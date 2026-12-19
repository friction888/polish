//! The header row every Polish plugin starts with: the plugin name (with "POLISH" above it) on the left, the plugin's
//! own controls in the middle, the SCALE menu on the right. It also keeps the window on screen.

use crate::controls;
use crate::theme::{self, palette, size};
use crate::window::{self, SCALES};
use atomic_float::AtomicF32;
use egui::{RichText, Ui};
use nice_plug::editor::dpi::LogicalSize;
use std::sync::atomic::Ordering;

const NAME_GAP: f32 = 20.0;
/// Room the SCALE caption and menu need at the right end; the middle must leave at least this free.
pub const SCALE_PICKER_WIDTH: f32 = 160.0;
/// A size counts as fitting when it is within this of the largest zoom that fits.
const FIT_TOLERANCE: f32 = 0.01;

/// `plugin_name` is shown big, as written (e.g. "Mastering"), under a small "POLISH". `ui_scale` is the plugin's
/// persisted scale choice; the window shows it, shrunk if needed so it fits the screen. `layout` is the
/// plugin's layout size in points (its default window size).
pub fn header(ui: &mut Ui, plugin_name: &str, ui_scale: &AtomicF32, layout: LogicalSize<f32>, add_middle: impl FnOnce(&mut Ui)) {
    let fitting = window::keep_on_screen(ui.ctx(), window::saved_scale(ui_scale), egui::vec2(layout.width, layout.height));
    ui.horizontal(|ui| {
        controls::plugin_title(ui, plugin_name);
        ui.add_space(NAME_GAP);
        add_middle(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| scale_picker(ui, ui_scale, fitting));
    });
}

fn scale_picker(ui: &mut Ui, ui_scale: &AtomicF32, fitting: Option<f32>) {
    let chosen = window::saved_scale(ui_scale);
    let shown = window::effective_zoom(chosen, fitting);
    let too_big = |scale: f32| fitting.is_some_and(|fitting| scale > fitting + FIT_TOLERANCE);
    let mut selected = chosen;
    let label = if too_big(chosen) { format!("{} · max", scale_label(shown)) } else { scale_label(shown) };
    egui::ComboBox::from_id_salt("ui-scale").selected_text(label).show_ui(ui, |ui| {
        for scale in SCALES {
            ui.add_enabled_ui(!too_big(scale), |ui| {
                ui.selectable_value(&mut selected, scale, scale_label(scale)).on_disabled_hover_text("Too big for this screen");
            });
        }
    });
    ui.label(RichText::new("SCALE").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM))
        .on_hover_text("Window size. Sizes that would not fit your screen are greyed out");
    if selected != chosen {
        ui_scale.store(selected, Ordering::Relaxed);
    }
}

fn scale_label(scale: f32) -> String {
    format!("{}%", (scale * 100.0).round() as u32)
}
