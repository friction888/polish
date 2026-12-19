//! The Polish family's design system: colour tokens, the yellow → green → pink scale, JetBrains Mono
//! type scale.
//! See DESIGN.md for the rationale and contrast figures.

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

pub mod palette {
    use egui::Color32;
    pub const BACKGROUND: Color32 = Color32::from_rgb(0x0a, 0x10, 0x1d);
    pub const PANEL: Color32 = Color32::from_rgb(0x0f, 0x17, 0x27);
    pub const CARD: Color32 = Color32::from_rgb(0x16, 0x21, 0x35);
    /// Knob bodies and unselected buttons: one step above the card (was #1E2B44, 1.14:1, too close to
    /// see; 2026-11-24).
    pub const RAISED: Color32 = Color32::from_rgb(0x24, 0x32, 0x4e);
    pub const CARD_BORDER: Color32 = Color32::from_rgb(0x2a, 0x3a, 0x58);
    /// Unfilled part of knob arcs: 3.1:1 on cards, so a knob's range shows (was #263450, 1.3:1).
    pub const TRACK: Color32 = Color32::from_rgb(0x58, 0x6c, 0x96);
    /// The family turquoise for the few generic accents left (text selection, links).
    pub const ACCENT: Color32 = super::family::TURQUOISE;
    pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x15, 0x58, 0x55);
    /// ~15:1 on cards.
    pub const TEXT: Color32 = Color32::from_rgb(0xe8, 0xee, 0xf7);
    /// ~6:1 on cards; was #6b7a90 (~3.5:1), which failed for small text.
    pub const TEXT_DIM: Color32 = Color32::from_rgb(0x97, 0xa6, 0xbe);
    /// Pierre's pure red: over the ceiling, negative correlation. Bars, fills and lines (4.0:1 on cards).
    pub const OVER: Color32 = Color32::from_rgb(0xff, 0x00, 0x00);
    /// OVER for text: pure red is under the 4.5:1 text floor on cards, this tint is 4.75:1.
    pub const OVER_TEXT: Color32 = Color32::from_rgb(0xff, 0x45, 0x45);
    /// Orange "check this", always with a text label; orange so it can't be mistaken for the mustard
    /// end of the scale (7.0:1 on cards).
    pub const WARN: Color32 = Color32::from_rgb(0xff, 0x8c, 0x42);
    /// Warm pastel mint: everything that belongs to an assistant, in every plugin (user 2026-11-19).
    pub const ASSISTANT: Color32 = Color32::from_rgb(0xc6, 0xec, 0xc9);
    /// Soft lavender for signal-flow arrows between modules (user 2026-11-19: arrows "in some colour").
    pub const FLOW: Color32 = Color32::from_rgb(0xb9, 0xa7, 0xf5);
    /// Card fill behind assistant controls: the card colour leaning toward the mint.
    pub const ASSISTANT_FILL: Color32 = Color32::from_rgb(0x1a, 0x2e, 0x2c);
}

/// The family's three main colours, Pierre's own (2026-11-24). On any scale (frequency, level, amount)
/// mustard is the low end, turquoise the middle and pink the high end. Contrast on cards: 8.2, 7.4, 5.7:1.
pub mod family {
    use egui::Color32;
    pub const MUSTARD: Color32 = Color32::from_rgb(0xe3, 0xb2, 0x3c);
    pub const TURQUOISE: Color32 = Color32::from_rgb(0x2e, 0xc4, 0xb6);
    pub const PINK: Color32 = Color32::from_rgb(0xf2, 0x6c, 0xa7);
}

/// Colour at `position` (0 = low, 1 = high) on the family scale mustard → turquoise → pink.
pub fn scale_color(position: f32) -> Color32 {
    let position = position.clamp(0.0, 1.0);
    if position < 0.5 {
        mix(family::TURQUOISE, family::MUSTARD, position * 2.0)
    } else {
        mix(family::PINK, family::TURQUOISE, (position - 0.5) * 2.0)
    }
}

/// `amount` of `color` over `base`.
pub fn mix(color: Color32, base: Color32, amount: f32) -> Color32 {
    let channel = |a: u8, b: u8| (b as f32 + (a as f32 - b as f32) * amount).round() as u8;
    Color32::from_rgb(channel(color.r(), base.r()), channel(color.g(), base.g()), channel(color.b(), base.b()))
}

/// Type scale (points). About 15% larger than egui's defaults.
pub mod size {
    pub const SMALL: f32 = 12.0;
    pub const BODY: f32 = 14.5;
    pub const HEADING: f32 = 17.0;
    pub const LOGO: f32 = 30.0;
    pub const READOUT: f32 = 34.0;
}

const BOLD: &str = "jetbrains-mono-bold";
const EXTRA_BOLD: &str = "jetbrains-mono-extrabold";

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub fn extra_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(EXTRA_BOLD.into()))
}

/// Fonts, visuals, text styles and spacing for the whole editor.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_visuals(visuals());
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, regular(size::SMALL)),
            (TextStyle::Body, regular(size::BODY)),
            (TextStyle::Button, regular(size::BODY)),
            (TextStyle::Monospace, regular(size::BODY)),
            (TextStyle::Heading, bold(size::HEADING)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
    });
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let faces: [(&str, &'static [u8]); 3] = [
        ("jetbrains-mono", include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf")),
        (BOLD, include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf")),
        (EXTRA_BOLD, include_bytes!("../assets/fonts/JetBrainsMono-ExtraBold.ttf")),
    ];
    for (name, bytes) in faces {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    // egui's bundled fonts stay as fallbacks for symbols JetBrains Mono lacks.
    let fallbacks = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.entry(family).or_default().insert(0, "jetbrains-mono".to_owned());
    }
    for name in [BOLD, EXTRA_BOLD] {
        let mut chain = vec![name.to_owned()];
        chain.extend(fallbacks.iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), chain);
    }
    fonts
}

fn visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = palette::PANEL;
    visuals.window_fill = palette::PANEL;
    visuals.extreme_bg_color = palette::BACKGROUND;
    visuals.override_text_color = Some(palette::TEXT);
    visuals.selection.bg_fill = palette::ACCENT_DIM;
    visuals.selection.stroke = Stroke::new(1.0, palette::ACCENT);
    visuals.widgets.inactive.bg_fill = palette::RAISED;
    visuals.widgets.inactive.weak_bg_fill = palette::RAISED;
    // Outline controls so unchecked boxes stay visible on cards.
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette::CARD_BORDER);
    visuals.widgets.hovered.weak_bg_fill = palette::CARD_BORDER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, palette::TEXT_DIM);
    visuals.widgets.active.bg_fill = palette::ACCENT_DIM;
    visuals.hyperlink_color = palette::ACCENT;
    let rounding = egui::CornerRadius::same(6);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = rounding;
    }
    visuals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_runs_mustard_turquoise_pink() {
        assert_eq!(scale_color(0.0), family::MUSTARD);
        assert_eq!(scale_color(0.5), family::TURQUOISE);
        assert_eq!(scale_color(1.0), family::PINK);
        assert_eq!(scale_color(-1.0), family::MUSTARD);
    }
}
