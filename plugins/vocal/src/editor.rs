use crate::analysis::{AssistantState, LevelState, METER_FLOOR_DB, Shared};
use crate::assistant::{self, Measurements};
use crate::dsp::pitch::{self, TracePoint};
use crate::dsp::{MODULES, Module, Register};
use crate::params::{AssistantMode, VocalParams};
use crate::presets::{self, Preset};
use egui::{Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use polish_dsp::distortion::{CLEAN_PERCENT, HEAVY_PERCENT};
use polish_ui::controls::{self, Knob};
use polish_ui::graph::{self, FrequencyAxes, SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB, Shade};
use polish_ui::header::header;
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED, amount_knob, neutral_knob, set};
use polish_ui::history::{self, AssistantUndo, History};
use polish_ui::presets::PresetBar;
use polish_ui::theme::{self, palette, scale_color, size};
use polish_ui::widgets::{self, AssistantButton, AssistantStep, accent_card, card, section_label, stat, toggle_button};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1100.0, 853.0);
/// The toolbar's assistant group: what is left beside bypass, Suggest | Apply and the history controls.
const ASSISTANT_WIDTH: f32 = 380.0;

// Two peak columns (150), spacing (8), the Output knob (84) and the card's margins and border (34),
// plus a few points of slack; any more content and the right margin is gone (2026-11-19).
const SIDE_PANEL_WIDTH: f32 = 280.0;
// 88 since the chip rows got room for arrows and the toolbar a mint assistant box (2026-11-19);
// 64 since the assistant's key line made its longest result one row longer (2026-11-22): that result
// keeps a 14 px bottom margin.
const GRAPH_HEIGHT: f32 = 64.0;
const GRAPH_DB_LINES: [f32; 3] = [-72.0, -36.0, 0.0];
const NO_PRESET: &str = "Default";
const CHIPS_PER_ROW: usize = 6;
const CHIP_HEIGHT: f32 = 36.0;
const CHIP_BORDER: f32 = 2.0;
const CHIP_BORDER_SELECTED: f32 = 3.0;
const ACTIVITY_BAR_HEIGHT: f32 = 3.0;
/// The chip's activity bar is full at this much reduction.
const ACTIVITY_FULL_DB: f32 = 12.0;
/// Per GUI frame, so the activity readout falls back over roughly half a second.
const ACTIVITY_DECAY: f32 = 0.9;
/// "Overdone" lines (RESEARCH.md): sustained compression and noise reduction beyond these.
const COMPRESSION_WARN_DB: f32 = 10.0;
const NOISE_WARN_DB: f32 = 18.0;
/// COMPRESS keeps the level within 2 dB while the voice is within this of Auto Level's −18 dBFS RMS
/// (measured: ±3 dB at 100 %, ±4 dB at 50 %; RESEARCH.md "Part 1.5").
const COMPRESS_LEVEL_WINDOW_DB: f32 = 3.0;
/// The pitch graph shows the last 4 s (the detector reports every 5.3 ms).
const PITCH_GRAPH_POINTS: usize = 750;
const PITCH_GRAPH_HEIGHT: f32 = 96.0;
/// Room for "±120 ct · check key" so the readout never pushes the graph.
const CORRECTION_WIDTH: f32 = 118.0;
/// At least this many semitones high, so a held note doesn't fill the graph.
const PITCH_GRAPH_MIN_SPAN: f32 = 7.0;
const CENTS_PER_SEMITONE: f32 = 100.0;
const KEY_DROPDOWN_WIDTH: f32 = 72.0;
const PITCH_LABEL_WIDTH: f32 = 34.0;
/// Note labels need this much height each; closer lines are labelled every few notes.
const PITCH_LABEL_SPACING: f32 = 12.0;
/// Average correction past half a semitone: the singer isn't near the scale, almost always the wrong
/// key (RESEARCH.md "Part 2").
const CORRECTION_WARN_CENTS: f32 = 50.0;

pub struct VocalEditor {
    params: Arc<VocalParams>,
    shared: Arc<Shared>,
    history: History,
    assistant_undo: AssistantUndo,
    preset_bar: PresetBar,
    presets: Vec<Preset>,
    selected: Module,
    activity: [f32; MODULES.len()],
    seen_profile_version: u32,
    /// The measurements Apply mode already applied, so it applies each listening once.
    applied: Option<Measurements>,
    /// Input gain before the last Auto Level, for RESTORE.
    level_restore: Option<f32>,
    /// Sung and corrected pitch over the last 4 s.
    pitch_history: VecDeque<TracePoint>,
}

impl VocalEditor {
    pub fn new(params: Arc<VocalParams>, shared: Arc<Shared>) -> Self {
        let presets = presets::built_in();
        show_demo_assistant(&shared);
        Self {
            preset_bar: preset_bar(&presets),
            presets,
            params,
            shared,
            history: History::default(),
            assistant_undo: AssistantUndo::default(),
            selected: start_module(),
            activity: [0.0; MODULES.len()],
            seen_profile_version: 0,
            applied: None,
            level_restore: None,
            pitch_history: demo_pitch_history(),
        }
    }
}

