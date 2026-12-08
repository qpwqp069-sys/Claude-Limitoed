//! Встроенные PNG-ресурсы и быстрый кеширующий движок пиксельных анимаций.
//!
//! Все спрайты и 8-кадровые sprite-sheets вшиты прямо в бинарник через include_bytes!,
//! что обеспечивает мгновенный запуск без внешних файлов рядом с .exe.

use crate::state_machine::MascotState;
use image::ImageFormat;
use std::collections::HashMap;
use std::sync::Arc;

pub const FRAME_W: u32 = 276;
pub const FRAME_H: u32 = 228;
pub const BASELINE_Y: i32 = 210;
pub const NUM_FRAMES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkinId {
    Chef,
    Mage,
    Detective,
    VibeCoder,
}

impl SkinId {
    pub const ALL: &'static [SkinId] = &[
        SkinId::Chef,
        SkinId::Mage,
        SkinId::Detective,
        SkinId::VibeCoder,
    ];

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "mage" => SkinId::Mage,
            "detective" => SkinId::Detective,
            "worker" | "vibecoder" => SkinId::VibeCoder,
            _ => SkinId::Chef,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SkinId::Chef => "chef",
            SkinId::Mage => "mage",
            SkinId::Detective => "detective",
            SkinId::VibeCoder => "vibecoder",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            SkinId::Chef => "Повар",
            SkinId::Mage => "Маг",
            SkinId::Detective => "Детектив",
            SkinId::VibeCoder => "Вайбкодер",
        }
    }

    pub fn role_badge(self) -> &'static str {
        match self {
            SkinId::Chef => "Гурман • Готовит и напоминает поесть",
            SkinId::Mage => "Арканист • Читает заклятия над ОЗУ",
            SkinId::Detective => "Сыщик • Ищет игры и открытые архивы",
            SkinId::VibeCoder => "Жук Лимитоед • Живёт на промптах и дедлайнах",
        }
    }
}

pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Кадр в формате Premultiplied BGRA (готовый к передаче в Win32 UpdateLayeredWindow).
pub struct PremulFrame {
    pub width: i32,
    pub height: i32,
    pub bgra: Vec<u8>,
}

macro_rules! embed_sheet {
    ($skin:literal, $state:literal) => {
        include_bytes!(concat!("../assets/animations/", $skin, "/", $state, "_sheet.png"))
    };
}

