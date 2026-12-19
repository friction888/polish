use crate::MasteringParams;
use crate::analysis::SharedMeters;
use crate::assistant_panel::{self, AssistantPanelState};
use crate::assistant_worker::AssistantControl;
use crate::character_panel;
use crate::compare::CompareControl;
use crate::controls::{self, Knob};
use crate::dynamics_panel;
use crate::equalizer_panel::{self, EqualizerPanelState};
use crate::exciter_imager_panel;
use crate::gain_reduction::{self, GainReductionMeters};
use crate::history::{self, History};
use crate::match_eq_panel::{self, MatchEqPanelState};
use crate::match_worker::LearnControl;
use crate::preset_bar::PresetBar;
use crate::render_file::RenderJob;
use crate::spectral_curves::SpectralCurves;
use crate::theme::{self, module_color, module_color_dim, size};
use egui::{Align2, Color32, CornerRadius, RichText, Sense, Stroke, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use polish_dsp::loudness::SILENCE_LUFS;
use polish_ui::editor::{self, Body, GAP, ROW_GAP};
use polish_ui::header::header;
use polish_ui::widgets::{LevelCard, MeterScale};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub(crate) use crate::theme::palette;
pub(crate) use polish_ui::widgets::{self, card, gain_reduction_bar, section_label, toggle_button};

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1180.0, 876.0);

const STREAMING_TARGET_LUFS: f64 = -14.0;
const METER_TOP_DB: f64 = 0.0;
const LOUDNESS_METER: MeterScale = MeterScale {
    bottom_db: SILENCE_LUFS,
    top_db: METER_TOP_DB,
    target_db: Some(STREAMING_TARGET_LUFS),
    ceiling_db: None,
};
const TRUE_PEAK_CEILING_DBTP: f32 = -1.0;
const LEVEL_CARD: LevelCard = LevelCard {
    caption: "numbers: true peak\nbars: short-term LUFS",
    floor_db: SILENCE_LUFS as f32,
    peak_ceiling_db: TRUE_PEAK_CEILING_DBTP,
    scale: &LOUDNESS_METER,
};
const READOUT_HEIGHT: f32 = 20.0;
const PLR_WARN_DB: f64 = 8.0;
const PLR_FAIL_DB: f64 = 6.0;
const SIDE_PANEL_WIDTH: f32 = 260.0;
/// Module chip outlines: bold, as in the reference designs, heavier on the open module.
const CHIP_BORDER: f32 = 2.0;
const CHIP_BORDER_SELECTED: f32 = 3.0;
const CHIPS_PER_ROW: usize = 6;
const CHIP_HEIGHT: f32 = 36.0;
/// Per GUI frame, so the gain-reduction readout falls back over roughly half a second.
const GAIN_REDUCTION_DISPLAY_DECAY: f32 = 0.9;
/// Panel name for the assistant, opened from the toolbar (LISTEN, DETAILS) rather than the chain strip.
const ASSISTANT: &str = "Assistant";

/// Modules in signal-chain order; shown as the chain strip.
const MODULE_CHAIN: [&str; 12] = [
    "Match EQ",
    "Spectral",
    "Equalizer",
    "Dynamic EQ",
    "Dynamics",
    "Vintage",
    "Impact",
    "Low End",
    "Tape",
    "Exciter",
    "Imager",
    "Maximizer",
];

pub struct PolishEditor {
    params: Arc<MasteringParams>,
    meters: Arc<SharedMeters>,
    gain_reduction: Arc<GainReductionMeters>,
    spectral_curves: Arc<SpectralCurves>,
    learn: Arc<LearnControl>,
    assistant: Arc<AssistantControl>,
    assistant_panel: AssistantPanelState,
    compare: Arc<CompareControl>,
    history: History,
    shown: ShownGainReduction,
    selected_module: &'static str,
    equalizer_panel: EqualizerPanelState,
    match_eq_panel: MatchEqPanelState,
    preset_bar: PresetBar,
    render_job: Arc<RenderJob>,
}

impl PolishEditor {
    pub fn new(
        params: Arc<MasteringParams>,
        meters: Arc<SharedMeters>,
        gain_reduction: Arc<GainReductionMeters>,
        spectral_curves: Arc<SpectralCurves>,
        learn: Arc<LearnControl>,
        assistant: Arc<AssistantControl>,
        compare: Arc<CompareControl>,
    ) -> Self {
        Self {
            params,
            meters,
            gain_reduction,
            spectral_curves,
            learn,
            assistant_panel: AssistantPanelState::new(&assistant),
            assistant,
            compare,
            history: History::default(),
            shown: ShownGainReduction::default(),
            selected_module: start_panel(),
            equalizer_panel: EqualizerPanelState::default(),
            match_eq_panel: MatchEqPanelState::default(),
            preset_bar: PresetBar::default(),
            render_job: Arc::default(),
        }
    }
}

