//! The EQ graph: spectra behind, band curves in family-scale colours, the selected band filled,
//! the summed curve on top and Pro-Q-style handles; below it, the band strip with every band and the
//! selected band's controls. In graphic mode the graph shows the sliders' curve and can be painted.

use crate::filters::{BandDesign, BandFilter, BandType, Placement};
use crate::graphic::{self, GraphicDesigner};
use crate::params::{BandParams, DEFAULT_Q, EqParams, EqType, GAIN_RANGE_DB, ProcessingMode};
use crate::presets::{self, BandSpec};
use crate::zero_latency::BAND_COUNT;
use egui::{Align2, Color32, CornerRadius, Mesh, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};
use nice_plug::prelude::*;
use polish_dsp::spectrum::DISPLAY_POINTS;
use polish_ui::controls::{self, Knob};
use polish_ui::graph::{self, FrequencyAxes, Memo, SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB, Shade, frequency_scale_position};
use polish_ui::theme::{self, palette, scale_color, size};
use polish_ui::widgets::{section_label, toggle_button};
use std::time::{Duration, Instant};

/// The graph shows less than the full gain range, so small moves stay visible.
const GRAPH_RANGE_DB: f32 = 18.0;
const GRID_GAINS_DB: [f32; 7] = [-18.0, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0];
const HANDLE_RADIUS: f32 = 5.0;
const HANDLE_GRAB_RADIUS: f32 = 12.0;
const SELECTED_RING: f32 = 1.5;
const CURVE_STEP_PX: f32 = 2.0;
/// ~35 % of the band colour, per DESIGN.md "Curves and handles".
/// Light enough that yellow bands stay yellow on navy (35 % turned them olive); the curve outlines it.
const SELECTED_FILL_ALPHA: f32 = 0.2;
const SELECTED_CURVE_WIDTH: f32 = 2.0;
const Q_SCROLL_FACTOR: f32 = 1.1;
const POINTS_PER_SCROLL_NOTCH: f32 = 50.0;
/// A double-click right after a click that added a band does not remove that band.
const ADD_GRACE: Duration = Duration::from_millis(500);
const CHIP_SIZE: egui::Vec2 = egui::Vec2::new(140.0, 30.0);
const CHIP_GAP: f32 = 6.0;
const GRAPHIC_DOT_RADIUS: f32 = 3.5;

/// One band's response curve, recomputed only when its design, the plot rect or the rate changes.
type CurveMemo = Memo<(BandDesign, Rect, f32), Vec<f32>>;

#[derive(Default)]

pub struct GraphState {
    selected: Option<usize>,
    dragging: Option<usize>,
    added: Option<(usize, Instant)>,
    /// Built for the host rate the first time the graphic curve is drawn.
    designer: Option<GraphicDesigner>,
    /// Each band's curve (dB per column), redesigned only when the band, the graph or the rate changes.
    band_curves: [CurveMemo; BAND_COUNT],
    graphic_curve: Memo<([f32; graphic::BAND_COUNT], Rect, f32), Vec<f32>>,
}

/// The columns a curve is evaluated at.
fn curve_xs(rect: Rect) -> impl Iterator<Item = f32> {
    (0..=(rect.width() / CURVE_STEP_PX) as usize).map(move |step| rect.left() + step as f32 * CURVE_STEP_PX)
}

impl GraphState {
    pub fn select(&mut self, index: usize) {
        self.selected = Some(index);
    }

    fn designer(&mut self, sample_rate: f32) -> &GraphicDesigner {
        if self.designer.as_ref().is_none_or(|designer| designer.sample_rate() != sample_rate) {
            self.designer = Some(GraphicDesigner::new(sample_rate));
        }
        self.designer.as_ref().expect("just built")
    }
}

pub struct Spectra<'a> {
    pub input: &'a [f32; DISPLAY_POINTS],
    pub output: &'a [f32; DISPLAY_POINTS],
    pub external: Option<&'a [f32; DISPLAY_POINTS]>,
}

/// Colour of a band: its frequency on the family scale (DESIGN.md "Family accents and scales").
pub fn band_color(frequency_hz: f32) -> Color32 {
    scale_color(frequency_scale_position(frequency_hz))
}

