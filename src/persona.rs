//! Живой диалоговый движок маскота: сотни фраз, характер по профессии, эскалация и shuffle-bag без повторов.

use crate::assets::SkinId;
use crate::config::data_root;
use crate::state_machine::MascotState;
use chrono::{Local, Timelike};
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct DialoguePack {
    #[serde(default)]
    common: HashMap<String, Vec<String>>,
    #[serde(default)]
    professions: HashMap<String, HashMap<String, Vec<String>>>,
}

pub const CUSTOM_CATEGORIES: &[(&str, &str)] = &[
    ("tap_1", "👆 Обычный тап"),
    ("tap_2", "😠 Повторный тап"),
    ("pet_gentle", "🐾 Поглаживание"),
    ("app_steam", "🎮 Steam"),
    ("app_games", "🕹 Игры"),
    ("app_vpn", "🛡 Hiro VPN / VPN"),
    ("app_music", "🎧 Spotify / Музыка"),
    ("app_ai_vibecode", "🤖 ИИ / Вайбкод"),
    ("app_dev_sites", "💻 GitHub / Docs / Хабр"),
    ("app_twitch", "📺 Twitch / Стримы"),
    ("app_shopping", "🛒 Ozon / WB / Авито"),
    ("app_browser", "🌐 Браузер"),
    ("app_messenger", "💬 Telegram / Discord"),
    ("usb_inserted", "🔌 Подключение флешки"),
    ("stealth_screenshot", "📸 Ножницы / скриншот"),
    ("goodbye", "👋 Прощание при выходе"),
    ("ambient_idle", "💭 Случайные мысли"),
];

pub fn custom_dialogues_path() -> PathBuf {
    data_root().join("config").join("dialogues.json")
}

pub fn load_custom_category_lines(category: &str) -> Vec<String> {
    let path = custom_dialogues_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(pack) = serde_json::from_str::<DialoguePack>(&raw) else {
        return Vec::new();
    };
    pack.common.get(category).cloned().unwrap_or_default()
}

pub fn save_custom_category_lines(category: &str, lines: Vec<String>) -> Result<usize, String> {
    let path = custom_dialogues_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Ошибка создания config/: {}", e))?;
    }
    let mut pack = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<DialoguePack>(&s).ok())
        .unwrap_or_default();

    let clean: Vec<String> = lines
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let count = clean.len();
    if clean.is_empty() {
        pack.common.remove(category);
    } else {
        pack.common.insert(category.to_string(), clean);
    }

    let json = serde_json::to_string_pretty(&pack).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| format!("Ошибка записи файла фраз: {}", e))?;
    Ok(count)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatterLevel {
    Quiet,
    Normal,
    Lively,
}

