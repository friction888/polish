use crate::analysis::{METER_FLOOR_DB, MeterSnapshot, Shared};
use crate::assistant::{self, Verdict};
use crate::dsp::measure::{self, Module, Mono};
use crate::dsp::{Lfo, Settings};
use crate::params::ModulationParams;
use crate::presets::BUILT_IN;
use egui::{Align2, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use polish_ui::controls::{self, Knob};
use polish_ui::graph::{self, FrequencyAxes, Memo, SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB, Shade};
use polish_ui::header::header;
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED, amount_knob, neutral_knob, set};
use polish_ui::history::{self, AssistantUndo, History};
use polish_ui::presets::PresetBar;
use polish_ui::theme::{self, palette, scale_color, size};
use polish_ui::widgets::{self, ASSISTANT_GROUP_WIDTH, AssistantButton, AssistantStep, CHAIN_GAP, accent_card, card, section_label};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1210.0, 786.0);

// Two fixed peak columns (150) plus the card frame (34) and a little slack (Polish Dynamics).
const SIDE_PANEL_WIDTH: f32 = 190.0;
const GRAPH_HEIGHT: f32 = 230.0;
/// The response curve's own dB scale (the spectrum behind it keeps the family's −90…0).
const RESPONSE_BOTTOM_DB: f32 = -30.0;
const RESPONSE_TOP_DB: f32 = 12.0;
const RESPONSE_LINES_DB: [f32; 3] = [-24.0, -12.0, 0.0];
const RESPONSE_POINTS: usize = 480;
/// The response curve is averaged over ±SMOOTH_POINTS above this frequency.
const SMOOTH_ABOVE_HZ: f32 = 2_000.0;
const SMOOTH_POINTS: usize = 4;
/// How much of the card colour backs the corner text: the curve still shows faintly behind it.
const CORNER_BACKING_OPACITY: f32 = 0.85;
/// Room the "WOBBLE" caption needs beside the wobble value.
const WOBBLE_CAPTION_WIDTH: f32 = 70.0;
const NO_PRESET: &str = "Default";
/// Each card holds rows of three knobs.
const KNOBS_PER_ROW: usize = 3;
const CARD_COUNT: usize = 3;
/// A card's frame adds its padding (16 each side) and border around the width it is given.
const CARD_FRAME_WIDTH: f32 = 34.0;

pub struct ModulationEditor {
    params: Arc<ModulationParams>,
    shared: Arc<Shared>,
    history: History,
    assistant_undo: AssistantUndo,
    preset_bar: PresetBar,
    /// The response line, dB per point.
    response: Memo<(Settings, [Lfo; 3], f64, Rect), Vec<f32>>,
}

impl ModulationEditor {
    pub fn new(params: Arc<ModulationParams>, shared: Arc<Shared>) -> Self {
        Self {
            params,
            shared,
            history: History::default(),
            assistant_undo: AssistantUndo::default(),
            preset_bar: preset_bar(),
            response: Memo::default(),
        }
    }
}

impl Body for ModulationEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn opened(&mut self, gui: &GuiContext) {
        if demo() {
            show_worst_case(&self.params, gui);
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        let (current, now) = (history::capture(&*self.params), Instant::now());
        self.assistant_undo.observe(&current, now);
        self.history.observe(current, now);
        editor::window(ui, "polish-modulation-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui);
            ui.add_space(ROW_GAP);
            editor::columns(
                ui,
                self,
                SIDE_PANEL_WIDTH,
                |ui, editor| {
                    editor.response_graph(ui);
                    ui.add_space(GAP);
                    editor.module_cards(ui, &setter);
                },
                |ui, editor| editor.side_column(ui, &setter),
            );
        });
    }
}

fn on_off(ui: &mut egui::Ui, param: &BoolParam, setter: &ParamSetter) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        controls::on_off(ui, param, setter, SELECTED);
    });
}

fn depth_param(params: &ModulationParams, module: Module) -> &FloatParam {
    match module {
        Module::Phaser => &params.phaser_depth_octaves,
        Module::Flanger => &params.flanger_depth_ms,
        Module::Chorus => &params.chorus_depth_ms,
    }
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn module_name(module: Module) -> &'static str {
    match module {
        Module::Phaser => "Phaser",
        Module::Flanger => "Flanger",
        Module::Chorus => "Chorus",
    }
}

