//! Логика посадки на окна и детектора тряски окна.

use super::{truncate_title, OverlayApp};
use crate::assets::AssetBank;
use crate::config::save_settings;
use crate::state_machine::MascotState;
use crate::window_tracker::WindowInfo;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

pub(super) fn work_area_for_point(x: i32, y: i32) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            return mi.rcWork;
        }
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        }
    }
}

pub(super) fn virtual_screen_bounds() -> RECT {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw > 0 && vh > 0 {
            RECT {
                left: vx,
                top: vy,
                right: vx + vw,
                bottom: vy + vh,
            }
        } else {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        }
    }
}

impl OverlayApp {
    pub(super) fn is_docked(&self) -> bool {
        let st = self.shared.lock().unwrap();
        st.pinned_hwnd.is_some() || st.settings.dock_to_active_window
    }

    fn sit_y_for_window(&self, win: &WindowInfo) -> i32 {
        let scale = self.current_scale();
        let baseline = AssetBank::baseline_offset(scale);
        let head = AssetBank::head_pad(scale);
        let cx = (win.left + win.right) / 2;
        let work = work_area_for_point(cx, win.top);
        let min_y = work.top - head + 2;
        let target_y = win.top - baseline;
        if win.top <= work.top + 12 {
            min_y
        } else {
            target_y.max(min_y)
        }
    }

    pub(super) fn seat_on_window(&mut self, hwnd_val: isize, title: String) {
        {
            let mut st = self.shared.lock().unwrap();
            st.pinned_hwnd = Some(hwnd_val);
            st.pinned_title = title.clone();
            st.push_log(&format!("Сел на окно: {}", truncate_title(&title, 48)));
            st.request_hub_repaint();
        }
        self.last_dock_hwnd = hwnd_val;
        self.win_move_hist.clear();
        self.state_machine.set_walking(false);
        self.state_machine.set_sitting(true);
        self.rearm_anim_timer();
        if let Some(win) = self.win_tracker.get_window_by_hwnd(hwnd_val) {
            self.snap_onto_window(&win);
        }
        let skin = self.current_skin();
        let short = truncate_title(&title, 26);
        let line = self
            .persona
            .pick_formatted(skin, "dock_attach", &[("title", &short)]);
        self.say(&line, 2400);
    }

    pub(super) fn enable_active_dock(&mut self) {
        {
            let mut st = self.shared.lock().unwrap();
            st.pinned_hwnd = None;
            st.pinned_title.clear();
            st.settings.dock_to_active_window = true;
            save_settings(&st.settings);
            st.push_log("Включена авто-посадка на активное окно");
            st.request_hub_repaint();
        }
        self.win_move_hist.clear();
        self.state_machine.set_walking(false);
        self.state_machine.set_sitting(true);
        self.rearm_anim_timer();
        self.say("Авто-посадка на активное окно! ✨", 2000);
    }

    pub(super) fn leave_window(&mut self, note: Option<&str>) {
        let was_docked = {
            let mut st = self.shared.lock().unwrap();
            let had = st.pinned_hwnd.is_some() || st.settings.dock_to_active_window;
            st.pinned_hwnd = None;
            st.pinned_title.clear();
            st.settings.dock_to_active_window = false;
            save_settings(&st.settings);
            if let Some(msg) = note {
                st.push_log(msg);
            } else if had {
                st.push_log("Слез с окна в свободный режим");
            }
            st.request_hub_repaint();
            had
        };
        self.last_dock_hwnd = 0;
        self.win_move_hist.clear();
        self.state_machine.set_sitting(false);
        self.rearm_anim_timer();
        if was_docked {
            if let Some(msg) = note {
                self.say(msg, 1900);
            } else {
                let skin = self.current_skin();
                let line = self.persona.pick_formatted(skin, "dock_detach", &[]);
                self.say(&line, 1900);
            }
        }
    }

    pub(super) fn toggle_active_dock(&mut self) {
        if self.is_docked() {
            self.leave_window(Some("Отцепился от окна (хоткей)"));
        } else {
            self.enable_active_dock();
        }
    }

    pub(super) fn snap_onto_window(&mut self, win: &WindowInfo) {
        let scale = self.current_scale();
        let (fw, _) = AssetBank::frame_size(scale);
        let avail_w = (win.width() - fw).max(1);
        let target_x = win.left + ((avail_w as f32 * self.dock_x_offset).round() as i32);
        let target_y = self.sit_y_for_window(win);
        if (self.pos_x - target_x).abs() > 1 || (self.pos_y - target_y).abs() > 1 {
            self.pos_x = target_x;
            self.pos_y = target_y;
            self.clamp_position();
            self.render_frame();
        }
    }

    pub(super) fn handle_window_shake(&mut self, win: &WindowInfo) {
        let now = Instant::now();
        if self.last_dock_hwnd != win.hwnd {
            self.last_dock_hwnd = win.hwnd;
            self.win_move_hist.clear();
            return;
        }
        if let Some(&(_, lx, ly)) = self.win_move_hist.back() {
            if lx != win.left || ly != win.top {
                self.win_move_hist.push_back((now, win.left, win.top));
            }
        } else {
            self.win_move_hist.push_back((now, win.left, win.top));
        }
        while let Some(&(t, _, _)) = self.win_move_hist.front() {
            if now.duration_since(t) > Duration::from_millis(650) {
                self.win_move_hist.pop_front();
            } else {
                break;
            }
        }
        if self.win_move_hist.len() >= 4 && self.last_shake_at.elapsed() > Duration::from_secs(4) {
            let mut total_dist = 0i32;
            let mut prev: Option<(i32, i32)> = None;
            for &(_, wx, wy) in &self.win_move_hist {
                if let Some((px, py)) = prev {
                    total_dist += (wx - px).abs() + (wy - py).abs();
                }
                prev = Some((wx, wy));
            }
            if total_dist > 260 {
                self.last_shake_at = now;
                self.win_move_hist.clear();
                self.state_machine.trigger_transient(MascotState::Scold, 2600);
                self.rearm_anim_timer();
                let skin = self.current_skin();
                let line = self.persona.pick_formatted(skin, "window_shake", &[]);
                self.say(&line, 2400);
            }
        }
    }
}