impl ChatterLevel {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "quiet" => ChatterLevel::Quiet,
            "lively" => ChatterLevel::Lively,
            _ => ChatterLevel::Normal,
        }
    }

    pub fn cooldown_scale(self) -> f32 {
        match self {
            ChatterLevel::Quiet => 2.2,
            ChatterLevel::Normal => 1.0,
            ChatterLevel::Lively => 0.55,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PersonaReaction {
    pub text: String,
    pub state: Option<MascotState>,
    pub state_ms: u64,
    pub bubble_ms: u64,
    pub jump: bool,
}

pub struct PersonaEngine {
    pack: DialoguePack,
    bags: HashMap<(String, String), VecDeque<String>>,
    recent_lines: VecDeque<String>,
    tap_streak: u32,
    last_tap_at: Instant,
    pet_streak: u32,
    last_pet_at: Instant,
    last_category_at: HashMap<String, Instant>,
    last_app_cat: Option<&'static str>,
    last_app_react_at: Instant,
    last_window_key: String,
    last_ambient_at: Instant,
    last_night_warn_at: Instant,
}

pub struct ActiveWindowCtx<'a> {
    pub hwnd: isize,
    pub proc_name: &'a str,
    pub exe_path: &'a str,
    pub title: &'a str,
    pub app_reactions_enabled: bool,
    pub context_reactions_enabled: bool,
    pub level: ChatterLevel,
}

impl PersonaEngine {
    pub fn load() -> Self {
        let mut pack: DialoguePack =
            serde_json::from_slice(crate::assets::dialogues_json_bytes()).unwrap_or_default();

        // Опциональный пользовательский оверрайд рядом с settings.json
        let custom_path = data_root().join("config").join("dialogues.json");
        if let Ok(raw) = fs::read_to_string(&custom_path) {
            if let Ok(extra) = serde_json::from_str::<DialoguePack>(&raw) {
                for (cat, lines) in extra.common {
                    pack.common.entry(cat).or_default().extend(lines);
                }
                for (prof, cats) in extra.professions {
                    let target = pack.professions.entry(prof).or_default();
                    for (cat, lines) in cats {
                        target.entry(cat).or_default().extend(lines);
                    }
                }
            }
        }

        let now = Instant::now();
        Self {
            pack,
            bags: HashMap::new(),
            recent_lines: VecDeque::with_capacity(12),
            tap_streak: 0,
            last_tap_at: now - Duration::from_secs(60),
            pet_streak: 0,
            last_pet_at: now - Duration::from_secs(60),
            last_category_at: HashMap::new(),
            last_app_cat: None,
            last_app_react_at: now - Duration::from_secs(60),
            last_window_key: String::new(),
            last_ambient_at: now,
            last_night_warn_at: now - Duration::from_secs(3600),
        }
    }

    pub fn pick_line(&mut self, skin: SkinId, category: &str) -> Option<String> {
        let skin_key = skin.key().to_string();
        let bag_key = (skin_key.clone(), category.to_string());

        let needs_refill = self
            .bags
            .get(&bag_key)
            .map(|q| q.is_empty())
            .unwrap_or(true);
        if needs_refill {
            let mut pool: Vec<String> = Vec::new();
            if let Some(common_lines) = self.pack.common.get(category) {
                pool.extend(common_lines.iter().cloned());
            }
            if let Some(prof_map) = self.pack.professions.get(&skin_key) {
                if let Some(prof_lines) = prof_map.get(category) {
                    // Профессиональные фразы добавляем дважды в колоду до дедупликации? Нет — просто приоритетно смешиваем
                    pool.extend(prof_lines.iter().cloned());
                }
            }
            if pool.is_empty() {
                return None;
            }
            let mut rng = rand::thread_rng();
            pool.shuffle(&mut rng);
            // Стараемся, чтобы первая фраза новой колоды не совпала с последней показанной
            if pool.len() > 1 && self.recent_lines.back() == pool.first() {
                pool.swap(0, 1);
            }
            self.bags.insert(bag_key.clone(), VecDeque::from(pool));
        }

        let bag = self.bags.get_mut(&bag_key)?;
        let line = bag.pop_front()?;
        if self.recent_lines.len() >= 10 {
            self.recent_lines.pop_front();
        }
        self.recent_lines.push_back(line.clone());
        Some(line)
    }

    pub fn pick_formatted(&mut self, skin: SkinId, category: &str, vars: &[(&str, &str)]) -> String {
        let mut s = self
            .pick_line(skin, category)
            .unwrap_or_else(|| "...".to_string());
        for (k, v) in vars {
            s = s.replace(&format!("{{{}}}", k), v);
        }
        s
    }

    pub fn on_tap(&mut self, skin: SkinId) -> PersonaReaction {
        if self.last_tap_at.elapsed() > Duration::from_secs(7) {
            self.tap_streak = 0;
        }
        self.tap_streak = self.tap_streak.saturating_add(1);
        self.last_tap_at = Instant::now();

        match self.tap_streak {
            1..=2 => PersonaReaction {
                text: self.pick_formatted(skin, "tap_1", &[]),
                state: Some(MascotState::Happy),
                state_ms: 1200,
                bubble_ms: 2300,
                jump: false,
            },
            3..=4 => PersonaReaction {
                text: self.pick_formatted(skin, "tap_2", &[]),
                state: Some(MascotState::Scold),
                state_ms: 1800,
                bubble_ms: 2700,
                jump: false,
            },
            5..=7 => PersonaReaction {
                text: self.pick_formatted(skin, "tap_3", &[]),
                state: Some(MascotState::Scold),
                state_ms: 2400,
                bubble_ms: 3000,
                jump: false,
            },
            _ => {
                self.tap_streak = 4; // Остаётся в напряжённом состоянии при продолжении спама
                PersonaReaction {
                    text: self.pick_formatted(skin, "tap_angry", &[]),
                    state: Some(MascotState::Panic),
                    state_ms: 2500,
                    bubble_ms: 3300,
                    jump: true,
                }
            }
        }
    }

    pub fn on_pet(&mut self, skin: SkinId) -> PersonaReaction {
        if self.last_pet_at.elapsed() > Duration::from_secs(18) {
            self.pet_streak = 0;
        }
        self.pet_streak = self.pet_streak.saturating_add(1);
        self.last_pet_at = Instant::now();

        if self.pet_streak >= 4 {
            PersonaReaction {
                text: self.pick_formatted(skin, "pet_spam", &[]),
                state: Some(MascotState::Curious),
                state_ms: 1700,
                bubble_ms: 2400,
                jump: false,
            }
        } else {
            PersonaReaction {
                text: self.pick_formatted(skin, "pet_gentle", &[]),
                state: Some(MascotState::Happy),
                state_ms: 1800,
                bubble_ms: 2200,
                jump: false,
            }
        }
    }

    fn cooldown_ok(&mut self, key: &str, base_secs: u64, level: ChatterLevel) -> bool {
        let eff = ((base_secs as f32) * level.cooldown_scale()).round() as u64;
        if let Some(prev) = self.last_category_at.get(key) {
            if prev.elapsed() < Duration::from_secs(eff.max(4)) {
                return false;
            }
        }
        self.last_category_at.insert(key.to_string(), Instant::now());
        true
    }

    pub fn on_active_window(
        &mut self,
        skin: SkinId,
        win: &ActiveWindowCtx<'_>,
    ) -> Option<PersonaReaction> {
        let win_key = format!(
            "{}:{}:{}",
            win.hwnd,
            win.proc_name.to_lowercase(),
            win.title.to_lowercase()
        );
        if win_key == self.last_window_key {
            return None;
        }

        let cat = classify_window_category(win.proc_name, win.exe_path, win.title)?;
        let is_security_or_setup = matches!(cat, "app_password" | "app_installer");
        if is_security_or_setup && !win.context_reactions_enabled {
            return None;
        }
        if !is_security_or_setup && !win.app_reactions_enabled {
            return None;
        }

        let min_switch_gap = match win.level {
            ChatterLevel::Quiet => Duration::from_secs(8),
            ChatterLevel::Normal => Duration::from_secs(3),
            ChatterLevel::Lively => Duration::from_secs(2),
        };
        if self.last_app_cat != Some(cat) && self.last_app_react_at.elapsed() < min_switch_gap {
            return None;
        }

        let cooldown_secs = app_category_cooldown_secs(cat);
        if !self.cooldown_ok(cat, cooldown_secs, win.level) {
            return None;
        }
        self.last_window_key = win_key;
        Some(self.build_app_reaction(skin, cat))
    }

    pub fn on_process_launched(
        &mut self,
        skin: SkinId,
        cat: &'static str,
        level: ChatterLevel,
    ) -> Option<PersonaReaction> {
        let cooldown_secs = app_category_cooldown_secs(cat);
        if !self.cooldown_ok(cat, cooldown_secs, level) {
            return None;
        }
        Some(self.build_app_reaction(skin, cat))
    }

    fn build_app_reaction(&mut self, skin: SkinId, cat: &'static str) -> PersonaReaction {
        self.last_app_cat = Some(cat);
        self.last_app_react_at = Instant::now();

        let (state, state_ms) = match cat {
            "app_password" | "app_vpn" => (Some(MascotState::Guard), 3000),
            "app_music" => (Some(MascotState::Happy), 2600),
            "app_ai_vibecode" | "app_montage_design" | "app_obs_stream" | "app_dev_sites" => {
                (Some(MascotState::Action), 2500)
            }
            _ => (Some(MascotState::Curious), 2500),
        };

        PersonaReaction {
            text: self.pick_formatted(skin, cat, &[]),
            state,
            state_ms,
            bubble_ms: 3900,
            jump: false,
        }
    }

    pub fn maybe_ambient(
        &mut self,
        skin: SkinId,
        ambient_enabled: bool,
        level: ChatterLevel,
    ) -> Option<String> {
        if !ambient_enabled || level == ChatterLevel::Quiet {
            return None;
        }

        let hour = Local::now().hour();
        if (0..=4).contains(&hour) && self.last_night_warn_at.elapsed() >= Duration::from_secs(45 * 60) {
            self.last_night_warn_at = Instant::now();
            self.last_ambient_at = Instant::now();
            return Some(self.pick_formatted(skin, "night_owl", &[]));
        }

        let interval = match level {
            ChatterLevel::Lively => Duration::from_secs(55),
            _ => Duration::from_secs(110),
        };
        if self.last_ambient_at.elapsed() >= interval {
            self.last_ambient_at = Instant::now();
            return Some(self.pick_formatted(skin, "ambient_idle", &[]));
        }
        None
    }

    pub fn try_sys_reaction(
        &mut self,
        skin: SkinId,
        cat: &str,
        vars: &[(&str, &str)],
        level: ChatterLevel,
    ) -> Option<String> {
        if !self.cooldown_ok(cat, 25, level) {
            return None;
        }
        Some(self.pick_formatted(skin, cat, vars))
    }

    pub fn total_phrase_count(&self) -> usize {
        let c: usize = self.pack.common.values().map(|v| v.len()).sum();
        let p: usize = self
            .pack
            .professions
            .values()
            .flat_map(|m| m.values())
            .map(|v| v.len())
            .sum();
        c + p
    }
}

fn app_category_cooldown_secs(cat: &str) -> u64 {
    match cat {
        "app_password" | "app_installer" => 12,
        "app_vpn" | "app_obs_stream" | "app_montage_design" | "app_torrent" | "app_ai_vibecode"
        | "app_steam" | "app_games" | "app_music" | "app_video" | "app_twitch"
        | "app_dev_sites" | "app_shopping" | "app_social_feed" => 18,
        "app_messenger" | "app_taskmgr" => 26,
        "app_explorer" | "app_browser" => 60,
        _ => 28,
    }
}

/// Определяет категорию приложения только по имени/пути исполняемого файла (для трекера запущенных процессов).
pub fn classify_process_category(proc_name: &str, exe_path: &str) -> Option<&'static str> {
    let p = proc_name.to_lowercase();
    let e = exe_path.to_lowercase();

    // VPN и обход блокировок (Hiro VPN, AmneziaVPN, Nekoray, Outline, WARP и др.)
    if p == "hiro.exe"
        || [
            "hirovpn",
            "hiro-vpn",
            "hiro_vpn",
            "hiro vpn",
            "amneziavpn",
        "nekoray",
        "nekobox",
        "outline",
        "wireguard",
        "v2rayn",
        "v2ray",
        "protonvpn",
        "cloudflare warp",
        "warp-svc",
        "openvpn",
        "psiphon",
        "adguardvpn",
        "expressvpn",
        "nordvpn",
        "surfshark",
        "goodbyedpi",
        "winws.exe",
        "hiddify",
        "clash",
    ]
    .iter()
    .any(|k| p.contains(k) || e.contains(k))
    {
        return Some("app_vpn");
    }

    // OBS / запись экрана и стрим-студии
    if [
        "obs64",
        "obs32",
        "streamlabs",
        "xsplit",
        "bandicam",
        "nvidia broadcast",
    ]
    .iter()
    .any(|k| p.contains(k) || e.contains(k))
    {
        return Some("app_obs_stream");
    }

    // Монтажки, 3D, графика и звук (Premiere, After Effects, Resolve, CapCut, Blender, Photoshop, FL Studio)
    if [
        "premiere",
        "afterfx",
        "after effects",
        "resolve.exe",
        "capcut",
        "vegas",
        "movavi",
        "filmora",
        "photoshop",
        "illustrator",
        "blender",
        "figma",
        "audacity",
        "fl64.exe",
        "fl.exe",
        "ableton",
        "reaper",
        "krita",
        "paintdotnet",
        "aseprite",
    ]
    .iter()
    .any(|k| p.contains(k) || e.contains(k))
    {
        return Some("app_montage_design");
    }

    // Музыкальные клиенты
    if [
        "spotify",
        "aimp",
        "foobar2000",
        "musicbee",
        "winamp",
        "itunes",
        "yandexmusic",
    ]
    .iter()
    .any(|k| p.contains(k) || e.contains(k))
    {
        return Some("app_music");
    }

    // Steam
    if p.contains("steam") || e.contains("steam.exe") {
        return Some("app_steam");
    }

    // Игры и игровые лаунчеры
    if [
        "epicgameslauncher",
        "battle.net",
        "riotclient",
        "ubisoftconnect",
        "eadesktop",
        "goggalaxy",
        "dota2",
        "cs2",
        "csgo",
        "valorant",
        "minecraft",
        "cyberpunk",
        "gta",
        "genshin",
        "honkai",
        "zenless",
        "fortnite",
        "roblox",
        "tlauncher",
        "prismlauncher",
        "witcher",
        "eldenring",
        "helldivers",
        "terraria",
        "factorio",
        "rimworld",
        "stalker",
        "pubg",
        "overwatch",
        "r5apex",
        "escapefromtarkov",
        "warframe",
        "hearthstone",
        "rustclient",
        "deadlock",
    ]
    .iter()
    .any(|k| p.contains(k) || e.contains(k))
    {
        return Some("app_games");
    }

    // ИИ-клиенты, IDE и терминалы
    if [
        "antigravity",
        "claude",
        "cursor",
        "windsurf",
        "code.exe",
        "rustrover",
        "zed",
        "pycharm",
        "idea64",
        "clion",
        "devenv",
        "windowsterminal",
        "wt.exe",
        "powershell",
        "pwsh",
        "alacritty",
        "wezterm",
        "lm studio",
        "ollama",
        "rider64",
        "goland64",
        "webstorm64",
    ]
    .iter()
    .any(|k| p.contains(k) || e.contains(k))
    {
        return Some("app_ai_vibecode");
    }

    // Локальные видеоплееры
    if ["vlc", "mpv", "potplayer", "mpc-hc"]
        .iter()
        .any(|k| p.contains(k))
    {
        return Some("app_video");
    }

    // Торренты и качалки
    if [
        "qbittorrent",
        "utorrent",
        "bittorrent",
        "transmission",
        "deluge",
        "tixati",
        "fdm",
    ]
    .iter()
    .any(|k| p.contains(k))
    {
        return Some("app_torrent");
    }

    // Мессенджеры и звонки
    if [
        "telegram",
        "discord",
        "whatsapp",
        "slack",
        "viber",
        "teams",
        "zoom",
        "skype",
        "element",
    ]
    .iter()
    .any(|k| p.contains(k))
    {
        return Some("app_messenger");
    }

    // Диспетчер задач и системные мониторы
    if [
        "taskmgr",
        "procexp",
        "processhacker",
        "systeminformer",
        "hwinfo",
        "cpu-z",
        "gpuz",
        "afterburner",
        "perfmon",
    ]
    .iter()
    .any(|k| p.contains(k))
    {
        return Some("app_taskmgr");
    }

    // Архиваторы и файловые менеджеры
    if ["7zfm", "winrar", "totalcmd", "far.exe"]
        .iter()
        .any(|k| p.contains(k))
    {
        return Some("app_explorer");
    }

    // Браузеры
    if [
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "opera.exe",
        "brave.exe",
        "vivaldi.exe",
        "arc.exe",
        "browser.exe",
        "yandex.exe",
        "zen.exe",
    ]
    .iter()
    .any(|k| p == *k)
    {
        return Some("app_browser");
    }

    None
}

