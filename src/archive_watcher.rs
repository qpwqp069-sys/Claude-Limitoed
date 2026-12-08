//! Детектор архивов без пароля и неверного пароля для RustArch, WinRAR, 7-Zip и Windows Explorer.

use crate::shared::{SharedState, WM_ARCHIVE_EVENTS};
use crate::window_tracker::WindowTracker;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use sysinfo::{ProcessesToUpdate, System};
use zip::ZipArchive;

const SEVENZ_SIG: &[u8] = b"7z\xbc\xaf\x27\x1c";
const SEVENZ_AES_CODER: &[u8] = b"\x06\xf1\x07\x01";
const RAR5_SIG: &[u8] = b"Rar!\x1a\x07\x01\x00";
const RAR4_SIG: &[u8] = b"Rar!\x1a\x07\x00";

#[derive(Debug, Clone)]
pub enum ArchiveEvent {
    ArchiverDetected {
        source: String,
        title: String,
    },
    ArchiveChecked {
        path: String,
        encrypted: bool,
        source: String,
    },
    WrongPasswordDialog {
        source: String,
        detail: String,
    },
}

pub fn is_archive_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_lowercase())
            .as_deref(),
        Some("zip" | "7z" | "rar")
    )
}

fn read_vint(buf: &[u8], mut idx: usize) -> Option<(u64, usize)> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while idx < buf.len() && shift < 56 {
        let b = buf[idx];
        idx += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some((val, idx));
        }
        shift += 7;
    }
    None
}

fn parse_rar5_extra_has_crypt(extra: &[u8]) -> bool {
    let mut pos = 0usize;
    while pos < extra.len() {
        let Some((rec_size, p1)) = read_vint(extra, pos) else {
            break;
        };
        let Some(rec_sz) = usize::try_from(rec_size).ok() else {
            break;
        };
        let Some(rec_end) = p1.checked_add(rec_sz) else {
            break;
        };
        if rec_end > extra.len() || rec_sz == 0 {
            break;
        }
        if let Some((rec_type, _)) = read_vint(extra, p1) {
            if rec_type == 0x01 {
                return true; // FHEXTRA_CRYPT
            }
        }
        pos = rec_end;
    }
    false
}

