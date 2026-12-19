use crate::analysis::{AssistantState, LISTEN_SECONDS, Shared};
use crate::assistant::{Reason, Suggestion};
use crate::graph::{self, GraphState, Spectra, band_color};
use crate::params::{EqParams, EqType};
use crate::sliders;
use crate::presets::{self, BandSpec, BuiltIn};
use polish_ui::presets::PresetBar;
use egui::RichText;
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use polish_dsp::loudness::SILENCE_LUFS;
use polish_ui::controls::{self, Knob};
use polish_ui::header::header;
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP};
use polish_ui::history::{self, AssistantUndo, History};
use polish_ui::theme::{self, palette, size};
use polish_ui::widgets::{self, AssistantButton, AssistantStep, LevelCard, MeterScale, card, section_label, toggle_button};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// Fits inside REAPER at 125 % scaling on a 1920×1080 screen (LESSONS.md 2026-11-03).
pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1120.0, 760.0);

const MIN_GRAPH_HEIGHT: f32 = 160.0;
// Two LEVEL columns (150) plus the card frame (34) and a little slack (Polish Dynamics).
const METER_COLUMN_WIDTH: f32 = 190.0;
const ASSISTANT_HEIGHT: f32 = 104.0;
/// Room under the graph for the band strip (chips and the chosen band's controls).
const BAND_SECTION_HEIGHT: f32 = 215.0;
const SLIDER_HEIGHT: f32 = 160.0;
/// Slider bank plus its title row and the card's padding.
const GRAPHIC_SECTION_HEIGHT: f32 = SLIDER_HEIGHT + 72.0;
const TRUE_PEAK_CEILING_DBTP: f32 = -1.0;
const LEVEL_METER: MeterScale = MeterScale { bottom_db: SILENCE_LUFS, top_db: 0.0, target_db: None, ceiling_db: None };
const LEVEL_CARD: LevelCard = LevelCard {
    caption: "numbers: true peak\nbars: short-term LUFS",
    floor_db: SILENCE_LUFS as f32,
    peak_ceiling_db: TRUE_PEAK_CEILING_DBTP,
    scale: &LEVEL_METER,
};
const NO_PRESET: &str = "Clean slate";
/// The toolbar's assistant group: what is left beside bypass, Suggest | Apply and the history controls.
const ASSISTANT_WIDTH: f32 = 350.0;

pub struct EqEditor {
    params: Arc<EqParams>,
    shared: Arc<Shared>,
    graph: GraphState,
    history: History,
    assistant_undo: AssistantUndo,
    built_in: Vec<BuiltIn>,
    preset_bar: PresetBar,
    status: String,
}

impl EqEditor {
    pub fn new(params: Arc<EqParams>, shared: Arc<Shared>) -> Self {
        Self {
            params,
            shared,
            graph: GraphState::default(),
            history: History::default(),
            assistant_undo: AssistantUndo::default(),
            preset_bar: preset_bar(&presets::built_in()),
            built_in: presets::built_in(),
            status: String::new(),
        }
    }
}

impl Body for EqEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn opened(&mut self, gui: &GuiContext) {
        if let Some(demo) = polish_ui::editor::demo_mode("EQ") {
            self.load_demo(&gui.param_setter(), demo == "graphic");
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        let meters = self.shared.snapshot();
        let (current, now) = (history::capture(self.params.as_ref()), Instant::now());
        self.assistant_undo.observe(&current, now);
        self.history.observe(current, now);
        self.apply_automatically(&setter);
        editor::window(ui, "polish-eq-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui);
            ui.add_space(ROW_GAP);
            editor::columns(
                ui,
                self,
                METER_COLUMN_WIDTH,
                |ui, editor| editor.graph_column(ui, &setter, &meters),
                |ui, editor| editor.meter_column(ui, &meters, &setter),
            );
        });
    }
}

impl EqEditor {
    fn graph_column(&mut self, ui: &mut egui::Ui, setter: &ParamSetter, meters: &crate::analysis::MeterSnapshot) {
        let graphic = self.params.eq_type.value() == EqType::Graphic;
        let suggestions = self.suggestions();
        let assistant = if suggestions.is_empty() { 0.0 } else { ASSISTANT_HEIGHT + GAP };
        let section = if graphic { GRAPHIC_SECTION_HEIGHT } else { BAND_SECTION_HEIGHT };
        let spacing = 2.0 * ui.spacing().item_spacing.y;
        let height = (ui.available_height() - assistant - section - GAP - spacing).max(MIN_GRAPH_HEIGHT);
        let dynamic_gains = std::array::from_fn(|index| self.shared.dynamic_gains_db[index].load(Ordering::Relaxed));
        let spectra = Spectra {
            input: &meters.input_spectrum_db,
            output: &meters.output_spectrum_db,
            external: meters.external_spectrum_db.as_ref(),
        };
        graph::show(ui, &mut self.graph, &self.params, setter, &spectra, &dynamic_gains, self.shared.sample_rate(), height);
        ui.add_space(GAP);
        card(ui, |ui| {
            if graphic {
                sliders::show(ui, &self.params, setter, SLIDER_HEIGHT);
            } else {
                graph::band_section(ui, &mut self.graph, &self.params, setter);
            }
        });
        if !suggestions.is_empty() {
            ui.add_space(GAP);
            widgets::assistant_card(ui, |ui| {
                ui.set_min_height(ASSISTANT_HEIGHT - 34.0);
                self.suggestion_list(ui, setter, &suggestions);
            });
        }
    }

