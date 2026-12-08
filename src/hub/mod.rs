//! Главное окно панели управления «Claude-Limitoed» на eframe / egui.

mod tabs;
pub(crate) mod theme;

use self::theme::{accent_btn, apply_theme_visuals, card_frame, danger_btn, meter_color, soft_btn, HubPalette};
use crate::assets::{cutout_bytes, ui_font_bytes, SkinId};
use crate::cleaner::list_mounted_drives;
use crate::config::save_settings;
use crate::shared::{HubCommand, SharedState, WM_SYNC_SETTINGS};
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, RichText, Rounding, Stroke, Vec2};
use image::ImageFormat;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, EnumThreadWindows, GetWindowTextW, IsIconic, IsWindow, IsWindowVisible,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_WNDPROC, HWND_TOP,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW, WM_CLOSE, WNDPROC,
};
use winit::platform::windows::EventLoopBuilderExtWindows;

fn find_hub_hwnd_on_current_thread() -> isize {
    struct Search {
        exact: isize,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Search);
        let mut buf = [0u16; 128];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title == "Claude-Limitoed" {
                ctx.exact = hwnd.0 as isize;
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut s = Search { exact: 0 };
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(enum_cb),
            LPARAM(&mut s as *mut Search as isize),
        );
    }
    s.exact
}

static ORIG_HUB_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static SUBCLASSED_HUB_HWND: AtomicIsize = AtomicIsize::new(0);
static HUB_SHARED_CELL: OnceLock<Arc<Mutex<SharedState>>> = OnceLock::new();

unsafe extern "system" fn hub_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        let exiting = HUB_SHARED_CELL
            .get()
            .and_then(|sh| sh.lock().ok().map(|st| st.app_exiting))
            .unwrap_or(false);
        if !exiting {
            let _ = ShowWindow(hwnd, SW_HIDE);
            if let Some(sh) = HUB_SHARED_CELL.get() {
                if let Ok(mut st) = sh.lock() {
                    st.hub_visible = false;
                }
            }
            return LRESULT(0);
        }
    }
    let orig = ORIG_HUB_WNDPROC.load(Ordering::Relaxed);
    if orig != 0 {
        let f: WNDPROC = std::mem::transmute(orig);
        return CallWindowProcW(f, hwnd, msg, wparam, lparam);
    }
    LRESULT(0)
}

fn ensure_hub_subclassed(hwnd_val: isize, shared: &Arc<Mutex<SharedState>>) {
    if hwnd_val == 0 || SUBCLASSED_HUB_HWND.load(Ordering::Relaxed) == hwnd_val {
        return;
    }
    let _ = HUB_SHARED_CELL.set(Arc::clone(shared));
    unsafe {
        let hwnd = HWND(hwnd_val as *mut c_void);
        if IsWindow(hwnd).as_bool() {
            let prev = SetWindowLongPtrW(
                hwnd,
                GWLP_WNDPROC,
                hub_subclass_proc as *const () as isize,
            );
            if prev != 0 {
                ORIG_HUB_WNDPROC.store(prev, Ordering::Relaxed);
                SUBCLASSED_HUB_HWND.store(hwnd_val, Ordering::Relaxed);
            }
        }
    }
}