fn sheet_bytes(skin: SkinId, state: MascotState) -> &'static [u8] {
    match (skin, state) {
        (SkinId::Chef, MascotState::Idle) => embed_sheet!("chef", "idle"),
        (SkinId::Chef, MascotState::Walk) => embed_sheet!("chef", "walk"),
        (SkinId::Chef, MascotState::Sit) => embed_sheet!("chef", "sit"),
        (SkinId::Chef, MascotState::Eat) => embed_sheet!("chef", "eat"),
        (SkinId::Chef, MascotState::Action) => embed_sheet!("chef", "action"),
        (SkinId::Chef, MascotState::Happy) => embed_sheet!("chef", "happy"),
        (SkinId::Chef, MascotState::Sleep) => embed_sheet!("chef", "sleep"),
        (SkinId::Chef, MascotState::Panic) => embed_sheet!("chef", "panic"),
        (SkinId::Chef, MascotState::Tired) => embed_sheet!("chef", "tired"),
        (SkinId::Chef, MascotState::Portal) => embed_sheet!("chef", "portal"),
        (SkinId::Chef, MascotState::Scold) => embed_sheet!("chef", "scold"),
        (SkinId::Chef, MascotState::Guard) => embed_sheet!("chef", "guard"),
        (SkinId::Chef, MascotState::Curious) => embed_sheet!("chef", "curious"),

        (SkinId::Mage, MascotState::Idle) => embed_sheet!("mage", "idle"),
        (SkinId::Mage, MascotState::Walk) => embed_sheet!("mage", "walk"),
        (SkinId::Mage, MascotState::Sit) => embed_sheet!("mage", "sit"),
        (SkinId::Mage, MascotState::Eat) => embed_sheet!("mage", "eat"),
        (SkinId::Mage, MascotState::Action) => embed_sheet!("mage", "action"),
        (SkinId::Mage, MascotState::Happy) => embed_sheet!("mage", "happy"),
        (SkinId::Mage, MascotState::Sleep) => embed_sheet!("mage", "sleep"),
        (SkinId::Mage, MascotState::Panic) => embed_sheet!("mage", "panic"),
        (SkinId::Mage, MascotState::Tired) => embed_sheet!("mage", "tired"),
        (SkinId::Mage, MascotState::Portal) => embed_sheet!("mage", "portal"),
        (SkinId::Mage, MascotState::Scold) => embed_sheet!("mage", "scold"),
        (SkinId::Mage, MascotState::Guard) => embed_sheet!("mage", "guard"),
        (SkinId::Mage, MascotState::Curious) => embed_sheet!("mage", "curious"),

        (SkinId::Detective, MascotState::Idle) => embed_sheet!("detective", "idle"),
        (SkinId::Detective, MascotState::Walk) => embed_sheet!("detective", "walk"),
        (SkinId::Detective, MascotState::Sit) => embed_sheet!("detective", "sit"),
        (SkinId::Detective, MascotState::Eat) => embed_sheet!("detective", "eat"),
        (SkinId::Detective, MascotState::Action) => embed_sheet!("detective", "action"),
        (SkinId::Detective, MascotState::Happy) => embed_sheet!("detective", "happy"),
        (SkinId::Detective, MascotState::Sleep) => embed_sheet!("detective", "sleep"),
        (SkinId::Detective, MascotState::Panic) => embed_sheet!("detective", "panic"),
        (SkinId::Detective, MascotState::Tired) => embed_sheet!("detective", "tired"),
        (SkinId::Detective, MascotState::Portal) => embed_sheet!("detective", "portal"),
        (SkinId::Detective, MascotState::Scold) => embed_sheet!("detective", "scold"),
        (SkinId::Detective, MascotState::Guard) => embed_sheet!("detective", "guard"),
        (SkinId::Detective, MascotState::Curious) => embed_sheet!("detective", "curious"),

        (SkinId::VibeCoder, MascotState::Idle) => embed_sheet!("worker", "idle"),
        (SkinId::VibeCoder, MascotState::Walk) => embed_sheet!("worker", "walk"),
        (SkinId::VibeCoder, MascotState::Sit) => embed_sheet!("worker", "sit"),
        (SkinId::VibeCoder, MascotState::Eat) => embed_sheet!("worker", "eat"),
        (SkinId::VibeCoder, MascotState::Action) => embed_sheet!("worker", "action"),
        (SkinId::VibeCoder, MascotState::Happy) => embed_sheet!("worker", "happy"),
        (SkinId::VibeCoder, MascotState::Sleep) => embed_sheet!("worker", "sleep"),
        (SkinId::VibeCoder, MascotState::Panic) => embed_sheet!("worker", "panic"),
        (SkinId::VibeCoder, MascotState::Tired) => embed_sheet!("worker", "tired"),
        (SkinId::VibeCoder, MascotState::Portal) => embed_sheet!("worker", "portal"),
        (SkinId::VibeCoder, MascotState::Scold) => embed_sheet!("worker", "scold"),
        (SkinId::VibeCoder, MascotState::Guard) => embed_sheet!("worker", "guard"),
        (SkinId::VibeCoder, MascotState::Curious) => embed_sheet!("worker", "curious"),
    }
}

pub fn cutout_bytes(skin: SkinId) -> &'static [u8] {
    match skin {
        SkinId::Chef => include_bytes!("../assets/cutouts/chef.png"),
        SkinId::Mage => include_bytes!("../assets/cutouts/mage.png"),
        SkinId::Detective => include_bytes!("../assets/cutouts/detective.png"),
        SkinId::VibeCoder => include_bytes!("../assets/cutouts/worker.png"),
    }
}

pub fn icon_ico_bytes() -> &'static [u8] {
    include_bytes!("../assets/mascot.ico")
}

pub fn ui_font_bytes() -> &'static [u8] {
    include_bytes!("../assets/fonts/Nunito-Regular.ttf")
}

pub fn dialogues_json_bytes() -> &'static [u8] {
    include_bytes!("../assets/dialogues.json")
}

pub struct AssetBank {
    sheets: HashMap<(SkinId, MascotState), Vec<RawFrame>>,
    scaled_cache: HashMap<(SkinId, MascotState, usize, u32, bool), Arc<PremulFrame>>,
}

