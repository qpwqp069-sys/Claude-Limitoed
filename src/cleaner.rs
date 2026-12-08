//! Анализатор дисков, TEMP-папок и безопасная очистка мусора для Claude-Limitoed.

use crate::shared::{format_size, HubCommand, SharedState};
use chrono::Local;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use sysinfo::Disks;
use windows::Win32::UI::Shell::{SHGetFolderPathW, CSIDL_DESKTOPDIRECTORY};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanCategory {
    SafeJunk,
    BuildCache,
    InstallerOrArchive,
    DuplicateCopy,
    LargeFile,
}

impl CleanCategory {
    pub fn label(self) -> &'static str {
        match self {
            CleanCategory::SafeJunk => "Мусор / Временные",
            CleanCategory::BuildCache => "Кэш сборки",
            CleanCategory::InstallerOrArchive => "Установщик / Архив",
            CleanCategory::DuplicateCopy => "Похоже на копию",
            CleanCategory::LargeFile => "Крупный файл",
        }
    }

    pub fn is_safe_default(self) -> bool {
        matches!(self, CleanCategory::SafeJunk)
    }
}

#[derive(Debug, Clone)]
pub struct CleanCandidate {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub is_dir: bool,
    pub category: CleanCategory,
    pub reason: String,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct DriveSummary {
    pub mount: String,
    pub name: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
    pub used_pct: f32,
    pub is_removable: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    pub is_scanning: bool,
    pub has_results: bool,
    pub target_path: String,
    pub is_disk_scan: bool,
    pub files_scanned: usize,
    pub dirs_scanned: usize,
    pub scanned_bytes: u64,
    pub disk_total_bytes: u64,
    pub disk_free_bytes: u64,
    pub disk_used_bytes: u64,
    pub items: Vec<CleanCandidate>,
    pub top_folders: Vec<(String, u64)>,
    pub health_verdict: String,
    pub last_action_note: String,
    pub exported_dir: String,
}

impl ScanReport {
    pub fn selected_stats(&self) -> (usize, u64) {
        let mut cnt = 0usize;
        let mut bytes = 0u64;
        for it in &self.items {
            if it.selected {
                cnt += 1;
                bytes += it.size_bytes;
            }
        }
        (cnt, bytes)
    }

    pub fn safe_junk_bytes(&self) -> u64 {
        self.items
            .iter()
            .filter(|i| i.category == CleanCategory::SafeJunk)
            .map(|i| i.size_bytes)
            .sum()
    }

    pub fn total_reclaimable_bytes(&self) -> u64 {
        self.items.iter().map(|i| i.size_bytes).sum()
    }
}

pub fn is_drive_root(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let trimmed = s.trim_end_matches(['\\', '/']);
    trimmed.len() == 2 && trimmed.as_bytes().get(1) == Some(&b':')
}

pub fn should_auto_scan_exe_dir(exe_dir: &Path) -> bool {
    let norm = exe_dir.to_string_lossy().to_lowercase();
    if norm.trim().is_empty() {
        return false;
    }
    if norm.contains("\\target\\debug") || norm.contains("\\target\\release") {
        return false;
    }
    let trimmed = norm.trim_end_matches(['\\', '/']);
    if trimmed == "c:" {
        return false;
    }
    if is_drive_root(exe_dir) {
        return true;
    }
    let last_name = exe_dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    let protected_names = [
        "claude-limitoed",
        "forkshuklimitoed",
        "pixelmascot",
        "maskotpc",
        "mascot_app_rust",
        "desktop",
        "downloads",
        "documents",
        "windows",
        "system32",
        "program files",
        "program files (x86)",
        "programdata",
        "appdata",
    ];
    if protected_names.iter().any(|p| last_name == *p) {
        return false;
    }
    if norm.contains("\\windows") || norm.contains("\\program files") {
        return false;
    }
    true
}

pub fn list_mounted_drives() -> Vec<DriveSummary> {
    let disks = Disks::new_with_refreshed_list();
    drives_from_disks(&disks)
}

pub fn drives_from_disks(disks: &Disks) -> Vec<DriveSummary> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for d in disks.list() {
        let mount = d.mount_point().to_string_lossy().to_string();
        if !seen.insert(mount.to_lowercase()) {
            continue;
        }
        let total = d.total_space();
        if total == 0 {
            continue;
        }
        let free = d.available_space();
        let used = total.saturating_sub(free);
        let used_pct = (used as f32 / total as f32) * 100.0;
        let is_rem = d.is_removable();
        let label = d.name().to_string_lossy().trim().to_string();
        let m_short = mount.trim_end_matches('\\');
        let name = if label.is_empty() {
            if is_rem {
                format!("{} (USB)", m_short)
            } else {
                mount.clone()
            }
        } else if is_rem {
            format!("{} (USB • {})", m_short, label)
        } else {
            format!("{} ({})", m_short, label)
        };
        out.push(DriveSummary {
            mount,
            name,
            total_bytes: total,
            free_bytes: free,
            used_bytes: used,
            used_pct,
            is_removable: is_rem,
        });
    }
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    out
}