fn handle_db(band: &BandParams) -> f32 {
    if band.band_type.value().has_gain() { band.gain.value().clamp(-GRAPH_RANGE_DB, GRAPH_RANGE_DB) } else { 0.0 }
}

fn placement_letter(placement: Placement) -> Option<&'static str> {
    match placement {
        Placement::Stereo => None,
        Placement::Left => Some("L"),
        Placement::Right => Some("R"),
        Placement::Mid => Some("M"),
        Placement::Side => Some("S"),
    }
}

#[allow(clippy::too_many_arguments)] // the graph's whole input: params, live state and meters
pub fn show(
    ui: &mut egui::Ui,
    state: &mut GraphState,
    params: &EqParams,
    setter: &ParamSetter,
    spectra: &Spectra,
    dynamic_gains_db: &[f32; BAND_COUNT],
    sample_rate: f32,
    height: f32,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let axes = FrequencyAxes::new(rect, -GRAPH_RANGE_DB, GRAPH_RANGE_DB);
    painter.rect_filled(rect, CornerRadius::same(6), palette::BACKGROUND);
    let levels = axes.with_db_range(SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB);
    graph::draw_spectrum(&painter, &levels, spectra.input, Shade::Input);
    graph::draw_spectrum(&painter, &levels, spectra.output, Shade::Output);
    if let Some(external) = spectra.external {
        graph::draw_spectrum(&painter, &levels, external, Shade::External);
    }
    graph::draw_grid(&painter, &axes, &GRID_GAINS_DB);
    if params.eq_type.value() == EqType::Graphic {
        if sample_rate > 0.0 {
            let sliders = params.graphic_sliders();
            let designs = state.designer(sample_rate).designs(&sliders);
            let curve = state.graphic_curve.get((sliders, rect, sample_rate), |_| {
                let filters: Vec<BandFilter> = designs.iter().map(|design| BandFilter::design(design, sample_rate)).collect();
                curve_xs(rect).map(|x| filters.iter().map(|filter| filter.magnitude_db(axes.frequency_at(x), sample_rate)).sum()).collect()
            });
            draw_graphic(&painter, &axes, params, curve);
        }
        paint_sliders(&response, params, setter, &axes);
        return;
    }
    if state.selected.is_some_and(|index| !params.bands[index].enabled.value()) {
        state.selected = None;
    }

    if sample_rate > 0.0 {
        draw_curves(&painter, &axes, params, state.selected, &mut state.band_curves, dynamic_gains_db, sample_rate);
    }
    let handles: Vec<Option<Pos2>> = params
        .bands
        .iter()
        .map(|band| band.enabled.value().then(|| pos2(axes.frequency_x(band.frequency.value()), axes.db_y(handle_db(band)))))
        .collect();
    interact(ui, &response, state, params, setter, &axes, &handles);
    for (index, (band, handle)) in params.bands.iter().zip(&handles).enumerate() {
        let Some(position) = *handle else {
            continue;
        };
        let color = band_color(band.frequency.value());
        let selected = state.selected == Some(index);
        let ring = if selected { Stroke::new(SELECTED_RING, Color32::WHITE) } else { Stroke::NONE };
        painter.circle(position, HANDLE_RADIUS, color, ring);
        let label = placement_letter(band.placement.value()).map_or((index + 1).to_string(), |letter| format!("{}{letter}", index + 1));
        painter.text(position - vec2(0.0, HANDLE_RADIUS + 3.0), Align2::CENTER_BOTTOM, label, theme::bold(size::SMALL), color);
    }
    if params.bands.iter().all(|band| !band.enabled.value()) {
        painter.text(
            pos2(rect.center().x, axes.db_y(GRID_GAINS_DB[4] / 2.0)),
            Align2::CENTER_CENTER,
            "Click to add a band · drag to move · scroll for Q · double-click to remove",
            theme::regular(size::BODY),
            palette::TEXT_DIM,
        );
    }
}

