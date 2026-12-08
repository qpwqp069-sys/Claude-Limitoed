//! Именные таймеры (1–3 параллельных таймера) с паузой, форматированием и срабатыванием.

use std::time::Instant;

pub const MAX_ACTIVE_TIMERS: usize = 3;

#[derive(Debug, Clone)]
pub struct NamedTimer {
    pub id: u64,
    pub label: String,
    pub total_secs: u64,
    pub remaining_secs: u64,
    pub paused: bool,
    last_tick: Instant,
}

impl NamedTimer {
    pub fn progress(&self) -> f32 {
        if self.total_secs == 0 {
            return 1.0;
        }
        let elapsed = self.total_secs.saturating_sub(self.remaining_secs);
        (elapsed as f32 / self.total_secs as f32).clamp(0.0, 1.0)
    }

    pub fn formatted_remaining(&self) -> String {
        format_duration_hms(self.remaining_secs)
    }
}

pub fn format_duration_hms(total_secs: u64) -> String {
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{:02}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

#[derive(Debug, Default)]
pub struct TimerManager {
    pub timers: Vec<NamedTimer>,
    next_id: u64,
}

impl TimerManager {
    pub fn add_timer(&mut self, label: &str, duration_secs: u64) -> Result<NamedTimer, String> {
        if self.timers.len() >= MAX_ACTIVE_TIMERS {
            return Err(format!(
                "Максимум {} активных таймера одновременно",
                MAX_ACTIVE_TIMERS
            ));
        }
        let secs = duration_secs.max(1);
        let clean_label = {
            let t = label.trim();
            if t.is_empty() {
                "Таймер".to_string()
            } else {
                t.chars().take(40).collect()
            }
        };
        self.next_id += 1;
        let timer = NamedTimer {
            id: self.next_id,
            label: clean_label,
            total_secs: secs,
            remaining_secs: secs,
            paused: false,
            last_tick: Instant::now(),
        };
        self.timers.push(timer.clone());
        Ok(timer)
    }

    pub fn toggle_pause(&mut self, id: u64) -> Option<bool> {
        if let Some(t) = self.timers.iter_mut().find(|t| t.id == id) {
            t.paused = !t.paused;
            t.last_tick = Instant::now();
            return Some(t.paused);
        }
        None
    }

    pub fn add_seconds(&mut self, id: u64, delta_secs: u64) {
        if let Some(t) = self.timers.iter_mut().find(|t| t.id == id) {
            t.remaining_secs = t.remaining_secs.saturating_add(delta_secs);
            t.total_secs = t.total_secs.saturating_add(delta_secs);
        }
    }

    pub fn remove_timer(&mut self, id: u64) -> Option<NamedTimer> {
        let pos = self.timers.iter().position(|t| t.id == id)?;
        Some(self.timers.remove(pos))
    }

    pub fn clear_all(&mut self) -> usize {
        let n = self.timers.len();
        self.timers.clear();
        n
    }

    /// Обновляет все активные таймеры и возвращает завершившиеся (удаляя их из активного списка).
    pub fn tick_all(&mut self) -> Vec<NamedTimer> {
        let now = Instant::now();
        let mut finished = Vec::new();
        let mut keep = Vec::with_capacity(self.timers.len());

        for mut t in self.timers.drain(..) {
            if t.paused {
                t.last_tick = now;
                keep.push(t);
                continue;
            }
            let elapsed = now.duration_since(t.last_tick).as_secs();
            if elapsed > 0 {
                t.last_tick = now;
                t.remaining_secs = t.remaining_secs.saturating_sub(elapsed);
            }
            if t.remaining_secs == 0 {
                finished.push(t);
            } else {
                keep.push(t);
            }
        }
        self.timers = keep;
        finished
    }

    pub fn nearest_summary(&self) -> Option<String> {
        let next = self
            .timers
            .iter()
            .filter(|t| !t.paused)
            .min_by_key(|t| t.remaining_secs)
            .or_else(|| self.timers.first())?;
        let pause_tag = if next.paused { " ⏸" } else { "" };
        Some(format!(
            "{}: {}{}",
            next.label,
            next.formatted_remaining(),
            pause_tag
        ))
    }

    pub fn active_hud_summary(&self) -> String {
        if self.timers.is_empty() {
            return String::new();
        }
        let mut sorted: Vec<&NamedTimer> = self.timers.iter().collect();
        sorted.sort_by_key(|t| (t.paused, t.remaining_secs));
        let parts: Vec<String> = sorted
            .into_iter()
            .map(|t| {
                let p = if t.paused { " ⏸" } else { "" };
                format!("{} {}{}", t.label, t.formatted_remaining(), p)
            })
            .collect();
        format!("⏱ {}", parts.join(" • "))
    }
}