/// Проверяет бинарный заголовок архива:
/// - Some(true)  -> защищён паролем
/// - Some(false) -> БЕЗ пароля
/// - None        -> ещё дописывается / повреждён / не удалось прочитать
pub fn check_archive_encryption(path: &Path) -> Option<bool> {
    if !path.is_file() {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())?;
    let size = fs::metadata(path).ok()?.len();
    if size < 20 {
        return None;
    }

    match ext.as_str() {
        "zip" => {
            let file = File::open(path).ok()?;
            let mut archive = ZipArchive::new(file).ok()?;
            let n = archive.len();
            if n == 0 {
                return Some(false);
            }
            for i in 0..n {
                if let Ok(raw) = archive.by_index_raw(i) {
                    if raw.encrypted() {
                        return Some(true);
                    }
                }
            }
            Some(false)
        }
        "7z" => {
            if size < 32 {
                return None;
            }
            let mut f = File::open(path).ok()?;
            let mut start_hdr = [0u8; 32];
            f.read_exact(&mut start_hdr).ok()?;
            if !start_hdr.starts_with(SEVENZ_SIG) {
                return None;
            }

            let next_offset = u64::from_le_bytes(start_hdr[12..20].try_into().ok()?);
            let next_size = u64::from_le_bytes(start_hdr[20..28].try_into().ok()?);
            // Если EndHeader ещё не дописан до конца — считаем файл в процессе записи.
            let expected_min = 32u64.checked_add(next_offset)?.checked_add(next_size)?;
            if next_size == 0 || size < expected_min {
                return None;
            }

            // Проверяем StartHeader на inline-данные и сам NextHeader (где лежат кодеры AES).
            let mut head = [0u8; 64];
            let _ = f.seek(SeekFrom::Start(0));
            let n = f.read(&mut head).ok()?;
            if head[..n]
                .windows(SEVENZ_AES_CODER.len())
                .any(|w| w == SEVENZ_AES_CODER)
            {
                return Some(true);
            }

            let nh_start = 32u64 + next_offset;
            let nh_read = next_size.min(65536) as usize;
            if f.seek(SeekFrom::Start(nh_start)).is_ok() {
                let mut nh_buf = vec![0u8; nh_read];
                if f.read_exact(&mut nh_buf).is_ok()
                    && nh_buf
                        .windows(SEVENZ_AES_CODER.len())
                        .any(|w| w == SEVENZ_AES_CODER)
                {
                    return Some(true);
                }
            }

            let tail_len = size.min(65536);
            f.seek(SeekFrom::Start(size.saturating_sub(tail_len))).ok()?;
            let mut tail = vec![0u8; tail_len as usize];
            f.read_exact(&mut tail).ok()?;
            Some(
                tail.windows(SEVENZ_AES_CODER.len())
                    .any(|w| w == SEVENZ_AES_CODER),
            )
        }
        "rar" => {
            let mut f = File::open(path).ok()?;
            let read_len = size.min(32768) as usize;
            let mut data = vec![0u8; read_len];
            f.read_exact(&mut data).ok()?;

            if data.starts_with(RAR5_SIG) {
                let mut pos = 8usize;
                while pos + 6 <= data.len() {
                    let pos_after_crc = pos + 4;
                    let Some((hdr_size_u64, p1)) = read_vint(&data, pos_after_crc) else {
                        break;
                    };
                    let Ok(hdr_size) = usize::try_from(hdr_size_u64) else {
                        break;
                    };
                    if hdr_size == 0 {
                        break;
                    }
                    let Some(hdr_end) = p1.checked_add(hdr_size) else {
                        break;
                    };
                    if hdr_end > data.len() {
                        break;
                    }
                    let Some((hdr_type, p2)) = read_vint(&data, p1) else {
                        break;
                    };
                    let Some((flags, p3)) = read_vint(&data, p2) else {
                        break;
                    };
                    if hdr_type == 4 {
                        return Some(true); // HEAD_CRYPT (шифрование заголовков)
                    }

                    let mut extra_size = 0usize;
                    let mut cursor = p3;
                    if (flags & 0x0001) != 0 {
                        let Some((es, p4)) = read_vint(&data, cursor) else {
                            break;
                        };
                        extra_size = usize::try_from(es).unwrap_or(0);
                        cursor = p4;
                    }

                    let mut data_size = 0usize;
                    if (flags & 0x0002) != 0 {
                        let Some((ds, _)) = read_vint(&data, cursor) else {
                            break;
                        };
                        data_size = usize::try_from(ds).unwrap_or(usize::MAX);
                    }

                    if hdr_type == 2 {
                        if (flags & 0x0001) != 0 && extra_size > 0 && extra_size <= hdr_end.saturating_sub(p1) {
                            let extra_start = hdr_end - extra_size;
                            if extra_start <= hdr_end && parse_rar5_extra_has_crypt(&data[extra_start..hdr_end]) {
                                return Some(true);
                            }
                        }
                        return Some(false);
                    }

                    let Some(next_pos) = hdr_end.checked_add(data_size) else {
                        break;
                    };
                    pos = next_pos;
                }
                return Some(false);
            }
            if data.starts_with(RAR4_SIG) {
                let mut pos = 7usize;
                while pos + 7 <= data.len() {
                    let hdr_type = data[pos + 2];
                    let flags = u16::from_le_bytes([data[pos + 3], data[pos + 4]]);
                    let hdr_size = u16::from_le_bytes([data[pos + 5], data[pos + 6]]) as usize;
                    if hdr_type == 0x73 && (flags & 0x0080) != 0 {
                        return Some(true);
                    }
                    if hdr_type == 0x74 {
                        return Some((flags & 0x0004) != 0);
                    }
                    if hdr_size < 7 {
                        break;
                    }
                    let Some(next_pos) = pos.checked_add(hdr_size) else {
                        break;
                    };
                    pos = next_pos;
                }
                return Some(false);
            }
            None
        }
        _ => None,
    }
}

pub fn is_wrong_password_text(text_low: &str) -> bool {
    const ERROR_TOKENS: &[&str] = &[
        "неверный пароль",
        "неправильный пароль",
        "ошибка пароля",
        "wrong password",
        "incorrect password",
        "invalid password",
        "bad password",
        "ошибка контрольной суммы",
        "checksum error",
        "crc failed",
        "неверная контрольная сумма",
        "ошибка данных",
        "data error",
        "decryption error",
        "ошибка расшифров",
        "can not open encrypted",
        "cannot open encrypted",
        "не удается открыть",
        "пароль не подходит",
    ];
    ERROR_TOKENS.iter().any(|tok| text_low.contains(tok))
}