/// Debug builds open on `POLISH_START_PANEL=<module>` (e.g. `Noise`, `Reverb`) for screenshots.
fn start_module() -> Module {
    if cfg!(debug_assertions)
        && let Ok(wanted) = std::env::var("POLISH_START_PANEL")
    {
        return MODULES.into_iter().find(|module| module_name(*module).eq_ignore_ascii_case(&wanted)).unwrap_or(Module::Eq);
    }
    Module::Eq
}

/// Debug builds show finished assistant results with `POLISH_VOCAL_DEMO=assistant`, and a voice
/// 9 dB under −18 dBFS with `POLISH_VOCAL_DEMO=level` (for screenshots).
const DEMO_VOICE_LEVEL_DB: f32 = -27.0;
fn show_demo_assistant(shared: &Shared) {
    if polish_ui::editor::demo_mode("VOCAL").is_some_and(|demo| demo == "assistant") {
        *shared.assistant.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = AssistantState::Done(Measurements {
            noise_floor_db: -55.0,
            peak_percentiles_db: [-16.5, -7.6, -4.6],
            low_f0_hz: Some(150.0),
            sibilance_hz: Some(6_900.0),
            tone_offsets_db: [4.0, 2.0, 0.0, -4.0, -6.0, -8.0],
            pitch_classes: [4.0, 0.0, 1.0, 0.0, 2.0, 1.0, 0.0, 3.0, 0.0, 1.0, 0.0, 1.0],
            off_pitch_cents: Some(27.0),
        });
    }
}

/// Debug builds show a sung phrase in the pitch graph with `POLISH_VOCAL_DEMO=pitch` (for screenshots):
/// A3, B3, C#4 sung 30 cents flat with a 6 Hz vibrato, a gap, then E4.
fn demo_pitch_history() -> VecDeque<TracePoint> {
    let mut history = VecDeque::with_capacity(PITCH_GRAPH_POINTS);
    if polish_ui::editor::demo_mode("VOCAL").is_some_and(|demo| demo == "pitch") {
        const HOPS_PER_SECOND: f32 = 187.5;
        for index in 0..PITCH_GRAPH_POINTS {
            let t = index as f32 / HOPS_PER_SECOND;
            let note = match t {
                t if t < 0.9 => 57.0,
                t if t < 1.8 => 59.0,
                t if t < 2.6 => 61.0,
                t if t < 2.9 => f32::NAN,
                _ => 64.0,
            };
            let vibrato = 0.4 * (std::f32::consts::TAU * 6.0 * t).sin();
            history.push_back([note - 0.3 + vibrato, note + 0.8 * vibrato]);
        }
    }
    history
}

fn module_name(module: Module) -> &'static str {
    match module {
        Module::Noise => "Noise",
        Module::Gate => "Gate",
        Module::Breath => "Breath",
        Module::Pitch => "Pitch",
        Module::Eq => "EQ",
        Module::Compressor => "Comp",
        Module::DeEsser => "De-ess",
        Module::Saturation => "Saturate",
        Module::Doubler => "Double",
        Module::Delay => "Delay",
        Module::Reverb => "Reverb",
    }
}

impl Body for VocalEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        let (current, now) = (history::capture(&*self.params), Instant::now());
        self.assistant_undo.observe(&current, now);
        self.history.observe(current, now);
        self.keep_learned_profile();
        self.follow_activity();
        self.follow_pitch();
        self.follow_pitch();
        self.apply_mode(&setter);
        self.apply_auto_level(&setter);
        editor::window(ui, "polish-vocal-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui);
            ui.add_space(ROW_GAP);
            editor::columns(
                ui,
                self,
                SIDE_PANEL_WIDTH,
                |ui, editor| {
                    editor.spectrum(ui);
                    ui.add_space(GAP);
                    editor.module_strip(ui);
                    ui.add_space(GAP);
                    editor.module_card(ui, &setter);
                    ui.add_space(GAP);
                    widgets::assistant_card(ui, |ui| editor.assistant_panel(ui));
                },
                |ui, editor| editor.side_column(ui, &setter),
            );
        });
    }
}

fn gain_knob(ui: &mut egui::Ui, param: &FloatParam, setter: &ParamSetter, label: &str) -> egui::Response {
    Knob::new(param, setter, label, palette::TEXT_DIM).bipolar().show(ui)
}


/// The same Duck parameter shows in the Delay and Reverb cards.
fn duck_knob(ui: &mut egui::Ui, param: &FloatParam, setter: &ParamSetter) {
    amount_knob(ui, param, setter, "Duck").on_hover_text("Echoes (up to −10 dB) and reverb (up to −6 dB) dip while the voice sings and come back between phrases");
}

impl VocalEditor {
    fn on_param(&self, module: Module) -> &BoolParam {
        let p = &self.params;
        match module {
            Module::Noise => &p.noise_on,
            Module::Gate => &p.gate_on,
            Module::Breath => &p.breath_on,
            Module::Pitch => &p.pitch_on,
            Module::Eq => &p.eq_on,
            Module::Compressor => &p.compressor_on,
            Module::DeEsser => &p.deesser_on,
            Module::Saturation => &p.saturation_on,
            Module::Doubler => &p.doubler_on,
            Module::Delay => &p.delay_on,
            Module::Reverb => &p.reverb_on,
        }
    }