/// The graphic EQ's real response, with a dot at each slider's setting.
fn draw_graphic(painter: &egui::Painter, axes: &FrequencyAxes, params: &EqParams, curve: &[f32]) {
    let points: Vec<Pos2> = curve_xs(axes.rect).zip(curve).map(|(x, &db)| pos2(x, axes.db_y(db))).collect();
    painter.add(Shape::line(points, Stroke::new(2.0, palette::TEXT)));
    for (band, slider) in params.graphic_sliders().iter().enumerate() {
        let frequency = graphic::centre_hz(band);
        painter.circle_filled(pos2(axes.frequency_x(frequency), axes.db_y(*slider)), GRAPHIC_DOT_RADIUS, band_color(frequency));
    }
}

/// Dragging across the graph sets each slider under the pointer, so a curve can be drawn by hand.
fn paint_sliders(response: &egui::Response, params: &EqParams, setter: &ParamSetter, axes: &FrequencyAxes) {
    if !(response.dragged() || response.clicked()) {
        return;
    }
    let Some(pointer) = response.interact_pointer_pos() else {
        return;
    };
    let pointer = axes.rect.clamp(pointer);
    let frequency = axes.frequency_at(pointer.x);
    let band = (0..graphic::BAND_COUNT)
        .min_by(|&a, &b| (graphic::centre_hz(a) / frequency).ln().abs().total_cmp(&(graphic::centre_hz(b) / frequency).ln().abs()))
        .expect("bands exist");
    let gain = &params.graphic[band].gain;
    setter.begin_set_parameter(gain);
    setter.set_parameter(gain, axes.db_at(pointer.y).clamp(-graphic::GAIN_RANGE_DB, graphic::GAIN_RANGE_DB));
    setter.end_set_parameter(gain);
}

fn draw_curves(
    painter: &egui::Painter,
    axes: &FrequencyAxes,
    params: &EqParams,
    selected: Option<usize>,
    curves: &mut [CurveMemo; BAND_COUNT],
    dynamic_gains_db: &[f32; BAND_COUNT],
    sample_rate: f32,
) {
    let linear = params.mode.value() == ProcessingMode::LinearPhase;
    let rect = axes.rect;
    let xs: Vec<f32> = curve_xs(rect).collect();
    let mut total = vec![0.0f32; xs.len()];
    for (index, band) in params.bands.iter().enumerate() {
        let settings = band.settings();
        if !settings.design.enabled {
            continue;
        }
        let mut design = settings.design;
        if settings.dynamics.is_some() && !linear {
            design.gain_db += dynamic_gains_db[index];
        }
        let curve = curves[index].get((design, rect, sample_rate), |_| {
            let filter = BandFilter::design(&design, sample_rate);
            xs.iter().map(|&x| filter.magnitude_db(axes.frequency_at(x), sample_rate)).collect()
        });
        for (sum, value) in total.iter_mut().zip(curve) {
            *sum += value;
        }
        let color = band_color(design.frequency_hz);
        let points: Vec<Pos2> = xs.iter().zip(curve).map(|(&x, &db)| pos2(x, axes.db_y(db))).collect();
        if selected == Some(index) {
            painter.add(fill_to_zero(&points, axes.db_y(0.0), color.gamma_multiply(SELECTED_FILL_ALPHA)));
        }
        let width = if selected == Some(index) { SELECTED_CURVE_WIDTH } else { 1.0 };
        painter.add(Shape::line(points, Stroke::new(width, color)));
    }
    let points: Vec<Pos2> = xs.iter().zip(&total).map(|(&x, &db)| pos2(x, axes.db_y(db))).collect();
    painter.add(Shape::line(points, Stroke::new(2.0, palette::TEXT)));
}

/// Translucent area between a curve and the 0 dB line.
fn fill_to_zero(points: &[Pos2], zero_y: f32, color: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for point in points {
        mesh.colored_vertex(pos2(point.x, zero_y), color);
        mesh.colored_vertex(*point, color);
    }
    for pair in 1..points.len() as u32 {
        let (previous, current) = (2 * (pair - 1), 2 * pair);
        mesh.add_triangle(previous, previous + 1, current + 1);
        mesh.add_triangle(previous, current + 1, current);
    }
    Shape::mesh(mesh)
}

