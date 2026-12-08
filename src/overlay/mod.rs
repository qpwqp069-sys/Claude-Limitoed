//! Нативный Win32-оверлей маскота Claude-Limitoed (UpdateLayeredWindow, трей, хоткеи, Drag&Drop).

mod behavior;
mod docking;
mod menu;

use crate::archive_watcher::{
    check_archive_encryption, is_archive_ext, spawn_archive_watcher_thread, ArchiveEvent,
};
use crate::assets::{icon_ico_bytes, AssetBank, SkinId};
use crate::bubble::SpeechBubble;
use crate::cleaner::{is_drive_root, start_background_scan};
use crate::config::{save_settings, Position};
use crate::hotkeys::{HotkeyAction, HotkeyManager};
use crate::hub::ensure_hub_started;
use crate::persona::{ChatterLevel, PersonaEngine, PersonaReaction};
use crate::process_watcher::ProcessWatcher;
use crate::shared::{
    format_size, HubCommand, SharedState, WM_ARCHIVE_EVENTS, WM_CMD_FROM_HUB, WM_SYNC_SETTINGS,
};
use crate::state_machine::{MascotState, StateMachine};
use crate::system_monitor::{SystemFlags, SystemMonitor};
use crate::window_tracker::{WindowInfo, WindowTracker};
use rand::Rng;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, Shell_NotifyIconW, HDROP, NIF_ICON, NIF_MESSAGE,
    NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, UpdateLayeredWindow, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    HICON, HWND_NOTOPMOST, HWND_TOPMOST, IDC_HAND, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_COMMAND, WM_DESTROY, WM_DROPFILES, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const TRAY_ICON_ID: u32 = 1;
const WM_TRAYICON: u32 = WM_APP + 10;

pub(super) const TIMER_ANIM: usize = 1;
pub(super) const TIMER_BEHAVIOR: usize = 2;
pub(super) const TIMER_SYS_POLL: usize = 3;
pub(super) const TIMER_TIMER_TICK: usize = 4;
pub(super) const TIMER_CONTEXT_AMBIENT: usize = 5;

pub(super) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(super) fn truncate_title(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        format!(
            "{}...",
            s.chars()
                .take(max_chars.saturating_sub(3))
                .collect::<String>()
        )
    }
}

struct DibSurface {
    mem_dc: HDC,
    bmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl DibSurface {
    fn new() -> Self {
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(screen_dc);
            ReleaseDC(None, screen_dc);
            Self {
                mem_dc,
                bmp: HBITMAP::default(),
                old_obj: HGDIOBJ::default(),
                bits: std::ptr::null_mut(),
                width: 0,
                height: 0,
            }
        }
    }