pub fn classify_window_category(proc_name: &str, exe_path: &str, title: &str) -> Option<&'static str> {
    let p = proc_name.to_lowercase();
    let e = exe_path.to_lowercase();
    let t = title.to_lowercase();

    let proc_cat = classify_process_category(proc_name, exe_path);
    let is_ai_or_ide = proc_cat == Some("app_ai_vibecode")
        || [
            "antigravity",
            "claude",
            "chatgpt",
            "gemini",
            "deepseek",
            "copilot",
            "perplexity",
            "cursor",
            "windsurf",
            "visual studio code",
            "rustrover",
        ]
        .iter()
        .any(|k| t.contains(k));

    let explicit_password_mgr = [
        "enter password",
        "введите пароль",
        "password required",
        "keepass",
        "bitwarden",
        "1password",
        "veracrypt",
    ]
    .iter()
    .any(|k| t.contains(k) || p.contains(k));

    if explicit_password_mgr
        || (!is_ai_or_ide
            && ["password", "пароль", "sign in", "login", "войти", "авториз"]
                .iter()
                .any(|k| t.contains(k)))
    {
        return Some("app_password");
    }

    if !is_ai_or_ide
        && (["setup", "install", "установ", "wizard", "installer"]
            .iter()
            .any(|k| t.contains(k))
            || p.contains("msiexec"))
    {
        return Some("app_installer");
    }

    if [
        "hiro vpn",
        "hirovpn",
        "amneziavpn",
        "nekoray",
        "nekobox",
        "outline",
        "wireguard",
        "proton vpn",
        "cloudflare warp",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return Some("app_vpn");
    }

    if [
        "spotify",
        "яндекс музыка",
        "yandex music",
        "apple music",
        "soundcloud",
        "vk музыка",
        "deezer",
        "tidal",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return Some("app_music");
    }

    if ["twitch", "kick.com"]
        .iter()
        .any(|k| t.contains(k))
    {
        return Some("app_twitch");
    }

    if [
        "youtube",
        "rutube",
        "vk видео",
        "vk video",
        "netflix",
        "кинопоиск",
        "kinopoisk",
        "tiktok",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return Some("app_video");
    }

    if is_ai_or_ide {
        return Some("app_ai_vibecode");
    }

    if [
        "obs studio",
        "streamlabs",
        "premiere",
        "after effects",
        "davinci resolve",
        "capcut",
        "photoshop",
        "figma",
        "blender",
        "fl studio",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return if t.contains("obs") || t.contains("streamlabs") {
            Some("app_obs_stream")
        } else {
            Some("app_montage_design")
        };
    }

    if [
        "github",
        "gitlab",
        "bitbucket",
        "stackoverflow",
        "stack overflow",
        "docs.rs",
        "crates.io",
        "habr",
        "хабр",
        "leetcode",
        "localhost:",
        "127.0.0.1",
        "cloudflare",
        "vercel",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return Some("app_dev_sites");
    }

    if [
        "ozon",
        "озон",
        "wildberries",
        "вайлдберриз",
        "яндекс маркет",
        "yandex market",
        "avito",
        "авито",
        "aliexpress",
        "алиэкспресс",
        "amazon",
        "dns-shop",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return Some("app_shopping");
    }

    if [
        "reddit",
        "pikabu",
        "пикабу",
        "pinterest",
        "9gag",
        "вконтакте",
        "лента новостей",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return Some("app_social_feed");
    }

    if let Some(cat) = proc_cat {
        if cat == "app_browser" && t.is_empty() {
            return None;
        }
        return Some(cat);
    }

    if ["telegram", "discord", "whatsapp", "slack"]
        .iter()
        .any(|k| t.contains(k))
    {
        return Some("app_messenger");
    }

    if ["диспетчер задач", "task manager", "монитор ресурсов"]
        .iter()
        .any(|k| t.contains(k))
    {
        return Some("app_taskmgr");
    }

    if p == "explorer.exe" && !t.is_empty() && t != "program manager" {
        return Some("app_explorer");
    }

    if [
        "dota 2",
        "counter-strike",
        "valorant",
        "minecraft",
        "cyberpunk",
        "fortnite",
        "gta",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return Some("app_games");
    }

    if t == "steam" || t.contains("steam —") {
        return Some("app_steam");
    }

    // Проверка на путь (на случай лаунчера в e)
    if e.contains("\\steam\\") {
        return Some("app_steam");
    }

    None
}
