//! Менеджер конфигурации приложения Claude-Limitoed (чтение и запись config/settings.json).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

impl Default for Position {
    fn default() -> Self {
        Self { x: 420, y: 240 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub config_version: u32,
    pub skin: String,
    pub theme: String, // dark | light
    pub random_skin_on_open: bool,
    pub scale: f32,
    pub opacity: f32,
    pub always_on_top: bool,
    pub dock_to_active_window: bool,
    pub walk_enabled: bool,
    pub auto_stealth_enabled: bool,
    pub show_timer_hud: bool,
    pub app_reactions_enabled: bool,
    pub context_reactions_enabled: bool,
    pub ambient_chatter_enabled: bool,
    pub chatter_level: String, // quiet | normal | lively
    pub archive_watch_enabled: bool,
    pub auto_export_clean_lists: bool,
    pub rustarch_path: String,
    pub hotkey: String,
    pub hotkey_sit_active: String,
    pub hotkey_hub: String,
    pub cpu_panic_threshold: f32,
    pub ram_tired_threshold: f32,
    pub gpu_tired_threshold: f32,
    pub disk_tired_threshold: f32,
    pub resource_poll_ms: u64,
    pub reminder_enabled: bool,
    pub reminder_interval_min: u32,
    pub reminders: Vec<String>,
    pub sticky_note: String,
    pub position: Position,
}

fn default_rustarch_path() -> String {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return Path::new(&local)
            .join("Programs")
            .join("RustArch")
            .join("RustArch.exe")
            .to_string_lossy()
            .to_string();
    }
    r"C:\Program Files\RustArch\RustArch.exe".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            config_version: 5,
            skin: "vibecoder".to_string(),
            theme: "dark".to_string(),
            random_skin_on_open: true,
            scale: 0.62,
            opacity: 1.0,
            always_on_top: true,
            dock_to_active_window: false,
            walk_enabled: true,
            auto_stealth_enabled: true,
            show_timer_hud: true,
            app_reactions_enabled: true,
            context_reactions_enabled: true,
            ambient_chatter_enabled: true,
            chatter_level: "normal".to_string(),
            archive_watch_enabled: true,
            auto_export_clean_lists: true,
            rustarch_path: default_rustarch_path(),
            hotkey: "Ctrl+Shift+M".to_string(),
            hotkey_sit_active: "Ctrl+Shift+W".to_string(),
            hotkey_hub: "Ctrl+Shift+H".to_string(),
            cpu_panic_threshold: 85.0,
            ram_tired_threshold: 88.0,
            gpu_tired_threshold: 88.0,
            disk_tired_threshold: 92.0,
            resource_poll_ms: 1500,
            reminder_enabled: true,
            reminder_interval_min: 30,
            reminders: vec![
                "Попей воды, лимиты подождут!".to_string(),
                "Выпрями спину, жук следит!".to_string(),
                "Дай глазам отдохнуть 20 секунд!".to_string(),
            ],
            sticky_note: String::new(),
            position: Position::default(),
        }
    }
}

/// Каталог хранения настроек (portable рядом с .exe или %APPDATA%\Claude-Limitoed).
pub fn data_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cfg_dir = dir.join("config");
            if fs::create_dir_all(&cfg_dir).is_ok() {
                let probe = cfg_dir.join(".write_test");
                if fs::write(&probe, b"ok").is_ok() {
                    let _ = fs::remove_file(&probe);
                    return dir.to_path_buf();
                }
            }
        }
    }
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
    let fallback = Path::new(&appdata).join("Claude-Limitoed");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn settings_path() -> PathBuf {
    data_root().join("config").join("settings.json")
}

pub fn migrate_settings(s: &mut Settings) -> bool {
    let mut changed = false;
    if s.config_version < 5 {
        if s.config_version < 2 && (s.scale - 1.0).abs() < 0.01 {
            s.scale = 0.62;
        }
        if s.skin == "worker" {
            s.skin = "vibecoder".to_string();
        }
        if !matches!(s.chatter_level.as_str(), "quiet" | "normal" | "lively") {
            s.chatter_level = "normal".to_string();
        }
        s.config_version = 5;
        changed = true;
    }
    if s.skin == "worker" {
        s.skin = "vibecoder".to_string();
        changed = true;
    }
    s.scale = s.scale.clamp(0.35, 1.80);
    s.opacity = s.opacity.clamp(0.25, 1.0);
    s.cpu_panic_threshold = s.cpu_panic_threshold.clamp(20.0, 100.0);
    s.ram_tired_threshold = s.ram_tired_threshold.clamp(25.0, 100.0);
    s.gpu_tired_threshold = s.gpu_tired_threshold.clamp(25.0, 100.0);
    s.disk_tired_threshold = s.disk_tired_threshold.clamp(30.0, 100.0);
    s.resource_poll_ms = s.resource_poll_ms.clamp(500, 15000);
    changed
}

pub fn load_settings() -> Settings {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    if !path.exists() {
        let def = Settings::default();
        save_settings(&def);
        return def;
    }

    match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(mut s) => {
                if migrate_settings(&mut s) {
                    save_settings(&s);
                }
                s
            }
            Err(_) => {
                let def = Settings::default();
                save_settings(&def);
                def
            }
        },
        Err(_) => {
            let def = Settings::default();
            save_settings(&def);
            def
        }
    }
}

pub fn save_settings(settings: &Settings) {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = fs::write(path, json);
    }
}

#[cfg(windows)]
const AUTOSTART_SUBKEY: windows::core::PCWSTR =
    windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
#[cfg(windows)]
const AUTOSTART_VAL_NAME: windows::core::PCWSTR = windows::core::w!("Claude-Limitoed");

/// Проверяет, включён ли автозапуск Claude-Limitoed в реестре HKCU\...\Run.
pub fn is_windows_autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
        };
        unsafe {
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, AUTOSTART_SUBKEY, 0, KEY_READ, &mut hkey)
                != ERROR_SUCCESS
            {
                return false;
            }
            let exists = RegQueryValueExW(hkey, AUTOSTART_VAL_NAME, None, None, None, None)
                == ERROR_SUCCESS;
            let _ = RegCloseKey(hkey);
            exists
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Включает или отключает автозапуск Claude-Limitoed при входе пользователя в Windows.
pub fn set_windows_autostart_enabled(enable: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
            REG_SZ,
        };
        unsafe {
            let mut hkey = HKEY::default();
            let err = RegCreateKeyW(HKEY_CURRENT_USER, AUTOSTART_SUBKEY, &mut hkey);
            if err != ERROR_SUCCESS {
                return Err(format!("Ошибка открытия реестра Windows: код {}", err.0));
            }
            let res = if enable {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                let cmd = format!("\"{}\"", exe.to_string_lossy());
                let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                let s_err = RegSetValueExW(hkey, AUTOSTART_VAL_NAME, 0, REG_SZ, Some(bytes));
                if s_err == ERROR_SUCCESS {
                    Ok(())
                } else {
                    Err(format!("Ошибка записи автозапуска: код {}", s_err.0))
                }
            } else {
                let d_err = RegDeleteValueW(hkey, AUTOSTART_VAL_NAME);
                if d_err == ERROR_SUCCESS || d_err == ERROR_FILE_NOT_FOUND {
                    Ok(())
                } else {
                    Err(format!("Ошибка удаления автозапуска: код {}", d_err.0))
                }
            };
            let _ = RegCloseKey(hkey);
            res
        }
    }
    #[cfg(not(windows))]
    {
        let _ = enable;
        Ok(())
    }
}