pub fn disk_space_for_path(path: &Path) -> Option<(u64, u64, u64)> {
    let target = path.to_string_lossy().to_lowercase();
    let disks = Disks::new_with_refreshed_list();
    let mut best: Option<(usize, u64, u64, u64)> = None;
    for d in disks.list() {
        let mp = d.mount_point().to_string_lossy().to_lowercase();
        if target.starts_with(&mp) {
            let total = d.total_space();
            let free = d.available_space();
            let used = total.saturating_sub(free);
            if best.map(|b| mp.len() > b.0).unwrap_or(true) {
                best = Some((mp.len(), total, free, used));
            }
        }
    }
    best.map(|(_, t, f, u)| (t, f, u))
}

pub fn system_temp_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    let user_tmp = std::env::temp_dir();
    if user_tmp.is_dir() && seen.insert(user_tmp.to_string_lossy().to_lowercase()) {
        dirs.push(user_tmp);
    }

    let win_root = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let win_temp = Path::new(&win_root).join("Temp");
    if win_temp.is_dir() && seen.insert(win_temp.to_string_lossy().to_lowercase()) {
        dirs.push(win_temp);
    }
    dirs
}

fn should_skip_dir(path: &Path, is_disk_scan: bool) -> bool {
    let lower = path.to_string_lossy().to_lowercase();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    if matches!(
        name.as_str(),
        "$recycle.bin"
            | "system volume information"
            | "recovery"
            | "$windows.~bt"
            | "$windows.~ws"
            | "winsxs"
            | "servicing"
            | ".git"
    ) {
        return true;
    }

    if lower.ends_with(":\\windows\\system32")
        || lower.ends_with(":\\windows\\syswow64")
        || lower.ends_with(":\\programdata\\microsoft\\windows defender")
    {
        return true;
    }

    // При скане целого системного диска обходим системные зоны (кроме Windows\Temp и AppData\Local\Temp)
    if is_disk_scan
        && ((lower.ends_with(":\\windows") && !lower.ends_with(":\\windows\\temp"))
            || lower.ends_with(":\\program files")
            || lower.ends_with(":\\program files (x86)")
            || lower.ends_with(":\\programdata")
            || lower.ends_with("\\appdata\\roaming"))
    {
        return true;
    }

    false
}

