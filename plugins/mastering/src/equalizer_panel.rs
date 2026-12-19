//! Equalizer curve editor: spectrum behind, composite EQ curve, draggable band nodes.

use crate::controls::{self, Knob};
use crate::dynamics_panel::power;
use crate::editor::{module_card, palette, section_label, toggle_button};
use crate::theme::{self, module_color, size};
use crate::equalizer_params::{BandParams, GAIN_RANGE_DB};
use egui::{Align2, Color32, CornerRadius, Pos2, Sense, Shape, Stroke, Vec2, pos2};
use nice_plug::prelude::*;
use polish_dsp::equalizer::{self, BAND_COUNT, BandShape};
use polish_ui::graph::{self, FrequencyAxes, SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB, Shade};

const GRAPH_HEIGHT: f32 = 240.0;
const NODE_RADIUS: f32 = 7.0;
const NODE_GRAB_RADIUS: f32 = 14.0;
const CURVE_STEP_PX: f32 = 2.0;
/// Q change per scroll-wheel notch (multiplicative).
const Q_SCROLL_FACTOR: f32 = 1.1;
/// egui reports roughly this many points per wheel notch.
const POINTS_PER_SCROLL_NOTCH: f32 = 50.0;
const GRID_GAINS_DB: [f32; 5] = [-12.0, -6.0, 0.0, 6.0, 12.0];

#[derive(Default)]
pub struct EqualizerPanelState {
    selected_band: usize,
    dragging_band: Option<usize>,
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut EqualizerPanelState,
    bands: &[BandParams; BAND_COUNT],
    setter: &ParamSetter,
    spectra_db: (&[f32], &[f32]),
    sample_rate: f32,
) {
    let color = module_color("Equalizer");
    module_card(ui, "Equalizer", |ui| {
        controls::panel_title(
            ui,
            "EQUALIZER",
            color,
            "Drag a node for frequency and gain, scroll on it for Q, double-click to switch it on or off.",
        );
        ui.add_space(10.0);
        graph(ui, state, bands, setter, spectra_db, sample_rate);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            section_label(ui, "Band");
            band_selector(ui, state, bands, color);
        });
        ui.add_space(8.0);
        band_controls(ui, &bands[state.selected_band], setter, color);
    });
}

