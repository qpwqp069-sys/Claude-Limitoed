//! Мониторинг системных ресурсов (CPU, RAM, GPU, системный диск) через sysinfo и Windows PDH.

use crate::cleaner::{drives_from_disks, DriveSummary};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use sysinfo::{Disks, System};
use windows::core::w;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_MORE_DATA,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemStats {
    pub cpu_percent: f32,
    pub ram_percent: f32,
    pub gpu_percent: f32,
    pub disk_percent: f32,
    pub gpu_available: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemFlags {
    pub cpu_panic: bool,
    pub ram_tired: bool,
    pub gpu_tired: bool,
    pub disk_tired: bool,
}

struct GpuPdhReader {
    query: isize,
    counter: isize,
    primed: bool,
}

impl GpuPdhReader {
    fn new() -> Option<Self> {
        unsafe {
            let mut query: isize = 0;
            if PdhOpenQueryW(None, 0, &mut query) != 0 || query == 0 {
                return None;
            }
            let mut counter: isize = 0;
            let status = PdhAddEnglishCounterW(
                query,
                w!(r"\GPU Engine(*)\Utilization Percentage"),
                0,
                &mut counter,
            );
            if status != 0 || counter == 0 {
                let _ = PdhCloseQuery(query);
                return None;
            }
            let _ = PdhCollectQueryData(query);
            Some(Self {
                query,
                counter,
                primed: false,
            })
        }
    }

    fn sample(&mut self) -> Option<f32> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            if !self.primed {
                self.primed = true;
                return Some(0.0);
            }
            let mut buf_bytes: u32 = 0;
            let mut item_count: u32 = 0;
            let st1 = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_bytes,
                &mut item_count,
                None,
            );
            if st1 != PDH_MORE_DATA || buf_bytes == 0 {
                return Some(0.0);
            }

            let elem_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let cap_elems = (buf_bytes as usize).div_ceil(elem_size) + 2;
            let mut buf = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); cap_elems];
            let st2 = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_bytes,
                &mut item_count,
                Some(buf.as_mut_ptr()),
            );
            if st2 != 0 {
                return None;
            }

            let count = (item_count as usize).min(buf.len());
            let mut by_engine: HashMap<String, f64> = HashMap::new();
            for item in &buf[..count] {
                if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA {
                    continue;
                }
                let val = item.FmtValue.Anonymous.doubleValue;
                if !val.is_finite() || val <= 0.0 {
                    continue;
                }
                let name = if !item.szName.0.is_null() {
                    item.szName.to_string().unwrap_or_default()
                } else {
                    String::new()
                };
                let eng_key = extract_gpu_engine_key(&name);
                *by_engine.entry(eng_key).or_insert(0.0) += val;
            }

            let peak = by_engine
                .values()
                .copied()
                .fold(0.0_f64, f64::max)
                .clamp(0.0, 100.0);
            Some(peak as f32)
        }
    }
}

impl Drop for GpuPdhReader {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
            self.query = 0;
        }
    }
}

/// Extracts the unique hardware GPU engine identifier (`luid_..._phys_..._eng_..._engtype_...`)
/// by stripping only the leading `pid_<N>_` prefix so multiple adapters/engines never sum together.
fn extract_gpu_engine_key(instance_name: &str) -> String {
    let lower = instance_name.trim().to_ascii_lowercase();
    if let Some(luid_pos) = lower.find("luid_") {
        return lower[luid_pos..].to_string();
    }
    if let Some(pos) = lower.find("engtype_") {
        return lower[pos..].to_string();
    }
    if lower.is_empty() {
        "default".to_string()
    } else {
        lower
    }
}

fn update_hysteresis(active: &mut bool, val: f32, threshold: f32) {
    let low_thr = (threshold - 10.0).max(10.0);
    if !*active && val >= threshold {
        *active = true;
    } else if *active && val < low_thr {
        *active = false;
    }
}

pub struct SystemMonitor {
    sys: System,
    disks: Disks,
    gpu_reader: Option<GpuPdhReader>,
    last_disk_refresh: Instant,
    last_drive_list_refresh: Instant,
    last_cpu_refresh: Instant,
    last_gpu_refresh: Instant,
    known_mounts: HashMap<String, String>,
    cached_disk_pct: f32,
    cached_cpu_pct: f32,
    cached_gpu_pct: f32,
    cached_gpu_available: bool,
    warmup_polls: u8,
    gpu_has_sample: bool,
    cpu_panic_active: bool,
    ram_tired_active: bool,
    gpu_tired_active: bool,
    disk_tired_active: bool,
}