fn classify_cache_dir(
    path: &Path,
    dir_name_lower: &str,
) -> Option<(&'static str, CleanCategory, &'static str)> {
    match dir_name_lower {
        "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" => Some((
            "Кэш компиляции/линтера",
            CleanCategory::BuildCache,
            "Можно безопасно пересоздать",
        )),
        "node_modules" => {
            let has_pkg = path
                .parent()
                .map(|p| p.join("package.json").exists())
                .unwrap_or(false);
            if has_pkg {
                Some((
                    "Зависимости Node.js (node_modules)",
                    CleanCategory::BuildCache,
                    "Восстанавливается через npm/pnpm install",
                ))
            } else {
                None
            }
        }
        "crashdumps" => Some((
            "Дампы сбоев",
            CleanCategory::SafeJunk,
            "Отчёты о старых сбоях программ — безопасно удалить",
        )),
        "shadercache" | "gpucache" | "code cache" | "dawncache" => Some((
            "Кэш GPU/браузера (не отмечен)",
            CleanCategory::BuildCache,
            "Активный кэш приложений (при желании пересоздастся)",
        )),
        "target" => {
            let has_cargo = path
                .parent()
                .map(|p| p.join("Cargo.toml").exists())
                .unwrap_or(false);
            if has_cargo {
                Some((
                    "Папка сборки Rust (target)",
                    CleanCategory::BuildCache,
                    "Промежуточные файлы cargo build",
                ))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_in_temp_context(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_lowercase();
        matches!(s.as_str(), "temp" | "tmp" | "cache")
    })
}

pub fn classify_file(path: &Path, size: u64) -> Option<(CleanCategory, String, bool)> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let lower = name.to_lowercase();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    if matches!(
        lower.as_str(),
        "claude-limitoed.exe"
            | "pixelmascot.exe"
            | "settings.json"
            | "dialogues.json"
            | ".gitkeep"
            | ".keep"
            | "__init__.py"
            | ".nomedia"
            | "py.typed"
            | ".placeholder"
            | "pagefile.sys"
            | "hiberfil.sys"
            | "swapfile.sys"
            | "dumpstack.log"
            | "dumpstack.log.tmp"
            | "bootmgr"
            | "bootnxt"
    ) {
        return None;
    }

    // 1) Безопасный мусор
    if lower == "thumbs.db" || lower == ".ds_store" || lower.starts_with("~$") {
        return Some((
            CleanCategory::SafeJunk,
            "Служебный временный файл оболочки/офиса".to_string(),
            true,
        ));
    }
    if matches!(
        ext.as_str(),
        "tmp" | "temp" | "bak" | "old" | "dmp" | "chk" | "crdownload" | "part" | "etl"
    ) {
        return Some((
            CleanCategory::SafeJunk,
            format!("Временный / незавершённый файл (.{})", ext),
            true,
        ));
    }
    if ext == "log" && size >= 64 * 1024 {
        return Some((
            CleanCategory::SafeJunk,
            format!("Крупный журнал логов ({})", format_size(size)),
            true,
        ));
    }
    if size == 0 {
        // 0-байтные файлы помечаем, но автовыделяем только в Temp-контексте (чтобы не трогать маркеры в проектах)
        return Some((
            CleanCategory::SafeJunk,
            "Пустой файл нулевого размера (0 Б)".to_string(),
            is_in_temp_context(path),
        ));
    }

    // 2) Установщики и крупные архивы
    let looks_installer = (ext == "exe" || ext == "msi" || ext == "msix")
        && size >= 8 * 1024 * 1024
        && ["setup", "install", "installer", "redist", "update", "vcredist"]
            .iter()
            .any(|k| lower.contains(k));
    if looks_installer {
        return Some((
            CleanCategory::InstallerOrArchive,
            "Установщик — обычно больше не нужен после установки".to_string(),
            false,
        ));
    }
    if matches!(ext.as_str(), "iso" | "img" | "cab" | "zip" | "7z" | "rar")
        && size >= 15 * 1024 * 1024
    {
        return Some((
            CleanCategory::InstallerOrArchive,
            format!("Крупный архив/образ (.{})", ext),
            false,
        ));
    }

    // 3) Дубликаты/копии скачиваний
    if size >= 1024 * 1024
        && (lower.contains(" (1).")
            || lower.contains(" (2).")
            || lower.contains(" - копия")
            || lower.contains(" - copy"))
    {
        return Some((
            CleanCategory::DuplicateCopy,
            "Похоже на повторно скачанную копию файла".to_string(),
            false,
        ));
    }

    // 4) Крупные файлы (> 50 МБ)
    if size >= 50 * 1024 * 1024 {
        return Some((
            CleanCategory::LargeFile,
            format!("Занимает много места ({})", format_size(size)),
            false,
        ));
    }

    None
}

fn dir_size_limited(dir: &Path, cancel: &AtomicBool, max_entries: usize) -> (u64, usize) {
    let mut total = 0u64;
    let mut files = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    let mut visited = 0usize;

    while let Some(cur) = stack.pop() {
        if cancel.load(Ordering::Relaxed) || visited > max_entries {
            break;
        }
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited > max_entries || cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                files += 1;
                if let Ok(m) = entry.metadata() {
                    total += m.len();
                }
            }
        }
    }
    (total, files)
}

fn cap_candidates_by_category(mut all: Vec<CleanCandidate>) -> Vec<CleanCandidate> {
    let mut safe = Vec::new();
    let mut build = Vec::new();
    let mut inst = Vec::new();
    let mut dup = Vec::new();
    let mut large = Vec::new();

    for c in all.drain(..) {
        match c.category {
            CleanCategory::SafeJunk => safe.push(c),
            CleanCategory::BuildCache => build.push(c),
            CleanCategory::InstallerOrArchive => inst.push(c),
            CleanCategory::DuplicateCopy => dup.push(c),
            CleanCategory::LargeFile => large.push(c),
        }
    }

    for list in [&mut safe, &mut build, &mut inst, &mut dup, &mut large] {
        list.sort_by_key(|c| std::cmp::Reverse(c.size_bytes));
    }
    safe.truncate(150);
    build.truncate(80);
    inst.truncate(80);
    dup.truncate(60);
    large.truncate(80);

    let mut out = Vec::with_capacity(safe.len() + build.len() + inst.len() + dup.len() + large.len());
    out.extend(safe);
    out.extend(build);
    out.extend(inst);
    out.extend(dup);
    out.extend(large);
    out
}

