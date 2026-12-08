//! Фоновый детектор запуска новых процессов (Steam, Hiro VPN, Spotify, OBS, монтажки и т.д.)
//! чтобы маскот реагировал за 1–2 секунды ещё до фокуса или прогрузки главного окна.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Debug, Clone)]
pub struct LaunchedApp {
    pub proc_name: String,
    #[allow(dead_code)]
    pub exe_path: String,
    pub category: &'static str,
}

pub struct ProcessWatcher {
    sys: System,
    known_pids: HashSet<Pid>,
    last_proc_trigger: HashMap<String, Instant>,
    initialized: bool,
}

impl ProcessWatcher {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
        let known_pids: HashSet<Pid> = sys.processes().keys().copied().collect();
        Self {
            sys,
            known_pids,
            last_proc_trigger: HashMap::new(),
            initialized: true,
        }
    }

    /// Проверяет процессы, появившиеся с прошлого опроса, возвращая наиболее специфичный запуск.
    pub fn poll_new_launch<F>(&mut self, mut classifier: F) -> Option<LaunchedApp>
    where
        F: FnMut(&str, &str) -> Option<&'static str>,
    {
        if !self.initialized {
            self.initialized = true;
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::new(),
            );
            self.known_pids = self.sys.processes().keys().copied().collect();
            return None;
        }

        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::new(),
        );

        let now = Instant::now();
        let mut current_pids = HashSet::with_capacity(self.sys.processes().len());
        let mut best: Option<(u8, LaunchedApp)> = None;

        for (&pid, proc_info) in self.sys.processes() {
            current_pids.insert(pid);
            if self.known_pids.contains(&pid) {
                continue;
            }

            let proc_name = proc_info.name().to_string_lossy().to_string();
            let lower = proc_name.to_lowercase();
            if is_noise_helper_process(&lower) {
                continue;
            }

            let exe_path = proc_info
                .exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();

            let Some(cat) = classifier(&proc_name, &exe_path) else {
                continue;
            };

            // Дедупликация дочерних воркеров одного и того же приложения
            if let Some(prev) = self.last_proc_trigger.get(&lower) {
                if now.duration_since(*prev) < Duration::from_secs(20) {
                    continue;
                }
            }

            let prio = category_priority(cat);
            if best.as_ref().map(|(bp, _)| prio > *bp).unwrap_or(true) {
                best = Some((
                    prio,
                    LaunchedApp {
                        proc_name,
                        exe_path,
                        category: cat,
                    },
                ));
            }
        }

        self.known_pids = current_pids;

        if let Some((_, app)) = best {
            self.last_proc_trigger
                .insert(app.proc_name.to_lowercase(), now);
            return Some(app);
        }
        None
    }

    pub fn refresh_snapshot(&mut self) {
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::new(),
        );
        self.known_pids = self.sys.processes().keys().copied().collect();
        self.initialized = true;
    }

    pub fn has_running_process(&self, keywords: &[&str]) -> bool {
        self.sys.processes().values().any(|p| {
            let name = p.name().to_string_lossy().to_lowercase();
            keywords.iter().any(|k| name.contains(k))
        })
    }
}

fn is_noise_helper_process(lower: &str) -> bool {
    [
        "crashpad",
        "msedgewebview2",
        "webview2",
        "steamwebhelper",
        "gameoverlayui",
        "steamerrorreporter",
        "vgc.exe",
        "easyanticheat",
        "conhost",
        "dllhost",
        "svchost",
        "backgroundtaskhost",
        "runtimebroker",
        "updater",
        "update.exe",
        "uninst",
        "helper",
    ]
    .iter()
    .any(|n| lower.contains(n))
}

fn category_priority(cat: &str) -> u8 {
    match cat {
        "app_vpn" => 90,
        "app_games" => 88,
        "app_steam" => 86,
        "app_obs_stream" => 84,
        "app_montage_design" => 82,
        "app_music" => 80,
        "app_ai_vibecode" => 78,
        "app_torrent" => 74,
        "app_messenger" => 70,
        "app_taskmgr" => 68,
        "app_browser" => 40,
        _ => 50,
    }
}
