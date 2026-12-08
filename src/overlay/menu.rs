//! Системный трей и чистое ПКМ-меню только с активными функциями Claude-Limitoed.

use super::{to_wide, truncate_title, OverlayApp};
use crate::assets::SkinId;
use crate::config::save_settings;
use crate::state_machine::MascotState;
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, HMENU, LR_DEFAULTCOLOR, MF_CHECKED,
    MF_DISABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, WM_NULL,
};

const CMD_OPEN_HUB: u32 = 1001;
const CMD_OPEN_TIMERS: u32 = 1002;
const CMD_OPEN_CLEANER: u32 = 1003;
const CMD_TOGGLE_VISIBILITY: u32 = 1004;
const CMD_TOGGLE_DOCK_ACTIVE: u32 = 1005;
const CMD_LEAVE_WINDOW: u32 = 1006;
const CMD_EXIT: u32 = 1007;

const CMD_SKIN_BASE: u32 = 1010; // +0..3
const CMD_STATE_BASE: u32 = 1020; // +0..12
const CMD_STATE_AUTO: u32 = 1039;

const CMD_TIMER_5: u32 = 1040;
const CMD_TIMER_15: u32 = 1041;
const CMD_TIMER_25: u32 = 1042;
const CMD_TIMER_CLEAR_ALL: u32 = 1043;

const CMD_NOTE_FOCUS: u32 = 1050;
const CMD_NOTE_BREAK: u32 = 1051;
const CMD_NOTE_COMMIT: u32 = 1052;
const CMD_NOTE_CLEAR: u32 = 1053;
const CMD_NOTE_EDIT_HUB: u32 = 1054;

const CMD_WINDOW_BASE: u32 = 3000;

pub(super) fn enable_menus_for_theme(dark: bool) {
    unsafe {
        if let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) {
            if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(135 as *const u8)) {
                let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
                // 2 = ForceDark, 3 = ForceLight (Win10 1903+)
                set_mode(if dark { 2 } else { 3 });
            }
            if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(136 as *const u8)) {
                let flush: extern "system" fn() = std::mem::transmute(f);
                flush();
            }
        }
    }
}