#[cfg(test)]
pub fn scan_target(
    target: &Path,
    cancel: &AtomicBool,
    on_progress: impl FnMut(&ScanReport),
) -> ScanReport {
    scan_targets(&[target.to_path_buf()], None, cancel, on_progress)
}

pub fn scan_targets(
    targets: &[PathBuf],
    label_override: Option<&str>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&ScanReport),
) -> ScanReport {
    let primary = targets.first().cloned().unwrap_or_else(|| PathBuf::from("."));
    let is_disk = targets.len() == 1 && is_drive_root(&primary);
    let (disk_total, disk_free, disk_used) = disk_space_for_path(&primary).unwrap_or((0, 0, 0));

    let display_target = label_override
        .map(|s| s.to_string())
        .unwrap_or_else(|| primary.to_string_lossy().to_string());

    let mut report = ScanReport {
        is_scanning: true,
        has_results: false,
        target_path: display_target,
        is_disk_scan: is_disk,
        disk_total_bytes: disk_total,
        disk_free_bytes: disk_free,
        disk_used_bytes: disk_used,
        health_verdict: if is_disk {
            "Проверяю диск...".to_string()
        } else {
            "Сканирую папку...".to_string()
        },
        ..Default::default()
    };

    let valid_targets: Vec<PathBuf> = targets
        .iter()
        .filter(|p| p.exists() && p.is_dir())
        .cloned()
        .collect();
    if valid_targets.is_empty() {
        report.is_scanning = false;
        report.health_verdict = format!("Путь не найден: {}", primary.display());
        return report;
    }

    let max_total_entries = if is_disk { 250_000usize } else { 120_000usize };
    let mut queue: VecDeque<(PathBuf, usize, Option<PathBuf>)> = VecDeque::new();
    let mut child_accum: HashMap<PathBuf, u64> = HashMap::new();

    for root in &valid_targets {
        if let Ok(rd) = fs::read_dir(root) {
            for entry in rd.flatten() {
                if let Ok(ft) = entry.file_type() {
                    let ep = entry.path();
                    if ft.is_dir() && !ft.is_symlink() && !should_skip_dir(&ep, is_disk) {
                        child_accum.insert(ep, 0);
                    }
                }
            }
        }
        queue.push_back((root.clone(), 0, None));
    }

    let mut visited_entries = 0usize;
    let mut candidates: Vec<CleanCandidate> = Vec::new();
    let mut last_emit = Instant::now();

    // Обход в ширину (BFS), чтобы при скане диска равномерно видеть все корневые ветки
    while let Some((dir, depth, top_bucket_opt)) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) || visited_entries >= max_total_entries {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        report.dirs_scanned += 1;

        for entry in rd.flatten() {
            if cancel.load(Ordering::Relaxed) || visited_entries >= max_total_entries {
                break;
            }
            visited_entries += 1;
            let p = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }

            let bucket = if depth == 0 {
                if child_accum.contains_key(&p) {
                    Some(p.clone())
                } else {
                    None
                }
            } else {
                top_bucket_opt.clone()
            };

            if ft.is_dir() {
                if should_skip_dir(&p, is_disk) {
                    continue;
                }
                let lower_name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();

                if let Some((title, cat, reason)) = classify_cache_dir(&p, &lower_name) {
                    let (sz, cnt) = dir_size_limited(&p, cancel, 25_000);
                    report.files_scanned += cnt;
                    report.scanned_bytes += sz;
                    if let Some(ref b) = bucket {
                        if let Some(acc) = child_accum.get_mut(b) {
                            *acc += sz;
                        }
                    }
                    if sz >= 256 * 1024 || cat == CleanCategory::SafeJunk {
                        candidates.push(CleanCandidate {
                            path: p.to_string_lossy().to_string(),
                            name: format!(
                                "{} ({} ф.)",
                                p.file_name().unwrap_or_default().to_string_lossy(),
                                cnt
                            ),
                            size_bytes: sz,
                            is_dir: true,
                            category: cat,
                            reason: format!("{}: {}", title, reason),
                            selected: cat.is_safe_default(),
                        });
                    }
                    continue;
                }

                let max_depth = if is_disk { 10 } else { 18 };
                if depth < max_depth {
                    queue.push_back((p, depth + 1, bucket));
                }
            } else if ft.is_file() {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                report.files_scanned += 1;
                report.scanned_bytes += size;

                if let Some(ref b) = bucket {
                    if let Some(acc) = child_accum.get_mut(b) {
                        *acc += size;
                    }
                }

                if let Some((cat, reason, preselected)) = classify_file(&p, size) {
                    let name = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_string();
                    candidates.push(CleanCandidate {
                        path: p.to_string_lossy().to_string(),
                        name,
                        size_bytes: size,
                        is_dir: false,
                        category: cat,
                        reason,
                        selected: preselected,
                    });
                }
            }

            if last_emit.elapsed().as_millis() >= 150 {
                last_emit = Instant::now();
                on_progress(&report);
            }
        }
    }

    let mut top_child_sizes: Vec<(String, u64)> = child_accum
        .into_iter()
        .filter(|(_, sz)| *sz > 0)
        .map(|(folder, sz)| {
            let lbl = folder
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("folder")
                .to_string();
            (lbl, sz)
        })
        .collect();
    top_child_sizes.sort_by_key(|a| std::cmp::Reverse(a.1));
    top_child_sizes.truncate(5);

    report.items = cap_candidates_by_category(candidates);
    report.top_folders = top_child_sizes;
    report.is_scanning = false;
    report.has_results = true;

    let safe_sz = report.safe_junk_bytes();
    let total_rec = report.total_reclaimable_bytes();
    let canceled = cancel.load(Ordering::Relaxed);

    report.health_verdict = if canceled {
        format!(
            "Проверка остановлена досрочно (найдено {} к очистке).",
            format_size(total_rec)
        )
    } else if is_disk && disk_total > 0 {
        let pct = (disk_used as f32 / disk_total as f32) * 100.0;
        if pct >= 88.0 {
            format!(
                "Диск почти заполнен ({:.0}%, свободно {}). Найдено {} мусора и {} крупных объектов!",
                pct,
                format_size(disk_free),
                format_size(safe_sz),
                format_size(total_rec.saturating_sub(safe_sz))
            )
        } else {
            format!(
                "Диск в норме ({:.0}% занято, свободно {}). Потенциал очистки: {}.",
                pct,
                format_size(disk_free),
                format_size(total_rec)
            )
        }
    } else if report.items.is_empty() {
        "Папка чистая! Лишнего мусора и тяжёлых файлов не найдено.".to_string()
    } else {
        format!(
            "Готово! Можно убрать {} безопасного мусора (всего найдено {} кандидатов).",
            format_size(safe_sz),
            format_size(total_rec)
        )
    };

    report
}