fn interact(
    ui: &egui::Ui,
    response: &egui::Response,
    state: &mut GraphState,
    params: &EqParams,
    setter: &ParamSetter,
    axes: &FrequencyAxes,
    handles: &[Option<Pos2>],
) {
    let nearest = |pointer: Pos2| {
        handles
            .iter()
            .enumerate()
            .filter_map(|(index, handle)| handle.map(|handle| (index, handle.distance(pointer))))
            .filter(|&(_, distance)| distance <= HANDLE_GRAB_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    };
    let hovered = response.hover_pos().and_then(nearest);
    let just_added = |index| state.added.is_some_and(|(added, at)| added == index && at.elapsed() < ADD_GRACE);

    if response.double_clicked()
        && let Some(index) = hovered
        && !just_added(index)
    {
        presets::clear_band(setter, &params.bands[index], index);
        state.selected = None;
    } else if response.clicked() {
        match hovered {
            Some(index) => state.selected = Some(index),
            None => add_band(state, params, setter, axes, response.interact_pointer_pos()),
        }
    }

    if response.drag_started()
        && let Some(index) = response.interact_pointer_pos().and_then(nearest)
    {
        state.selected = Some(index);
        state.dragging = Some(index);
        setter.begin_set_parameter(&params.bands[index].frequency);
        setter.begin_set_parameter(&params.bands[index].gain);
    }
    if let (Some(index), Some(pointer)) = (state.dragging, response.interact_pointer_pos()) {
        let band = &params.bands[index];
        let pointer = axes.rect.clamp(pointer);
        setter.set_parameter(&band.frequency, axes.frequency_at(pointer.x));
        if band.band_type.value().has_gain() {
            setter.set_parameter(&band.gain, axes.db_at(pointer.y));
        }
    }
    if response.drag_stopped()
        && let Some(index) = state.dragging.take()
    {
        setter.end_set_parameter(&params.bands[index].frequency);
        setter.end_set_parameter(&params.bands[index].gain);
    }

    if let Some(index) = hovered {
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        if scroll != 0.0 {
            let q = &params.bands[index].q;
            setter.begin_set_parameter(q);
            setter.set_parameter(q, q.value() * Q_SCROLL_FACTOR.powf(scroll / POINTS_PER_SCROLL_NOTCH));
            setter.end_set_parameter(q);
        }
    }
}

fn add_band(state: &mut GraphState, params: &EqParams, setter: &ParamSetter, axes: &FrequencyAxes, pointer: Option<Pos2>) {
    let (Some(pointer), Some(index)) = (pointer, presets::first_free_band(params)) else {
        return;
    };
    let spec = BandSpec {
        band_type: BandType::Bell,
        frequency_hz: axes.frequency_at(pointer.x),
        gain_db: axes.db_at(pointer.y).clamp(-GAIN_RANGE_DB, GAIN_RANGE_DB),
        q: DEFAULT_Q,
        slope: crate::filters::Slope::Twelve,
        dynamics: None,
    };
    presets::write_band(setter, &params.bands[index], &spec);
    state.selected = Some(index);
    state.added = Some((index, Instant::now()));
}

/// Short type names for the band chips.
fn type_short(band_type: BandType) -> &'static str {
    match band_type {
        BandType::Bell => "Bell",
        BandType::LowShelf => "Lo shelf",
        BandType::HighShelf => "Hi shelf",
        BandType::LowCut => "Lo cut",
        BandType::HighCut => "Hi cut",
        BandType::Notch => "Notch",
        BandType::BandPass => "Band pass",
        BandType::Tilt => "Tilt",
    }
}

fn format_hz(frequency_hz: f32) -> String {
    if frequency_hz >= 1_000.0 { format!("{:.1}k", frequency_hz / 1_000.0) } else { format!("{frequency_hz:.0}") }
}