pub(super) fn create_hicon_from_ico(ico: &[u8]) -> HICON {
    if ico.len() < 22 || ico[0..4] != [0, 0, 1, 0] {
        return HICON::default();
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut best_off = 0usize;
    let mut best_len = 0usize;
    let mut best_score = i32::MAX;
    let mut best_dim = 32i32;

    for i in 0..count {
        let entry_off = 6 + i * 16;
        if entry_off + 16 > ico.len() {
            break;
        }
        let w = if ico[entry_off] == 0 {
            256
        } else {
            ico[entry_off] as i32
        };
        let bytes_len = u32::from_le_bytes([
            ico[entry_off + 8],
            ico[entry_off + 9],
            ico[entry_off + 10],
            ico[entry_off + 11],
        ]) as usize;
        let data_off = u32::from_le_bytes([
            ico[entry_off + 12],
            ico[entry_off + 13],
            ico[entry_off + 14],
            ico[entry_off + 15],
        ]) as usize;
        if data_off + bytes_len <= ico.len() && bytes_len > 0 {
            let score = (w - 32).abs();
            if score < best_score {
                best_score = score;
                best_off = data_off;
                best_len = bytes_len;
                best_dim = w.clamp(16, 64);
            }
        }
    }

    if best_len > 0 {
        unsafe {
            if let Ok(icon) = CreateIconFromResourceEx(
                &ico[best_off..best_off + best_len],
                true,
                0x0003_0000,
                best_dim,
                best_dim,
                LR_DEFAULTCOLOR,
            ) {
                return icon;
            }
        }
    }
    HICON::default()
}

pub(super) fn display_context_menu(hwnd: HWND, cell: &RefCell<OverlayApp>) {
    let menu_opt = if let Ok(mut app) = cell.try_borrow_mut() {
        app.build_context_menu()
    } else {
        None
    };
    let Some(menu) = menu_opt else {
        return;
    };
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

impl OverlayApp {
    pub(super) fn build_context_menu(&mut self) -> Option<HMENU> {
        let windows = self.win_tracker.list_open_windows();
        self.menu_windows = windows;

        let (skin_key, pinned_hwnd, dock_active, stats, timer_count, timer_labels) = {
            let st = self.shared.lock().unwrap();
            let labels: Vec<String> = st
                .timers
                .timers
                .iter()
                .map(|t| format!("• {} ({})", t.label, t.formatted_remaining()))
                .collect();
            (
                st.settings.skin.clone(),
                st.pinned_hwnd,
                st.settings.dock_to_active_window,
                st.latest_stats,
                st.timers.timers.len(),
                labels,
            )
        };
        let active_skin = SkinId::from_str(&skin_key);

        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return None;
            };

            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_OPEN_HUB as usize,
                PCWSTR(to_wide("✨ Открыть Claude-Limitoed").as_ptr()),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_OPEN_TIMERS as usize,
                PCWSTR(to_wide("⏱ Таймеры и стикер").as_ptr()),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_OPEN_CLEANER as usize,
                PCWSTR(to_wide("🧹 Очистка дисков и TEMP").as_ptr()),
            );
            let vis_label = if self.visible && !self.hide_after_fade {
                "👻 Скрыть лимитоеда"
            } else {
                "👁 Показать лимитоеда"
            };
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_TOGGLE_VISIBILITY as usize,
                PCWSTR(to_wide(vis_label).as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

            // Посадка на окно
            if let Ok(sub_win) = CreatePopupMenu() {
                let active_flags = if dock_active {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(
                    sub_win,
                    active_flags,
                    CMD_TOGGLE_DOCK_ACTIVE as usize,
                    PCWSTR(to_wide("⚡ На любое активное окно").as_ptr()),
                );
                if pinned_hwnd.is_some() || dock_active {
                    let _ = AppendMenuW(
                        sub_win,
                        MF_STRING,
                        CMD_LEAVE_WINDOW as usize,
                        PCWSTR(to_wide("🚶 Слезть с окна").as_ptr()),
                    );
                }
                let _ = AppendMenuW(sub_win, MF_SEPARATOR, 0, None);
                if self.menu_windows.is_empty() {
                    let _ = AppendMenuW(
                        sub_win,
                        MF_STRING | MF_GRAYED | MF_DISABLED,
                        0,
                        PCWSTR(to_wide("Нет открытых окон").as_ptr()),
                    );
                } else {
                    for (idx, w) in self.menu_windows.iter().take(18).enumerate() {
                        let flag = if pinned_hwnd == Some(w.hwnd) {
                            MF_STRING | MF_CHECKED
                        } else {
                            MF_STRING
                        };
                        let label = truncate_title(&w.title, 42);
                        let _ = AppendMenuW(
                            sub_win,
                            flag,
                            (CMD_WINDOW_BASE + idx as u32) as usize,
                            PCWSTR(to_wide(&label).as_ptr()),
                        );
                    }
                }
                let _ = AppendMenuW(
                    menu,
                    MF_POPUP,
                    sub_win.0 as usize,
                    PCWSTR(to_wide("🪟 Посадить на окно").as_ptr()),
                );
            }

            // Профессии (скины)
            if let Ok(sub_skin) = CreatePopupMenu() {
                for (idx, skin) in SkinId::ALL.iter().enumerate() {
                    let flag = if *skin == active_skin {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    };
                    let _ = AppendMenuW(
                        sub_skin,
                        flag,
                        (CMD_SKIN_BASE + idx as u32) as usize,
                        PCWSTR(to_wide(skin.display_name()).as_ptr()),
                    );
                }
                let _ = AppendMenuW(
                    menu,
                    MF_POPUP,
                    sub_skin.0 as usize,
                    PCWSTR(to_wide("🎭 Профессия").as_ptr()),
                );
            }

            // Таймеры (быстрые + статус)
            if let Ok(sub_tmr) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    sub_tmr,
                    MF_STRING,
                    CMD_TIMER_5 as usize,
                    PCWSTR(to_wide("⏱ Быстрый: Перерыв (5 мин)").as_ptr()),
                );
                let _ = AppendMenuW(
                    sub_tmr,
                    MF_STRING,
                    CMD_TIMER_15 as usize,
                    PCWSTR(to_wide("🍽 Быстрый: Покушац (15 мин)").as_ptr()),
                );
                let _ = AppendMenuW(
                    sub_tmr,
                    MF_STRING,
                    CMD_TIMER_25 as usize,
                    PCWSTR(to_wide("📚 Быстрый: Учёба / Фокус (25 мин)").as_ptr()),
                );
                let _ = AppendMenuW(
                    sub_tmr,
                    MF_STRING,
                    CMD_OPEN_TIMERS as usize,
                    PCWSTR(to_wide("✏ Свой именной таймер...").as_ptr()),
                );
                if timer_count > 0 {
                    let _ = AppendMenuW(sub_tmr, MF_SEPARATOR, 0, None);
                    for lbl in &timer_labels {
                        let _ = AppendMenuW(
                            sub_tmr,
                            MF_STRING | MF_GRAYED | MF_DISABLED,
                            0,
                            PCWSTR(to_wide(lbl).as_ptr()),
                        );
                    }
                    let _ = AppendMenuW(
                        sub_tmr,
                        MF_STRING,
                        CMD_TIMER_CLEAR_ALL as usize,
                        PCWSTR(to_wide("✖ Остановить все таймеры").as_ptr()),
                    );
                }
                let _ = AppendMenuW(
                    menu,
                    MF_POPUP,
                    sub_tmr.0 as usize,
                    PCWSTR(to_wide("⏰ Таймеры").as_ptr()),
                );
            }

            // Записка над головой
            if let Ok(sub_note) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    sub_note,
                    MF_STRING,
                    CMD_NOTE_FOCUS as usize,
                    PCWSTR(to_wide("📌 Фокус!").as_ptr()),
                );
                let _ = AppendMenuW(
                    sub_note,
                    MF_STRING,
                    CMD_NOTE_BREAK as usize,
                    PCWSTR(to_wide("📌 Не забудь перерыв").as_ptr()),
                );
                let _ = AppendMenuW(
                    sub_note,
                    MF_STRING,
                    CMD_NOTE_COMMIT as usize,
                    PCWSTR(to_wide("📌 Сделать коммит").as_ptr()),
                );
                let _ = AppendMenuW(sub_note, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(
                    sub_note,
                    MF_STRING,
                    CMD_NOTE_EDIT_HUB as usize,
                    PCWSTR(to_wide("✏ Свой текст в панели...").as_ptr()),
                );
                let _ = AppendMenuW(
                    sub_note,
                    MF_STRING,
                    CMD_NOTE_CLEAR as usize,
                    PCWSTR(to_wide("✖ Убрать записку").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_POPUP,
                    sub_note.0 as usize,
                    PCWSTR(to_wide("📌 Записка").as_ptr()),
                );
            }

            // Анимации (просмотр)
            if let Ok(sub_anim) = CreatePopupMenu() {
                let auto_flag = if self.state_machine.manual_override.is_none() {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(
                    sub_anim,
                    auto_flag,
                    CMD_STATE_AUTO as usize,
                    PCWSTR(to_wide("🔄 Авто-режим").as_ptr()),
                );
                let _ = AppendMenuW(sub_anim, MF_SEPARATOR, 0, None);
                for (idx, st) in MascotState::ALL.iter().enumerate() {
                    let flag = if self.state_machine.manual_override == Some(*st) {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    };
                    let _ = AppendMenuW(
                        sub_anim,
                        flag,
                        (CMD_STATE_BASE + idx as u32) as usize,
                        PCWSTR(to_wide(st.title()).as_ptr()),
                    );
                }
                let _ = AppendMenuW(
                    menu,
                    MF_POPUP,
                    sub_anim.0 as usize,
                    PCWSTR(to_wide("🎬 Анимации").as_ptr()),
                );
            }

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let sys_line = if stats.gpu_available {
                format!(
                    "💻 CPU {:.0}% | RAM {:.0}% | GPU {:.0}%",
                    stats.cpu_percent, stats.ram_percent, stats.gpu_percent
                )
            } else {
                format!(
                    "💻 CPU {:.0}% | RAM {:.0}% | Диск {:.0}%",
                    stats.cpu_percent, stats.ram_percent, stats.disk_percent
                )
            };
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED | MF_DISABLED,
                0,
                PCWSTR(to_wide(&sys_line).as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_EXIT as usize,
                PCWSTR(to_wide("🚪 Выход").as_ptr()),
            );

            Some(menu)
        }
    }

    pub(super) fn handle_menu_command(&mut self, id: u32) {
        match id {
            CMD_OPEN_HUB => self.open_hub(0),
            CMD_OPEN_TIMERS => self.open_hub(1),
            CMD_OPEN_CLEANER => self.open_hub(2),
            CMD_TOGGLE_VISIBILITY => self.toggle_visibility(),
            CMD_TOGGLE_DOCK_ACTIVE => self.toggle_active_dock(),
            CMD_LEAVE_WINDOW => self.leave_window(None),
            CMD_EXIT => self.request_exit(),
            CMD_STATE_AUTO => {
                self.state_machine.set_manual_override(None);
                self.rearm_anim_timer();
                self.render_frame();
            }
            CMD_TIMER_5 | CMD_TIMER_15 | CMD_TIMER_25 => {
                let (label, mins) = match id {
                    CMD_TIMER_5 => ("Перерыв", 5u64),
                    CMD_TIMER_15 => ("Покушац", 15u64),
                    _ => ("Учёба", 25u64),
                };
                let res = {
                    let mut st = self.shared.lock().unwrap();
                    let r = st.timers.add_timer(label, mins * 60);
                    if r.is_ok() {
                        st.push_log(&format!("Запущен таймер «{}» ({} мин)", label, mins));
                        st.request_hub_repaint();
                    }
                    r
                };
                match res {
                    Ok(_) => {
                        let skin = self.current_skin();
                        let line = self
                            .persona
                            .pick_formatted(skin, "timer_start", &[("label", label)]);
                        self.state_machine.trigger_transient(MascotState::Action, 1400);
                        self.rearm_anim_timer();
                        self.say(&line, 2400);
                        self.update_tray_tooltip();
                    }
                    Err(err) => {
                        self.say(&err, 2600);
                    }
                }
            }
            CMD_TIMER_CLEAR_ALL => {
                let cleared = {
                    let mut st = self.shared.lock().unwrap();
                    let n = st.timers.clear_all();
                    st.push_log(&format!("Остановлено таймеров: {}", n));
                    st.request_hub_repaint();
                    n
                };
                if cleared > 0 {
                    self.say("Все таймеры остановлены!", 1800);
                    self.update_tray_tooltip();
                }
            }
            CMD_NOTE_FOCUS | CMD_NOTE_BREAK | CMD_NOTE_COMMIT | CMD_NOTE_CLEAR => {
                let text = match id {
                    CMD_NOTE_FOCUS => "Фокус!",
                    CMD_NOTE_BREAK => "Не забудь перерыв",
                    CMD_NOTE_COMMIT => "Сделать коммит",
                    _ => "",
                };
                {
                    let mut st = self.shared.lock().unwrap();
                    st.settings.sticky_note = text.to_string();
                    save_settings(&st.settings);
                    st.request_hub_repaint();
                }
                let (ax, ay) = self.bubble_anchor();
                self.bubble.set_sticky_note(text, ax, ay);
            }
            CMD_NOTE_EDIT_HUB => self.open_hub(1),
            id if (CMD_SKIN_BASE..CMD_SKIN_BASE + SkinId::ALL.len() as u32).contains(&id) => {
                let idx = (id - CMD_SKIN_BASE) as usize;
                self.select_skin(SkinId::ALL[idx]);
            }
            id if (CMD_STATE_BASE..CMD_STATE_BASE + MascotState::ALL.len() as u32)
                .contains(&id) =>
            {
                let idx = (id - CMD_STATE_BASE) as usize;
                let state = MascotState::ALL[idx];
                self.state_machine.set_manual_override(Some(state));
                self.rearm_anim_timer();
                self.render_frame();
                self.say(&format!("Анимация: {}", state.title()), 1600);
            }
            id if id >= CMD_WINDOW_BASE => {
                let idx = (id - CMD_WINDOW_BASE) as usize;
                if let Some(w) = self.menu_windows.get(idx).cloned() {
                    self.seat_on_window(w.hwnd, w.title);
                }
            }
            _ => {}
        }
    }
}