impl Body for PolishEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.meters.editor_open
    }

    fn opened(&mut self, _gui: &GuiContext) {
        if editor::demo_mode("MASTERING").is_some() {
            assistant_panel::load_demo_result(&self.params);
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, gui_context: &GuiContext) {
        let setter = gui_context.param_setter();
        let meters = self.meters.snapshot();
        self.shown.update(&self.gain_reduction);
        let current = history::capture(&self.params);
        assistant_panel::sync(&mut self.assistant_panel, &self.params, &setter, &self.assistant, &current);
        self.history.observe(current, Instant::now());
        editor::window(ui, "polish-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui_context);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui_context);
            ui.add_space(ROW_GAP);
            editor::columns(
                ui,
                self,
                SIDE_PANEL_WIDTH,
                |ui, editor| {
                    module_chain(ui, &mut editor.selected_module);
                    ui.add_space(GAP);
                    editor.module_panel(ui, &setter, &meters);
                },
                |ui, editor| editor.meter_panel(ui, &meters, &setter),
            );
        });
    }
}

/// Gain reduction as drawn: jumps up to new peaks, falls back smoothly.
#[derive(Default)]
struct ShownGainReduction {
    maximizer: f32,
    dynamics: [f32; polish_dsp::crossover::BAND_COUNT],
    dynamic_eq: [f32; polish_dsp::dynamic_eq::BAND_COUNT],
    vintage_comp: f32,
    vintage_limiter: f32,
}

impl ShownGainReduction {
    fn update(&mut self, meters: &GainReductionMeters) {
        let follow = |shown: &mut f32, meter| {
            *shown = gain_reduction::take(meter).max(*shown * GAIN_REDUCTION_DISPLAY_DECAY);
        };
        follow(&mut self.maximizer, &meters.maximizer);
        follow(&mut self.vintage_comp, &meters.vintage_comp);
        follow(&mut self.vintage_limiter, &meters.vintage_limiter);
        for (shown, meter) in self.dynamics.iter_mut().zip(&meters.dynamics) {
            follow(shown, meter);
        }
        for (shown, meter) in self.dynamic_eq.iter_mut().zip(&meters.dynamic_eq) {
            follow(shown, meter);
        }
    }
}