fn show_hub_win32(hwnd_val: isize) {
    if hwnd_val == 0 {
        return;
    }
    unsafe {
        let hwnd = HWND(hwnd_val as *mut c_void);
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn hide_hub_win32(hwnd_val: isize) {
    if hwnd_val == 0 {
        return;
    }
    unsafe {
        let hwnd = HWND(hwnd_val as *mut c_void);
        if IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub fn ensure_hub_started(shared: Arc<Mutex<SharedState>>, tab: usize) {
    let (need_spawn, hub_hwnd, ctx_opt) = {
        let mut st = shared.lock().unwrap();
        st.hub_tab = tab;
        st.hub_visible = true;
        let spawn = if !st.hub_thread_started {
            st.hub_thread_started = true;
            true
        } else {
            false
        };
        (spawn, st.hub_hwnd, st.egui_ctx.clone())
    };

    if !need_spawn {
        show_hub_win32(hub_hwnd);
        if let Some(ctx) = ctx_opt {
            ctx.request_repaint();
        }
        return;
    }

    std::thread::spawn(move || {
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Claude-Limitoed")
                .with_decorations(false)
                .with_transparent(true)
                .with_inner_size([960.0, 680.0])
                .with_min_inner_size([860.0, 620.0])
                .with_resizable(true),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        };

        let shared_ref = Arc::clone(&shared);
        let shared_cleanup = Arc::clone(&shared);
        let _ = eframe::run_native(
            "ClaudeLimitoedHub",
            options,
            Box::new(move |cc| {
                let init_theme = {
                    let st = shared_ref.lock().unwrap();
                    st.settings.theme.clone()
                };
                setup_fonts(&cc.egui_ctx);
                apply_theme_visuals(&cc.egui_ctx, &HubPalette::from_theme(&init_theme));
                let found_hwnd = find_hub_hwnd_on_current_thread();
                ensure_hub_subclassed(found_hwnd, &shared_ref);
                {
                    let mut st = shared_ref.lock().unwrap();
                    st.egui_ctx = Some(cc.egui_ctx.clone());
                    if found_hwnd != 0 {
                        st.hub_hwnd = found_hwnd;
                    }
                }
                Ok(Box::new(MascotHubApp::new(cc, shared_ref, init_theme)))
            }),
        );
        if let Ok(mut st) = shared_cleanup.lock() {
            st.hub_thread_started = false;
            st.hub_hwnd = 0;
            st.egui_ctx = None;
            st.hub_visible = false;
        };
    });
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "nunito".to_owned(),
        FontData::from_static(ui_font_bytes()),
    );
    if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
        fam.insert(0, "nunito".to_owned());
    }

    if let Ok(emoji_bytes) = std::fs::read(r"C:\Windows\Fonts\seguiemj.ttf") {
        fonts
            .font_data
            .insert("seguiemj".to_owned(), FontData::from_owned(emoji_bytes));
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            let pos = fam.len().min(1);
            fam.insert(pos, "seguiemj".to_owned());
        }
    }
    if let Ok(segoe_bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoeui".to_owned(), FontData::from_owned(segoe_bytes));
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            let pos = fam.len().min(2);
            fam.insert(pos, "segoeui".to_owned());
        }
    }
    for mono_path in [
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(mono_path) {
            fonts
                .font_data
                .insert("mono_ui".to_owned(), FontData::from_owned(bytes));
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.insert(0, "mono_ui".to_owned());
            }
            break;
        }
    }

    ctx.set_fonts(fonts);
}

#[derive(Clone, PartialEq)]
pub(super) enum CaptureTarget {
    MainToggle,
    SitActive,
    OpenHub,
}

enum KeyCaptureResult {
    Captured(String),
    Cancelled,
}

pub struct MascotHubApp {
    pub(super) shared: Arc<Mutex<SharedState>>,
    pub(super) textures: HashMap<SkinId, egui::TextureHandle>,
    pub(super) applied_theme: String,
    pub(super) selected_window_hwnd: Option<isize>,
    pub(super) capturing: Option<CaptureTarget>,
    pub(super) timer_name_draft: String,
    pub(super) timer_mins_draft: u32,
    pub(super) timer_secs_draft: u32,
    pub(super) timer_err_note: String,
    pub(super) sticky_draft: String,
    pub(super) reminders_draft: String,
    pub(super) cleaner_filter: usize,
    pub(super) confirm_perm_delete: bool,
    pub(super) was_visible: bool,
    pub(super) autostart_enabled: bool,
    pub(super) custom_cat_idx: usize,
    pub(super) custom_lines_draft: String,
    pub(super) custom_save_note: String,
}