    /// A profile learned on the audio thread goes into the persisted parameter, so the project keeps it.
    fn keep_learned_profile(&mut self) {
        let version = self.shared.learned_version.load(Ordering::Relaxed);
        if version == self.seen_profile_version {
            return;
        }
        self.seen_profile_version = version;
        let learned = self.shared.learned_profile.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        *self.params.noise_profile.write().unwrap_or_else(std::sync::PoisonError::into_inner) = learned;
    }

    fn follow_pitch(&mut self) {
        let mut trace = self.shared.pitch_trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.pitch_history.extend(trace.drain(..));
        let excess = self.pitch_history.len().saturating_sub(PITCH_GRAPH_POINTS);
        self.pitch_history.drain(..excess);
    }

    /// Average correction over the voiced points of the graph, cents.
    fn average_correction_cents(&self) -> Option<f32> {
        let corrections: Vec<f32> = self.pitch_history.iter().filter(|[sung, _]| sung.is_finite()).map(|[sung, out]| (out - sung).abs() * CENTS_PER_SEMITONE).collect();
        (!corrections.is_empty()).then(|| corrections.iter().sum::<f32>() / corrections.len() as f32)
    }

    fn follow_activity(&mut self) {
        for (shown, slot) in self.activity.iter_mut().zip(&self.shared.activity) {
            *shown = slot.swap(0.0, Ordering::Relaxed).max(*shown * ACTIVITY_DECAY);
        }
    }