impl AssetBank {
    pub fn load_embedded() -> Self {
        let mut sheets = HashMap::new();
        for &skin in SkinId::ALL {
            for &state in MascotState::ALL {
                let bytes = sheet_bytes(skin, state);
                if let Ok(img) = image::load_from_memory_with_format(bytes, ImageFormat::Png) {
                    let rgba = img.to_rgba8();
                    let sw = rgba.width();
                    let sh = rgba.height();
                    let count = (sw / FRAME_W).max(1) as usize;
                    let mut frames = Vec::with_capacity(count);
                    for i in 0..count {
                        let x0 = (i as u32) * FRAME_W;
                        let mut buf = Vec::with_capacity((FRAME_W * FRAME_H * 4) as usize);
                        let raw = rgba.as_raw();
                        let h = FRAME_H.min(sh);
                        for y in 0..h {
                            let row_start = ((y * sw + x0) * 4) as usize;
                            let row_end = row_start + (FRAME_W * 4) as usize;
                            buf.extend_from_slice(&raw[row_start..row_end]);
                        }
                        frames.push(RawFrame {
                            width: FRAME_W,
                            height: h,
                            rgba: buf,
                        });
                    }
                    sheets.insert((skin, state), frames);
                }
            }
        }

        Self {
            sheets,
            scaled_cache: HashMap::new(),
        }
    }

    pub fn get_scaled_frame(
        &mut self,
        skin: SkinId,
        state: MascotState,
        frame_idx: usize,
        scale: f32,
        flipped: bool,
    ) -> Option<Arc<PremulFrame>> {
        let scale_pct = (scale.clamp(0.35, 1.80) * 100.0).round() as u32;
        let idx = frame_idx % NUM_FRAMES;
        let key = (skin, state, idx, scale_pct, flipped);
        if let Some(cached) = self.scaled_cache.get(&key) {
            return Some(Arc::clone(cached));
        }

        let frames = self.sheets.get(&(skin, state))?;
        let raw = &frames[idx % frames.len()];
        let dst_w = ((FRAME_W as f32 * (scale_pct as f32 / 100.0)).round() as u32).max(24);
        let dst_h = ((FRAME_H as f32 * (scale_pct as f32 / 100.0)).round() as u32).max(24);

        let mut bgra = vec![0u8; (dst_w * dst_h * 4) as usize];
        for dy in 0..dst_h {
            let sy = ((dy * raw.height) / dst_h).min(raw.height - 1);
            for dx in 0..dst_w {
                let sx_raw = ((dx * raw.width) / dst_w).min(raw.width - 1);
                let sx = if flipped { raw.width - 1 - sx_raw } else { sx_raw };
                let s_off = ((sy * raw.width + sx) * 4) as usize;
                let d_off = ((dy * dst_w + dx) * 4) as usize;

                let r = raw.rgba[s_off] as u32;
                let g = raw.rgba[s_off + 1] as u32;
                let b = raw.rgba[s_off + 2] as u32;
                let a = raw.rgba[s_off + 3] as u32;

                if a == 0 {
                    continue;
                }
                bgra[d_off] = ((b * a + 127) / 255) as u8;
                bgra[d_off + 1] = ((g * a + 127) / 255) as u8;
                bgra[d_off + 2] = ((r * a + 127) / 255) as u8;
                bgra[d_off + 3] = a as u8;
            }
        }

        let built = Arc::new(PremulFrame {
            width: dst_w as i32,
            height: dst_h as i32,
            bgra,
        });
        if self.scaled_cache.len() > 600 {
            self.scaled_cache.clear();
        }
        self.scaled_cache.insert(key, Arc::clone(&built));
        Some(built)
    }

    pub fn frame_size(scale: f32) -> (i32, i32) {
        let scale_pct = (scale.clamp(0.35, 1.80) * 100.0).round() / 100.0;
        (
            ((FRAME_W as f32 * scale_pct).round() as i32).max(24),
            ((FRAME_H as f32 * scale_pct).round() as i32).max(24),
        )
    }

    pub fn baseline_offset(scale: f32) -> i32 {
        let scale_pct = (scale.clamp(0.35, 1.80) * 100.0).round() / 100.0;
        (BASELINE_Y as f32 * scale_pct).round() as i32
    }

    pub fn head_pad(scale: f32) -> i32 {
        let scale_pct = (scale.clamp(0.35, 1.80) * 100.0).round() / 100.0;
        (56.0 * scale_pct).round() as i32
    }
}
