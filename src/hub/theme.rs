//! Цветовая палитра, визуальная тема и переиспользуемые виджеты Hub.

use eframe::egui::{self, Color32, RichText, Rounding, Stroke};

#[derive(Clone, Copy, PartialEq)]
pub struct HubPalette {
    pub is_light: bool,
    pub bg_main: Color32,
    pub bg_card: Color32,
    pub bg_dark: Color32,
    pub bg_btn_soft: Color32,
    pub border_soft: Color32,
    pub border_dark: Color32,
    pub border_btn: Color32,
    pub accent: Color32,
    pub accent_fg: Color32,
    pub text_main: Color32,
    pub text_muted: Color32,
    pub gold: Color32,
    pub mint: Color32,
    pub blue_info: Color32,
    pub pink_warn: Color32,
    pub danger_bg: Color32,
    pub danger_border: Color32,
    pub danger_fg: Color32,
    pub selected_skin_bg: Color32,
}

impl HubPalette {
    pub fn from_theme(theme: &str) -> Self {
        if theme == "light" {
            Self {
                is_light: true,
                bg_main: Color32::from_rgb(246, 244, 240),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_dark: Color32::from_rgb(236, 233, 227),
                bg_btn_soft: Color32::from_rgb(228, 224, 217),
                border_soft: Color32::from_rgb(212, 206, 196),
                border_dark: Color32::from_rgb(200, 194, 184),
                border_btn: Color32::from_rgb(188, 181, 170),
                accent: Color32::from_rgb(229, 90, 48),
                accent_fg: Color32::from_rgb(255, 255, 255),
                text_main: Color32::from_rgb(26, 23, 34),
                text_muted: Color32::from_rgb(98, 91, 112),
                gold: Color32::from_rgb(176, 102, 0),
                mint: Color32::from_rgb(14, 132, 86),
                blue_info: Color32::from_rgb(35, 104, 184),
                pink_warn: Color32::from_rgb(184, 52, 82),
                danger_bg: Color32::from_rgb(253, 235, 239),
                danger_border: Color32::from_rgb(217, 79, 109),
                danger_fg: Color32::from_rgb(142, 29, 53),
                selected_skin_bg: Color32::from_rgb(253, 237, 230),
            }
        } else {
            Self {
                is_light: false,
                bg_main: Color32::from_rgb(18, 16, 25),
                bg_card: Color32::from_rgb(29, 26, 40),
                bg_dark: Color32::from_rgb(12, 10, 18),
                bg_btn_soft: Color32::from_rgb(41, 36, 55),
                border_soft: Color32::from_rgb(56, 50, 76),
                border_dark: Color32::from_rgb(52, 46, 70),
                border_btn: Color32::from_rgb(68, 61, 90),
                accent: Color32::from_rgb(242, 108, 66),
                accent_fg: Color32::from_rgb(20, 16, 26),
                text_main: Color32::from_rgb(255, 244, 224),
                text_muted: Color32::from_rgb(176, 165, 194),
                gold: Color32::from_rgb(255, 186, 82),
                mint: Color32::from_rgb(91, 228, 168),
                blue_info: Color32::from_rgb(142, 194, 255),
                pink_warn: Color32::from_rgb(255, 130, 152),
                danger_bg: Color32::from_rgb(72, 34, 49),
                danger_border: Color32::from_rgb(168, 68, 99),
                danger_fg: Color32::from_rgb(255, 214, 224),
                selected_skin_bg: Color32::from_rgb(52, 37, 42),
            }
        }
    }
}

pub fn apply_theme_visuals(ctx: &egui::Context, p: &HubPalette) {
    let mut visuals = if p.is_light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    visuals.override_text_color = Some(p.text_main);
    visuals.window_fill = p.bg_main;
    visuals.panel_fill = p.bg_main;
    visuals.extreme_bg_color = p.bg_dark;
    visuals.faint_bg_color = p.bg_card;
    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_main);
    visuals.widgets.inactive.bg_fill = p.bg_btn_soft;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_main);
    visuals.widgets.hovered.bg_fill = p.border_soft;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.bg_fill = p.accent;
    // В egui 0.29 strong_text_color() читается из widgets.active.fg_stroke.color
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_main);
    visuals.selection.bg_fill = p.accent;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent_fg);
    ctx.set_visuals(visuals);
}

pub fn card_frame(p: &HubPalette) -> egui::Frame {
    egui::Frame::none()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0_f32, p.border_soft))
        .rounding(Rounding::same(11.0_f32))
        .inner_margin(egui::Margin::same(10.0_f32))
}

pub fn list_frame(p: &HubPalette) -> egui::Frame {
    egui::Frame::none()
        .fill(p.bg_dark)
        .stroke(Stroke::new(1.0_f32, p.border_dark))
        .rounding(Rounding::same(10.0_f32))
        .inner_margin(egui::Margin::same(6.0_f32))
}

pub fn accent_btn<'a>(p: &HubPalette, label: &'a str) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).color(p.accent_fg).strong())
        .fill(p.accent)
        .rounding(Rounding::same(8.0_f32))
}

pub fn soft_btn<'a>(p: &HubPalette, label: &'a str) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).color(p.text_main))
        .fill(p.bg_btn_soft)
        .stroke(Stroke::new(1.0_f32, p.border_btn))
        .rounding(Rounding::same(8.0_f32))
}

pub fn danger_btn<'a>(p: &HubPalette, label: &'a str) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).color(p.danger_fg))
        .fill(p.danger_bg)
        .stroke(Stroke::new(1.0_f32, p.danger_border))
        .rounding(Rounding::same(8.0_f32))
}

pub fn meter_color(p: &HubPalette, val: f32, threshold: f32) -> Color32 {
    if val >= threshold {
        p.danger_border
    } else if val >= (threshold - 15.0).max(10.0) {
        p.gold
    } else {
        p.mint
    }
}