    /// Debug builds with `POLISH_EQ_DEMO` set open with a few bands and one selected, so the GUI can be
    /// screenshotted without clicking.
    fn load_demo(&mut self, setter: &ParamSetter, graphic: bool) {
        use crate::filters::{BandType, Placement, Slope};
        if graphic {
            setter.set_parameter(&self.params.eq_type, EqType::Graphic);
            for (band, param) in self.params.graphic.iter().enumerate() {
                setter.set_parameter(&param.gain, (4.0 * (band as f32 * 0.45).sin()).round());
            }
            return;
        }
        self.params.apply(setter, &self.built_in[1].bands);
        let presence = BandSpec { band_type: BandType::Bell, frequency_hz: 3_000.0, gain_db: 4.0, q: 1.5, slope: Slope::Twelve, dynamics: None };
        presets::write_band(setter, &self.params.bands[2], &presence);
        let air = BandSpec { band_type: BandType::HighShelf, frequency_hz: 10_000.0, gain_db: 3.0, q: 0.7, ..presence };
        presets::write_band(setter, &self.params.bands[3], &air);
        setter.set_parameter(&self.params.bands[3].placement, Placement::Side);
        let mud = BandSpec { band_type: BandType::Bell, frequency_hz: 300.0, gain_db: -5.0, q: 2.0, ..presence };
        presets::write_band(setter, &self.params.bands[4], &mud);
        self.graph.select(1);
    }

    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let params = self.params.clone();
        header(ui, "EQ", &params.ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            self.preset_bar(ui, gui);
            ui.add_space(GROUP_GAP);
            ui.label(RichText::new("EQ").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM))
                .on_hover_text("Parametric: bands you place on the graph. Graphic: 31 fixed sliders, one per third-octave.");
            controls::segmented(ui, &self.params.eq_type, &gui.param_setter(), editor::SELECTED);
        });
    }

    fn preset_bar(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        if let Some(index) = self.preset_bar.show(ui, self.params.as_ref(), gui) {
            self.params.apply(&gui.param_setter(), &self.built_in[index].bands);
            self.status = "Starting point loaded: press LISTEN for suggestions".to_owned();
        }
    }

    /// Listening comparison and the assistant (Suggest | Apply beside it) on the left, snapshots and undo
    /// on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        ui.horizontal(|ui| {
            editor::bypass_button(ui, &self.shared.bypass, self.shared.bypass_gain_db.load(Ordering::Relaxed), "the output's loudness");
            ui.add_space(GROUP_GAP);
            self.assistant(ui, gui);
            controls::segmented(ui, &self.params.assistant_mode, &gui.param_setter(), editor::SELECTED);
            editor::history_controls(ui, &mut self.history, self.params.as_ref(), &self.params.snapshots, gui, editor::SELECTED, |ui| {
                widgets::status_line(ui, &self.status, palette::TEXT_DIM);
            });
        });
    }

    /// The suggested cuts, once the assistant has some.
    fn suggestions(&self) -> Vec<Suggestion> {
        match self.shared.assistant() {
            AssistantState::Done(found) => found,
            _ => Vec::new(),
        }
    }

    /// LISTEN → listening → "N cuts found" with APPLY (all of them) → UNDO. Single cuts are picked in
    /// the card under the graph.
    fn assistant(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let state = self.shared.assistant();
        let parametric = self.params.eq_type.value() == EqType::Parametric;
        let listen_hint = format!("Play the loudest part of the track; the assistant listens for {LISTEN_SECONDS:.0} s and finds resonances, and clashes with a sidechain track");
        let sentence;
        let step = match &state {
            AssistantState::Listening(progress) => {
                sentence = format!("Listening… {:.0} %", progress * 100.0);
                AssistantStep::say(&sentence).listening(*progress)
            }
            _ if self.assistant_undo.can_undo() => AssistantStep::say("Cuts added. UNDO removes them.").button(AssistantButton::Undo, "Remove the bands APPLY added"),
            _ if !parametric => AssistantStep::say("The assistant places bands: switch EQ to Parametric."),
            AssistantState::Done(found) if !found.is_empty() => {
                sentence = format!("{} cuts found: APPLY adds all, or pick below.", found.len());
                AssistantStep::say(&sentence).button(AssistantButton::Apply, "Add every suggested cut as a band")
            }
            AssistantState::Done(_) => AssistantStep::say("Nothing to fix: no resonance or clash worth a band.").button(AssistantButton::Listen, &listen_hint),
            AssistantState::Idle => AssistantStep::say("Play the loudest part, then press LISTEN.").button(AssistantButton::Listen, &listen_hint),
        };
        match widgets::assistant_group(ui, ASSISTANT_WIDTH, step) {
            Some(AssistantButton::Listen) => {
                self.assistant_undo.forget();
                self.shared.request_listen();
            }
            Some(AssistantButton::Apply) => {
                if let AssistantState::Done(found) = state {
                    self.add_cuts(&gui.param_setter(), &found);
                    self.shared.clear_suggestions();
                }
            }
            Some(AssistantButton::Undo) => self.assistant_undo.undo(self.params.as_ref(), gui),
            _ => {}
        }
    }

    fn meter_column(&self, ui: &mut egui::Ui, meters: &crate::analysis::MeterSnapshot, setter: &ParamSetter) {
        let level = |reading: &polish_dsp::loudness::LoudnessReading| (reading.true_peak_dbtp as f32, reading.short_term_lufs as f32);
        widgets::level_card(ui, level(&meters.input), level(&meters.output), &LEVEL_CARD);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.vertical_centered(|ui| {
                Knob::new(&self.params.output_gain, setter, "Output", palette::TEXT_DIM).bipolar().show(ui);
            });
        });
        ui.add_space(GAP);
        card(ui, |ui| {
            section_label(ui, "Processing").on_hover_text(
                "Zero latency: no delay, like analogue EQ (best for single tracks). Linear phase: no phase shift, \
                 adds ~0.17 s latency (the host compensates) and can pre-ring on narrow low bands.",
            );
            controls::dropdown(ui, "processing", &self.params.mode, setter);
        });
    }

    /// In Apply mode the cuts become bands as soon as the analysis finishes; they land in one frame,
    /// so the shared history makes them one undo step.
    fn apply_automatically(&mut self, setter: &ParamSetter) {
        let AssistantState::Done(found) = self.shared.assistant() else {
            return;
        };
        if self.params.eq_type.value() != EqType::Parametric {
            return;
        }
        let added = presets::automatic_bands(&self.params, &found);
        if added.is_empty() {
            return;
        }
        self.assistant_undo.remember(history::capture(self.params.as_ref()), Instant::now());
        for (index, spec) in &added {
            presets::write_band(setter, &self.params.bands[*index], spec);
        }
        self.shared.clear_suggestions();
        let skipped = found.len() - added.len();
        self.status = if skipped == 0 {
            format!("Assistant added {} cuts", added.len())
        } else {
            format!("Assistant added {} cuts; {skipped} more need free bands", added.len())
        };
    }

    /// One chip per suggested cut: click one to add it as a band.
    fn suggestion_list(&mut self, ui: &mut egui::Ui, setter: &ParamSetter, found: &[Suggestion]) {
        let mut chosen: Vec<Suggestion> = Vec::new();
        ui.label(RichText::new("SUGGESTED CUTS: click one to add it").font(theme::bold(size::SMALL)).color(palette::ASSISTANT));
        ui.horizontal_wrapped(|ui| {
            for suggestion in found {
                let reason = match suggestion.reason {
                    Reason::Resonance => "resonance",
                    Reason::Clash => "clash",
                };
                let text = format!("{} {:.0} Hz {:+.1} dB Q {:.1}", reason, suggestion.frequency_hz, suggestion.gain_db, suggestion.q);
                if toggle_button(ui, &text, false, band_color(suggestion.frequency_hz), true).on_hover_text("Add this cut as a band").clicked() {
                    chosen.push(*suggestion);
                }
            }
        });
        if !chosen.is_empty() {
            self.add_cuts(setter, &chosen);
        }
    }

    /// Adds `cuts` as bands, as many as there are free bands.
    fn add_cuts(&mut self, setter: &ParamSetter, cuts: &[Suggestion]) {
        let planned = presets::planned_bands(&self.params, cuts);
        if planned.len() < cuts.len() {
            self.status = "All 12 bands are in use".to_owned();
        }
        self.assistant_undo.remember(history::capture(self.params.as_ref()), Instant::now());
        for (index, spec) in &planned {
            presets::write_band(setter, &self.params.bands[*index], spec);
        }
    }
}

/// The shared preset bar with Polish EQ's starting points; user presets in `~/.local/share/polish/eq/presets/`.
fn preset_bar(built_in: &[BuiltIn]) -> PresetBar {
    editor::preset_bar("eq", built_in.iter().map(|preset| ("Starting points".to_owned(), preset.name.to_owned())), NO_PRESET)
}