fn graph(
    ui: &mut egui::Ui,
    state: &mut EqualizerPanelState,
    bands: &[BandParams; BAND_COUNT],
    setter: &ParamSetter,
    spectra_db: (&[f32], &[f32]),
    sample_rate: f32,
) {
    let size = Vec2::new(ui.available_width(), GRAPH_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let axes = FrequencyAxes::new(rect, -GAIN_RANGE_DB, GAIN_RANGE_DB);
    painter.rect_filled(rect, CornerRadius::same(6), palette::BACKGROUND);
    let (input_db, output_db) = spectra_db;
    let levels = axes.with_db_range(SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB);
    graph::draw_spectrum(&painter, &levels, input_db, Shade::Input);
    graph::draw_spectrum(&painter, &levels, output_db, Shade::Output);
    graph::draw_grid(&painter, &axes, &GRID_GAINS_DB);

    let settings: Vec<_> = bands.iter().map(BandParams::settings).collect();
    if sample_rate > 0.0 {
        let coefficients: Vec<_> = settings
            .iter()
            .map(|band| equalizer::design(band, sample_rate))
            .collect();
        let points: Vec<Pos2> = (0..=(rect.width() / CURVE_STEP_PX) as usize)
            .map(|step| {
                let x = rect.left() + step as f32 * CURVE_STEP_PX;
                let frequency = axes.frequency_at(x);
                let gain: f32 = coefficients
                    .iter()
                    .map(|band| band.magnitude_db(frequency as f64, sample_rate as f64) as f32)
                    .sum();
                pos2(x, axes.db_y(gain))
            })
            .collect();
        painter.add(Shape::line(points, Stroke::new(2.0, palette::ACCENT)));
    }

    let node_positions: Vec<Pos2> = settings
        .iter()
        .map(|band| {
            let gain = if band.shape.has_gain() { band.gain_db } else { 0.0 };
            pos2(axes.frequency_x(band.frequency_hz), axes.db_y(gain))
        })
        .collect();
    handle_interaction(ui, &response, state, bands, setter, &axes, &node_positions);

    for (index, (position, band)) in node_positions.iter().zip(&settings).enumerate() {
        let fill = match (band.enabled, index == state.selected_band) {
            (true, true) => palette::ACCENT,
            (true, false) => palette::ACCENT_DIM,
            (false, _) => palette::CARD_BORDER,
        };
        painter.circle(*position, NODE_RADIUS, fill, Stroke::new(1.0, palette::TEXT));
        painter.text(
            *position,
            Align2::CENTER_CENTER,
            (index + 1).to_string(),
            theme::bold(size::SMALL - 2.0),
            palette::BACKGROUND,
        );
    }
}

fn handle_interaction(
    ui: &egui::Ui,
    response: &egui::Response,
    state: &mut EqualizerPanelState,
    bands: &[BandParams; BAND_COUNT],
    setter: &ParamSetter,
    axes: &FrequencyAxes,
    node_positions: &[Pos2],
) {
    let nearest_node = |pointer: Pos2| {
        node_positions
            .iter()
            .enumerate()
            .map(|(index, node)| (index, node.distance(pointer)))
            .filter(|&(_, distance)| distance <= NODE_GRAB_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    };
    let hovered_node = response.hover_pos().and_then(nearest_node);

    if response.double_clicked()
        && let Some(index) = hovered_node
    {
        let enabled = &bands[index].enabled;
        setter.begin_set_parameter(enabled);
        setter.set_parameter(enabled, !enabled.value());
        setter.end_set_parameter(enabled);
    } else if response.clicked()
        && let Some(index) = hovered_node
    {
        state.selected_band = index;
    }

    if response.drag_started()
        && let Some(index) = response.interact_pointer_pos().and_then(nearest_node)
    {
        state.selected_band = index;
        state.dragging_band = Some(index);
        setter.begin_set_parameter(&bands[index].frequency);
        setter.begin_set_parameter(&bands[index].gain);
    }
    if let (Some(index), Some(pointer)) = (state.dragging_band, response.interact_pointer_pos()) {
        let band = &bands[index];
        let pointer = axes.rect.clamp(pointer);
        setter.set_parameter(&band.frequency, axes.frequency_at(pointer.x));
        if BandShape::from(band.shape.value()).has_gain() {
            setter.set_parameter(&band.gain, axes.db_at(pointer.y));
        }
    }
    if response.drag_stopped()
        && let Some(index) = state.dragging_band.take()
    {
        setter.end_set_parameter(&bands[index].frequency);
        setter.end_set_parameter(&bands[index].gain);
    }

    if let Some(index) = hovered_node {
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        if scroll != 0.0 {
            let q = &bands[index].q;
            let factor = Q_SCROLL_FACTOR.powf(scroll / POINTS_PER_SCROLL_NOTCH);
            setter.begin_set_parameter(q);
            setter.set_parameter(q, q.value() * factor);
            setter.end_set_parameter(q);
        }
    }
}

fn band_selector(ui: &mut egui::Ui, state: &mut EqualizerPanelState, bands: &[BandParams; BAND_COUNT], color: Color32) {
    ui.spacing_mut().item_spacing.x = 4.0;
    for (index, band) in bands.iter().enumerate() {
        let selected = index == state.selected_band;
        let response = toggle_button(ui, &format!("{}", index + 1), selected, color, true);
        let response = if band.enabled.value() { response } else { response.on_hover_text("This band is off") };
        if response.clicked() {
            state.selected_band = index;
        }
    }
}

fn band_controls(ui: &mut egui::Ui, band: &BandParams, setter: &ParamSetter, color: Color32) {
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.add_space(18.0);
            power(ui, &band.enabled, setter, color);
        });
        ui.add_space(8.0);
        Knob::new(&band.frequency, setter, "Frequency", color).large().show(ui);
        Knob::new(&band.gain, setter, "Gain", color).large().bipolar().show(ui);
        Knob::new(&band.q, setter, "Q", color).large().show(ui);
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.add_space(10.0);
            section_label(ui, "Shape");
            controls::segmented(ui, &band.shape, setter, color);
        });
    });
}
