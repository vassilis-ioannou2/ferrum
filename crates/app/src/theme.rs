//! Colours, fonts and widget styling.

use crate::settings::BoardStyle;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextStyle, vec2,
};
use std::sync::Arc;

pub const BACKGROUND: Color32 = Color32::from_rgb(0x14, 0x16, 0x1B);
pub const PANEL: Color32 = Color32::from_rgb(0x1A, 0x1D, 0x24);
pub const CARD: Color32 = Color32::from_rgb(0x22, 0x26, 0x2F);
pub const RAISED: Color32 = Color32::from_rgb(0x2B, 0x30, 0x3B);
pub const RAISED_HOVER: Color32 = Color32::from_rgb(0x37, 0x3E, 0x4C);
pub const CONTROL: Color32 = Color32::from_rgb(0x43, 0x4B, 0x5B);
pub const BORDER: Color32 = Color32::from_rgb(0x2E, 0x34, 0x40);
pub const TEXT: Color32 = Color32::from_rgb(0xE4, 0xE7, 0xEC);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x98, 0xA1, 0xB0);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x6B, 0x74, 0x84);
/// Glowing iron.
pub const ACCENT: Color32 = Color32::from_rgb(0xE2, 0x7A, 0x45);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(0x8C, 0x45, 0x23);
/// Behind white text, for what matters most.
pub const PRIMARY: Color32 = Color32::from_rgb(0xB9, 0x59, 0x2C);
pub const GOOD: Color32 = Color32::from_rgb(0x55, 0xC5, 0x8D);
pub const WARNING: Color32 = Color32::from_rgb(0xE5, 0xB4, 0x54);
pub const ERROR: Color32 = Color32::from_rgb(0xEE, 0x6A, 0x62);
/// The winner's crown, and the mark on the king that has lost.
pub const GOLD: Color32 = Color32::from_rgb(0xD9, 0x9A, 0x1C);
/// For brilliant moves, and the same as text on a dark background.
pub const BRILLIANT: Color32 = Color32::from_rgb(0x12, 0xA8, 0xA2);
pub const BRILLIANT_TEXT: Color32 = Color32::from_rgb(0x35, 0xD0, 0xC8);
/// For what a review finds out, from the best move to the worst. Good moves are plain,
/// so that nobody takes them for the best ones.
pub const BEST_MOVE: Color32 = Color32::from_rgb(0x46, 0x9E, 0x5E);
pub const GOOD_MOVE: Color32 = Color32::from_rgb(0x6F, 0x82, 0xA3);
pub const INACCURACY: Color32 = Color32::from_rgb(0xD8, 0xA5, 0x1E);
pub const MISTAKE: Color32 = Color32::from_rgb(0xE4, 0x7F, 0x2A);
pub const BLUNDER: Color32 = Color32::from_rgb(0xE0, 0x47, 0x3C);
/// White's and Black's share of the evaluation.
pub const WHITE_SHARE: Color32 = Color32::from_rgb(0xEC, 0xEE, 0xF2);
pub const BLACK_SHARE: Color32 = Color32::from_rgb(0x3A, 0x40, 0x4D);
pub const DEFEAT: Color32 = Color32::from_rgb(0xC4, 0x22, 0x1A);

/// One colour per recommended move, best first; used for the arrows and for
/// the matching lines in the engine panel.
const LINE_COLORS: [Color32; 5] = [
    Color32::from_rgb(0x3F, 0xC0, 0x84),
    Color32::from_rgb(0x4A, 0x97, 0xE8),
    Color32::from_rgb(0xE8, 0xAE, 0x3C),
    Color32::from_rgb(0xA8, 0x79, 0xE6),
    Color32::from_rgb(0xE0, 0x6C, 0x9A),
];

pub fn line_color(index: usize) -> Color32 {
    LINE_COLORS[index % LINE_COLORS.len()]
}

const MEDIUM: &str = "medium";
const BOLD: &str = "bold";

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Light square, dark square.
pub fn board_colors(style: BoardStyle) -> (Color32, Color32) {
    let rgb = Color32::from_rgb;
    match style {
        BoardStyle::Slate => (rgb(0xDA, 0xDF, 0xE7), rgb(0x73, 0x83, 0x9C)),
        BoardStyle::Walnut => (rgb(0xEB, 0xD9, 0xBC), rgb(0xA9, 0x7A, 0x52)),
        BoardStyle::Forest => (rgb(0xE9, 0xEC, 0xD6), rgb(0x6F, 0x92, 0x5B)),
        BoardStyle::Ocean => (rgb(0xD5, 0xE5, 0xEE), rgb(0x4C, 0x86, 0xA8)),
        BoardStyle::Rose => (rgb(0xF1, 0xDF, 0xDD), rgb(0xB3, 0x78, 0x7E)),
        BoardStyle::Steel => (rgb(0xC8, 0xCB, 0xD0), rgb(0x68, 0x6C, 0x76)),
    }
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let faces: [(&str, &'static [u8]); 3] = [
        ("Inter", include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        ("Inter Medium", include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        ("Inter SemiBold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
    ];
    for (name, data) in faces {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    }
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);

    // Every weight falls back to the icon font and egui's symbol fonts.
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (family, face) in [
        (FontFamily::Proportional, "Inter"),
        (FontFamily::Name(MEDIUM.into()), "Inter Medium"),
        (FontFamily::Name(BOLD.into()), "Inter SemiBold"),
    ] {
        let mut list = vec![face.to_string()];
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    fonts
}

/// Applies the look of the application to an egui context.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, regular(11.5)),
            (TextStyle::Body, regular(14.0)),
            (TextStyle::Button, medium(13.5)),
            (TextStyle::Heading, bold(19.0)),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.icon_width = 18.0;
        style.spacing.icon_width_inner = 10.0;
        style.spacing.icon_spacing = 8.0;
        style.spacing.window_margin = Margin::same(18);
        style.spacing.menu_margin = Margin::same(6);
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.4;

        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_shadow =
            Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(130) };
        v.popup_shadow =
            Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
        v.extreme_bg_color = Color32::from_rgb(0x11, 0x13, 0x18);
        v.faint_bg_color = CARD;
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARNING;
        v.error_fg_color = ERROR;
        v.selection.bg_fill = ACCENT_DARK;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.slider_trailing_fill = true;

        let radius = CornerRadius::same(7);
        for (widget, fill, text) in [
            (&mut v.widgets.noninteractive, CARD, TEXT),
            (&mut v.widgets.inactive, RAISED, TEXT),
            (&mut v.widgets.hovered, RAISED_HOVER, Color32::WHITE),
            (&mut v.widgets.active, ACCENT_DARK, Color32::WHITE),
            (&mut v.widgets.open, RAISED_HOVER, Color32::WHITE),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.fg_stroke = Stroke::new(1.0, text);
            widget.bg_stroke = Stroke::NONE;
            widget.corner_radius = radius;
            widget.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        // Checkboxes and the rails of sliders would hardly be visible otherwise.
        v.widgets.inactive.bg_fill = CONTROL;
    });
}