impl ModulationEditor {
    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Modulation", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            if let Some(index) = self.preset_bar.show(ui, &*self.params, gui) {
                self.params.apply(&gui.param_setter(), &BUILT_IN[index].settings);
            }
        });
    }

    /// Bypass and the assistant on the left, snapshots and undo on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        ui.horizontal(|ui| {
            editor::bypass_button(ui, &self.shared.bypass, self.shared.bypass_gain_db.load(Ordering::Relaxed), "the processed loudness");
            ui.add_space(GROUP_GAP);
            self.assistant(ui, gui);
            editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui, SELECTED, |_| {});
        });
    }

    /// What the wobble and mono readings mean, in words; APPLY only when a module wobbles too far (the
    /// measured right amount is 15 cents), then UNDO.
    fn assistant(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let settings = self.params.settings();
        let advice = advice(measure::wobble(&settings), self.mono());
        let suggestion = assistant::suggest(&settings);
        let (undo_sentence, hint);
        let step = if self.assistant_undo.can_undo() {
            undo_sentence = format!("Depth turned down to {:.0} cents. UNDO puts it back.", assistant::CLEAR_CENTS);
            AssistantStep::say(&undo_sentence).button(AssistantButton::Undo, "Put the depth from before APPLY back")
        } else if let Some(suggestion) = suggestion {
            hint = format!("Turn {} depth down so it wobbles {:.0} cents", module_name(suggestion.module), assistant::CLEAR_CENTS);
            AssistantStep::say(&advice).warn().button(AssistantButton::Apply, &hint)
        } else {
            AssistantStep::say(&advice)
        };
        match widgets::assistant_group(ui, ASSISTANT_GROUP_WIDTH, step) {
            Some(AssistantButton::Apply) => {
                if let Some(suggestion) = suggestion {
                    self.assistant_undo.remember(history::capture(&*self.params), Instant::now());
                    set(&gui.param_setter(), depth_param(&self.params, suggestion.module), suggestion.depth as f32);
                }
            }
            Some(AssistantButton::Undo) => self.assistant_undo.undo(&*self.params, gui),
            _ => {}
        }
    }

    fn mono(&self) -> Mono {
        if demo() { WORST_MONO } else { *self.shared.mono.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }
    }

    fn meters(&self) -> MeterSnapshot {
        if demo() { worst_meters() } else { self.shared.meters() }
    }

    /// The summed response of the modules that are on, at the live LFO positions, over the in/out spectrum.
    fn response_graph(&mut self, ui: &mut egui::Ui) {
        let meters = self.meters();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), GRAPH_HEIGHT), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let spectrum_axes = FrequencyAxes::new(rect.shrink(1.0), SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB);
        graph::draw_spectrum(&painter, &spectrum_axes, &meters.input_spectrum_db, Shade::Input);
        graph::draw_spectrum(&painter, &spectrum_axes, &meters.output_spectrum_db, Shade::Output);
        let axes = spectrum_axes.with_db_range(RESPONSE_BOTTOM_DB, RESPONSE_TOP_DB);
        graph::draw_grid(&painter, &axes, &RESPONSE_LINES_DB);
        let settings = self.params.settings();
        let sample_rate = (self.shared.sample_rate.load(Ordering::Relaxed) as f64).max(measure::MEASURE_RATE);
        let lfos: [Lfo; 3] = self.shared.lfos();
        let any_on = settings.phaser.enabled || settings.flanger.enabled || settings.chorus.enabled;
        let (left, right) = (rect.left() + 1.0, rect.right() - 1.0);
        let x_at = |index: usize| left + (right - left) * index as f32 / (RESPONSE_POINTS - 1) as f32;
        // Recomputed only when the settings, the LFOs' positions, the rate or the graph change.
        let response_db = self.response.get((settings, lfos, sample_rate, rect), |_| {
            (0..RESPONSE_POINTS)
                .map(|index| {
                    let hz = axes.frequency_at(x_at(index)) as f64;
                    let db = if any_on { measure::response_db(&settings, lfos, hz, sample_rate) as f32 } else { 0.0 };
                    db.clamp(RESPONSE_BOTTOM_DB, RESPONSE_TOP_DB)
                })
                .collect::<Vec<f32>>()
        });
        // Above ~2 kHz a chorus or flanger comb has more notches than pixels and draws a solid wall;
        // averaging neighbours there keeps the overall shape and drops the noise.
        let smooth_from = (0..RESPONSE_POINTS).find(|&index| axes.frequency_at(x_at(index)) >= SMOOTH_ABOVE_HZ).unwrap_or(RESPONSE_POINTS);
        let points: Vec<Pos2> = (0..response_db.len())
            .map(|index| {
                let db = if index < smooth_from {
                    response_db[index]
                } else {
                    let window = &response_db[index.saturating_sub(SMOOTH_POINTS)..(index + SMOOTH_POINTS + 1).min(response_db.len())];
                    window.iter().sum::<f32>() / window.len() as f32
                };
                pos2(x_at(index), axes.db_y(db))
            })
            .collect();
        let color = if any_on { palette::TEXT } else { palette::TEXT_DIM };
        painter.add(Shape::line(points, Stroke::new(2.0, color)));
        // A backing under the corner text, so a busy curve never runs through it; sized once the text is laid out.
        let backing = painter.add(Shape::Noop);
        let readouts_left = self.readouts(&painter, pos2(rect.right() - 12.0, rect.top() + 10.0), &settings);
        let legend = painter.text(
            pos2(rect.right() - 12.0, rect.top() + 30.0),
            Align2::RIGHT_TOP,
            "line: the modules now (left) · dark: input · light: output",
            theme::regular(size::SMALL),
            palette::TEXT_DIM,
        );
        let corner = Rect::from_min_max(pos2(readouts_left.min(legend.left()), rect.top() + 10.0), legend.right_bottom()).expand(4.0);
        painter.set(backing, Shape::rect_filled(corner, CornerRadius::same(4), palette::CARD.gamma_multiply(CORNER_BACKING_OPACITY)));
    }

    /// The measurements, in the graph's corner: the widest module's wobble and the mono check. Returns
    /// their left edge.
    fn readouts(&self, painter: &egui::Painter, top_right: Pos2, settings: &Settings) -> f32 {
        let (wobble_text, wobble_color) = match measure::wobble(settings) {
            Some(wobble) => {
                let verdict = Verdict::of(&wobble);
                let color = if verdict == Verdict::Seasick { palette::WARN } else { palette::TEXT };
                (format!("{}: pitch wobbles ±{:.1} cents", capitalised(verdict.name()), wobble.cents), color)
            }
            None => ("All off: no wobble".to_owned(), palette::TEXT_DIM),
        };
        let mono = self.mono();
        let (mono_text, mono_color) = if mono.correlation < 0.0 {
            (format!("Mono: sides cancel ({:+.1} dB)", mono.loss_db), palette::OVER_TEXT)
        } else {
            (format!("Mono: fine ({:+.1} dB)", mono.loss_db), palette::TEXT)
        };
        let mono_galley = painter.layout_no_wrap(mono_text, theme::bold(size::SMALL), mono_color);
        let mono_left = top_right.x - mono_galley.size().x;
        painter.galley(pos2(mono_left, top_right.y), mono_galley, mono_color);
        painter.text(pos2(mono_left - 16.0, top_right.y), Align2::RIGHT_TOP, wobble_text, theme::bold(size::SMALL), wobble_color).left()
    }

    /// PHASER → FLANGER → CHORUS, joined by the family's chain arrows.
    fn module_cards(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let spacing = ui.spacing().item_spacing.x;
        let row_width = KNOBS_PER_ROW as f32 * controls::KNOB_MIN_WIDTH + (KNOBS_PER_ROW - 1) as f32 * spacing;
        let gaps = (CARD_COUNT - 1) as f32 * CHAIN_GAP;
        let extra = ((ui.available_width() - gaps - CARD_COUNT as f32 * (row_width + CARD_FRAME_WIDTH)) / CARD_COUNT as f32).max(0.0);
        let width = row_width + extra;
        let wobbles = measure::module_wobbles(&self.params.settings());
        let mut rects = Vec::with_capacity(CARD_COUNT);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = CHAIN_GAP;
            for (index, (_, enabled, _, _)) in wobbles.into_iter().enumerate() {
                let rect = ui
                    .vertical(|ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.x = spacing;
                        accent_card(ui, widgets::module_strip(enabled), |ui| match index {
                            0 => self.phaser_card(ui, setter),
                            1 => self.flanger_card(ui, setter),
                            _ => self.chorus_card(ui, setter),
                        });
                    })
                    .response
                    .rect;
                rects.push(rect);
            }
        });
        // The arrows sit level with the cards' title rows, where every card starts the same.
        let arrow_rects: Vec<Rect> = rects.iter().map(|rect| Rect::from_min_size(rect.min, Vec2::new(rect.width(), 2.0 * 26.0))).collect();
        widgets::chain_arrows(ui.painter(), &arrow_rects);
    }

    /// "WOBBLE ±8.0 cents" on one line, right-aligned after whatever the row already holds.
    fn wobble_line(&self, ui: &mut egui::Ui, module: Module) {
        let cents = measure::module_wobbles(&self.params.settings()).into_iter().find(|(found, ..)| *found == module).map_or(0.0, |(.., cents, _)| cents);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("±{cents:.1} cents")).font(theme::bold(size::BODY)).color(palette::TEXT));
            // The phaser's STAGES switch shares this row, so the caption only shows where it fits.
            if ui.available_width() > WOBBLE_CAPTION_WIDTH {
                section_label(ui, "Wobble");
            }
        });
    }

    fn spread_knob(ui: &mut egui::Ui, param: &FloatParam, setter: &ParamSetter) {
        neutral_knob(ui, param, setter, "Spread").on_hover_text("How far the right side's sweep runs behind the left (0° = mono)");
    }

    fn phaser_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        ui.horizontal(|ui| {
            controls::panel_title(ui, "PHASER", palette::TEXT, "Notches that sweep up and down, from allpass stages.");
            on_off(ui, &params.phaser_on, setter);
        });
        ui.add_enabled_ui(params.phaser_on.value(), |ui| {
            ui.horizontal_top(|ui| {
                neutral_knob(ui, &params.phaser_rate_hz, setter, "Rate");
                amount_knob(ui, &params.phaser_depth_octaves, setter, "Depth").on_hover_text("Sweep width in octaves");
                amount_knob(ui, &params.phaser_mix, setter, "Mix").on_hover_text("50 % gives the deepest notches");
            });
            ui.horizontal_top(|ui| {
                neutral_knob(ui, &params.phaser_centre_hz, setter, "Centre");
                amount_knob(ui, &params.phaser_feedback, setter, "Feedback").on_hover_text("Resonance: sharper, ringing notches");
                Self::spread_knob(ui, &params.phaser_spread, setter);
            });
            ui.horizontal(|ui| {
                section_label(ui, "Stages");
                controls::segmented(ui, &params.phaser_stages, setter, SELECTED);
                self.wobble_line(ui, Module::Phaser);
            });
        });
    }

    fn flanger_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        ui.horizontal(|ui| {
            controls::panel_title(ui, "FLANGER", palette::TEXT, "A comb of notches from a very short, moving delay.");
            on_off(ui, &params.flanger_on, setter);
        });
        ui.add_enabled_ui(params.flanger_on.value(), |ui| {
            ui.horizontal_top(|ui| {
                neutral_knob(ui, &params.flanger_rate_hz, setter, "Rate");
                amount_knob(ui, &params.flanger_depth_ms, setter, "Depth").on_hover_text("How far the delay sweeps above Delay");
                amount_knob(ui, &params.flanger_mix, setter, "Mix").on_hover_text("50 % gives the deepest notches");
            });
            ui.horizontal_top(|ui| {
                neutral_knob(ui, &params.flanger_delay_ms, setter, "Delay").on_hover_text("Shortest delay of the sweep");
                Knob::new(&params.flanger_feedback, setter, "Feedback", scale_color(params.flanger_feedback.value().abs() / 0.95))
                    .bipolar()
                    .show(ui)
                    .on_hover_text("Deeper notches and a metallic ring; minus flips which notes ring");
                Self::spread_knob(ui, &params.flanger_spread, setter);
            });
            ui.horizontal(|ui| self.wobble_line(ui, Module::Flanger));
        });
    }

    fn chorus_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        ui.horizontal(|ui| {
            controls::panel_title(ui, "CHORUS", palette::TEXT, "A slightly detuned copy that thickens and widens.");
            on_off(ui, &params.chorus_on, setter);
        });
        ui.add_enabled_ui(params.chorus_on.value(), |ui| {
            ui.horizontal_top(|ui| {
                neutral_knob(ui, &params.chorus_rate_hz, setter, "Rate");
                amount_knob(ui, &params.chorus_depth_ms, setter, "Depth").on_hover_text("How far the delay swings either side of Delay");
                amount_knob(ui, &params.chorus_mix, setter, "Mix");
            });
            ui.horizontal_top(|ui| {
                neutral_knob(ui, &params.chorus_delay_ms, setter, "Delay").on_hover_text("Centre of the swing; under 5 ms starts to flange");
                Self::spread_knob(ui, &params.chorus_spread, setter);
            });
            ui.horizontal(|ui| self.wobble_line(ui, Module::Chorus));
        });
    }

    fn side_column(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let meters = self.meters();
        editor::level_card(ui, (meters.input_peak_db, meters.input_rms_db), (meters.output_peak_db, meters.output_rms_db), METER_FLOOR_DB);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.vertical_centered(|ui| {
                Knob::new(&self.params.output_db, setter, "Output", palette::TEXT_DIM).bipolar().show(ui);
            });
            ui.label(RichText::new("Latency 0 ms.").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        });
    }
}

