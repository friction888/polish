use crate::analysis::{METER_FLOOR_DB, Shared};
use crate::dsp::Settings;
use crate::params::ReverbParams;
use crate::presets::BUILT_IN;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use polish_ui::controls::{self, Knob};
use polish_ui::graph::{self, FrequencyAxes, SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB, Shade};
use polish_ui::header::header;
use polish_ui::history::{self, History};
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED, amount_knob, neutral_knob};
use polish_ui::presets::PresetBar;
use polish_ui::theme::{self, family, palette, scale_color, size};
use polish_ui::widgets::{self, accent_card, card, section_label};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1100.0, 688.0);

const SIDE_PANEL_WIDTH: f32 = 220.0;
const GRAPH_HEIGHT: f32 = 170.0;
const GRAPH_DB_LINES: [f32; 4] = [-72.0, -48.0, -24.0, 0.0];
const DECAY_GRAPH_HEIGHT: f32 = 150.0;
const DECAY_FLOOR_DB: f32 = -70.0;
const DECAY_GRID_DB: [f32; 3] = [-20.0, -40.0, -60.0];
/// The decay picture always shows at least this much time.
const DECAY_MIN_SPAN_S: f32 = 0.5;
const DECAY_SPAN_PER_T60: f32 = 1.15;
/// C50's early window.
const CLARITY_WINDOW_S: f32 = 0.05;
const NO_PRESET: &str = "Default";
/// Clarity bands (RESEARCH.md "Too much reverb").
const SUBTLE_C50_DB: f32 = 10.0;
const CLEAR_C50_DB: f32 = 3.0;
const SPACIOUS_C50_DB: f32 = 0.0;

pub struct ReverbEditor {
    params: Arc<ReverbParams>,
    shared: Arc<Shared>,
    history: History,
    preset_bar: PresetBar,
}

impl ReverbEditor {
    pub fn new(params: Arc<ReverbParams>, shared: Arc<Shared>) -> Self {
        Self { params, shared, history: History::default(), preset_bar: preset_bar() }
    }
}

impl Body for ReverbEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        self.history.observe(history::capture(&*self.params), Instant::now());
        editor::window(ui, "polish-reverb-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui);
            ui.add_space(ROW_GAP);
            editor::columns(ui, self, SIDE_PANEL_WIDTH, |ui, editor| editor.main_column(ui, &setter), |ui, editor| editor.side_column(ui, &setter));
        });
    }
}

/// The clarity measurement in words, so the graph leads with what it means (C50 stays on hover).
fn clarity_verdict(c50_db: f32) -> &'static str {
    match c50_db {
        db if db >= SUBTLE_C50_DB => "Subtle: the dry sound stays in front",
        db if db >= CLEAR_C50_DB => "Clear: words and attacks stay sharp",
        db if db >= SPACIOUS_C50_DB => "Spacious: a soft wash around the sound",
        _ => "Washed out: words and attacks blur",
    }
}