impl PolishEditor {
    fn module_panel(&mut self, ui: &mut egui::Ui, setter: &ParamSetter, meters: &crate::analysis::MeterSnapshot) {
        match self.selected_module {
            ASSISTANT => assistant_panel::show(ui, &self.params, setter),
            "Match EQ" => match_eq_panel::show(ui, &mut self.match_eq_panel, &self.params.match_eq, setter, &self.learn),
            "Equalizer" => equalizer_panel::show(
                ui,
                &mut self.equalizer_panel,
                &self.params.equalizer_bands,
                setter,
                (&meters.input_spectrum_db, &meters.output_spectrum_db),
                self.meters.sample_rate(),
            ),
            "Dynamic EQ" => {
                dynamics_panel::show_dynamic_eq(ui, &self.params.dynamic_eq_bands, setter, &self.shown.dynamic_eq)
            }
            "Dynamics" => dynamics_panel::show_dynamics(ui, &self.params.dynamics, setter, &self.shown.dynamics),
            "Spectral" => character_panel::show_spectral(ui, &self.params.spectral, setter, &self.spectral_curves.read()),
            "Vintage" => character_panel::show_vintage(
                ui,
                &self.params.character,
                setter,
                [self.shown.vintage_comp, self.shown.vintage_limiter],
            ),
            "Impact" => character_panel::show_impact(ui, &self.params.character, setter),
            "Low End" => character_panel::show_low_end(ui, &self.params.character, setter),
            "Tape" => character_panel::show_tape(ui, &self.params.character, setter),
            "Exciter" => exciter_imager_panel::show_exciter(ui, &self.params.exciter, setter),
            "Imager" => exciter_imager_panel::show_imager(ui, &self.params.imager, setter, meters.output_correlation),
            _ => self.maximizer_panel(ui, setter),
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, gui_context: &GuiContext) {
        header(ui, "Mastering", &self.params.ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            self.preset_bar.show(ui, &self.params, gui_context);
            ui.add_space(editor::GROUP_GAP);
            ui.label(RichText::new("QUALITY").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM))
                .on_hover_text("Eco: less CPU while mixing (sample-peak limiting, no exciter oversampling). Bounces always use High.");
            controls::segmented(ui, &self.params.quality, &gui_context.param_setter(), editor::SELECTED);
        });
    }

    /// Listening comparisons and the assistant on the left, snapshots and undo on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui_context: &GuiContext) {
        ui.horizontal(|ui| {
            editor::bypass_button(ui, &self.compare.bypass, self.compare.bypass_gain_db(), "the master's loudness");
            let listening = self.compare.listen_to_reference.load(Ordering::Relaxed);
            let ready = self.compare.reference_ready();
            let reference = toggle_button(ui, "REFERENCE", listening, module_color("Match EQ"), ready)
                .on_hover_text("Hear the first ticked Match EQ reference, at the master's loudness")
                .on_disabled_hover_text(self.compare.status());
            if reference.clicked() {
                self.compare.listen_to_reference.store(!listening, Ordering::Relaxed);
            }
            ui.add_space(editor::GROUP_GAP);
            if assistant_panel::toolbar_group(ui, &mut self.assistant_panel, &self.params, gui_context, &self.assistant) {
                self.selected_module = ASSISTANT;
            }
            let open = self.selected_module == ASSISTANT;
            if toggle_button(ui, "DETAILS", open, module_color(ASSISTANT), true)
                .on_hover_text("The assistant's settings, macros and last result")
                .clicked()
            {
                self.selected_module = ASSISTANT;
            }


            editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui_context, editor::SELECTED, |ui| {
                widgets::status_line(ui, &self.render_job.status(), palette::TEXT_DIM);
            });
        });
    }

    fn maximizer_panel(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let color = module_color("Maximizer");
        module_card(ui, "Maximizer", |ui| {
            controls::panel_title(ui, "MAXIMIZER", color, "Lookahead true-peak limiter: sets final loudness and the ceiling.");
            ui.add_space(14.0);
            let params = &self.params;
            ui.horizontal_top(|ui| {
                Knob::new(&params.maximizer_gain, setter, "Gain", color).large().show(ui);
                ui.add_space(8.0);
                Knob::new(&params.maximizer_ceiling, setter, "Ceiling", color).large().show(ui);
                ui.add_space(8.0);
                Knob::new(&params.maximizer_release, setter, "Release", color).show(ui);
            });
            ui.add_space(14.0);
            section_label(ui, "Character");
            controls::segmented(ui, &params.maximizer_character, setter, color);
            ui.add_space(16.0);
            section_label(ui, "Gain reduction");
            gain_reduction_bar(ui, self.shown.maximizer, color);
        });
    }

    fn meter_panel(&self, ui: &mut egui::Ui, meters: &crate::analysis::MeterSnapshot, setter: &ParamSetter) {
        let level = |reading: &polish_dsp::loudness::LoudnessReading| (reading.true_peak_dbtp as f32, reading.short_term_lufs as f32);
        widgets::level_card(ui, level(&meters.input), level(&meters.output), &LEVEL_CARD);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                section_label(ui, "Loudness");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_button(ui, "RESET METERS", false, palette::TEXT, true).clicked() {
                        self.meters.request_reset();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(format_lufs(meters.output.short_term_lufs)).font(theme::extra_bold(size::READOUT)).color(palette::TEXT));
                ui.label(
                    RichText::new(format!("LUFS SHORT-TERM\ntarget {STREAMING_TARGET_LUFS:.0}"))
                        .font(theme::regular(size::SMALL))
                        .color(palette::TEXT_DIM),
                );
            });
            readout(ui, "Integrated", format_lufs(meters.output.integrated_lufs) + " LUFS", palette::TEXT);
            readout(ui, "Momentary", format_lufs(meters.output.momentary_lufs) + " LUFS", palette::TEXT);
            readout(ui, "Range", format!("{:.1} LU", meters.output.range_lu), palette::TEXT);
            let (plr, plr_color) = peak_to_loudness(meters.output.true_peak_dbtp, meters.output.integrated_lufs);
            readout(ui, "PLR", plr, plr_color)
                .on_hover_text("Peak-to-loudness ratio: how much punch is left. Amber below 8 dB, red below 6 dB means over-limited");
        });

        ui.add_space(GAP);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                Knob::new(&self.params.output_gain, setter, "Output gain", palette::TEXT_DIM).bipolar().show(ui);
                let rendering = self.render_job.is_running();
                let render = toggle_button(ui, if rendering { "RENDERING…" } else { "RENDER FILE…" }, false, palette::TEXT, !rendering)
                    .on_hover_text("Master an audio file with the current settings and save it as WAV or FLAC");
                if render.clicked() {
                    self.render_job.start(self.params.settings());
                }
            });
        });
    }
}