impl MascotHubApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        shared: Arc<Mutex<SharedState>>,
        init_theme: String,
    ) -> Self {
        let mut textures = HashMap::new();
        for &skin in SkinId::ALL {
            if let Ok(img) = image::load_from_memory_with_format(cutout_bytes(skin), ImageFormat::Png)
            {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                let tex = cc.egui_ctx.load_texture(
                    format!("skin_{}", skin.key()),
                    color_image,
                    egui::TextureOptions::NEAREST,
                );
                textures.insert(skin, tex);
            }
        }

        let (sticky, reminders) = {
            let st = shared.lock().unwrap();
            (
                st.settings.sticky_note.clone(),
                st.settings.reminders.join("\n"),
            )
        };

        let autostart_enabled = crate::config::is_windows_autostart_enabled();
        let init_cat = crate::persona::CUSTOM_CATEGORIES[0].0;
        let custom_lines_draft = crate::persona::load_custom_category_lines(init_cat).join("\n");

        Self {
            shared,
            textures,
            applied_theme: init_theme,
            selected_window_hwnd: None,
            capturing: None,
            timer_name_draft: "Учёба".to_string(),
            timer_mins_draft: 25,
            timer_secs_draft: 0,
            timer_err_note: String::new(),
            sticky_draft: sticky,
            reminders_draft: reminders,
            cleaner_filter: 0,
            confirm_perm_delete: false,
            was_visible: true,
            autostart_enabled,
            custom_cat_idx: 0,
            custom_lines_draft,
            custom_save_note: String::new(),
        }
    }

    fn key_to_combo(ctx: &egui::Context) -> Option<KeyCaptureResult> {
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = ev
                {
                    if *key == egui::Key::Escape {
                        return Some(KeyCaptureResult::Cancelled);
                    }
                    let (key_name, is_fn_key) = match key {
                        egui::Key::A => ("A", false),
                        egui::Key::B => ("B", false),
                        egui::Key::C => ("C", false),
                        egui::Key::D => ("D", false),
                        egui::Key::E => ("E", false),
                        egui::Key::F => ("F", false),
                        egui::Key::G => ("G", false),
                        egui::Key::H => ("H", false),
                        egui::Key::I => ("I", false),
                        egui::Key::J => ("J", false),
                        egui::Key::K => ("K", false),
                        egui::Key::L => ("L", false),
                        egui::Key::M => ("M", false),
                        egui::Key::N => ("N", false),
                        egui::Key::O => ("O", false),
                        egui::Key::P => ("P", false),
                        egui::Key::Q => ("Q", false),
                        egui::Key::R => ("R", false),
                        egui::Key::S => ("S", false),
                        egui::Key::T => ("T", false),
                        egui::Key::U => ("U", false),
                        egui::Key::V => ("V", false),
                        egui::Key::W => ("W", false),
                        egui::Key::X => ("X", false),
                        egui::Key::Y => ("Y", false),
                        egui::Key::Z => ("Z", false),
                        egui::Key::Num0 => ("0", false),
                        egui::Key::Num1 => ("1", false),
                        egui::Key::Num2 => ("2", false),
                        egui::Key::Num3 => ("3", false),
                        egui::Key::Num4 => ("4", false),
                        egui::Key::Num5 => ("5", false),
                        egui::Key::Num6 => ("6", false),
                        egui::Key::Num7 => ("7", false),
                        egui::Key::Num8 => ("8", false),
                        egui::Key::Num9 => ("9", false),
                        egui::Key::F1 => ("F1", true),
                        egui::Key::F2 => ("F2", true),
                        egui::Key::F3 => ("F3", true),
                        egui::Key::F4 => ("F4", true),
                        egui::Key::F5 => ("F5", true),
                        egui::Key::F6 => ("F6", true),
                        egui::Key::F7 => ("F7", true),
                        egui::Key::F8 => ("F8", true),
                        egui::Key::F9 => ("F9", true),
                        egui::Key::F10 => ("F10", true),
                        egui::Key::F11 => ("F11", true),
                        egui::Key::F12 => ("F12", true),
                        egui::Key::ArrowUp => ("Up", false),
                        egui::Key::ArrowDown => ("Down", false),
                        egui::Key::ArrowLeft => ("Left", false),
                        egui::Key::ArrowRight => ("Right", false),
                        _ => continue,
                    };
                    let has_mod = modifiers.ctrl || modifiers.shift || modifiers.alt;
                    if !has_mod && !is_fn_key {
                        continue;
                    }
                    let mut parts = Vec::new();
                    if modifiers.ctrl {
                        parts.push("Ctrl");
                    }
                    if modifiers.shift {
                        parts.push("Shift");
                    }
                    if modifiers.alt {
                        parts.push("Alt");
                    }
                    parts.push(key_name);
                    return Some(KeyCaptureResult::Captured(parts.join("+")));
                }
            }
            None
        })
    }

    pub(super) fn apply_and_save(&self) {
        let mut st = self.shared.lock().unwrap();
        let lines: Vec<String> = self
            .reminders_draft
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        st.settings.reminders = lines;
        st.settings.sticky_note = self.sticky_draft.trim().to_string();
        save_settings(&st.settings);
        st.notify_main(WM_SYNC_SETTINGS);
    }
}