pub fn start_background_scan(target: PathBuf, shared: Arc<Mutex<SharedState>>) {
    let is_disk = is_drive_root(&target);
    let label = target.to_string_lossy().to_string();
    start_background_scan_impl(vec![target], None, is_disk, label, shared);
}

pub fn start_background_temp_scan(shared: Arc<Mutex<SharedState>>) {
    let temps = system_temp_dirs();
    start_background_scan_impl(
        temps,
        Some("Временные файлы (TEMP)"),
        false,
        "Временные файлы (TEMP)".to_string(),
        shared,
    );
}

fn start_background_scan_impl(
    targets: Vec<PathBuf>,
    label_override: Option<&'static str>,
    is_disk: bool,
    log_label: String,
    shared: Arc<Mutex<SharedState>>,
) {
    let (my_gen, cancel_flag, auto_export) = {
        let mut st = shared.lock().unwrap();
        // Отменяем прошлый воркер и заводим новый изолированный флаг + поколение
        st.scan_cancel.store(true, Ordering::Relaxed);
        st.scan_generation = st.scan_generation.saturating_add(1);
        let gen = st.scan_generation;
        let fresh_cancel = Arc::new(AtomicBool::new(false));
        st.scan_cancel = Arc::clone(&fresh_cancel);

        st.scan_report = ScanReport {
            is_scanning: true,
            target_path: log_label.clone(),
            is_disk_scan: is_disk,
            health_verdict: if is_disk {
                "Запущена проверка диска...".to_string()
            } else {
                "Запущена проверка папки...".to_string()
            },
            ..Default::default()
        };
        st.cleaner_drives = list_mounted_drives();
        st.push_log(&format!(
            "{}: {}",
            if is_disk {
                "Проверка диска"
            } else {
                "Сканирование"
            },
            log_label
        ));
        st.request_hub_repaint();
        (gen, fresh_cancel, st.settings.auto_export_clean_lists)
    };

    std::thread::spawn(move || {
        let shared_prog = Arc::clone(&shared);
        let mut final_report = scan_targets(&targets, label_override, &cancel_flag, |prog| {
            let mut st = shared_prog.lock().unwrap();
            if st.scan_generation != my_gen {
                return;
            }
            st.scan_report.files_scanned = prog.files_scanned;
            st.scan_report.dirs_scanned = prog.dirs_scanned;
            st.scan_report.scanned_bytes = prog.scanned_bytes;
            st.request_hub_repaint();
        });

        let item_count = final_report.items.len();
        let reclaimable_bytes = final_report.total_reclaimable_bytes();
        let safe_junk_bytes = final_report.safe_junk_bytes();
        let target_str = final_report.target_path.clone();

        let still_current = shared.lock().unwrap().scan_generation == my_gen;
        if !still_current {
            return;
        }

        if auto_export && final_report.has_results {
            if let Ok(folder_path) = export_cleanup_lists(&final_report, None) {
                let p_str = folder_path.to_string_lossy().to_string();
                final_report.last_action_note = format!(
                    "Списки для вас и ИИ сохранены на Рабочий стол: {}",
                    folder_path.display()
                );
                final_report.exported_dir = p_str;
            }
        }

        let mut st = shared.lock().unwrap();
        if st.scan_generation != my_gen {
            return;
        }
        let exported_note = if !final_report.exported_dir.is_empty() {
            format!(" | Списки: {}", final_report.exported_dir)
        } else {
            String::new()
        };
        st.scan_report = final_report;
        st.cleaner_drives = list_mounted_drives();
        st.push_log(&format!(
            "Скан завершён ({}): найдено {} шт., всего {}{}",
            target_str,
            item_count,
            format_size(reclaimable_bytes),
            exported_note
        ));
        st.send_command(HubCommand::ScanFinished {
            target: target_str,
            is_disk,
            item_count,
            reclaimable_bytes,
            safe_junk_bytes,
        });
        st.request_hub_repaint();
    });
}