pub struct ArchiveWatcher {
    pub enabled: bool,
    pub rustarch_path: String,
    watch_dirs: Vec<PathBuf>,
    seen_files: HashMap<String, (SystemTime, u64)>,
    pending_stability: HashMap<String, (SystemTime, u64, Instant)>,
    start_time: SystemTime,
    last_archiver_key: Option<(String, isize)>,
    last_wrong_pw_key: Option<(String, isize)>,
    last_wrong_pw_at: Instant,
    active_archiver_name: String,
    proc_sys: System,
}

impl ArchiveWatcher {
    pub fn new(rustarch_path: String, enabled: bool) -> Self {
        let mut watch_dirs = Vec::new();
        if let Ok(home) = std::env::var("USERPROFILE") {
            let hp = Path::new(&home);
            for sub in ["Desktop", "Downloads", "Documents"] {
                let p = hp.join(sub);
                if p.exists() {
                    watch_dirs.push(p);
                }
            }
        }
        let app_dir = crate::config::data_root();
        if app_dir.exists() && !watch_dirs.contains(&app_dir) {
            watch_dirs.push(app_dir);
        }

        let mut watcher = Self {
            enabled,
            rustarch_path,
            watch_dirs,
            seen_files: HashMap::new(),
            pending_stability: HashMap::new(),
            start_time: SystemTime::now(),
            last_archiver_key: None,
            last_wrong_pw_key: None,
            last_wrong_pw_at: Instant::now() - Duration::from_secs(10),
            active_archiver_name: String::new(),
            proc_sys: System::new(),
        };
        watcher.seed_existing();
        watcher
    }