impl eframe::App for MascotHubApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (hub_hwnd, hub_visible, theme_str, app_exiting) = {
            let mut st = self.shared.lock().unwrap();
            if st.hub_hwnd == 0 {
                let h = find_hub_hwnd_on_current_thread();
                if h != 0 {
                    st.hub_hwnd = h;
                }
            }
            (
                st.hub_hwnd,
                st.hub_visible,
                st.settings.theme.clone(),
                st.app_exiting,
            )
        };
        if app_exiting {
            return;
        }
        ensure_hub_subclassed(hub_hwnd, &self.shared);

        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            hide_hub_win32(hub_hwnd);
            if let Ok(mut st) = self.shared.lock() {
                st.hub_visible = false;
            }
            self.was_visible = false;
            return;
        }

        if !hub_visible {
            hide_hub_win32(hub_hwnd);
            self.was_visible = false;
            return;
        } else if !self.was_visible {
            show_hub_win32(hub_hwnd);
            self.was_visible = true;
            if let Ok(mut st) = self.shared.lock() {
                self.sticky_draft = st.settings.sticky_note.clone();
                self.reminders_draft = st.settings.reminders.join("\n");
                st.send_command(HubCommand::RefreshOpenWindows);
            }
        }

        let p = HubPalette::from_theme(&theme_str);
        if self.applied_theme != theme_str {
            self.applied_theme = theme_str.clone();
            apply_theme_visuals(ctx, &p);
        }

        // Захват хоткея
        if let Some(target) = self.capturing.clone() {
            if let Some(res) = Self::key_to_combo(ctx) {
                if let KeyCaptureResult::Captured(combo) = res {
                    let mut st = self.shared.lock().unwrap();
                    match target {
                        CaptureTarget::MainToggle => st.settings.hotkey = combo,
                        CaptureTarget::SitActive => st.settings.hotkey_sit_active = combo,
                        CaptureTarget::OpenHub => st.settings.hotkey_hub = combo,
                    }
                    save_settings(&st.settings);
                    st.notify_main(WM_SYNC_SETTINGS);
                }
                self.capturing = None;
            }
        }

        let outer_frame = egui::Frame::none()
            .fill(p.bg_main)
            .stroke(Stroke::new(2.0_f32, p.accent))
            .rounding(Rounding::same(16.0_f32))
            .inner_margin(egui::Margin::same(14.0_f32));

        egui::CentralPanel::default().frame(outer_frame).show(ctx, |ui| {
            let (
                skin_now,
                dock_text,
                active_tab,
                stats,
                cpu_thr,
                ram_thr,
                gpu_thr,
                disk_thr,
                drives,
                timer_cnt,
                has_active_timers,
            ) = {
                let st = self.shared.lock().unwrap();
                (
                    SkinId::from_str(&st.settings.skin),
                    st.dock_status_text(),
                    st.hub_tab,
                    st.latest_stats,
                    st.settings.cpu_panic_threshold,
                    st.settings.ram_tired_threshold,
                    st.settings.gpu_tired_threshold,
                    st.settings.disk_tired_threshold,
                    st.cleaner_drives.clone(),
                    st.timers.timers.len(),
                    !st.timers.timers.is_empty(),
                )
            };

            if has_active_timers {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }

            // Шапка
            ui.horizontal(|ui| {
                if let Some(tex) = self.textures.get(&skin_now) {
                    let sz = tex.size_vec2();
                    let scale = (38.0 / sz.y).min(38.0 / sz.x);
                    ui.image(egui::load::SizedTexture::new(tex.id(), sz * scale));
                }
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Claude-Limitoed")
                            .size(16.5)
                            .strong()
                            .color(p.text_main),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{}  •  Таймеров: {}/3  •  {}",
                            skin_now.display_name(),
                            timer_cnt,
                            dock_text
                        ))
                        .size(11.5)
                        .color(p.text_muted),
                    );
                });

                let avail_w = (ui.available_width() - 285.0).max(16.0);
                let drag_rect = ui.allocate_response(Vec2::new(avail_w, 38.0), egui::Sense::drag());
                if drag_rect.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                let theme_btn_lbl = if p.is_light { "🌙 Тёмная" } else { "☀ Светлая" };
                if ui.add(soft_btn(&p, theme_btn_lbl)).clicked() {
                    let next_theme = if p.is_light { "dark" } else { "light" };
                    {
                        let mut st = self.shared.lock().unwrap();
                        st.settings.theme = next_theme.to_string();
                        save_settings(&st.settings);
                        st.notify_main(WM_SYNC_SETTINGS);
                    }
                    let next_pal = HubPalette::from_theme(next_theme);
                    self.applied_theme = next_theme.to_string();
                    apply_theme_visuals(ctx, &next_pal);
                }
                if ui.add(soft_btn(&p, "👻 Скрыть/Показать")).clicked() {
                    self.shared
                        .lock()
                        .unwrap()
                        .send_command(HubCommand::ToggleVisibility);
                }
                if ui.add_sized([28.0, 28.0], danger_btn(&p, "✕")).clicked() {
                    hide_hub_win32(hub_hwnd);
                    self.shared.lock().unwrap().hub_visible = false;
                    self.was_visible = false;
                }
            });

            ui.add_space(10.0);

            // Тело: боковая панель + рабочая область
            let avail_h = ui.available_height() - 40.0;
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(182.0, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let nav_items = [
                            (0, "🎭 Лимитоед и характер"),
                            (1, "⏱ Таймеры и стикер"),
                            (2, "🧹 Очистка и диски"),
                            (3, "⚙ Монитор и система"),
                        ];
                        for (idx, title) in nav_items {
                            let selected = active_tab == idx;
                            let btn = egui::Button::new(
                                RichText::new(title)
                                    .color(if selected { p.accent_fg } else { p.text_main })
                                    .strong(),
                            )
                            .fill(if selected {
                                p.accent
                            } else {
                                Color32::TRANSPARENT
                            })
                            .min_size(Vec2::new(176.0, 34.0))
                            .rounding(Rounding::same(9.0_f32));

                            if ui.add(btn).clicked() {
                                let mut st = self.shared.lock().unwrap();
                                st.hub_tab = idx;
                                if idx == 0 {
                                    st.send_command(HubCommand::RefreshOpenWindows);
                                } else if idx == 2 {
                                    st.cleaner_drives = list_mounted_drives();
                                }
                            }
                        }

                        ui.add_space(10.0);

                        // Живая карточка телеметрии CPU / RAM / GPU в сайдбаре
                        card_frame(&p).show(ui, |ui| {
                            ui.label(
                                RichText::new("📊 Нагрузка ПК")
                                    .color(p.gold)
                                    .strong()
                                    .size(12.0),
                            );
                            ui.add_space(4.0);
                            draw_mini_meter(ui, &p, "CPU", stats.cpu_percent, cpu_thr);
                            draw_mini_meter(ui, &p, "RAM", stats.ram_percent, ram_thr);
                            if stats.gpu_available {
                                draw_mini_meter(ui, &p, "GPU", stats.gpu_percent, gpu_thr);
                            } else {
                                ui.label(
                                    RichText::new("GPU: счётчик недоступен")
                                        .size(10.5)
                                        .color(p.text_muted),
                                );
                            }
                            for d in drives.iter().take(3) {
                                let short = d.mount.trim_end_matches('\\');
                                let lbl = if d.is_removable {
                                    format!("USB {}", short)
                                } else {
                                    format!("Диск {}", short)
                                };
                                draw_mini_meter(ui, &p, &lbl, d.used_pct, disk_thr);
                            }
                        });

                        ui.add_space(8.0);

                        // Стикер над головой (синхронизируется мгновенно в settings.json)
                        card_frame(&p).show(ui, |ui| {
                            ui.label(
                                RichText::new("📌 Стикер над головой")
                                    .color(p.gold)
                                    .strong()
                                    .size(12.0),
                            );
                            ui.add_space(4.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut self.sticky_draft)
                                    .hint_text("Текст заметки...")
                                    .desired_width(152.0),
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if ui.add(accent_btn(&p, "📌")).clicked() {
                                    let txt = self.sticky_draft.trim().to_string();
                                    let mut st = self.shared.lock().unwrap();
                                    st.settings.sticky_note = txt.clone();
                                    save_settings(&st.settings);
                                    st.send_command(HubCommand::SetStickyNote(txt));
                                }
                                if ui.add(soft_btn(&p, "Убрать")).clicked() {
                                    self.sticky_draft.clear();
                                    let mut st = self.shared.lock().unwrap();
                                    st.settings.sticky_note.clear();
                                    save_settings(&st.settings);
                                    st.send_command(HubCommand::SetStickyNote(String::new()));
                                }
                            });
                        });
                    },
                );

                ui.add_space(10.0);

                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("hub_tab_outer_scroll")
                            .auto_shrink([false, false])
                            .max_height(avail_h)
                            .show(ui, |ui| match active_tab {
                                0 => self.draw_mascot_tab(ui, &p),
                                1 => self.draw_timers_tab(ui, &p),
                                2 => self.draw_cleaner_tab(ui, &p),
                                _ => self.draw_system_tab(ui, ctx, &p),
                            });
                    },
                );
            });

            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(accent_btn(&p, "Сохранить и закрыть")).clicked() {
                    self.apply_and_save();
                    hide_hub_win32(hub_hwnd);
                    self.shared.lock().unwrap().hub_visible = false;
                    self.was_visible = false;
                }
                if ui.add(soft_btn(&p, "Применить")).clicked() {
                    self.apply_and_save();
                }
            });
        });
    }
}

fn draw_mini_meter(ui: &mut egui::Ui, p: &HubPalette, label: &str, pct: f32, thr: f32) {
    let clamped = pct.clamp(0.0, 100.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{}:", label)).size(11.0).color(p.text_muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:.0}%", clamped))
                    .size(11.0)
                    .strong()
                    .color(meter_color(p, clamped, thr)),
            );
        });
    });
    ui.add(
        egui::ProgressBar::new(clamped / 100.0)
            .desired_height(6.0)
            .fill(meter_color(p, clamped, thr)),
    );
    ui.add_space(3.0);
}