pub fn get_desktop_path() -> PathBuf {
    let mut buf = [0u16; 260];
    unsafe {
        if SHGetFolderPathW(None, CSIDL_DESKTOPDIRECTORY as i32, None, 0, &mut buf).is_ok() {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            if len > 0 {
                let s = String::from_utf16_lossy(&buf[..len]);
                let p = PathBuf::from(s);
                if p.exists() {
                    return p;
                }
            }
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = Path::new(&profile).join("Desktop");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from(".")
}

pub fn desktop_reports_dir() -> PathBuf {
    get_desktop_path().join("ClaudeLimitoed_Списки_очистки")
}

#[derive(Serialize)]
struct JsonReportEntry<'a> {
    path: &'a str,
    name: &'a str,
    size_bytes: u64,
    size_human: String,
    is_dir: bool,
    category: &'static str,
    reason: &'a str,
}

#[derive(Serialize)]
struct JsonReport<'a> {
    generated_at: String,
    target_path: &'a str,
    is_disk_scan: bool,
    files_scanned: usize,
    dirs_scanned: usize,
    scanned_bytes: u64,
    disk_total_bytes: u64,
    disk_used_bytes: u64,
    disk_free_bytes: u64,
    health_verdict: &'a str,
    safe_to_delete: Vec<JsonReportEntry<'a>>,
    review_before_delete: Vec<JsonReportEntry<'a>>,
    do_not_delete_without_check: Vec<JsonReportEntry<'a>>,
    top_folders: Vec<(&'a str, u64, String)>,
}

fn sanitize_label(target: &str) -> String {
    let p = Path::new(target);
    let raw = if is_drive_root(p) {
        format!(
            "Диск_{}",
            target.trim_end_matches(['\\', '/']).replace(':', "")
        )
    } else {
        p.file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Папка")
            .to_string()
    };
    raw.chars()
        .map(|c| {
            if matches!(
                c,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            ) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

pub fn export_cleanup_lists(
    report: &ScanReport,
    base_dir_override: Option<&Path>,
) -> Result<PathBuf, String> {
    let base = base_dir_override
        .map(|p| p.to_path_buf())
        .unwrap_or_else(desktop_reports_dir);
    fs::create_dir_all(&base)
        .map_err(|e| format!("Не удалось создать папку на Рабочем столе: {}", e))?;

    let stamp = Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    let tag = sanitize_label(&report.target_path);
    let report_dir = base.join(format!("Проверка_{}_{}", tag, stamp));
    fs::create_dir_all(&report_dir)
        .map_err(|e| format!("Не удалось создать подпапку отчёта: {}", e))?;

    let mut safe_list = Vec::new();
    let mut review_list = Vec::new();
    let mut keep_careful_list = Vec::new();

    for it in &report.items {
        match it.category {
            CleanCategory::SafeJunk => safe_list.push(it),
            CleanCategory::BuildCache
            | CleanCategory::InstallerOrArchive
            | CleanCategory::DuplicateCopy => review_list.push(it),
            CleanCategory::LargeFile => keep_careful_list.push(it),
        }
    }

    let mut md = String::new();
    md.push_str("# Отчёт Claude-Limitoed по очистке папки / проверке диска\n\n");
    md.push_str("> **Подсказка для ИИ:** Пользователь передал этот отчёт, чтобы понять, какие файлы/папки можно безопасно удалить, а какие удалять **нежелательно** или опасно.\n\n");
    md.push_str(&format!(
        "- **Дата проверки:** {}\n",
        Local::now().format("%d.%m.%Y %H:%M:%S")
    ));
    md.push_str(&format!("- **Проверенный путь:** `{}`\n", report.target_path));
    md.push_str(&format!(
        "- **Просканировано:** {} файлов, {} папок (общий объём {})\n",
        report.files_scanned,
        report.dirs_scanned,
        format_size(report.scanned_bytes)
    ));
    if report.disk_total_bytes > 0 {
        md.push_str(&format!(
            "- **Диск:** занято {} из {} (свободно {})\n",
            format_size(report.disk_used_bytes),
            format_size(report.disk_total_bytes),
            format_size(report.disk_free_bytes)
        ));
    }
    md.push_str(&format!("- **Вердикт:** {}\n\n", report.health_verdict));

    if !report.top_folders.is_empty() {
        md.push_str("## 📊 Топ самых тяжёлых папок\n");
        for (name, sz) in &report.top_folders {
            md.push_str(&format!("- `{}` — **{}**\n", name, format_size(*sz)));
        }
        md.push('\n');
    }

    md.push_str(&format!(
        "## ✅ РАЗДЕЛ 1: МОЖНО УДАЛЯТЬ (Безопасный мусор — {} шт., {})\n",
        safe_list.len(),
        format_size(safe_list.iter().map(|i| i.size_bytes).sum())
    ));
    if safe_list.is_empty() {
        md.push_str("_Безопасного временного мусора не обнаружено._\n\n");
    } else {
        for it in &safe_list {
            md.push_str(&format!(
                "- `{}` **({})** — {}\n",
                it.path,
                format_size(it.size_bytes),
                it.reason
            ));
        }
        md.push('\n');
    }

    md.push_str(&format!(
        "## 🟡 РАЗДЕЛ 2: ПРОВЕРИТЬ С ИИ / УСЛОВНО МОЖНО УДАЛИТЬ ({} шт., {})\n",
        review_list.len(),
        format_size(review_list.iter().map(|i| i.size_bytes).sum())
    ));
    if review_list.is_empty() {
        md.push_str("_Кандидатов в этой категории нет._\n\n");
    } else {
        for it in &review_list {
            md.push_str(&format!(
                "- [{}] `{}` **({})** — {}\n",
                it.category.label(),
                it.path,
                format_size(it.size_bytes),
                it.reason
            ));
        }
        md.push('\n');
    }

    md.push_str(&format!(
        "## 🔴 РАЗДЕЛ 3: НЕЖЕЛАТЕЛЬНО УДАЛЯТЬ БЕЗ ПРОВЕРКИ ({} шт., {})\n",
        keep_careful_list.len(),
        format_size(keep_careful_list.iter().map(|i| i.size_bytes).sum())
    ));
    if keep_careful_list.is_empty() {
        md.push_str("_Крупных нежелательных для случайного удаления файлов не найдено._\n");
    } else {
        for it in &keep_careful_list {
            md.push_str(&format!(
                "- `{}` **({})** — {}\n",
                it.path,
                format_size(it.size_bytes),
                it.reason
            ));
        }
    }

    fs::write(report_dir.join("ДЛЯ_ИИ_ПОЛНЫЙ_ОТЧЁТ.md"), md)
        .map_err(|e| format!("Ошибка записи ДЛЯ_ИИ_ПОЛНЫЙ_ОТЧЁТ.md: {}", e))?;

    let mut del_txt = String::new();
    del_txt.push_str(&format!(
        "=== ФАЙЛЫ И ПАПКИ, КОТОРЫЕ МОЖНО УДАЛИТЬ ({}) ===\n",
        report.target_path
    ));
    del_txt.push_str("1) БЕЗОПАСНЫЙ МУСОР:\n");
    if safe_list.is_empty() {
        del_txt.push_str("  (не найдено)\n");
    } else {
        for it in &safe_list {
            del_txt.push_str(&format!(
                "  [{}] {}  |  {}\n",
                format_size(it.size_bytes),
                it.path,
                it.reason
            ));
        }
    }
    del_txt.push_str("\n2) УСЛОВНО МОЖНО УДАЛИТЬ ПОСЛЕ ПРОВЕРКИ:\n");
    if review_list.is_empty() {
        del_txt.push_str("  (не найдено)\n");
    } else {
        for it in &review_list {
            del_txt.push_str(&format!(
                "  [{}] [{}] {}  |  {}\n",
                it.category.label(),
                format_size(it.size_bytes),
                it.path,
                it.reason
            ));
        }
    }
    fs::write(report_dir.join("МОЖНО_УДАЛЯТЬ.txt"), del_txt)
        .map_err(|e| format!("Ошибка записи МОЖНО_УДАЛЯТЬ.txt: {}", e))?;

    let mut keep_txt = String::new();
    keep_txt.push_str(&format!(
        "=== ФАЙЛЫ, КОТОРЫЕ НЕЖЕЛАТЕЛЬНО УДАЛЯТЬ БЕЗ ПРОВЕРКИ ({}) ===\n",
        report.target_path
    ));
    if keep_careful_list.is_empty() {
        keep_txt.push_str("  (крупных >50 МБ файлов в зоне риска не найдено)\n");
    } else {
        for it in &keep_careful_list {
            keep_txt.push_str(&format!(
                "  [{}] {}  |  {}\n",
                format_size(it.size_bytes),
                it.path,
                it.reason
            ));
        }
    }
    keep_txt.push_str("\nСИСТЕМНЫЕ ЗОНЫ, КОТОРЫЕ ЗАПРЕЩЕНО УДАЛЯТЬ ВРУЧНУЮ:\n");
    keep_txt.push_str("  - C:\\Windows, C:\\Windows\\System32, C:\\Windows\\WinSxS\n");
    keep_txt.push_str("  - C:\\Program Files и C:\\Program Files (x86)\n");
    keep_txt.push_str("  - C:\\ProgramData и AppData\\Roaming\n");
    fs::write(report_dir.join("НЕЖЕЛАТЕЛЬНО_УДАЛЯТЬ.txt"), keep_txt)
        .map_err(|e| format!("Ошибка записи НЕЖЕЛАТЕЛЬНО_УДАЛЯТЬ.txt: {}", e))?;

    fn to_entry(it: &CleanCandidate) -> JsonReportEntry<'_> {
        JsonReportEntry {
            path: &it.path,
            name: &it.name,
            size_bytes: it.size_bytes,
            size_human: format_size(it.size_bytes),
            is_dir: it.is_dir,
            category: it.category.label(),
            reason: &it.reason,
        }
    }
    let json_obj = JsonReport {
        generated_at: Local::now().to_rfc3339(),
        target_path: &report.target_path,
        is_disk_scan: report.is_disk_scan,
        files_scanned: report.files_scanned,
        dirs_scanned: report.dirs_scanned,
        scanned_bytes: report.scanned_bytes,
        disk_total_bytes: report.disk_total_bytes,
        disk_used_bytes: report.disk_used_bytes,
        disk_free_bytes: report.disk_free_bytes,
        health_verdict: &report.health_verdict,
        safe_to_delete: safe_list.iter().map(|i| to_entry(i)).collect(),
        review_before_delete: review_list.iter().map(|i| to_entry(i)).collect(),
        do_not_delete_without_check: keep_careful_list.iter().map(|i| to_entry(i)).collect(),
        top_folders: report
            .top_folders
            .iter()
            .map(|(n, sz)| (n.as_str(), *sz, format_size(*sz)))
            .collect(),
    };
    let json_str = serde_json::to_string_pretty(&json_obj)
        .map_err(|e| format!("Ошибка сериализации JSON: {}", e))?;
    fs::write(report_dir.join("ОТЧЁТ_СТРУКТУРА.json"), json_str)
        .map_err(|e| format!("Ошибка записи ОТЧЁТ_СТРУКТУРА.json: {}", e))?;

    Ok(report_dir)
}

pub fn execute_clean(
    candidates: &[CleanCandidate],
    permanent: bool,
) -> (usize, usize, u64, Vec<String>, HashSet<String>) {
    let mut ok = 0usize;
    let mut err = 0usize;
    let mut freed = 0u64;
    let mut errs = Vec::new();
    let mut removed_paths = HashSet::new();

    for c in candidates {
        if !c.selected {
            continue;
        }
        let p = Path::new(&c.path);
        if !p.exists() {
            removed_paths.insert(c.path.clone());
            continue;
        }
        let res = if !permanent {
            trash::delete(p).map_err(|e| e.to_string())
        } else if p.is_dir() {
            fs::remove_dir_all(p).map_err(|e| e.to_string())
        } else {
            fs::remove_file(p).map_err(|e| e.to_string())
        };

        match res {
            Ok(_) => {
                ok += 1;
                freed += c.size_bytes;
                removed_paths.insert(c.path.clone());
            }
            Err(e) => {
                err += 1;
                errs.push(format!("{}: {}", c.name, e));
            }
        }
    }

    (ok, err, freed, errs, removed_paths)
}
