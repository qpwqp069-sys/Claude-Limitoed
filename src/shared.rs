//! Общее потокобезопасное состояние между Win32-оверлеем, фоновыми воркерами и UI «Claude-Limitoed» (egui).

use crate::archive_watcher::ArchiveEvent;
use crate::assets::SkinId;
use crate::cleaner::{list_mounted_drives, DriveSummary, ScanReport};
use crate::config::{load_settings, Settings};
use crate::system_monitor::SystemStats;
use crate::timers::TimerManager;
use crate::window_tracker::WindowInfo;
use chrono::Local;
use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP};

pub const WM_SYNC_SETTINGS: u32 = WM_APP + 1;
pub const WM_CMD_FROM_HUB: u32 = WM_APP + 2;
pub const WM_ARCHIVE_EVENTS: u32 = WM_APP + 3;

pub fn format_size(bytes: u64) -> String {
    let mut val = bytes as f64;
    for unit in ["Б", "КБ", "МБ", "ГБ"] {
        if val < 1024.0 || unit == "ГБ" {
            return if unit == "Б" {
                format!("{:.0} {}", val, unit)
            } else {
                format!("{:.1} {}", val, unit)
            };
        }
        val /= 1024.0;
    }
    format!("{} Б", bytes)
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn open_shell_command(file: &str, args: Option<&str>) -> Result<(), String> {
    let f_wide = to_wide_null(file);
    let a_wide = args.map(to_wide_null);
    let a_ptr = a_wide.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(f_wide.as_ptr()),
            a_ptr,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) > 32 {
        Ok(())
    } else {
        Err(format!("Ошибка запуска {}", file))
    }
}

#[derive(Debug, Clone)]
pub enum HubCommand {
    SelectSkin(SkinId),
    SeatOnWindow(isize, String),
    EnableActiveDock,
    LeaveWindow,
    RefreshOpenWindows,
    ToggleVisibility,
    SetStickyNote(String),
    SayMessage(String),
    ReloadPersona(String),
    TimerStarted(String, u64),
    RefreshOverlayAppearance,
    StartScan(String),
    ScanFinished {
        target: String,
        is_disk: bool,
        item_count: usize,
        reclaimable_bytes: u64,
        safe_junk_bytes: u64,
    },
}

pub struct SharedState {
    pub settings: Settings,
    pub timers: TimerManager,
    pub event_log: VecDeque<String>,
    pub open_windows: Vec<WindowInfo>,
    pub pinned_hwnd: Option<isize>,
    pub pinned_title: String,
    pub latest_stats: SystemStats,
    pub scan_report: ScanReport,
    pub scan_cancel: Arc<AtomicBool>,
    pub scan_generation: u64,
    pub cleaner_drives: Vec<DriveSummary>,
    pub main_hwnd: isize,
    pub hub_hwnd: isize,
    pub hub_visible: bool,
    pub hub_tab: usize,
    pub hub_thread_started: bool,
    pub app_exiting: bool,
    pub pending_commands: Vec<HubCommand>,
    pub pending_archive_events: Vec<ArchiveEvent>,
    pub egui_ctx: Option<eframe::egui::Context>,
}

impl SharedState {
    pub fn new() -> Arc<Mutex<Self>> {
        let settings = load_settings();
        let cleaner_drives = list_mounted_drives();
        Arc::new(Mutex::new(Self {
            settings,
            timers: TimerManager::default(),
            event_log: VecDeque::with_capacity(120),
            open_windows: Vec::new(),
            pinned_hwnd: None,
            pinned_title: String::new(),
            latest_stats: SystemStats::default(),
            scan_report: ScanReport::default(),
            scan_cancel: Arc::new(AtomicBool::new(false)),
            scan_generation: 0,
            cleaner_drives,
            main_hwnd: 0,
            hub_hwnd: 0,
            hub_visible: false,
            hub_tab: 0,
            hub_thread_started: false,
            app_exiting: false,
            pending_commands: Vec::new(),
            pending_archive_events: Vec::new(),
            egui_ctx: None,
        }))
    }

    pub fn push_log(&mut self, msg: &str) {
        let line = format!("[{}] {}", Local::now().format("%H:%M:%S"), msg);
        if self.event_log.len() >= 120 {
            self.event_log.pop_front();
        }
        self.event_log.push_back(line);
        if let Some(ctx) = &self.egui_ctx {
            ctx.request_repaint();
        }
    }

    pub fn dock_status_text(&self) -> String {
        if self.pinned_hwnd.is_some() {
            let short = if self.pinned_title.chars().count() > 36 {
                format!("{}...", self.pinned_title.chars().take(34).collect::<String>())
            } else {
                self.pinned_title.clone()
            };
            format!("Сидит на окне: {}", short)
        } else if self.settings.dock_to_active_window {
            "Авто-посадка на активное окно".to_string()
        } else {
            "Свободный режим на экране".to_string()
        }
    }

    pub fn send_command(&mut self, cmd: HubCommand) {
        self.pending_commands.push(cmd);
        self.notify_main(WM_CMD_FROM_HUB);
    }

    pub fn notify_main(&self, msg: u32) {
        if self.main_hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(self.main_hwnd as *mut std::ffi::c_void),
                    msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn request_hub_repaint(&self) {
        if let Some(ctx) = &self.egui_ctx {
            ctx.request_repaint();
        }
    }
}