    fn ensure_size(&mut self, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        if self.width == w && self.height == h && !self.bits.is_null() {
            return true;
        }
        unsafe {
            if !self.old_obj.0.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.bmp.0.is_null() {
                let _ = DeleteObject(self.bmp);
                self.bmp = HBITMAP::default();
                self.bits = std::ptr::null_mut();
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut ptr: *mut c_void = std::ptr::null_mut();
            if let Ok(bmp) = CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut ptr, None, 0)
            {
                self.old_obj = SelectObject(self.mem_dc, bmp);
                self.bmp = bmp;
                self.bits = ptr as *mut u8;
                self.width = w;
                self.height = h;
                return !self.bits.is_null();
            }
        }
        false
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.old_obj.0.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
            }
            if !self.bmp.0.is_null() {
                let _ = DeleteObject(self.bmp);
            }
            if !self.mem_dc.0.is_null() {
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

pub struct OverlayApp {
    pub(super) hwnd: HWND,
    pub(super) shared: Arc<Mutex<SharedState>>,
    pub(super) assets: AssetBank,
    pub(super) state_machine: StateMachine,
    pub(super) hotkeys: HotkeyManager,
    pub(super) win_tracker: WindowTracker,
    pub(super) sys_monitor: SystemMonitor,
    pub(super) prev_sys_flags: SystemFlags,
    pub(super) persona: PersonaEngine,
    pub(super) bubble: SpeechBubble,
    surface: DibSurface,
    tray_icon: HICON,
    wm_taskbar_created: u32,

    pub(super) pos_x: i32,
    pub(super) pos_y: i32,
    pub(super) frame_idx: usize,
    pub(super) flipped: bool,
    pub(super) visible: bool,
    pub(super) opacity_mult: f32,
    pub(super) fade_target: Option<f32>,
    pub(super) hide_after_fade: bool,
    pub(super) user_hidden: bool,
    pub(super) stealth_active: bool,
    pub(super) stealth_reason: Option<String>,
    pub(super) stealth_hide_at: Option<Instant>,

    // Физика прыжка (таймеры / эмоции)
    pub(super) jump_bounces_left: u8,
    pub(super) jump_step: u32,
    pub(super) jump_offset_y: i32,

    // Мышь, перетаскивание, поглаживание
    pub(super) dragging: bool,
    pub(super) drag_moved: bool,
    pub(super) drag_start_cursor: POINT,
    pub(super) drag_start_pos: (i32, i32),
    pub(super) hover_tracking: bool,
    pub(super) last_hover_pt: Option<POINT>,
    pub(super) last_hover_at: Instant,
    pub(super) pet_distance: f32,
    pub(super) pet_window_start: Instant,
    pub(super) last_pet_at: Instant,
    pub(super) last_interaction: Instant,

    // Автономная ходьба
    pub(super) walk_vx: i32,
    pub(super) walk_until: Option<Instant>,
    pub(super) next_walk_at: Instant,

    // Посадка на окна и тряска
    pub(super) dock_x_offset: f32,
    pub(super) last_dock_hwnd: isize,
    pub(super) win_move_hist: VecDeque<(Instant, i32, i32)>,
    pub(super) last_shake_at: Instant,

    // Напоминания и синхронизация
    pub(super) process_watcher: ProcessWatcher,
    pub(super) exiting_until: Option<Instant>,
    pub(super) last_reminder_at: Instant,
    pub(super) last_stats_push: Instant,
    pub(super) menu_windows: Vec<WindowInfo>,
}

impl OverlayApp {
    fn new(hwnd: HWND, hinstance: HINSTANCE, shared: Arc<Mutex<SharedState>>) -> Self {
        let mut rng = rand::thread_rng();
        let (start_x, start_y, poll_ms, sticky, is_light, init_skin) = {
            let mut st = shared.lock().unwrap();
            st.main_hwnd = hwnd.0 as isize;
            if st.settings.random_skin_on_open {
                let picked = SkinId::ALL[rng.gen_range(0..SkinId::ALL.len())];
                st.settings.skin = picked.key().to_string();
                save_settings(&st.settings);
                st.push_log(&format!(
                    "Выпал стартовый скин (25%): {}",
                    picked.display_name()
                ));
            }
            (
                st.settings.position.x,
                st.settings.position.y,
                st.settings.resource_poll_ms,
                st.settings.sticky_note.clone(),
                st.settings.theme == "light",
                SkinId::from_str(&st.settings.skin),
            )
        };

        let assets = AssetBank::load_embedded();
        let mut persona = PersonaEngine::load();
        let greet_line = persona.pick_formatted(init_skin, "greet", &[]);
        {
            let mut st = shared.lock().unwrap();
            st.push_log(&format!(
                "Загружено фраз характера: {} шт.",
                persona.total_phrase_count()
            ));
        }

        let mut sm = StateMachine::new();
        sm.trigger_transient(MascotState::Portal, 950);

        let tray_icon = menu::create_hicon_from_ico(icon_ico_bytes());
        let wm_taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

        let mut app = Self {
            hwnd,
            shared: Arc::clone(&shared),
            assets,
            state_machine: sm,
            hotkeys: HotkeyManager::new(),
            win_tracker: WindowTracker::new(),
            process_watcher: ProcessWatcher::new(),
            exiting_until: None,
            sys_monitor: SystemMonitor::new(),
            prev_sys_flags: SystemFlags::default(),
            persona,
            bubble: SpeechBubble::create(hinstance),
            surface: DibSurface::new(),
            tray_icon,
            wm_taskbar_created,
            pos_x: start_x,
            pos_y: start_y,
            frame_idx: 0,
            flipped: false,
            visible: true,
            opacity_mult: 0.05,
            fade_target: Some(1.0),
            hide_after_fade: false,
            user_hidden: false,
            stealth_active: false,
            stealth_reason: None,
            stealth_hide_at: None,
            jump_bounces_left: 0,
            jump_step: 0,
            jump_offset_y: 0,
            dragging: false,
            drag_moved: false,
            drag_start_cursor: POINT::default(),
            drag_start_pos: (start_x, start_y),
            hover_tracking: false,
            last_hover_pt: None,
            last_hover_at: Instant::now() - Duration::from_secs(10),
            pet_distance: 0.0,
            pet_window_start: Instant::now(),
            last_pet_at: Instant::now() - Duration::from_secs(10),
            last_interaction: Instant::now(),
            walk_vx: 3,
            walk_until: None,
            next_walk_at: Instant::now() + Duration::from_secs(6),
            dock_x_offset: 0.72,
            last_dock_hwnd: 0,
            win_move_hist: VecDeque::with_capacity(24),
            last_shake_at: Instant::now() - Duration::from_secs(10),
            last_reminder_at: Instant::now(),
            last_stats_push: Instant::now(),
            menu_windows: Vec::new(),
        };

        menu::enable_menus_for_theme(!is_light);
        app.bubble.light_theme = is_light;
        app.clamp_position();
        app.add_tray_icon();
        app.sync_hotkeys();
        app.apply_topmost();
        app.render_frame();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            DragAcceptFiles(hwnd, true);
        }
        if !sticky.trim().is_empty() {
            let (ax, ay) = app.bubble_anchor();
            app.bubble.set_sticky_note(&sticky, ax, ay);
        } else {
            let (ax, ay) = app.bubble_anchor();
            app.bubble.show_message(&greet_line, ax, ay, 2800);
        }
        app.arm_timers(poll_ms);
        spawn_archive_watcher_thread(shared);
        app
    }

    pub(super) fn current_skin(&self) -> SkinId {
        let key = self.shared.lock().unwrap().settings.skin.clone();
        SkinId::from_str(&key)
    }

    pub(super) fn current_chatter(&self) -> ChatterLevel {
        let lvl = self.shared.lock().unwrap().settings.chatter_level.clone();
        ChatterLevel::from_str(&lvl)
    }

    pub(super) fn current_scale(&self) -> f32 {
        self.shared.lock().unwrap().settings.scale.clamp(0.35, 1.80)
    }

    pub(super) fn clamp_position(&mut self) {
        let scale = self.current_scale();
        let (fw, fh) = AssetBank::frame_size(scale);
        let bounds = docking::virtual_screen_bounds();
        let head = AssetBank::head_pad(scale);
        let min_x = bounds.left - fw / 3;
        let max_x = (bounds.right - (fw * 2) / 3).max(min_x);
        let min_y = bounds.top - head;
        let max_y = (bounds.bottom - fh / 2).max(min_y);
        self.pos_x = self.pos_x.clamp(min_x, max_x);
        self.pos_y = self.pos_y.clamp(min_y, max_y);
    }

    pub(super) fn bubble_anchor(&self) -> (i32, i32) {
        let scale = self.current_scale();
        let (fw, _) = AssetBank::frame_size(scale);
        let head = AssetBank::head_pad(scale);
        (
            self.pos_x + fw / 2,
            self.pos_y + self.jump_offset_y + head / 2,
        )
    }

    fn arm_timers(&self, poll_ms: u64) {
        unsafe {
            SetTimer(
                self.hwnd,
                TIMER_ANIM,
                self.state_machine.current.interval_ms() as u32,
                None,
            );
            SetTimer(self.hwnd, TIMER_BEHAVIOR, 40, None);
            SetTimer(
                self.hwnd,
                TIMER_SYS_POLL,
                poll_ms.clamp(500, 15000) as u32,
                None,
            );
            SetTimer(self.hwnd, TIMER_TIMER_TICK, 1000, None);
            SetTimer(self.hwnd, TIMER_CONTEXT_AMBIENT, 450, None);
        }
    }

    pub(super) fn rearm_anim_timer(&self) {
        unsafe {
            SetTimer(
                self.hwnd,
                TIMER_ANIM,
                self.state_machine.current.interval_ms() as u32,
                None,
            );
        }
    }

    pub(super) fn trigger_jump(&mut self, bounces: u8) {
        if bounces == 0 {
            return;
        }
        self.jump_bounces_left = self.jump_bounces_left.max(bounces);
        if self.jump_offset_y == 0 {
            self.jump_step = 0;
        }
    }

    fn add_tray_icon(&self) {
        let tip_str = {
            let st = self.shared.lock().unwrap();
            let skin = SkinId::from_str(&st.settings.skin);
            format!("Claude-Limitoed • {}", skin.display_name())
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: self.tray_icon,
            ..Default::default()
        };
        let wide: Vec<u16> = tip_str.encode_utf16().take(127).collect();
        for (i, &c) in wide.iter().enumerate() {
            nid.szTip[i] = c;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    pub(super) fn update_tray_tooltip(&self) {
        let tip_str = {
            let st = self.shared.lock().unwrap();
            let skin = SkinId::from_str(&st.settings.skin);
            let timer_part = st
                .timers
                .nearest_summary()
                .map(|s| format!(" | ⏱ {}", s))
                .unwrap_or_default();
            if st.latest_stats.gpu_available {
                format!(
                    "{} | CPU {:.0}% RAM {:.0}% GPU {:.0}%{}",
                    skin.display_name(),
                    st.latest_stats.cpu_percent,
                    st.latest_stats.ram_percent,
                    st.latest_stats.gpu_percent,
                    timer_part
                )
            } else {
                format!(
                    "{} | CPU {:.0}% RAM {:.0}%{}",
                    skin.display_name(),
                    st.latest_stats.cpu_percent,
                    st.latest_stats.ram_percent,
                    timer_part
                )
            }
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        let wide: Vec<u16> = tip_str.encode_utf16().take(127).collect();
        for (i, &c) in wide.iter().enumerate() {
            nid.szTip[i] = c;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn remove_tray_icon(&self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    fn apply_topmost(&self) {
        let on_top = self.shared.lock().unwrap().settings.always_on_top;
        let insert_after = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn sync_hotkeys(&mut self) {
        let bindings = {
            let st = self.shared.lock().unwrap();
            vec![
                (st.settings.hotkey.clone(), HotkeyAction::ToggleMascot),
                (
                    st.settings.hotkey_sit_active.clone(),
                    HotkeyAction::ToggleSitActive,
                ),
                (st.settings.hotkey_hub.clone(), HotkeyAction::OpenHub),
            ]
        };
        self.hotkeys.sync_bindings(self.hwnd, bindings);
    }

    pub(super) fn render_frame(&mut self) {
        let (skin, scale, base_opacity) = {
            let st = self.shared.lock().unwrap();
            (
                SkinId::from_str(&st.settings.skin),
                st.settings.scale.clamp(0.35, 1.80),
                st.settings.opacity.clamp(0.25, 1.0),
            )
        };
        let state = self.state_machine.current;
        let Some(frame) = self
            .assets
            .get_scaled_frame(skin, state, self.frame_idx, scale, self.flipped)
        else {
            return;
        };

        if !self.surface.ensure_size(frame.width, frame.height) {
            return;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                frame.bgra.as_ptr(),
                self.surface.bits,
                frame.bgra.len(),
            );
            let pt_dst = POINT {
                x: self.pos_x,
                y: self.pos_y + self.jump_offset_y,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: frame.width,
                cy: frame.height,
            };
            let alpha =
                ((base_opacity * self.opacity_mult).clamp(0.0, 1.0) * 255.0).round() as u8;
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let screen_dc = GetDC(None);
            let _ = UpdateLayeredWindow(
                self.hwnd,
                screen_dc,
                Some(&pt_dst),
                Some(&sz),
                self.surface.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, screen_dc);
        }
        let (ax, ay) = self.bubble_anchor();
        self.bubble.reposition(ax, ay);
    }

    pub(super) fn set_visibility(&mut self, show: bool) {
        self.set_visibility_with_options(show, true, true);
    }

    pub(super) fn set_visibility_with_options(
        &mut self,
        show: bool,
        allow_random_skin: bool,
        announce_return: bool,
    ) {
        if show && (!self.visible || self.hide_after_fade) {
            let was_hidden = !self.visible;
            let (skin, is_random) = {
                let mut st = self.shared.lock().unwrap();
                let is_rand = allow_random_skin && st.settings.random_skin_on_open;
                if is_rand {
                    let mut rng = rand::thread_rng();
                    let picked = SkinId::ALL[rng.gen_range(0..SkinId::ALL.len())];
                    st.settings.skin = picked.key().to_string();
                    save_settings(&st.settings);
                    st.push_log(&format!(
                        "Выпал скин при открытии (25%): {}",
                        picked.display_name()
                    ));
                    st.request_hub_repaint();
                }
                (SkinId::from_str(&st.settings.skin), is_rand)
            };
            self.visible = true;
            self.hide_after_fade = false;
            self.opacity_mult = if was_hidden { 0.05 } else { self.opacity_mult.max(0.1) };
            self.fade_target = Some(1.0);
            self.state_machine.set_sleeping(false);
            self.state_machine.trigger_transient(MascotState::Portal, 950);
            self.rearm_anim_timer();
            self.render_frame();
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            if announce_return {
                let phrase = self.persona.pick_formatted(skin, "return_visible", &[]);
                let msg = if is_random {
                    format!("[{}] {}", skin.display_name(), phrase)
                } else {
                    phrase
                };
                self.say(&msg, 2600);
            }
            self.sync_timer_hud();
            self.update_tray_tooltip();
        } else if !show && self.visible {
            self.state_machine.trigger_transient(MascotState::Portal, 450);
            self.rearm_anim_timer();
            self.fade_target = Some(0.0);
            self.hide_after_fade = true;
            self.bubble.hide();
        }
    }

    pub(super) fn toggle_visibility(&mut self) {
        self.stealth_active = false;
        self.stealth_reason = None;
        self.stealth_hide_at = None;
        if self.visible && !self.hide_after_fade {
            self.user_hidden = true;
            self.set_visibility(false);
        } else {
            self.user_hidden = false;
            self.set_visibility(true);
        }
    }

    pub(super) fn sync_timer_hud(&mut self) {
        let (show_hud, summary) = {
            let st = self.shared.lock().unwrap();
            (st.settings.show_timer_hud, st.timers.active_hud_summary())
        };
        let (ax, ay) = self.bubble_anchor();
        if !self.visible || self.hide_after_fade || self.stealth_active || !show_hud {
            self.bubble.set_timer_text("", ax, ay);
        } else {
            self.bubble.set_timer_text(&summary, ax, ay);
        }
    }

    pub(super) fn say(&mut self, text: &str, duration_ms: u64) {
        if self.visible {
            let (ax, ay) = self.bubble_anchor();
            self.bubble.show_message(text, ax, ay, duration_ms);
        }
    }

    pub(super) fn apply_persona_reaction(&mut self, react: PersonaReaction) {
        if let Some(st) = react.state {
            self.state_machine.trigger_transient(st, react.state_ms);
            self.rearm_anim_timer();
        }
        if react.jump {
            self.trigger_jump(1);
        }
        self.say(&react.text, react.bubble_ms);
    }

    pub(super) fn select_skin(&mut self, skin: SkinId) {
        {
            let mut st = self.shared.lock().unwrap();
            st.settings.skin = skin.key().to_string();
            save_settings(&st.settings);
            st.push_log(&format!("Выбрана профессия: {}", skin.display_name()));
            st.request_hub_repaint();
        }
        self.state_machine.trigger_transient(MascotState::Happy, 1200);
        self.rearm_anim_timer();
        self.render_frame();
        self.update_tray_tooltip();
        let line = self.persona.pick_formatted(skin, "greet", &[]);
        self.say(&format!("[{}] {}", skin.display_name(), line), 2400);
    }

    pub(super) fn start_folder_or_disk_scan(&mut self, target: PathBuf, open_hub_tab: bool) {
        let is_disk = is_drive_root(&target);
        let short_name = target
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| target.to_str().unwrap_or("диск"))
            .to_string();

        let skin = self.current_skin();
        let line = self
            .persona
            .pick_formatted(skin, "cleaner_scan_start", &[("target", &short_name)]);
        self.state_machine.trigger_transient(MascotState::Curious, 2800);
        self.rearm_anim_timer();
        let prefix = if is_disk { "💾 " } else { "🧹 " };
        self.say(&format!("{}{}", prefix, line), 2600);
        start_background_scan(target, Arc::clone(&self.shared));
        if open_hub_tab {
            self.open_hub(2);
        }
    }

    fn handle_dropped_files(&mut self, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        self.last_interaction = Instant::now();
        self.state_machine.set_sleeping(false);
        let skin = self.current_skin();

        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut files: Vec<PathBuf> = Vec::new();
        for p in paths {
            let path = PathBuf::from(&p);
            if path.is_dir() {
                dirs.push(path);
            } else {
                files.push(path);
            }
        }

        if let Some(first_dir) = dirs.into_iter().next() {
            self.start_folder_or_disk_scan(first_dir, true);
        }
        if files.is_empty() {
            return;
        }

        for path in &files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("файл")
                .to_string();

            if is_archive_ext(path) {
                match check_archive_encryption(path) {
                    Some(false) => {
                        {
                            let mut st = self.shared.lock().unwrap();
                            st.push_log(&format!("🛡 Архив «{}» БЕЗ ПАРОЛЯ!", name));
                        }
                        self.state_machine.trigger_transient(MascotState::Guard, 4200);
                        self.rearm_anim_timer();
                        let line = self.persona.pick_formatted(
                            skin,
                            "archive_unprotected",
                            &[("name", &name), ("source", "Drag&Drop")],
                        );
                        self.say(&line, 3800);
                        return;
                    }
                    Some(true) => {
                        {
                            let mut st = self.shared.lock().unwrap();
                            st.push_log(&format!("🛡 Архив «{}» защищён паролем ✔", name));
                        }
                        self.state_machine.trigger_transient(MascotState::Happy, 1800);
                        self.rearm_anim_timer();
                        let line = self.persona.pick_formatted(
                            skin,
                            "archive_protected",
                            &[("name", &name), ("source", "Drag&Drop")],
                        );
                        self.say(&line, 2800);
                        return;
                    }
                    None => {}
                }
            }
        }

        if let Some(first) = files.first() {
            let name = first
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("файл")
                .to_string();
            let ext = first
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            let cat = if matches!(
                ext.as_str(),
                "rs" | "py" | "js" | "ts" | "tsx" | "c" | "cpp" | "h" | "json" | "toml" | "md"
            ) {
                "drop_file_code"
            } else if matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "mp4" | "mkv" | "mp3" | "wav"
            ) {
                "drop_file_media"
            } else {
                "drop_file_other"
            };
            self.state_machine.trigger_transient(MascotState::Curious, 2000);
            self.rearm_anim_timer();
            let line = self
                .persona
                .pick_formatted(skin, cat, &[("name", &truncate_title(&name, 20))]);
            self.say(&line, 2800);
        }
    }

    fn process_archive_events(&mut self) {
        let events: Vec<ArchiveEvent> = {
            let mut st = self.shared.lock().unwrap();
            std::mem::take(&mut st.pending_archive_events)
        };
        if events.is_empty() {
            return;
        }
        let skin = self.current_skin();
        for ev in events {
            match ev {
                ArchiveEvent::ArchiverDetected { source, title } => {
                    let mut st = self.shared.lock().unwrap();
                    st.push_log(&format!(
                        "Обнаружен архиватор {}: {}",
                        source,
                        truncate_title(&title, 44)
                    ));
                }
                ArchiveEvent::WrongPasswordDialog { source, detail } => {
                    {
                        let mut st = self.shared.lock().unwrap();
                        st.push_log(&format!(
                            "🛡 Неверный пароль в {} ({})",
                            source,
                            truncate_title(&detail, 40)
                        ));
                    }
                    self.state_machine.trigger_transient(MascotState::Guard, 4500);
                    self.rearm_anim_timer();
                    let line = self.persona.pick_formatted(
                        skin,
                        "archive_wrong_password",
                        &[("source", &source)],
                    );
                    self.say(&line, 4000);
                }
                ArchiveEvent::ArchiveChecked {
                    path,
                    encrypted,
                    source,
                } => {
                    let name = Path::new(&path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&path)
                        .to_string();
                    if !encrypted {
                        {
                            let mut st = self.shared.lock().unwrap();
                            st.push_log(&format!(
                                "🛡 Архив «{}» ({}) БЕЗ ПАРОЛЯ!",
                                name, source
                            ));
                        }
                        self.state_machine.trigger_transient(MascotState::Guard, 4500);
                        self.rearm_anim_timer();
                        let line = self.persona.pick_formatted(
                            skin,
                            "archive_unprotected",
                            &[("name", &truncate_title(&name, 20)), ("source", &source)],
                        );
                        self.say(&line, 4200);
                    } else {
                        let mut st = self.shared.lock().unwrap();
                        st.push_log(&format!(
                            "🛡 Архив «{}» ({}) защищён паролем ✔",
                            name, source
                        ));
                    }
                }
            }
        }
    }

    fn handle_hub_commands(&mut self) {
        let cmds: Vec<HubCommand> = {
            let mut st = self.shared.lock().unwrap();
            std::mem::take(&mut st.pending_commands)
        };
        let skin = self.current_skin();
        for cmd in cmds {
            match cmd {
                HubCommand::SelectSkin(s) => self.select_skin(s),
                HubCommand::SeatOnWindow(hwnd, title) => self.seat_on_window(hwnd, title),
                HubCommand::EnableActiveDock => self.enable_active_dock(),
                HubCommand::LeaveWindow => self.leave_window(None),
                HubCommand::RefreshOpenWindows => {
                    let wins = self.win_tracker.list_open_windows();
                    let mut st = self.shared.lock().unwrap();
                    st.open_windows = wins;
                    st.request_hub_repaint();
                }
                HubCommand::ToggleVisibility => self.toggle_visibility(),
                HubCommand::SetStickyNote(note) => {
                    let (ax, ay) = self.bubble_anchor();
                    self.bubble.set_sticky_note(&note, ax, ay);
                }
                HubCommand::SayMessage(msg) => self.say(&msg, 2800),
                HubCommand::ReloadPersona(cat) => {
                    self.persona = PersonaEngine::load();
                    let sample = if !cat.is_empty() {
                        self.persona.pick_formatted(skin, &cat, &[])
                    } else {
                        "✨ Запомнил новые фразы!".to_string()
                    };
                    self.state_machine.trigger_transient(MascotState::Happy, 1800);
                    self.rearm_anim_timer();
                    self.say(&sample, 3000);
                }
                HubCommand::TimerStarted(label, _secs) => {
                    let line = self
                        .persona
                        .pick_formatted(skin, "timer_start", &[("label", &label)]);
                    self.state_machine.trigger_transient(MascotState::Action, 1400);
                    self.rearm_anim_timer();
                    self.say(&line, 2500);
                    self.sync_timer_hud();
                    self.update_tray_tooltip();
                }
                HubCommand::RefreshOverlayAppearance => {
                    self.clamp_position();
                    self.render_frame();
                }
                HubCommand::StartScan(path_str) => {
                    self.start_folder_or_disk_scan(PathBuf::from(path_str), false);
                }
                HubCommand::ScanFinished {
                    target,
                    is_disk,
                    item_count,
                    reclaimable_bytes,
                    safe_junk_bytes,
                } => {
                    let short = truncate_title(&target, 18);
                    if item_count == 0 {
                        self.state_machine.trigger_transient(MascotState::Happy, 2400);
                        let line = self
                            .persona
                            .pick_formatted(skin, "cleaner_clean", &[("target", &short)]);
                        self.say(&line, 3000);
                    } else {
                        let st_anim = if safe_junk_bytes > 0 {
                            MascotState::Happy
                        } else {
                            MascotState::Curious
                        };
                        self.state_machine.trigger_transient(st_anim, 2600);
                        let junk_s = format_size(safe_junk_bytes);
                        let total_s = format_size(reclaimable_bytes);
                        let line = self.persona.pick_formatted(
                            skin,
                            "cleaner_dirty",
                            &[("target", &short), ("junk", &junk_s), ("total", &total_s)],
                        );
                        let prefix = if is_disk { "💾 " } else { "🧹 " };
                        self.say(&format!("{}{}", prefix, line), 3600);
                    }
                    self.rearm_anim_timer();
                }
            }
        }
    }

    fn sync_from_settings(&mut self) {
        let (poll_ms, sticky, dock_active, is_light) = {
            let st = self.shared.lock().unwrap();
            (
                st.settings.resource_poll_ms,
                st.settings.sticky_note.clone(),
                st.settings.dock_to_active_window,
                st.settings.theme == "light",
            )
        };
        menu::enable_menus_for_theme(!is_light);
        self.apply_topmost();
        self.sync_hotkeys();
        self.clamp_position();
        let (ax, ay) = self.bubble_anchor();
        self.bubble.set_light_theme(is_light, ax, ay);
        self.bubble.set_sticky_note(&sticky, ax, ay);
        self.sync_timer_hud();
        if !dock_active && self.shared.lock().unwrap().pinned_hwnd.is_none() {
            self.state_machine.set_sitting(false);
        }
        unsafe {
            SetTimer(
                self.hwnd,
                TIMER_SYS_POLL,
                poll_ms.clamp(500, 15000) as u32,
                None,
            );
        }
        self.render_frame();
        self.update_tray_tooltip();
    }

    pub(super) fn open_hub(&mut self, tab: usize) {
        let wins = self.win_tracker.list_open_windows();
        self.shared.lock().unwrap().open_windows = wins;
        ensure_hub_started(Arc::clone(&self.shared), tab);
    }

    fn on_mascot_tapped(&mut self) {
        let skin = self.current_skin();
        let react = self.persona.on_tap(skin);
        if react.jump {
            self.shared
                .lock()
                .unwrap()
                .push_log("Лимитоед разозлился от серии тапов!");
        }
        self.apply_persona_reaction(react);
    }

    fn request_exit(&mut self) {
        if self.exiting_until.is_some() {
            return;
        }
        if !self.visible {
            self.visible = true;
            self.opacity_mult = 1.0;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        self.hide_after_fade = false;
        self.fade_target = None;
        self.opacity_mult = self.opacity_mult.max(0.85);
        self.walk_until = None;
        self.state_machine.set_walking(false);
        self.state_machine.set_sleeping(false);
        self.state_machine.set_manual_override(None);
        self.state_machine.trigger_transient(MascotState::Happy, 1800);
        self.rearm_anim_timer();
        self.trigger_jump(2);
        let skin = self.current_skin();
        let bye = self.persona.pick_formatted(skin, "goodbye", &[]);
        self.say(&bye, 1800);
        self.render_frame();
        self.exiting_until = Some(Instant::now() + Duration::from_millis(1450));
    }

    pub(super) fn finalize_exit(&mut self) {
        {
            let mut st = self.shared.lock().unwrap();
            st.app_exiting = true;
            if let Some(ctx) = st.egui_ctx.clone() {
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                ctx.request_repaint();
            }
        }
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_DESTROY, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<OverlayApp>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*ptr;

    if let Ok(app_ref) = cell.try_borrow() {
        let tbc = app_ref.wm_taskbar_created;
        drop(app_ref);
        if tbc != 0 && msg == tbc {
            if let Ok(app) = cell.try_borrow_mut() {
                app.add_tray_icon();
            }
            return LRESULT(0);
        }
    }

    match msg {
        WM_TIMER => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                match wparam.0 {
                    TIMER_ANIM => app.on_anim_tick(),
                    TIMER_BEHAVIOR => app.on_behavior_tick(),
                    TIMER_SYS_POLL => app.on_system_poll(),
                    TIMER_TIMER_TICK => app.on_timer_countdown_tick(),
                    TIMER_CONTEXT_AMBIENT => app.on_context_and_ambient_tick(),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                app.dragging = true;
                app.drag_moved = false;
                app.drag_start_cursor = pt;
                app.drag_start_pos = (app.pos_x, app.pos_y);
                app.last_interaction = Instant::now();
                app.state_machine.set_sleeping(false);
                app.walk_until = None;
                app.state_machine.set_walking(false);
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);

                if app.dragging {
                    let dx = pt.x - app.drag_start_cursor.x;
                    let dy = pt.y - app.drag_start_cursor.y;
                    if !app.drag_moved && (dx.abs() > 4 || dy.abs() > 4) {
                        app.drag_moved = true;
                        let skin = app.current_skin();
                        let line = app.persona.pick_formatted(skin, "drag_start", &[]);
                        app.say(&line, 1800);
                    }
                    if app.is_docked() && dy.abs() > 28 {
                        let skin = app.current_skin();
                        let line = app.persona.pick_formatted(skin, "dock_detach", &[]);
                        app.leave_window(Some(&line));
                    }
                    app.pos_x = app.drag_start_pos.0 + dx;
                    app.pos_y = app.drag_start_pos.1 + dy;
                    app.clamp_position();
                    app.render_frame();
                } else {
                    if !app.hover_tracking {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        app.hover_tracking = true;
                    }
                    let now = Instant::now();
                    if now.duration_since(app.last_hover_at) > Duration::from_millis(1500) {
                        app.pet_window_start = now;
                        app.pet_distance = 0.0;
                        app.last_hover_pt = None;
                    } else if now.duration_since(app.pet_window_start) > Duration::from_millis(1600) {
                        app.pet_window_start = now;
                        app.pet_distance = 0.0;
                    }
                    app.last_hover_at = now;
                    if let Some(prev) = app.last_hover_pt {
                        let d = (((pt.x - prev.x).pow(2) + (pt.y - prev.y).pow(2)) as f32).sqrt();
                        if d > 1.0 && d <= 45.0 {
                            app.pet_distance += d;
                        }
                        if app.pet_distance > 85.0
                            && app.last_pet_at.elapsed() > Duration::from_secs(3)
                        {
                            app.pet_distance = 0.0;
                            app.last_pet_at = now;
                            app.last_interaction = now;
                            app.state_machine.set_sleeping(false);
                            let skin = app.current_skin();
                            let react = app.persona.on_pet(skin);
                            app.apply_persona_reaction(react);
                            app.shared.lock().unwrap().push_log("Погладили лимитоеда");
                        }
                    }
                    app.last_hover_pt = Some(pt);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                app.hover_tracking = false;
                app.last_hover_pt = None;
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                if app.dragging {
                    let _ = ReleaseCapture();
                    app.dragging = false;
                    if app.drag_moved {
                        {
                            let mut st = app.shared.lock().unwrap();
                            st.settings.position = Position {
                                x: app.pos_x,
                                y: app.pos_y,
                            };
                            save_settings(&st.settings);
                        }
                        let skin = app.current_skin();
                        let line = app.persona.pick_formatted(skin, "drag_drop", &[]);
                        app.say(&line, 1800);
                    } else {
                        app.on_mascot_tapped();
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                if app.dragging {
                    let _ = ReleaseCapture();
                    app.dragging = false;
                }
                app.open_hub(0);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            menu::display_context_menu(hwnd, cell);
            LRESULT(0)
        }
        WM_TRAYICON => {
            let ev = (lparam.0 as u32) & 0xFFFF;
            match ev {
                WM_RBUTTONUP => {
                    menu::display_context_menu(hwnd, cell);
                }
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    if let Ok(mut app) = cell.try_borrow_mut() {
                        if !app.visible {
                            app.set_visibility(true);
                        }
                        app.open_hub(0);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd_id = (wparam.0 & 0xFFFF) as u32;
            if let Ok(mut app) = cell.try_borrow_mut() {
                app.handle_menu_command(cmd_id);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            let hk_id = wparam.0 as i32;
            if let Ok(mut app) = cell.try_borrow_mut() {
                if let Some(action) = app.hotkeys.action_for_id(hk_id) {
                    match action {
                        HotkeyAction::ToggleMascot => app.toggle_visibility(),
                        HotkeyAction::ToggleSitActive => app.toggle_active_dock(),
                        HotkeyAction::OpenHub => app.open_hub(0),
                    }
                }
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut c_void);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len > 0 {
                    let mut buf = vec![0u16; len as usize + 1];
                    let written = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if written > 0 {
                        let s = String::from_utf16_lossy(&buf[..written as usize]);
                        paths.push(s);
                    }
                }
            }
            DragFinish(hdrop);
            if let Ok(mut app) = cell.try_borrow_mut() {
                app.handle_dropped_files(paths);
            }
            LRESULT(0)
        }
        WM_SYNC_SETTINGS => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                app.sync_from_settings();
            }
            LRESULT(0)
        }
        WM_CMD_FROM_HUB => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                app.handle_hub_commands();
            }
            LRESULT(0)
        }
        WM_ARCHIVE_EVENTS => {
            if let Ok(mut app) = cell.try_borrow_mut() {
                app.process_archive_events();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<OverlayApp>;
            if !ptr.is_null() {
                let boxed = Box::from_raw(ptr);
                if let Ok(mut app) = boxed.try_borrow_mut() {
                    {
                        let mut st = app.shared.lock().unwrap();
                        st.app_exiting = true;
                        if let Some(ctx) = st.egui_ctx.clone() {
                            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                            ctx.request_repaint();
                        }
                    }
                    app.hotkeys.unregister_all(hwnd);
                    app.remove_tray_icon();
                    if !app.tray_icon.0.is_null() {
                        let _ = DestroyIcon(app.tray_icon);
                    }
                }
                drop(boxed);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run(shared: Arc<Mutex<SharedState>>, initial_scan: Option<PathBuf>) {
    unsafe {
        let hmod = GetModuleHandleW(None).unwrap_or_default();
        let hinstance = HINSTANCE(hmod.0);
        let class_name = w!("ClaudeLimitoedOverlayClass");

        let cursor = LoadCursorW(None, IDC_HAND).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            w!("Claude-Limitoed"),
            WS_POPUP,
            100,
            100,
            200,
            200,
            None,
            None,
            hinstance,
            None,
        )
        .expect("Failed to create Claude-Limitoed overlay window");

        let app = Box::new(RefCell::new(OverlayApp::new(hwnd, hinstance, shared)));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(app) as isize);

        if let Some(scan_path) = initial_scan {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<OverlayApp>;
            if !ptr.is_null() {
                if let Ok(mut guard) = (*ptr).try_borrow_mut() {
                    guard.start_folder_or_disk_scan(scan_path, true);
                }
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