/// The one-line message at the end of the toolbar: what the readouts mean right now.
fn advice(wobble: Option<measure::Wobble>, mono: Mono) -> String {
    let Some(wobble) = wobble else {
        return "Turn a module on to hear it.".to_owned();
    };
    let verdict = Verdict::of(&wobble);
    let name = module_name(wobble.module);
    let pitch = match verdict {
        Verdict::Subtle => format!("{name} barely moves the pitch."),
        Verdict::Clear => format!("{name} stays in tune."),
        Verdict::Wide => format!("{name} is starting to sound out of tune."),
        Verdict::Seasick => format!("{name} sounds out of tune: APPLY brings it back to 15 cents."),
        Verdict::Vibrato => format!("{name} at {:.1} Hz reads as vibrato, not detuning.", wobble.rate_hz),
    };
    if mono.correlation < 0.0 { format!("{pitch} Mono: sides cancel ({:+.1} dB).", mono.loss_db) } else { pitch }
}

fn demo() -> bool {
    editor::demo_mode("MODULATION").is_some()
}

/// Debug start state for margin screenshots (`POLISH_MODULATION_DEMO=1`): every module on, the chorus
/// seasick just under the vibrato rate (longest readouts, APPLY shows), widest meter and mono texts.
fn show_worst_case(params: &ModulationParams, gui: &GuiContext) {
    let setter = gui.param_setter();
    set(&setter, &params.phaser_on, true);
    set(&setter, &params.flanger_on, true);
    set(&setter, &params.chorus_depth_ms, 8.0);
    set(&setter, &params.chorus_rate_hz, 4.99);
}

const WORST_MONO: Mono = Mono { correlation: -0.99, loss_db: -30.0 };

fn worst_meters() -> MeterSnapshot {
    // Above the meter floor, so the peaks print as numbers ("-69.9 dB" is as wide as any).
    let widest = -69.9;
    MeterSnapshot { input_peak_db: widest, output_peak_db: widest, input_rms_db: -18.0, output_rms_db: -18.0, ..MeterSnapshot::default() }
}

/// The shared preset bar grouped by module; user presets in `~/.local/share/polish/modulation/presets/`.
fn preset_bar() -> PresetBar {
    editor::preset_bar("modulation", BUILT_IN.iter().map(|preset| (preset.group.to_owned(), preset.name.to_owned())), NO_PRESET)
}
