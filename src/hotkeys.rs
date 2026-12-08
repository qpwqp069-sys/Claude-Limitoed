//! Глобальные горячие клавиши Windows через Win32 RegisterHotKey.

use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};

#[derive(Debug, Clone)]
pub enum HotkeyAction {
    ToggleMascot,
    ToggleSitActive,
    OpenHub,
}

pub fn parse_hotkey(shortcut: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods = MOD_NOREPEAT;
    let mut vk: Option<u32> = None;

    for raw in trimmed.split('+') {
        let tok = raw.trim().to_lowercase();
        if tok.is_empty() {
            continue;
        }
        match tok.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "alt" => mods |= MOD_ALT,
            "win" | "meta" | "super" => mods |= MOD_WIN,
            "space" => vk = Some(0x20),
            "tab" => vk = Some(0x09),
            "enter" | "return" => vk = Some(0x0D),
            "esc" | "escape" => vk = Some(0x1B),
            "backspace" => vk = Some(0x08),
            "insert" | "ins" => vk = Some(0x2D),
            "delete" | "del" => vk = Some(0x2E),
            "home" => vk = Some(0x24),
            "end" => vk = Some(0x23),
            "pgup" | "pageup" => vk = Some(0x21),
            "pgdown" | "pagedown" => vk = Some(0x22),
            "left" => vk = Some(0x25),
            "up" => vk = Some(0x26),
            "right" => vk = Some(0x27),
            "down" => vk = Some(0x28),
            ";" => vk = Some(0xBA),
            "=" => vk = Some(0xBB),
            "," => vk = Some(0xBC),
            "-" => vk = Some(0xBD),
            "." => vk = Some(0xBE),
            "/" => vk = Some(0xBF),
            "`" => vk = Some(0xC0),
            "[" => vk = Some(0xDB),
            "\\" => vk = Some(0xDC),
            "]" => vk = Some(0xDD),
            "'" => vk = Some(0xDE),
            other => {
                if let Some(num) = other.strip_prefix('f').and_then(|s| s.parse::<u32>().ok()) {
                    if (1..=12).contains(&num) {
                        vk = Some(0x70 + (num - 1));
                    }
                } else if let Some(num) = other.strip_prefix("num").and_then(|s| s.parse::<u32>().ok()) {
                    if num <= 9 {
                        vk = Some(0x60 + num);
                    }
                } else if other.len() == 1 {
                    let ch = other.chars().next().unwrap().to_ascii_uppercase();
                    if ch.is_ascii_alphanumeric() {
                        vk = Some(ch as u32);
                    }
                }
            }
        }
    }

    vk.map(|k| (mods, k))
}

pub struct HotkeyManager {
    registered: HashMap<i32, (String, HotkeyAction)>,
}

impl HotkeyManager {
    pub fn new() -> Self {
        Self {
            registered: HashMap::new(),
        }
    }

    pub fn unregister_all(&mut self, hwnd: HWND) {
        for &id in self.registered.keys() {
            unsafe {
                let _ = UnregisterHotKey(hwnd, id);
            }
        }
        self.registered.clear();
    }

    pub fn sync_bindings(
        &mut self,
        hwnd: HWND,
        bindings: Vec<(String, HotkeyAction)>,
    ) -> Vec<(String, bool)> {
        self.unregister_all(hwnd);
        let mut results = Vec::new();
        let mut seen: HashSet<(u32, u32)> = HashSet::new();
        let mut next_id = 1001i32;

        for (shortcut, action) in bindings {
            let trimmed = shortcut.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            let Some((mods, vk)) = parse_hotkey(&trimmed) else {
                results.push((trimmed, false));
                continue;
            };
            if !seen.insert((mods.0, vk)) {
                results.push((trimmed, false));
                continue;
            }
            let ok = unsafe { RegisterHotKey(hwnd, next_id, mods, vk).is_ok() };
            results.push((trimmed.clone(), ok));
            if ok {
                self.registered.insert(next_id, (trimmed, action));
            }
            next_id += 1;
        }
        results
    }

    pub fn action_for_id(&self, id: i32) -> Option<HotkeyAction> {
        self.registered.get(&id).map(|(_, act)| act.clone())
    }
}