impl ReverbEditor {
    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Reverb", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            if let Some(index) = self.preset_bar.show(ui, &*self.params, gui) {
                self.params.apply(&gui.param_setter(), &BUILT_IN[index].settings);
            }
        });
    }

    /// Listening comparison on the left, snapshots and undo on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        ui.horizontal(|ui| {
            editor::bypass_button(ui, &self.shared.bypass, self.shared.bypass_gain_db.load(Ordering::Relaxed), "the processed loudness");
            ui.add_space(GROUP_GAP);
            section_label(ui, "Space");
            controls::segmented(ui, &self.params.space, &gui.param_setter(), SELECTED);
            editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui, SELECTED, |_| {});
        });
    }

    fn main_column(&mut self, ui: &mut egui::Ui, setter: &ParamSetter) {
        self.spectrum(ui);
        ui.add_space(GAP);
        ui.columns(3, |columns| {
            self.space_card(&mut columns[0], setter);
            self.tone_card(&mut columns[1], setter);
            self.decay_card(&mut columns[2]);
        });
    }

    fn spectrum(&self, ui: &mut egui::Ui) {
        let meters = self.shared.meters();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), GRAPH_HEIGHT), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let axes = FrequencyAxes::new(rect.shrink(1.0), SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB);
        graph::draw_spectrum(&painter, &axes, &meters.input_spectrum_db, Shade::Input);
        graph::draw_spectrum(&painter, &axes, &meters.output_spectrum_db, Shade::Output);
        graph::draw_grid(&painter, &axes, &GRAPH_DB_LINES);
        let c50 = self.shared.clarity_db.load(Ordering::Relaxed);
        let color = if c50 < SPACIOUS_C50_DB { palette::WARN } else { palette::TEXT };
        painter.text(
            pos2(rect.right() - 12.0, rect.top() + 10.0),
            Align2::RIGHT_TOP,
            clarity_verdict(c50),
            theme::bold(size::SMALL),
            color,
        );
        painter.text(
            pos2(rect.right() - 12.0, rect.top() + 28.0),
            Align2::RIGHT_TOP,
            "dark: input · light: output",
            theme::regular(size::SMALL),
            palette::TEXT_DIM,
        );
        response.on_hover_text(format!(
            "C50 {c50:+.1} dB: sound arriving in the first 50 ms against everything later, measured on this plugin's own echo \
             at these settings. Below 0 dB, more than half arrives late and words and attacks blur. \
             On a send (Mix 100 %) the send level decides the amount instead."
        ));
    }

    fn space_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            controls::panel_title(ui, "SPACE", palette::TEXT, "How long it rings and how big it is.");
            ui.add_space(8.0);
            ui.horizontal_top(|ui| {
                Knob::new(&params.decay_s, setter, "Decay", palette::TEXT_DIM)
                    .large()
                    .show(ui)
                    .on_hover_text("Time for the reverb to fall by 60 dB (RT60). Rooms 0.3–0.8 s, halls 1.8–2.2 s, churches 3–8 s");
                neutral_knob(ui, &params.pre_delay_ms, setter, "Pre-delay")
                    .on_hover_text("Gap before the reverb starts. 10–40 ms keeps vocals clear; the best halls have about 20 ms");
            });
            ui.horizontal_top(|ui| {
                amount_knob(ui, &params.size, setter, "Size")
                    .on_hover_text("Spacing of the echoes; does not change the decay time");
            });
        });
    }

    fn tone_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            controls::panel_title(ui, "TONE", palette::TEXT, "Colour of the reverb only; the dry sound stays as is.");
            ui.add_space(8.0);
            ui.horizontal_top(|ui| {
                amount_knob(ui, &params.damping, setter, "Damping")
                    .on_hover_text("Makes the highs die away sooner, as air and audiences do in real halls");
            });
            ui.horizontal_top(|ui| {
                neutral_knob(ui, &params.low_cut_hz, setter, "Low cut").on_hover_text("Keeps the reverb out of the bass (usually 100–300 Hz)");
                neutral_knob(ui, &params.high_cut_hz, setter, "High cut").on_hover_text("Keeps hiss and 's' sounds out of the reverb (usually 6–10 kHz)");
            });
        });
    }

    /// Level over time after a click: the dry hit, the pre-delay gap, then the low/mid and high decays.
    fn decay_card(&self, ui: &mut egui::Ui) {
        let settings = self.params.settings();
        accent_card(ui, palette::CARD_BORDER, |ui| {
            controls::panel_title(ui, "DECAY", palette::TEXT, "Level over time after a click.");
            ui.add_space(8.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), DECAY_GRAPH_HEIGHT), Sense::hover());
            draw_decay(&ui.painter_at(rect), rect, &settings);
            ui.add_space(6.0);
            // Values in their line's colour, so the row doubles as the legend.
            ui.horizontal(|ui| {
                widgets::stat_colored(ui, "Lows", format!("{:.2} s", settings.decay_s), family::TURQUOISE);
                widgets::stat_colored(ui, "Highs", format!("{:.2} s", settings.high_decay_s()), family::PINK);
            });
        });
    }

    fn side_column(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let meters = self.shared.meters();
        editor::level_card(ui, (meters.input_peak_db, meters.input_rms_db), (meters.output_peak_db, meters.output_rms_db), METER_FLOOR_DB);
        ui.add_space(GAP);
        card(ui, |ui| {
            section_label(ui, "Output");
            ui.horizontal_top(|ui| {
                amount_knob(ui, &self.params.width, setter, "Width").on_hover_text("0 % puts the reverb in the middle, 100 % spreads it wide");
                Knob::new(&self.params.mix, setter, "Mix", scale_color(self.params.mix.unmodulated_normalized_value()))
                    .large()
                    .show(ui)
                    .on_hover_text("How loud the reverb is next to the dry sound. Use 100 % on an effects send");
            });
        });
    }
}

/// Seconds to dB-scale picture: dry hit at 0, the C50 window shaded, low/mid decay in green and high
/// decay in pink, each a straight line to −60 dB at pre-delay + its T60.
fn draw_decay(painter: &egui::Painter, rect: Rect, settings: &Settings) {
    painter.rect_filled(rect, CornerRadius::same(6), palette::BACKGROUND);
    let pre_delay = settings.pre_delay_ms as f32 * 1e-3;
    let span = (pre_delay + settings.decay_s as f32 * DECAY_SPAN_PER_T60).max(DECAY_MIN_SPAN_S);
    let x = |seconds: f32| rect.left() + rect.width() * (seconds / span).clamp(0.0, 1.0);
    let y = |db: f32| rect.top() + rect.height() * (db / DECAY_FLOOR_DB).clamp(0.0, 1.0);
    let clarity = Rect::from_min_max(pos2(x(0.0), rect.top()), pos2(x(CLARITY_WINDOW_S), rect.bottom()));
    painter.rect_filled(clarity, CornerRadius::ZERO, palette::CARD);
    for db in DECAY_GRID_DB {
        painter.hline(rect.x_range(), y(db), Stroke::new(1.0, palette::CARD));
        painter.text(pos2(rect.left() + 3.0, y(db) - 2.0), Align2::LEFT_BOTTOM, format!("{db:.0}"), theme::regular(size::SMALL), palette::TEXT_DIM);
    }
    painter.vline(x(0.0) + 1.0, rect.y_range(), Stroke::new(2.0, palette::TEXT));
    let line = |t60: f64, color: Color32| {
        let end = pre_delay + t60 as f32 * (DECAY_FLOOR_DB / -60.0);
        let points: Vec<Pos2> = vec![pos2(x(pre_delay), y(0.0)), pos2(x(end), y(DECAY_FLOOR_DB))];
        painter.add(Shape::line(points, Stroke::new(2.0, color)));
    };
    line(settings.high_decay_s(), family::PINK);
    line(settings.decay_s, family::TURQUOISE);
    painter.text(rect.right_top() + Vec2::new(-6.0, 4.0), Align2::RIGHT_TOP, format!("{span:.1} s"), theme::regular(size::SMALL), palette::TEXT_DIM);
}


/// Reverb's presets grouped by source.
fn preset_bar() -> PresetBar {
    editor::preset_bar("reverb", BUILT_IN.iter().map(|preset| (preset.group.to_owned(), preset.name.to_owned())), NO_PRESET)
}