    /// In Apply mode, a finished listening changes the settings once, without a click.
    fn apply_mode(&mut self, setter: &ParamSetter) {
        if self.params.assistant_mode.value() != AssistantMode::Apply {
            return;
        }
        if let AssistantState::Done(measurements) = self.shared.assistant()
            && self.applied.as_ref() != Some(&measurements)
        {
            let (settings, _) = assistant::suggest(&measurements, &self.params.settings());
            self.assistant_undo.remember(history::capture(&*self.params), Instant::now());
            self.params.apply_suggestion(setter, &settings);
            self.applied = Some(measurements);
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Vocal", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            if let Some(index) = self.preset_bar.show(ui, &*self.params, gui) {
                self.params.apply(&gui.param_setter(), &self.presets[index].settings);
            }
        });
    }

    /// Listening comparison and the assistant (Suggest | Apply beside it) on the left, snapshots and undo
    /// on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        ui.horizontal(|ui| {
            editor::bypass_button(ui, &self.shared.bypass, self.shared.bypass_gain_db.load(Ordering::Relaxed), "the processed loudness");
            ui.add_space(GROUP_GAP);
            self.assistant(ui, gui);
            controls::segmented(ui, &self.params.assistant_mode, &gui.param_setter(), SELECTED);
            editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui, SELECTED, |_| {});
        });
    }

    /// LISTEN → listening → "N changes ready" with APPLY → UNDO. The changes themselves are listed in
    /// the card under the module panel.
    fn assistant(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let state = self.shared.assistant();
        let listen_hint = "Play the raw vocal (8 s of singing); the assistant measures it and suggests settings";
        let sentence;
        let step = match &state {
            AssistantState::Listening(share) => {
                sentence = format!("Listening… {:.0} %", share * 100.0);
                AssistantStep::say(&sentence).listening(*share as f32)
            }
            AssistantState::TooQuiet => {
                AssistantStep::say("Heard less than 8 s of singing in a minute. Play the vocal and try again.").warn().button(AssistantButton::Listen, listen_hint)
            }
            AssistantState::Done(_) if self.assistant_undo.can_undo() => {
                AssistantStep::say("Changes applied. UNDO puts the old settings back.").button(AssistantButton::Undo, "Put the settings from before APPLY back")
            }
            AssistantState::Done(measurements) if self.applied.as_ref() == Some(measurements) => {
                AssistantStep::say("Changes applied. LISTEN again for a new take.").button(AssistantButton::Listen, listen_hint)
            }
            AssistantState::Done(measurements) => {
                let (_, notes) = assistant::suggest(measurements, &self.params.settings());
                sentence = format!("{} changes ready, listed below.", notes.len());
                AssistantStep::say(&sentence).button(AssistantButton::Apply, "Set every change listed below")
            }
            AssistantState::Idle => AssistantStep::say("Play 8 s of the raw vocal, then press LISTEN.").button(AssistantButton::Listen, listen_hint),
        };
        match widgets::assistant_group(ui, ASSISTANT_WIDTH, step) {
            Some(AssistantButton::Listen) => {
                self.assistant_undo.forget();
                self.shared.listen_request.store(true, Ordering::Relaxed);
            }
            Some(AssistantButton::Apply) => {
                if let AssistantState::Done(measurements) = state {
                    let (settings, _) = assistant::suggest(&measurements, &self.params.settings());
                    self.assistant_undo.remember(history::capture(&*self.params), Instant::now());
                    self.params.apply_suggestion(&gui.param_setter(), &settings);
                    self.applied = Some(measurements);
                }
            }
            Some(AssistantButton::Undo) => self.assistant_undo.undo(&*self.params, gui),
            _ => {}
        }
    }

    fn spectrum(&self, ui: &mut egui::Ui) {
        let meters = self.shared.meters();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), GRAPH_HEIGHT), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let axes = FrequencyAxes::new(rect.shrink(1.0), SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB);
        graph::draw_spectrum(&painter, &axes, &meters.input_spectrum_db, Shade::Input);
        graph::draw_spectrum(&painter, &axes, &meters.output_spectrum_db, Shade::Output);
        graph::draw_grid(&painter, &axes, &GRAPH_DB_LINES);
        painter.text(
            pos2(rect.right() - 12.0, rect.top() + 10.0),
            Align2::RIGHT_TOP,
            "dark: input · light: output",
            theme::regular(size::SMALL),
            palette::TEXT_DIM,
        );
    }

    /// Modules in signal order, 6 + 5 chips joined by arrows (row one returns to the start of row
    /// two); each chip shows on/off and how hard it is working.
    fn module_strip(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() - widgets::CHAIN_GAP * (CHIPS_PER_ROW - 1) as f32) / CHIPS_PER_ROW as f32;
        let mut chips = Vec::with_capacity(MODULES.len());
        for (row_index, row) in MODULES.chunks(CHIPS_PER_ROW).enumerate() {
            if row_index > 0 {
                ui.add_space(widgets::CHAIN_ROW_GAP);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = widgets::CHAIN_GAP;
                for &module in row {
                    let recording_skips = matches!(module, Module::Noise | Module::Pitch) && self.params.recording.value();
                    let on = self.on_param(module).value() && !recording_skips;
                    let activity = self.activity[module.index()];
                    let response = module_chip(ui, module, module == self.selected, on, activity, width);
                    if response.clicked() {
                        self.selected = module;
                    }
                    chips.push(response.rect);
                }
            });
        }
        widgets::chain_arrows(ui.painter(), &chips);
    }

    fn module_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let module = self.selected;
        let reduction = self.activity[module.index()];
        accent_card(ui, widgets::module_strip(self.on_param(module).value()), |ui| {
            ui.horizontal(|ui| {
                let (title, description) = describe(module);
                controls::panel_title(ui, title, palette::TEXT, description);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| { controls::on_off(ui, self.on_param(module), setter, SELECTED); });
            });
            ui.add_space(8.0);
            ui.horizontal_top(|ui| match module {
                Module::Noise => self.noise_controls(ui, setter, reduction),
                Module::Gate => self.gate_controls(ui, setter, reduction),
                Module::Breath => self.breath_controls(ui, setter, reduction),
                Module::Pitch => self.pitch_controls(ui, setter),
                Module::Eq => self.eq_controls(ui, setter),
                Module::Compressor => self.compressor_controls(ui, setter, reduction),
                Module::DeEsser => self.deesser_controls(ui, setter, reduction),
                Module::Saturation => self.saturation_controls(ui, setter),
                Module::Doubler => self.doubler_controls(ui, setter),
                Module::Delay => self.delay_controls(ui, setter),
                Module::Reverb => self.reverb_controls(ui, setter),
            });
        });
    }

    fn noise_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter, reduction: f32) {
        let p = &*self.params;
        amount_knob(ui, &p.noise_amount_db, setter, "Amount")
            .on_hover_text("Most the noise is turned down. 10–15 dB sounds natural; past 18 dB voices start to sound processed");
        ui.vertical(|ui| {
            section_label(ui, "Noise profile");
            controls::segmented(ui, &p.noise_mode, setter, SELECTED);
            ui.add_space(6.0);
            let learning = self.shared.learning.load(Ordering::Relaxed);
            if toggle_button(ui, if learning { "LEARNING… CLICK TO STOP" } else { "LEARN" }, learning, SELECTED, true)
                .on_hover_text("Play a stretch with only room noise (no singing), click LEARN, then click again to stop")
                .clicked()
            {
                self.shared.learning.store(!learning, Ordering::Relaxed);
            }
            let learned = !p.noise_profile.read().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty();
            ui.label(RichText::new(if learned { "Profile learned (saved with the project)" } else { "No profile yet: Adaptive is used" }).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        });
        reduction_readout(ui, "Reduction", reduction, NOISE_WARN_DB);
        if p.recording.value() {
            ui.label(RichText::new("Off while RECORDING is on").font(theme::regular(size::SMALL)).color(palette::WARN));
        }
    }

    fn gate_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter, reduction: f32) {
        let p = &*self.params;
        neutral_knob(ui, &p.gate_threshold_db, setter, "Threshold").on_hover_text("Between the room noise and the quietest singing");
        amount_knob(ui, &p.gate_range_db, setter, "Range").on_hover_text("How far the pauses are turned down; not to silence, so cuts aren't heard");
        reduction_readout(ui, "Reduction", reduction, f32::MAX);
    }

    fn breath_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter, reduction: f32) {
        let p = &*self.params;
        amount_knob(ui, &p.breath_amount_db, setter, "Amount").on_hover_text("How far breaths between phrases are turned down (6–12 dB is usual; not off)");
        reduction_readout(ui, "Reduction", reduction, f32::MAX);
    }

    fn pitch_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let p = &*self.params;
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width(KEY_DROPDOWN_WIDTH);
                    section_label(ui, "Key");
                    controls::dropdown(ui, "pitch-key", &p.pitch_key, setter);
                });
                ui.vertical(|ui| {
                    section_label(ui, "Style");
                    controls::segmented(ui, &p.pitch_style, setter, SELECTED);
                });
            });
            // Keeps this two-row column as short as the other cards' knob rows (14 pt bottom margin).
            ui.add_space(1.0);
            section_label(ui, "Scale");
            controls::segmented(ui, &p.pitch_scale, setter, SELECTED);
        });
        neutral_knob(ui, &p.pitch_speed_ms, setter, "Speed")
            .on_hover_text("Natural: how fast a note's centre moves to the scale (20 ms is Auto-Tune's default). Hard is always instant");
        ui.vertical(|ui| {
            ui.set_width(CORRECTION_WIDTH);
            let (text, color) = match self.average_correction_cents() {
                Some(cents) if cents > CORRECTION_WARN_CENTS => (format!("±{cents:.0} cents · check key"), palette::WARN),
                Some(cents) => (format!("±{cents:.0} cents"), palette::TEXT),
                None => ("–".to_owned(), palette::TEXT),
            };
            widgets::stat_colored(ui, "Correction", text, color).on_hover_text("Average distance moved over the last 4 s; over 50 cents usually means the key is wrong");
            if p.recording.value() {
                ui.label(RichText::new("Off while RECORDING").font(theme::regular(size::SMALL)).color(palette::WARN));
            }
        });
        self.pitch_graph(ui);
    }

    fn eq_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let p = &*self.params;
        neutral_knob(ui, &p.high_pass_hz, setter, "High-pass").on_hover_text("Removes rumble below the voice; keep it under the lowest sung note");
        gain_knob(ui, &p.body_db, setter, "Body").on_hover_text("Warmth or boxiness, 200–500 Hz");
        neutral_knob(ui, &p.body_hz, setter, "Body freq");
        gain_knob(ui, &p.presence_db, setter, "Presence").on_hover_text("Clarity, the singer's formant at 2.5–3.5 kHz");
        neutral_knob(ui, &p.presence_hz, setter, "Pres. freq");
        gain_knob(ui, &p.air_db, setter, "Air").on_hover_text("Breathy sheen above 10 kHz");
        neutral_knob(ui, &p.air_hz, setter, "Air freq");
        ui.vertical(|ui| {
            section_label(ui, "Air");
            let on = p.dynamic_air.value();
            if toggle_button(ui, "DYNAMIC", on, SELECTED, true)
                .on_hover_text("The air shelf backs off while the de-esser works, so an \"s\" gets no extra brightness")
                .clicked()
            {
                set(setter, &p.dynamic_air, !on);
            }
        });
    }

    fn compressor_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter, reduction: f32) {
        let p = &*self.params;
        Knob::new(&p.compress, setter, "Compress", scale_color(p.compress.unmodulated_normalized_value()))
            .large()
            .show(ui)
            .on_hover_text("One knob: parallel + firmer compression and a −2 dBFS peak limiter, level kept within 2 dB. 0 % leaves it out; the knobs to the right are the detailed compressor before it");
        ui.add_space(12.0);
        neutral_knob(ui, &p.threshold_db, setter, "Threshold");
        amount_knob(ui, &p.ratio, setter, "Ratio").on_hover_text("2–4:1 for most vocals");
        neutral_knob(ui, &p.attack_ms, setter, "Attack").on_hover_text("5 ms catches peaks; 15–30 ms keeps consonants punchy");
        neutral_knob(ui, &p.release_ms, setter, "Release");
        neutral_knob(ui, &p.makeup_db, setter, "Makeup");
        ui.vertical(|ui| {
            reduction_readout(ui, "Gain reduction", reduction, COMPRESSION_WARN_DB);
            self.auto_level_hint(ui);
        });
    }

    fn deesser_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter, reduction: f32) {
        let p = &*self.params;
        neutral_knob(ui, &p.deesser_hz, setter, "Frequency").on_hover_text("Where the \"s\" sounds are: lower voices 5 kHz, higher voices 7–8 kHz");
        amount_knob(ui, &p.deesser_range_db, setter, "Range").on_hover_text("Most the \"s\" is turned down (3–8 dB is usual)");
        reduction_readout(ui, "Reduction", reduction, f32::MAX);
    }

    fn saturation_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let p = &*self.params;
        ui.vertical(|ui| {
            section_label(ui, "Style");
            controls::segmented(ui, &p.saturation_style, setter, SELECTED);
        });
        amount_knob(ui, &p.drive, setter, "Drive");
        amount_knob(ui, &p.saturation_mix, setter, "Mix");
        let percent = self.shared.saturation_percent.load(Ordering::Relaxed) as f64;
        let (verdict, color) = match percent {
            x if x < CLEAN_PERCENT => ("clean", palette::TEXT),
            x if x < HEAVY_PERCENT => ("warm", palette::TEXT),
            _ => ("heavy", palette::WARN),
        };
        ui.vertical(|ui| {
            widgets::stat_colored(ui, "Distortion", format!("{percent:.2} % · {verdict}"), color)
                .on_hover_text("Multitone distortion of these settings: under 1 % is clean colour, over 3 % is deliberate grit");
        });
    }

    fn doubler_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let p = &*self.params;
        amount_knob(ui, &p.doubler_amount, setter, "Amount").on_hover_text("Level of the two extra voices");
        amount_knob(ui, &p.doubler_width, setter, "Width").on_hover_text("0 % keeps the voices in the middle, 100 % one each side");
    }

    fn delay_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let p = &*self.params;
        ui.vertical(|ui| {
            section_label(ui, "Time (host tempo)");
            controls::dropdown(ui, "delay-note", &p.delay_note, setter);
        });
        amount_knob(ui, &p.delay_feedback, setter, "Feedback");
        neutral_knob(ui, &p.delay_level_db, setter, "Level");
        duck_knob(ui, &p.duck, setter);
    }

    fn reverb_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let p = &*self.params;
        ui.vertical(|ui| {
            section_label(ui, "Space");
            controls::segmented(ui, &p.reverb_space, setter, SELECTED);
        });
        amount_knob(ui, &p.reverb_decay_s, setter, "Decay").on_hover_text("Plate 1–2 s for most vocals; rooms under 1 s");
        neutral_knob(ui, &p.reverb_pre_delay_ms, setter, "Pre-delay").on_hover_text("10–40 ms keeps the words ahead of the reverb");
        neutral_knob(ui, &p.reverb_level_db, setter, "Level");
        duck_knob(ui, &p.duck, setter);
    }

    /// The last 4 s: sung pitch (dim) and corrected pitch (green) over the scale's notes, filling the
    /// rest of the card's row.
    fn pitch_graph(&self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), PITCH_GRAPH_HEIGHT), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(6), palette::BACKGROUND);
        let voiced = self.pitch_history.iter().flatten().filter(|midi| midi.is_finite());
        let (low, high) = voiced.fold((f32::MAX, f32::MIN), |(low, high), &midi| (low.min(midi), high.max(midi)));
        if low > high {
            painter.text(rect.center(), Align2::CENTER_CENTER, "Sing to see the pitch", theme::regular(size::SMALL), palette::TEXT_DIM);
            return;
        }
        let middle = 0.5 * (low + high);
        let half_span = (0.5 * (high - low) + 1.0).max(0.5 * PITCH_GRAPH_MIN_SPAN);
        let (bottom, top) = (middle - half_span, middle + half_span);
        let y = |midi: f32| rect.bottom() - (midi - bottom) / (top - bottom) * rect.height();
        let (key, scale) = (self.params.pitch_key.value(), self.params.pitch_scale.value());
        let notes: Vec<i64> = ((bottom.ceil() as i64)..=(top.floor() as i64)).filter(|&note| scale.contains(key, note)).collect();
        // Scale notes are 1–2 semitones apart: label every n-th line so the names never overlap.
        let label_every = (PITCH_LABEL_SPACING * notes.len() as f32 / rect.height()).ceil().max(1.0) as usize;
        for (index, &note) in notes.iter().enumerate() {
            let line_y = y(note as f32);
            painter.line_segment([pos2(rect.left() + PITCH_LABEL_WIDTH, line_y), pos2(rect.right(), line_y)], Stroke::new(1.0, palette::CARD_BORDER));
            if index % label_every == 0 {
                painter.text(pos2(rect.left() + 6.0, line_y), Align2::LEFT_CENTER, pitch::note_name(note), theme::regular(size::SMALL), palette::TEXT_DIM);
            }
        }
        let x = |index: usize| rect.left() + PITCH_LABEL_WIDTH + (rect.width() - PITCH_LABEL_WIDTH) * index as f32 / (PITCH_GRAPH_POINTS - 1) as f32;
        let offset = PITCH_GRAPH_POINTS - self.pitch_history.len();
        for (channel, stroke) in [(0, Stroke::new(1.5, palette::TEXT_DIM)), (1, Stroke::new(2.0, theme::family::TURQUOISE))] {
            let mut line: Vec<egui::Pos2> = Vec::new();
            for (index, point) in self.pitch_history.iter().enumerate() {
                if point[channel].is_finite() {
                    line.push(pos2(x(offset + index), y(point[channel])));
                } else if !line.is_empty() {
                    painter.add(egui::Shape::line(std::mem::take(&mut line), stroke));
                }
            }
            painter.add(egui::Shape::line(line, stroke));
        }
    }

    fn side_column(&mut self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let meters = self.shared.meters();
        editor::level_card(ui, (meters.input_peak_db, meters.input_rms_db), (meters.output_peak_db, meters.output_rms_db), METER_FLOOR_DB);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.horizontal_top(|ui| {
                Knob::new(&self.params.output_db, setter, "Output", palette::TEXT_DIM).bipolar().show(ui);
                self.recording_switch(ui, setter);
            });
        });
        ui.add_space(GAP);
        card(ui, |ui| self.voice_panel(ui, setter));
    }

    /// The singer's register and the input level (Auto Level with one-click restore).
    fn voice_panel(&mut self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let p = &self.params;
        section_label(ui, "Voice");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let current = p.register.value();
            for register in [Register::Male, Register::Neutral, Register::Female] {
                let label = format!("{register:?}");
                let clicked = toggle_button(ui, &label, register == current, SELECTED, true)
                    .on_hover_text("Moves the high-pass, body, presence and de-esser frequencies to this range")
                    .clicked();
                if clicked {
                    apply_register(p, setter, register);
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            Knob::new(&p.input_db, setter, "Input", palette::TEXT_DIM).bipolar().show(ui).on_hover_text("Gain before everything; Auto Level sets it");
            ui.vertical(|ui| {
                let state = *self.shared.auto_level.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let listening = matches!(state, LevelState::Listening(_));
                if toggle_button(ui, "AUTO LEVEL", listening, SELECTED, !listening)
                    .on_hover_text("Play 10 s of the vocal: sets Input so the voice sits at −18 dBFS RMS, where the presets and COMPRESS expect it")
                    .clicked()
                {
                    self.shared.level_request.store(true, Ordering::Relaxed);
                }
                let small = |text: String, color: Color32| RichText::new(text).font(theme::regular(size::SMALL)).color(color);
                match state {
                    LevelState::Listening(share) => {
                        ui.label(small(format!("Listening… {:.0} %", share * 100.0), palette::TEXT_DIM));
                    }
                    LevelState::TooQuiet => {
                        ui.label(small("No voice heard in a minute".into(), palette::WARN));
                    }
                    LevelState::Idle | LevelState::Done(_) => {}
                }
                if let Some(previous) = self.level_restore
                    && toggle_button(ui, &format!("RESTORE {previous:+.1} dB"), false, SELECTED, true).clicked()
                {
                    set(setter, &p.input_db, previous);
                    self.level_restore = None;
                }
            });
        });
    }

    /// Next to the gain reduction: suggests Auto Level when COMPRESS is up and the voice is off −18 dBFS.
    fn auto_level_hint(&self, ui: &mut egui::Ui) {
        let demo = polish_ui::editor::demo_mode("VOCAL").is_some_and(|demo| demo == "level");
        let voice_db = if demo { DEMO_VOICE_LEVEL_DB } else { self.shared.voice_level_db.load(Ordering::Relaxed) };
        let target = crate::assistant::LEVEL_TARGET_DB as f32;
        if (self.params.compress.value() > 0.0 || demo) && voice_db.is_finite() && (voice_db - target).abs() > COMPRESS_LEVEL_WINDOW_DB {
            let text = format!("Voice at {voice_db:.0} dBFS: run AUTO LEVEL so COMPRESS keeps your level");
            ui.label(RichText::new(text).font(theme::regular(size::SMALL)).color(palette::WARN));
        }
    }

    /// A finished Auto Level sets the input gain once and keeps the old value for RESTORE.
    fn apply_auto_level(&mut self, setter: &ParamSetter) {
        let mut state = self.shared.auto_level.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let LevelState::Done(gain_db) = *state {
            self.level_restore = Some(self.params.input_db.value());
            set(setter, &self.params.input_db, gain_db as f32);
            *state = LevelState::Idle;
        }
    }

    /// RECORDING for tracking (no latency), with the latency the host is told.
    fn recording_switch(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let recording = self.params.recording.value();
        ui.vertical(|ui| {
            if toggle_button(ui, "RECORDING", recording, SELECTED, true)
                .on_hover_text("No latency for singing through the plugin: noise reduction and pitch correction off, saturation without oversampling")
                .clicked()
            {
                setter.begin_set_parameter(&self.params.recording);
                setter.set_parameter(&self.params.recording, !recording);
                setter.end_set_parameter(&self.params.recording);
            }
            stat(ui, "Latency", format!("{:.1} ms", self.shared.latency_ms.load(Ordering::Relaxed)));
        });
        if recording {
            ui.label(RichText::new("For tracking; turn off when mixing.").font(theme::regular(size::SMALL)).color(palette::WARN));
        }
    }

    /// What the assistant heard and would change, in two columns; LISTEN and APPLY are in the toolbar.
    fn assistant_panel(&mut self, ui: &mut egui::Ui) {
        let state = self.shared.assistant();
        let small = |text: String, color: Color32| RichText::new(text).font(theme::regular(size::SMALL)).color(color);
        let AssistantState::Done(measurements) = &state else {
            // Titled by what it holds, so "ASSISTANT" appears once (in the toolbar group).
            ui.horizontal(|ui| {
                ui.label(RichText::new("NO SUGGESTIONS YET").font(theme::bold(size::SMALL)).color(palette::ASSISTANT));
                ui.label(small("Suggested changes show here after LISTEN.".into(), palette::TEXT_DIM));
            });
            return;
        };
        let (_, notes) = assistant::suggest(measurements, &self.params.settings());
        let title = match (self.applied.as_ref() == Some(measurements), notes.len()) {
            (true, _) => "CHANGES APPLIED".to_owned(),
            (false, 1) => "1 CHANGE READY".to_owned(),
            (false, count) => format!("{count} CHANGES READY"),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).font(theme::bold(size::SMALL)).color(palette::ASSISTANT));
            ui.add_space(8.0);
            ui.label(small(format!("Level spread aim {:.0} dB · tone compared with a speech balance", assistant::TARGET_SPREAD_DB), palette::TEXT_DIM));
        });
        ui.add_space(4.0);
        let half = notes.len().div_ceil(2);
        ui.columns(2, |columns| {
            for (column, notes) in columns.iter_mut().zip(notes.chunks(half.max(1))) {
                for note in notes {
                    column.label(RichText::new(format!("· {note}")).font(theme::regular(size::SMALL)).color(palette::TEXT));
                }
            }
        });
    }
}