    fn seed_existing(&mut self) {
        for dir in &self.watch_dirs {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if is_archive_ext(&p) {
                        if let Ok(meta) = entry.metadata() {
                            if let Ok(mt) = meta.modified() {
                                self.seen_files
                                    .insert(p.to_string_lossy().to_string(), (mt, meta.len()));
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn identify_archiver(
        &self,
        proc_name: &str,
        exe_path: &str,
        title: &str,
    ) -> Option<&'static str> {
        let exe_low = exe_path.to_lowercase();
        let proc_low = proc_name.to_lowercase();
        let title_low = title.to_lowercase();
        let rust_name = Path::new(&self.rustarch_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("rustarch.exe")
            .to_lowercase();

        if proc_low == rust_name || exe_low.contains("rustarch") || title_low.contains("rustarch") {
            return Some("RustArch");
        }
        if proc_low == "winrar.exe"
            || proc_low == "rar.exe"
            || title_low.contains("winrar")
            || title_low.contains("имя и параметры архива")
            || title_low.contains("диагностические сообщения")
            || title_low.contains("diagnostic messages")
        {
            return Some("WinRAR");
        }
        if proc_low == "7zfm.exe"
            || proc_low == "7zg.exe"
            || proc_low == "7z.exe"
            || title_low.contains("7-zip")
            || title_low.contains("7zip")
        {
            return Some("7-Zip");
        }
        if (proc_low == "explorer.exe" || title_low.contains("zip"))
            && ["сжат", "zip-папк", "compressed", "zipped", "извлеч", "extract", ".zip"]
                .iter()
                .any(|tok| title_low.contains(tok))
        {
            return Some("Архиватор Windows");
        }
        None
    }

    fn running_archiver_hint(&mut self) -> Option<String> {
        self.proc_sys.refresh_processes(ProcessesToUpdate::All, true);
        let rust_name = Path::new(&self.rustarch_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("rustarch.exe")
            .to_lowercase();
        for proc_ in self.proc_sys.processes().values() {
            let pname = proc_.name().to_string_lossy().to_lowercase();
            if pname == rust_name || pname.contains("rustarch") {
                return Some("RustArch".to_string());
            }
            if pname == "winrar.exe" || pname == "rar.exe" {
                return Some("WinRAR".to_string());
            }
            if pname == "7zfm.exe" || pname == "7zg.exe" || pname == "7z.exe" {
                return Some("7-Zip".to_string());
            }
        }
        None
    }

    pub fn poll_events(&mut self, tracker: &mut WindowTracker) -> Vec<ArchiveEvent> {
        let mut events = Vec::new();
        if !self.enabled {
            return events;
        }

        // 1) Проверка активного окна архиватора и диалогов неверного пароля (WinRAR, 7-Zip, RustArch)
        if let Some(win) = tracker.get_active_window(true) {
            if let Some(name) = self.identify_archiver(&win.process_name, &win.exe_path, &win.title)
            {
                self.active_archiver_name = name.to_string();
                let key = (name.to_string(), win.hwnd);
                if self.last_archiver_key.as_ref() != Some(&key) {
                    self.last_archiver_key = Some(key);
                    events.push(ArchiveEvent::ArchiverDetected {
                        source: name.to_string(),
                        title: win.title.clone(),
                    });
                }

                let child_text = WindowTracker::read_dialog_child_text(win.hwnd);
                let combined_low = format!("{} | {}", win.title, child_text).to_lowercase();
                if is_wrong_password_text(&combined_low) {
                    let wp_key = (name.to_string(), win.hwnd);
                    if self.last_wrong_pw_key.as_ref() != Some(&wp_key)
                        || self.last_wrong_pw_at.elapsed() >= Duration::from_secs(4)
                    {
                        self.last_wrong_pw_key = Some(wp_key);
                        self.last_wrong_pw_at = Instant::now();
                        events.push(ArchiveEvent::WrongPasswordDialog {
                            source: name.to_string(),
                            detail: if !child_text.is_empty() {
                                child_text
                            } else {
                                win.title.clone()
                            },
                        });
                    }
                }
            } else {
                self.active_archiver_name.clear();
            }
        }

        // 2) Проверка новых/измененных архивов в отслеживаемых папках
        let default_source = if !self.active_archiver_name.is_empty() {
            self.active_archiver_name.clone()
        } else {
            self.running_archiver_hint()
                .unwrap_or_else(|| "Архиватор Windows".to_string())
        };

        let mut seen_pass = HashSet::new();
        let now = Instant::now();
        for dir in &self.watch_dirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if !is_archive_ext(&p) {
                    continue;
                }
                let key = p.to_string_lossy().to_string();
                if !seen_pass.insert(key.clone()) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let Ok(mt) = meta.modified() else {
                    continue;
                };
                let len = meta.len();
                if mt < self.start_time {
                    self.seen_files.insert(key, (mt, len));
                    continue;
                }
                let sig = (mt, len);
                if self.seen_files.get(&key) == Some(&sig) {
                    continue;
                }

                // Ждём стабилизации файла (~900мс без изменений), чтобы не срабатывать на дописываемый .7z/.zip
                match self.pending_stability.get(&key) {
                    Some(&(p_mt, p_len, first_seen))
                        if p_mt == mt && p_len == len && now.duration_since(first_seen) >= Duration::from_millis(900) =>
                    {
                        self.pending_stability.remove(&key);
                    }
                    _ => {
                        self.pending_stability.insert(key, (mt, len, now));
                        continue;
                    }
                }

                if let Some(encrypted) = check_archive_encryption(&p) {
                    self.seen_files.insert(key.clone(), sig);
                    let mut source = default_source.clone();
                    if source == "Архиватор Windows" {
                        let ext = p
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_lowercase();
                        if ext == "7z" || ext == "rar" {
                            source = "Архиватор".to_string();
                        }
                    }
                    events.push(ArchiveEvent::ArchiveChecked {
                        path: key,
                        encrypted,
                        source,
                    });
                }
            }
        }

        events
    }
}

/// Запускает фоновый поток-наблюдатель архивов, чтобы не тормозить Win32 UI-поток.
pub fn spawn_archive_watcher_thread(shared: Arc<Mutex<SharedState>>) {
    let (init_path, init_en) = {
        let st = shared.lock().unwrap();
        (
            st.settings.rustarch_path.clone(),
            st.settings.archive_watch_enabled,
        )
    };

    std::thread::spawn(move || {
        let mut watcher = ArchiveWatcher::new(init_path, init_en);
        let mut tracker = WindowTracker::new();

        loop {
            let (exiting, enabled, rustarch_path) = {
                let Ok(st) = shared.lock() else {
                    break;
                };
                (
                    st.app_exiting,
                    st.settings.archive_watch_enabled,
                    st.settings.rustarch_path.clone(),
                )
            };
            if exiting {
                break;
            }
            watcher.enabled = enabled;
            watcher.rustarch_path = rustarch_path;

            if enabled {
                let evs = watcher.poll_events(&mut tracker);
                if !evs.is_empty() {
                    if let Ok(mut st) = shared.lock() {
                        st.pending_archive_events.extend(evs);
                        st.notify_main(WM_ARCHIVE_EVENTS);
                    }
                }
            }

            std::thread::sleep(Duration::from_millis(1200));
        }
    });
}