/// Every placed band as a chip (click to choose it), then the chosen band's controls.
pub fn band_section(ui: &mut egui::Ui, state: &mut GraphState, params: &EqParams, setter: &ParamSetter) {
    let placed: Vec<usize> = (0..BAND_COUNT).filter(|&index| params.bands[index].enabled.value()).collect();
    if state.selected.is_none() {
        state.selected = placed.first().copied();
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(CHIP_GAP, CHIP_GAP);
        if placed.is_empty() {
            ui.label(egui::RichText::new("No bands yet: click the graph to add one, or pick a preset.").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        }
        for &index in &placed {
            if band_chip(ui, index, &params.bands[index], state.selected == Some(index)).clicked() {
                state.selected = Some(index);
            }
        }
    });
    if let Some(index) = state.selected {
        ui.add_space(8.0);
        let band = &params.bands[index];
        band_controls(ui, index, band, setter, band_color(band.frequency.value()), params.mode.value(), state);
    }
}

fn band_chip(ui: &mut egui::Ui, index: usize, band: &BandParams, selected: bool) -> egui::Response {
    let color = band_color(band.frequency.value());
    let (rect, response) = ui.allocate_exact_size(CHIP_SIZE, Sense::click());
    let (fill, text) = if selected { (color, palette::BACKGROUND) } else { (palette::RAISED, palette::TEXT) };
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(6), fill, Stroke::new(1.5, color), egui::StrokeKind::Inside);
    let number = placement_letter(band.placement.value()).map_or((index + 1).to_string(), |letter| format!("{}{letter}", index + 1));
    painter.text(rect.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, number, theme::extra_bold(size::SMALL), text);
    let detail = format!("{} {}", type_short(band.band_type.value()), format_hz(band.frequency.value()));
    painter.text(rect.left_center() + vec2(32.0, 0.0), Align2::LEFT_CENTER, detail, theme::bold(size::SMALL), text);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn band_controls(
    ui: &mut egui::Ui,
    index: usize,
    band: &BandParams,
    setter: &ParamSetter,
    color: Color32,
    mode: ProcessingMode,
    state: &mut GraphState,
) {
    let band_type = band.band_type.value();
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                section_label(ui, &format!("Band {}", index + 1));
                if toggle_button(ui, "REMOVE", false, palette::TEXT, true).on_hover_text("Remove this band (or double-click its handle)").clicked() {
                    presets::clear_band(setter, band, index);
                    state.selected = None;
                }
            });
            controls::dropdown(ui, &format!("band-type-{index}"), &band.band_type, setter);
            if band_type.has_slope() {
                controls::dropdown(ui, &format!("band-slope-{index}"), &band.slope, setter);
            }
            ui.add_space(4.0);
            controls::segmented(ui, &band.placement, setter, color);
            if band_type.has_gain() {
                dynamic_toggle(ui, band, setter, color, mode);
            }
        });
        Knob::new(&band.frequency, setter, "Freq", color).show(ui);
        if band_type.has_gain() {
            Knob::new(&band.gain, setter, "Gain", color).bipolar().show(ui);
        }
        if !band_type.has_slope() && band_type != BandType::Tilt {
            Knob::new(&band.q, setter, "Q", color).show(ui);
        }
        if band_type.has_gain() && band.dynamic.value() {
            Knob::new(&band.threshold, setter, "Threshold", color).show(ui);
            Knob::new(&band.range, setter, "Range", color).show(ui);
        }
    });
}

fn dynamic_toggle(ui: &mut egui::Ui, band: &BandParams, setter: &ParamSetter, color: Color32, mode: ProcessingMode) {
    let dynamic = band.dynamic.value();
    ui.horizontal(|ui| {
        let tooltip = "Dynamic: the gain moves by up to Range while this band's frequencies are above Threshold";
        if toggle_button(ui, "DYNAMIC", dynamic, color, true).on_hover_text(tooltip).clicked() {
            setter.begin_set_parameter(&band.dynamic);
            setter.set_parameter(&band.dynamic, !dynamic);
            setter.end_set_parameter(&band.dynamic);
        }
        if dynamic && mode == ProcessingMode::LinearPhase {
            ui.label(egui::RichText::new("static in linear phase").font(theme::regular(size::SMALL)).color(palette::WARN));
        }
    });
}
