//! Panels for the Exciter and the Imager. Both use the Dynamics crossover bands.

use crate::controls::{self, Knob};
use crate::dynamics_panel::power;
use crate::dynamics_params::DYNAMICS_BAND_NAMES;
use crate::editor::{module_card, palette, section_label};
use crate::exciter_imager_params::{ExciterParams, ImagerParams};
use crate::theme::{self, module_color, size};
use egui::{Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, Vec2, pos2};
use nice_plug::prelude::*;
use polish_dsp::crossover::BAND_COUNT;

const SHARED_BANDS_NOTE: &str = "Bands follow the split set in Dynamics.";

pub fn show_exciter(ui: &mut egui::Ui, params: &ExciterParams, setter: &ParamSetter) {
    let color = module_color("Exciter");
    module_card(ui, "Exciter", |ui| {
        ui.horizontal(|ui| {
            controls::panel_title(ui, "EXCITER", color, &format!("Adds harmonics per band for warmth and presence. {SHARED_BANDS_NOTE}"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| power(ui, &params.enabled, setter, color));
        });
        ui.add_space(12.0);
        section_label(ui, "Curve");
        controls::segmented(ui, &params.curve, setter, color);
        ui.add_space(14.0);
        ui.columns(BAND_COUNT, |columns| {
            for (index, column) in columns.iter_mut().enumerate() {
                let band = &params.bands[index];
                band_heading(column, DYNAMICS_BAND_NAMES[index], color);
                column.horizontal_top(|ui| {
                    Knob::new(&band.drive, setter, "Drive", color).show(ui);
                    Knob::new(&band.mix, setter, "Mix", color).show(ui);
                });
            }
        });
    });
}

pub fn show_imager(ui: &mut egui::Ui, params: &ImagerParams, setter: &ParamSetter, correlation: f32) {
    let color = module_color("Imager");
    module_card(ui, "Imager", |ui| {
        controls::panel_title(ui, "IMAGER", color, &format!("Stereo width per band, and mono bass below a cutoff. {SHARED_BANDS_NOTE}"));
        ui.add_space(14.0);
        ui.columns(BAND_COUNT, |columns| {
            for (index, column) in columns.iter_mut().enumerate() {
                band_heading(column, DYNAMICS_BAND_NAMES[index], color);
                Knob::new(&params.bands[index].width, setter, "Width", color).large().bipolar().show(column);
            }
        });
        ui.add_space(12.0);
        ui.horizontal_top(|ui| {
            Knob::new(&params.mono_bass, setter, "Mono bass", color).show(ui)
                .on_hover_text("Everything below this frequency is made mono; 0 Hz = off");
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.add_space(12.0);
                section_label(ui, "Correlation");
                correlation_bar(ui, correlation, color);
                ui.label(
                    RichText::new("+1 mono-safe · 0 wide · below 0 phase problems")
                        .font(theme::regular(size::SMALL))
                        .color(palette::TEXT_DIM),
                );
            });
        });
    });
}

fn band_heading(ui: &mut egui::Ui, name: &str, color: Color32) {
    ui.label(RichText::new(name.to_uppercase()).font(theme::extra_bold(size::BODY)).color(color));
}

/// -1 (out of phase) on the left, +1 (mono) on the right; negative readings turn red.
fn correlation_bar(ui: &mut egui::Ui, correlation: f32, color: Color32) {
    let size = Vec2::new(ui.available_width(), 18.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), palette::BACKGROUND);
    let centre = rect.center().x;
    let x = centre + correlation.clamp(-1.0, 1.0) * rect.width() / 2.0;
    let fill = Rect::from_min_max(pos2(centre.min(x), rect.top()), pos2(centre.max(x), rect.bottom()));
    painter.rect_filled(fill, CornerRadius::same(4), if correlation < 0.0 { palette::OVER } else { color });
    painter.vline(centre, rect.y_range(), Stroke::new(1.0, palette::TEXT_DIM));
    painter.text(
        rect.right_center() - Vec2::new(6.0, 0.0),
        Align2::RIGHT_CENTER,
        format!("{correlation:+.2}"),
        theme::bold(size::SMALL),
        palette::TEXT,
    );
}