impl SystemMonitor {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let disks = Disks::new_with_refreshed_list();
        let init_drives = drives_from_disks(&disks);
        let known_mounts = init_drives
            .iter()
            .map(|d| (d.mount.to_lowercase(), d.name.clone()))
            .collect();
        let cached_disk_pct = read_system_disk_percent(&disks);
        let gpu_reader = GpuPdhReader::new();
        let cached_gpu_available = gpu_reader.is_some();
        let now = Instant::now();
        Self {
            sys,
            disks,
            gpu_reader,
            last_disk_refresh: now,
            last_drive_list_refresh: now,
            last_cpu_refresh: now,
            last_gpu_refresh: now,
            known_mounts,
            cached_disk_pct,
            cached_cpu_pct: 0.0,
            cached_gpu_pct: 0.0,
            cached_gpu_available,
            warmup_polls: 0,
            gpu_has_sample: false,
            cpu_panic_active: false,
            ram_tired_active: false,
            gpu_tired_active: false,
            disk_tired_active: false,
        }
    }

    pub fn poll(
        &mut self,
        cpu_thr: f32,
        ram_thr: f32,
        gpu_thr: f32,
        disk_thr: f32,
    ) -> (SystemStats, SystemFlags) {
        self.sys.refresh_memory();

        if self.last_disk_refresh.elapsed() >= Duration::from_secs(20) {
            self.disks.refresh();
            self.cached_disk_pct = read_system_disk_percent(&self.disks);
            self.last_disk_refresh = Instant::now();
        }

        if self.last_cpu_refresh.elapsed() >= Duration::from_millis(450) {
            self.sys.refresh_cpu_usage();
            self.last_cpu_refresh = Instant::now();
            let raw_cpu = self.sys.global_cpu_usage();
            if self.warmup_polls == 0 {
                self.warmup_polls = 1;
                self.cached_cpu_pct = 0.0;
            } else if raw_cpu.is_finite() {
                let clamped = raw_cpu.clamp(0.0, 100.0);
                self.cached_cpu_pct = if self.warmup_polls == 1 {
                    self.warmup_polls = 2;
                    clamped
                } else {
                    (self.cached_cpu_pct * 0.45 + clamped * 0.55).clamp(0.0, 100.0)
                };
            }
        }
        let cpu = self.cached_cpu_pct;

        let total_mem = self.sys.total_memory().max(1) as f64;
        let used_mem = self.sys.used_memory() as f64;
        let ram = (((used_mem / total_mem) * 100.0) as f32).clamp(0.0, 100.0);

        if self.last_gpu_refresh.elapsed() >= Duration::from_millis(450) {
            self.last_gpu_refresh = Instant::now();
            if let Some(reader) = self.gpu_reader.as_mut() {
                if let Some(v) = reader.sample() {
                    self.cached_gpu_available = true;
                    if v.is_finite() {
                        let clamped = v.clamp(0.0, 100.0);
                        self.cached_gpu_pct = if !self.gpu_has_sample {
                            self.gpu_has_sample = true;
                            clamped
                        } else {
                            (self.cached_gpu_pct * 0.45 + clamped * 0.55).clamp(0.0, 100.0)
                        };
                    }
                }
            }
        }
        let (gpu, gpu_available) = (self.cached_gpu_pct, self.cached_gpu_available);

        let disk = self.cached_disk_pct.clamp(0.0, 100.0);

        update_hysteresis(&mut self.cpu_panic_active, cpu, cpu_thr);
        update_hysteresis(&mut self.ram_tired_active, ram, ram_thr);
        update_hysteresis(&mut self.gpu_tired_active, gpu, gpu_thr);
        update_hysteresis(&mut self.disk_tired_active, disk, disk_thr);

        let stats = SystemStats {
            cpu_percent: cpu,
            ram_percent: ram,
            gpu_percent: gpu,
            disk_percent: disk,
            gpu_available,
        };
        let flags = SystemFlags {
            cpu_panic: self.cpu_panic_active,
            ram_tired: self.ram_tired_active,
            gpu_tired: self.gpu_tired_active,
            disk_tired: self.disk_tired_active,
        };
        (stats, flags)
    }

    /// Проверяет подключение/отключение дисков и USB-флешек, обновляя телеметрию и cleaner_drives.
    pub fn poll_drive_changes(
        &mut self,
    ) -> Option<(Vec<DriveSummary>, Vec<DriveSummary>, Vec<String>)> {
        if self.last_drive_list_refresh.elapsed() < Duration::from_secs(2) {
            return None;
        }
        self.last_drive_list_refresh = Instant::now();
        self.disks.refresh_list();
        self.disks.refresh();
        self.cached_disk_pct = read_system_disk_percent(&self.disks);

        let current = drives_from_disks(&self.disks);
        let mut added = Vec::new();
        let mut next_map = HashMap::with_capacity(current.len());
        for d in &current {
            let key = d.mount.to_lowercase();
            if !self.known_mounts.contains_key(&key) {
                added.push(d.clone());
            }
            next_map.insert(key, d.name.clone());
        }

        let mut removed = Vec::new();
        for (old_key, old_name) in &self.known_mounts {
            if !next_map.contains_key(old_key) {
                removed.push(old_name.clone());
            }
        }

        self.known_mounts = next_map;
        Some((current, added, removed))
    }
}

fn read_system_disk_percent(disks: &Disks) -> f32 {
    let sys_drive = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "C:".to_string())
        .to_lowercase();

    for d in disks.list() {
        let mp = d.mount_point().to_string_lossy().to_lowercase();
        if mp.starts_with(&sys_drive) || mp == "/" {
            let tot = d.total_space().max(1) as f64;
            let avail = d.available_space() as f64;
            return (((tot - avail) / tot) * 100.0) as f32;
        }
    }
    0.0
}