/// A register chosen by hand moves its frequencies; one chosen by the assistant or a preset doesn't.
fn apply_register(params: &VocalParams, setter: &ParamSetter, register: Register) {
    let f = register.frequencies();
    set(setter, &params.register, register);
    set(setter, &params.high_pass_hz, f.high_pass_hz as f32);
    set(setter, &params.body_hz, f.body_hz as f32);
    set(setter, &params.presence_hz, f.presence_hz as f32);
    set(setter, &params.deesser_hz, f.deesser_hz as f32);
}

fn describe(module: Module) -> (&'static str, &'static str) {
    match module {
        Module::Noise => ("NOISE REDUCTION", "Turns down steady hiss and hum between and under the words."),
        Module::Gate => ("GATE", "Turns the pauses down so room noise doesn't build up."),
        Module::Breath => ("BREATH CONTROL", "Turns breaths between phrases down, not off."),
        Module::Pitch => ("PITCH", "Pulls each note to the nearest note of the key; formants stay."),
        Module::Eq => ("EQ", "High-pass for rumble, then body, presence and air."),
        Module::Compressor => ("COMPRESSOR", "Evens out loud and quiet words."),
        Module::DeEsser => ("DE-ESSER", "Tames sharp \"s\" and \"t\" sounds."),
        Module::Saturation => ("SATURATION", "Tube or tape warmth (2× oversampled)."),
        Module::Doubler => ("DOUBLER", "Two drifting copies, like a second take, for width."),
        Module::Delay => ("DELAY", "Echoes in time with the song, darker each repeat."),
        Module::Reverb => ("REVERB", "The space around the voice (Polish Reverb's engine)."),
    }
}

