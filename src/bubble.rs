//! Нативная прозрачная табличка-баббл (SpeechBubble / Sticky Note) на Win32 UpdateLayeredWindow.

use crate::assets::ui_font_bytes;
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HANDLE, HINSTANCE, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AddFontMemResourceEx, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC,
    DeleteObject, DrawTextW, GetDC, GetMonitorInfoW, MonitorFromPoint, ReleaseDC,
    RemoveFontMemResourceEx, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_WORDBREAK,
    FF_SWISS, FW_SEMIBOLD, HBITMAP, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, RegisterClassW, SetWindowPos,
    ShowWindow, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, SM_CXSCREEN,
    SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub struct SpeechBubble {
    hwnd: HWND,
    font: HFONT,
    font_mem_handle: HANDLE,
    visible: bool,
    pub light_theme: bool,
    pub sticky_text: String,
    pub timer_text: String,
    current_text: String,
    hide_at: Option<Instant>,
    width: i32,
    height: i32,
}

unsafe extern "system" fn bubble_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn work_area_for_anchor(x: i32, y: i32) -> RECT {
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

impl SpeechBubble {
    pub fn create(hinstance: HINSTANCE) -> Self {
        let class_name = w!("ClaudeLimitoedBubbleClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(bubble_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc);
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                class_name,
                w!(""),
                WS_POPUP,
                0,
                0,
                100,
                40,
                None,
                None,
                hinstance,
                None,
            )
            .unwrap_or_default()
        };

        let font_data = ui_font_bytes();
        let mut loaded_count = 0u32;
        let font_mem_handle = unsafe {
            AddFontMemResourceEx(
                font_data.as_ptr() as *const c_void,
                font_data.len() as u32,
                None,
                &mut loaded_count as *mut u32,
            )
        };
        let font_face = if !font_mem_handle.0.is_null() && loaded_count > 0 {
            w!("Nunito")
        } else {
            w!("Segoe UI")
        };

        let font = unsafe {
            CreateFontW(
                -15,
                0,
                0,
                0,
                FW_SEMIBOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                font_face,
            )
        };

        Self {
            hwnd,
            font,
            font_mem_handle,
            visible: false,
            light_theme: false,
            sticky_text: String::new(),
            timer_text: String::new(),
            current_text: String::new(),
            hide_at: None,
            width: 100,
            height: 40,
        }
    }

    pub fn set_light_theme(&mut self, light: bool, anchor_x: i32, anchor_y: i32) {
        if self.light_theme != light {
            self.light_theme = light;
            if self.visible && !self.current_text.is_empty() {
                let txt = self.current_text.clone();
                self.render_and_show(&txt, anchor_x, anchor_y);
            }
        }
    }

    pub fn hide(&mut self) {
        if self.visible && !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    fn compose_persistent_text(&self) -> Option<String> {
        match (self.sticky_text.is_empty(), self.timer_text.is_empty()) {
            (false, false) => Some(format!("📌 {}\n{}", self.sticky_text, self.timer_text)),
            (false, true) => Some(format!("📌 {}", self.sticky_text)),
            (true, false) => Some(self.timer_text.clone()),
            (true, true) => None,
        }
    }

    fn show_persistent_or_hide(&mut self, anchor_x: i32, anchor_y: i32) {
        if let Some(txt) = self.compose_persistent_text() {
            self.render_and_show(&txt, anchor_x, anchor_y);
        } else {
            self.current_text.clear();
            self.hide();
        }
    }

    pub fn set_sticky_note(&mut self, text: &str, anchor_x: i32, anchor_y: i32) {
        self.sticky_text = text.trim().to_string();
        self.hide_at = None;
        self.show_persistent_or_hide(anchor_x, anchor_y);
    }

    pub fn set_timer_text(&mut self, text: &str, anchor_x: i32, anchor_y: i32) {
        let trimmed = text.trim().to_string();
        let changed = self.timer_text != trimmed;
        self.timer_text = trimmed;
        if self.hide_at.is_some() {
            return;
        }
        let has_persistent = !self.sticky_text.is_empty() || !self.timer_text.is_empty();
        if !changed && self.visible == has_persistent {
            return;
        }
        self.show_persistent_or_hide(anchor_x, anchor_y);
    }

    pub fn show_message(&mut self, text: &str, anchor_x: i32, anchor_y: i32, duration_ms: u64) {
        self.hide_at = Some(Instant::now() + Duration::from_millis(duration_ms));
        self.render_and_show(text, anchor_x, anchor_y);
    }

    pub fn tick(&mut self, anchor_x: i32, anchor_y: i32) {
        if let Some(until) = self.hide_at {
            if Instant::now() >= until {
                self.hide_at = None;
                self.show_persistent_or_hide(anchor_x, anchor_y);
            }
        }
    }

    fn compute_pos(&self, anchor_x: i32, anchor_y: i32) -> POINT {
        let work = work_area_for_anchor(anchor_x, anchor_y);
        let min_x = work.left + 4;
        let max_x = (work.right - self.width - 4).max(min_x);
        let min_y = work.top + 4;
        let max_y = (work.bottom - self.height - 4).max(min_y);
        POINT {
            x: (anchor_x - self.width / 2).clamp(min_x, max_x),
            y: (anchor_y - self.height - 2).clamp(min_y, max_y),
        }
    }

    pub fn reposition(&mut self, anchor_x: i32, anchor_y: i32) {
        if !self.visible || self.hwnd.0.is_null() {
            return;
        }
        let pt_dst = self.compute_pos(anchor_x, anchor_y);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                pt_dst.x,
                pt_dst.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn render_and_show(&mut self, text: &str, anchor_x: i32, anchor_y: i32) {
        if self.hwnd.0.is_null() {
            return;
        }
        self.current_text = text.to_string();
        let wide: Vec<u16> = text.encode_utf16().collect();

        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(screen_dc);
            let old_font = SelectObject(mem_dc, self.font);

            let mut calc_rc = RECT {
                left: 0,
                top: 0,
                right: 256,
                bottom: 240,
            };
            DrawTextW(
                mem_dc,
                &mut wide.clone(),
                &mut calc_rc,
                DT_CALCRECT | DT_WORDBREAK | DT_CENTER,
            );

            let w = (calc_rc.right - calc_rc.left + 30).max(104);
            let h = (calc_rc.bottom - calc_rc.top + 28).max(40);
            self.width = w;
            self.height = h;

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

            let mut bits_ptr: *mut c_void = std::ptr::null_mut();
            let hbmp: HBITMAP =
                CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
                    .unwrap_or_default();
            if hbmp.0.is_null() || bits_ptr.is_null() {
                SelectObject(mem_dc, old_font);
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return;
            }
            let old_bmp = SelectObject(mem_dc, hbmp);
            let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, (w * h * 4) as usize);
            pixels.fill(0);

            let box_bot = h - 9;
            let rad = 9.0f32;
            let cx = w as f32 / 2.0;
            let mut in_card = vec![false; (w * h) as usize];

            let (border_b, border_g, border_r) = if self.light_theme {
                (48u8, 90u8, 229u8) // #E55A30
            } else {
                (66u8, 108u8, 242u8) // #F26C42
            };

            for y in 0..h {
                for x in 0..w {
                    let px_idx = (y * w + x) as usize;
                    let off = px_idx * 4;
                    if y >= box_bot && y < h - 1 {
                        let dy = (y - box_bot) as f32;
                        let half_w = (7.0 - dy * 0.9).max(0.0);
                        if (x as f32 - cx).abs() <= half_w {
                            pixels[off] = border_b;
                            pixels[off + 1] = border_g;
                            pixels[off + 2] = border_r;
                            pixels[off + 3] = 248;
                        }
                        continue;
                    }
                    if y >= box_bot {
                        continue;
                    }
                    let fx = x as f32 + 0.5;
                    let fy = y as f32 + 0.5;
                    let min_x = 1.0f32;
                    let max_x = w as f32 - 1.0;
                    let min_y = 1.0f32;
                    let max_y = box_bot as f32;

                    let qx = (fx - (min_x + rad))
                        .min(0.0)
                        .abs()
                        .max((fx - (max_x - rad)).max(0.0));
                    let qy = (fy - (min_y + rad))
                        .min(0.0)
                        .abs()
                        .max((fy - (max_y - rad)).max(0.0));
                    let in_corner_x = fx < min_x + rad || fx > max_x - rad;
                    let in_corner_y = fy < min_y + rad || fy > max_y - rad;

                    let dist_edge = if in_corner_x && in_corner_y {
                        rad - (qx * qx + qy * qy).sqrt()
                    } else {
                        (fx - min_x)
                            .min(max_x - fx)
                            .min(fy - min_y)
                            .min(max_y - fy)
                    };

                    if dist_edge >= 0.0 {
                        in_card[px_idx] = true;
                        if dist_edge < 2.2 {
                            pixels[off] = border_b;
                            pixels[off + 1] = border_g;
                            pixels[off + 2] = border_r;
                            pixels[off + 3] = 255;
                        } else if self.light_theme {
                            pixels[off] = 255;
                            pixels[off + 1] = 255;
                            pixels[off + 2] = 255;
                            pixels[off + 3] = 255;
                        } else {
                            pixels[off] = 38;
                            pixels[off + 1] = 23;
                            pixels[off + 2] = 27;
                            pixels[off + 3] = 255;
                        }
                    }
                }
            }

            SetBkMode(mem_dc, TRANSPARENT);
            let txt_col = if self.light_theme {
                COLORREF(0x00241A1E)
            } else {
                COLORREF(0x00E0F4FF)
            };
            SetTextColor(mem_dc, txt_col);
            let mut text_rc = RECT {
                left: 11,
                top: 8,
                right: w - 11,
                bottom: box_bot - 5,
            };
            let mut txt_w = wide;
            DrawTextW(mem_dc, &mut txt_w, &mut text_rc, DT_WORDBREAK | DT_CENTER);

            // Восстанавливаем alpha строго внутри скруглённого контура карточки (без тёмных артефактов в углах).
            for y in 0..h {
                for x in 0..w {
                    let px_idx = (y * w + x) as usize;
                    let off = px_idx * 4;
                    if in_card[px_idx] && pixels[off + 3] == 0 {
                        pixels[off + 3] = 246;
                    }
                    let a = pixels[off + 3] as u32;
                    if a > 0 && a < 255 {
                        pixels[off] = ((pixels[off] as u32 * a + 127) / 255) as u8;
                        pixels[off + 1] = ((pixels[off + 1] as u32 * a + 127) / 255) as u8;
                        pixels[off + 2] = ((pixels[off + 2] as u32 * a + 127) / 255) as u8;
                    }
                }
            }

            let pt_dst = self.compute_pos(anchor_x, anchor_y);
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let _ = UpdateLayeredWindow(
                self.hwnd,
                screen_dc,
                Some(&pt_dst),
                Some(&sz),
                mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            self.visible = true;

            SelectObject(mem_dc, old_bmp);
            SelectObject(mem_dc, old_font);
            let _ = DeleteObject(hbmp);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
        }
    }
}

impl Drop for SpeechBubble {
    fn drop(&mut self) {
        unsafe {
            if !self.font.0.is_null() {
                let _ = DeleteObject(self.font);
            }
            if !self.font_mem_handle.0.is_null() {
                let _ = RemoveFontMemResourceEx(self.font_mem_handle);
            }
            if !self.hwnd.0.is_null() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}