/// The panel shown when the editor opens. Debug builds accept `POLISH_START_PANEL=<module>` so
/// every panel can be screenshotted without clicking.
fn start_panel() -> &'static str {
    const DEFAULT: &str = "Equalizer";
    if cfg!(debug_assertions)
        && let Ok(wanted) = std::env::var("POLISH_START_PANEL")
    {
        return MODULE_CHAIN.into_iter().chain([ASSISTANT]).find(|name| *name == wanted).unwrap_or(DEFAULT);
    }
    DEFAULT
}

/// A card with a strip of the module's colour along its top edge.
pub(crate) fn module_card(ui: &mut egui::Ui, module: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    if module == ASSISTANT {
        widgets::assistant_card(ui, add_contents);
    } else {
        widgets::accent_card(ui, module_color(module), add_contents);
    }
}

/// Chain strip in signal order, as a grid of equal chips joined by arrows; each carries its module's colour.
fn module_chain(ui: &mut egui::Ui, selected_module: &mut &'static str) {
    let width = (ui.available_width() - widgets::CHAIN_GAP * (CHIPS_PER_ROW - 1) as f32) / CHIPS_PER_ROW as f32;
    let mut chips = Vec::with_capacity(MODULE_CHAIN.len());
    for (row_index, row) in MODULE_CHAIN.chunks(CHIPS_PER_ROW).enumerate() {
        if row_index > 0 {
            ui.add_space(widgets::CHAIN_ROW_GAP);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = widgets::CHAIN_GAP;
            for &name in row {
                let response = module_chip(ui, name, name == *selected_module, width);
                if response.clicked() {
                    *selected_module = name;
                }
                chips.push(response.rect);
            }
        });
    }
    widgets::chain_arrows(ui.painter(), &chips);
}

fn module_chip(ui: &mut egui::Ui, name: &str, selected: bool, width: f32) -> egui::Response {
    let color = module_color(name);
    let (fill, border) = if selected {
        (module_color_dim(name), color)
    } else {
        (palette::CARD, theme::mix(color, palette::CARD, 0.6))
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, CHIP_HEIGHT), Sense::click());
    let stroke_width = if selected { CHIP_BORDER_SELECTED } else { CHIP_BORDER };
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(8), fill, Stroke::new(stroke_width, border), egui::StrokeKind::Inside);
    let dot = pos2(rect.left() + 16.0, rect.center().y);
    painter.circle_filled(dot, 4.5, color);
    painter.text(pos2(dot.x + 12.0, dot.y), Align2::LEFT_CENTER, name, theme::bold(size::BODY), palette::TEXT);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// True peak minus integrated loudness, coloured by the over-limiting floors in TUNING_RESEARCH.md
/// (heuristic: listeners and engineers judge crushing by the result's crest, not the reduction).
fn peak_to_loudness(true_peak_dbtp: f64, integrated_lufs: f64) -> (String, Color32) {
    if integrated_lufs <= SILENCE_LUFS || true_peak_dbtp <= SILENCE_LUFS {
        return ("–".to_owned(), palette::TEXT);
    }
    let plr = true_peak_dbtp - integrated_lufs;
    let color = if plr < PLR_FAIL_DB {
        palette::OVER_TEXT
    } else if plr < PLR_WARN_DB {
        palette::WARN
    } else {
        palette::TEXT
    };
    (format!("{plr:.1} dB"), color)
}

/// Caption on the left, value right-aligned, one fixed-height row (Polish Analyzer's readout rows).
fn readout(ui: &mut egui::Ui, name: &str, value: String, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), READOUT_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.text(rect.left_center(), Align2::LEFT_CENTER, name.to_uppercase(), theme::regular(size::SMALL), palette::TEXT_DIM);
    painter.text(rect.right_center(), Align2::RIGHT_CENTER, value, theme::bold(size::SMALL + 1.0), color);
    response
}

fn format_lufs(lufs: f64) -> String {
    if lufs <= SILENCE_LUFS { "–∞".to_owned() } else { format!("{lufs:.1}") }
}