fn reduction_readout(ui: &mut egui::Ui, name: &str, reduction_db: f32, warn_db: f32) {
    ui.vertical(|ui| {
        let color = if reduction_db > warn_db { palette::WARN } else { palette::TEXT };
        let text = if reduction_db > warn_db { format!("{reduction_db:.1} dB · a lot") } else { format!("{reduction_db:.1} dB") };
        widgets::stat_colored(ui, name, text, color);
    });
}

fn module_chip(ui: &mut egui::Ui, module: Module, selected: bool, on: bool, activity_db: f32, width: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, CHIP_HEIGHT), Sense::click());
    let painter = ui.painter();
    let (fill, border) = if selected { (palette::RAISED, palette::TEXT) } else { (palette::CARD, palette::CARD_BORDER) };
    let stroke_width = if selected { CHIP_BORDER_SELECTED } else { CHIP_BORDER };
    painter.rect(rect, CornerRadius::same(8), fill, Stroke::new(stroke_width, border), egui::StrokeKind::Inside);
    let dot = pos2(rect.left() + 14.0, rect.center().y);
    if on {
        painter.circle_filled(dot, 4.5, palette::TEXT);
    } else {
        painter.circle_stroke(dot, 4.0, Stroke::new(1.5, palette::TEXT_DIM));
    }
    let text_color = if on { palette::TEXT } else { palette::TEXT_DIM };
    painter.text(pos2(dot.x + 12.0, dot.y), Align2::LEFT_CENTER, module_name(module), theme::bold(size::BODY), text_color);
    if on && activity_db > 0.05 {
        let share = (activity_db / ACTIVITY_FULL_DB).clamp(0.0, 1.0);
        let inner = rect.shrink(stroke_width + 2.0);
        let bar = Rect::from_min_max(pos2(inner.left(), inner.bottom() - ACTIVITY_BAR_HEIGHT), pos2(inner.left() + inner.width() * share, inner.bottom()));
        painter.rect_filled(bar, CornerRadius::same(1), scale_color(share));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if on { "On" } else { "Off: click, then ON in its panel" })
}

/// The shared preset bar with Vocal's presets; user presets in `~/.local/share/polish/vocal/presets/`.
fn preset_bar(built_in: &[Preset]) -> PresetBar {
    editor::preset_bar("vocal", built_in.iter().map(|preset| (preset.group.to_owned(), preset.name.to_owned())), NO_PRESET)
}
