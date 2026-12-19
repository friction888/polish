//! Polish Mastering's module accents on top of the family theme (`polish_ui::theme`).

pub use polish_ui::theme::*;

use egui::Color32;

/// Accent per module: the family's three colours by job (Pierre 2026-11-26, option B). Turquoise shapes
/// the tone, mustard adds colour, pink sets level and width. Every control also carries its module's
/// name, so the name tells modules of one job apart.
pub fn module_color(module: &str) -> Color32 {
    match module {
        "Match EQ" | "Spectral" | "Equalizer" | "Dynamic EQ" => family::TURQUOISE,
        "Vintage" | "Low End" | "Tape" | "Exciter" => family::MUSTARD,
        "Dynamics" | "Impact" | "Imager" | "Maximizer" => family::PINK,
        "Assistant" => palette::ASSISTANT,
        _ => palette::ACCENT,
    }
}

/// The module colour mixed into the card background, for selected chips and soft fills.
pub fn module_color_dim(module: &str) -> Color32 {
    mix(module_color(module), palette::CARD, 0.3)
}
