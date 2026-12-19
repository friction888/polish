//! Panels for the multiband Dynamics and the Dynamic EQ modules.

use crate::controls::{self, Knob};
use crate::dynamics_params::{DYNAMICS_BAND_NAMES, DynamicEqBandParams, DynamicsParams};
use crate::editor::{gain_reduction_bar, module_card, section_label};
use crate::theme::{self, module_color, size};
use egui::{Color32, RichText};
use nice_plug::prelude::*;
use polish_dsp::{crossover, dynamic_eq};

/// Compact slider rows: caption and value widths, so columns never overflow.
const LABEL_WIDTH: f32 = 62.0;
const CROSSOVER_LABELS: [&str; crossover::CROSSOVER_COUNT] = ["Split 1", "Split 2", "Split 3"];

pub fn show_dynamics(ui: &mut egui::Ui, params: &DynamicsParams, setter: &ParamSetter, gain_reduction_db: &[f32; crossover::BAND_COUNT]) {
    let color = module_color("Dynamics");
    module_card(ui, "Dynamics", |ui| {
        ui.horizontal(|ui| {
            controls::panel_title(ui, "DYNAMICS", color, "Four-band compressor: controls the low end, mids and top separately.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| power(ui, &params.enabled, setter, color));
        });
        ui.add_space(10.0);
        section_label(ui, "Band split");
        ui.horizontal_top(|ui| {
            for (crossover, label) in [&params.low_crossover, &params.mid_crossover, &params.high_crossover].into_iter().zip(CROSSOVER_LABELS) {
                Knob::new(crossover, setter, label, color).show(ui);
                ui.add_space(6.0);
            }
        });
        ui.add_space(10.0);
        ui.columns(crossover::BAND_COUNT, |columns| {
            for (index, column) in columns.iter_mut().enumerate() {
                let band = &params.bands[index];
                band_heading(column, DYNAMICS_BAND_NAMES[index], color);
                column.horizontal_top(|ui| {
                    Knob::new(&band.threshold, setter, "Threshold", color).show(ui);
                    Knob::new(&band.ratio, setter, "Ratio", color).show(ui);
                });
                controls::compact_slider(column, "Attack", &band.attack, setter, LABEL_WIDTH);
                controls::compact_slider(column, "Release", &band.release, setter, LABEL_WIDTH);
                controls::compact_slider(column, "Makeup", &band.makeup, setter, LABEL_WIDTH);
                column.add_space(8.0);
                gain_reduction_bar(column, gain_reduction_db[index], color);
            }
        });
    });
}

pub fn show_dynamic_eq(
    ui: &mut egui::Ui,
    bands: &[DynamicEqBandParams; dynamic_eq::BAND_COUNT],
    setter: &ParamSetter,
    gain_reduction_db: &[f32; dynamic_eq::BAND_COUNT],
) {
    let color = module_color("Dynamic EQ");
    module_card(ui, "Dynamic EQ", |ui| {
        controls::panel_title(ui, "DYNAMIC EQ", color, "Bells that cut only while their frequency range gets too loud.");
        ui.add_space(12.0);
        ui.columns(dynamic_eq::BAND_COUNT, |columns| {
            for (index, column) in columns.iter_mut().enumerate() {
                let band = &bands[index];
                column.horizontal(|ui| {
                    band_heading(ui, &format!("Band {}", index + 1), color);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| power(ui, &band.enabled, setter, color));
                });
                column.horizontal_top(|ui| {
                    Knob::new(&band.frequency, setter, "Freq", color).show(ui);
                    Knob::new(&band.range, setter, "Range", color).show(ui);
                });
                column.horizontal_top(|ui| {
                    Knob::new(&band.threshold, setter, "Threshold", color).show(ui);
                    Knob::new(&band.ratio, setter, "Ratio", color).show(ui);
                });
                controls::compact_slider(column, "Q", &band.q, setter, LABEL_WIDTH);
                controls::compact_slider(column, "Attack", &band.attack, setter, LABEL_WIDTH);
                controls::compact_slider(column, "Release", &band.release, setter, LABEL_WIDTH);
                column.add_space(8.0);
                gain_reduction_bar(column, gain_reduction_db[index], color);
            }
        });
    });
}

fn band_heading(ui: &mut egui::Ui, name: &str, color: Color32) {
    ui.label(RichText::new(name.to_uppercase()).font(theme::extra_bold(size::BODY)).color(color));
}

/// ON/OFF switch for a module or band, lit in the module's colour when on.
pub(crate) fn power(ui: &mut egui::Ui, param: &BoolParam, setter: &ParamSetter, color: Color32) {
    controls::on_off(ui, param, setter, color).on_hover_text(param.name());
}
