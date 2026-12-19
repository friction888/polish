use crate::analysis::{METER_FLOOR_DB, PeakReading, Shared};
use crate::assistant::Suggestion;
use crate::dsp::compressor::static_reduction_db;
use crate::params::{DynamicsParams, Key};
use crate::presets::{BUILT_IN, Preset};
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use polish_ui::controls::{self, Knob};
use polish_ui::header::header;
use polish_ui::history::{self, AssistantUndo, History};
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED, neutral_knob, set};
use polish_ui::presets::PresetBar;
use polish_ui::theme::{self, family, palette, scale_color, size};
use polish_ui::widgets::{self, ASSISTANT_GROUP_WIDTH, AssistantButton, AssistantStep, accent_card, card, section_label, stat, toggle_button};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

// 1210: the three cards' knob rows (918) plus the side column and margins, with a few points of slack
// (measured: 1200 left the right margin 2 pt short) (2026-11-21).
pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1210.0, 806.0);

// Two fixed peak columns (150) plus the card frame (34) and a little slack.
const SIDE_PANEL_WIDTH: f32 = 190.0;
// 124 since the toolbar got the mint assistant box, so the compressor card keeps its bottom margin.
const GRAPH_HEIGHT: f32 = 124.0;
const CURVE_WIDTH: f32 = GRAPH_HEIGHT;
/// History columns: one per GUI frame, ≈ 5 s.
const HISTORY_LENGTH: usize = 150;
/// The graph's level axis, dBFS; gain reduction hangs from the top on its own 0–24 dB scale.
const GRAPH_BOTTOM_DB: f32 = -60.0;
const GRAPH_LINES_DB: [f32; 4] = [-48.0, -36.0, -24.0, -12.0];
const REDUCTION_RANGE_DB: f32 = 24.0;
/// RESEARCH.md "Overdone readouts".
const REDUCTION_WARN_DB: f32 = 10.0;
const NO_PRESET: &str = "Default";
/// Gain reduction below this draws no line in the level history.
const VISIBLE_REDUCTION_DB: f32 = 0.1;
const GATE_LAMP_SIZE: f32 = 10.0;
/// Knobs in the widest row of the gate, transient and compressor cards: each card gets that row's
/// width, and what is left of the column is shared equally (2026-11-21: fixed shares overflowed).
const CARD_KNOBS_PER_ROW: [usize; 3] = [3, 2, 4];
/// A card's frame adds its padding (16 each side) and border around the width it is given.
const CARD_FRAME_WIDTH: f32 = 34.0;
/// Compact slider rows (Mastering's layout): caption and value widths, so cards never overflow.
const SLIDER_LABEL_WIDTH: f32 = 58.0;
const SOURCE_MENU_WIDTH: f32 = 130.0;

pub struct DynamicsEditor {
    params: Arc<DynamicsParams>,
    shared: Arc<Shared>,
    history: History,
    assistant_undo: AssistantUndo,
    preset_bar: PresetBar,
    levels: VecDeque<PeakReading>,
}

impl DynamicsEditor {
    pub fn new(params: Arc<DynamicsParams>, shared: Arc<Shared>) -> Self {
        Self {
            params,
            shared,
            history: History::default(),
            assistant_undo: AssistantUndo::default(),
            preset_bar: preset_bar(),
            levels: VecDeque::with_capacity(HISTORY_LENGTH),
        }
    }
}

impl Body for DynamicsEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn opened(&mut self, _gui: &GuiContext) {
        if demo() {
            self.levels.extend(demo_levels());
            *self.shared.suggestion.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Ok(Suggestion { compressor_threshold_db: -23.4, reduction_db: 6.0, gate_threshold_db: Some(-38.0) }));
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        let (current, now) = (history::capture(&*self.params), Instant::now());
        self.assistant_undo.observe(&current, now);
        self.history.observe(current, now);
        if !demo() {
            self.record_levels();
        }
        editor::window(ui, "polish-dynamics-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui);
            ui.add_space(ROW_GAP);
            editor::columns(
                ui,
                self,
                SIDE_PANEL_WIDTH,
                |ui, editor| {
                    editor.graphs(ui);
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

impl DynamicsEditor {
    fn record_levels(&mut self) {
        if self.levels.len() == HISTORY_LENGTH {
            self.levels.pop_front();
        }
        self.levels.push_back(self.shared.peaks.take());
    }

    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Dynamics", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            if let Some(index) = self.preset_bar.show(ui, &*self.params, gui) {
                let preset = &BUILT_IN[index];
                self.params.apply(&gui.param_setter(), &preset.settings);
                set(&gui.param_setter(), &self.params.source, preset.source);
            }
        });
    }

    /// Bypass and the assistant (with the source it aims for beside it) on the left, snapshots and undo
    /// on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        ui.horizontal(|ui| {
            editor::bypass_button(ui, &self.shared.bypass, self.shared.bypass_gain_db.load(Ordering::Relaxed), "the processed loudness");
            ui.add_space(GROUP_GAP);
            self.assistant(ui, gui);
            ui.allocate_ui(Vec2::new(SOURCE_MENU_WIDTH, ui.available_height()), |ui| controls::dropdown(ui, "source", &self.params.source, &setter))
                .response
                .on_hover_text("The source the assistant aims for: its usual gain reduction");
            editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui, SELECTED, |_| {});
        });
    }

    /// LISTEN → (STOP while listening) → the suggestion with APPLY → UNDO.
    fn assistant(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        let listening = self.shared.listening.load(Ordering::Relaxed);
        let suggestion = self.shared.suggestion.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let listen_hint = "Play 8 s of the track: sets the compressor threshold for the source's usual gain reduction, and the gate between bleed and hits";
        let sentence;
        let step = if listening {
            sentence = "Listening… play the track".to_owned();
            AssistantStep::say(&sentence).listening(self.shared.listen_progress.load(Ordering::Relaxed)).button(AssistantButton::Stop, "Stop listening")
        } else {
            match &suggestion {
                Some(Ok(found)) => {
                    let gate = found.gate_threshold_db.map(|db| format!(", gate at {db:.0} dB")).unwrap_or_default();
                    sentence = format!("Compressor at {:.1} dB for {:.1} dB reduction{gate}.", found.compressor_threshold_db, found.reduction_db);
                    AssistantStep::say(&sentence).button(AssistantButton::Apply, "Set the thresholds and turn the compressor on")
                }
                _ if self.assistant_undo.can_undo() => {
                    sentence = "Thresholds set. UNDO puts the old ones back.".to_owned();
                    AssistantStep::say(&sentence).button(AssistantButton::Undo, "Put the settings from before APPLY back")
                }
                Some(Err(error)) => {
                    sentence = error.clone();
                    AssistantStep::say(&sentence).warn().button(AssistantButton::Listen, listen_hint)
                }
                None => {
                    sentence = "Play 8 s of the track, then press LISTEN.".to_owned();
                    AssistantStep::say(&sentence).button(AssistantButton::Listen, listen_hint)
                }
            }
        };
        match widgets::assistant_group(ui, ASSISTANT_GROUP_WIDTH, step) {
            Some(AssistantButton::Listen) => {
                self.assistant_undo.forget();
                self.shared.start_listening();
            }
            Some(AssistantButton::Stop) => self.shared.listening.store(false, Ordering::Relaxed),
            Some(AssistantButton::Apply) => {
                if let Some(Ok(found)) = suggestion {
                    self.assistant_undo.remember(history::capture(&*self.params), Instant::now());
                    set(&setter, &self.params.threshold_db, found.compressor_threshold_db as f32);
                    set(&setter, &self.params.compressor_on, true);
                    if let Some(gate) = found.gate_threshold_db {
                        set(&setter, &self.params.gate_threshold_db, gate as f32);
                    }
                    *self.shared.suggestion.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                }
            }
            Some(AssistantButton::Undo) => self.assistant_undo.undo(&*self.params, gui),
            Some(AssistantButton::StartOver) | None => {}
        }
    }

    fn graphs(&self, ui: &mut egui::Ui) {
        ui.horizontal_top(|ui| {
            let width = ui.available_width() - CURVE_WIDTH - GAP;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, GRAPH_HEIGHT), Sense::hover());
            self.level_history(ui, rect);
            ui.add_space(GAP - ui.spacing().item_spacing.x);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(CURVE_WIDTH, GRAPH_HEIGHT), Sense::hover());
            self.transfer_curve(ui, rect);
        });
    }

    /// Scrolling input (dark) and output (light) peaks, gain reduction hanging from the top, and the
    /// thresholds as dashed lines.
    fn level_history(&self, ui: &egui::Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let inner = rect.shrink2(Vec2::new(10.0, 8.0));
        let y_of_db = |db: f32| inner.bottom() - ((db - GRAPH_BOTTOM_DB) / -GRAPH_BOTTOM_DB).clamp(0.0, 1.0) * inner.height();
        let y_of_level = |amplitude: f32| y_of_db(20.0 * amplitude.max(1e-6).log10());
        let column = inner.width() / HISTORY_LENGTH as f32;
        let offset = HISTORY_LENGTH - self.levels.len();
        for (index, reading) in self.levels.iter().enumerate() {
            let x = inner.left() + (offset + index) as f32 * column;
            let bar = |amplitude: f32, color: Color32| {
                painter.rect_filled(Rect::from_min_max(pos2(x, y_of_level(amplitude)), pos2(x + column, inner.bottom())), 0, color);
            };
            bar(reading.input, palette::RAISED);
            bar(reading.output, theme::mix(palette::TEXT_DIM, palette::CARD, 0.55));
        }
        for db in GRAPH_LINES_DB {
            let y = y_of_db(db);
            painter.line_segment([pos2(inner.left(), y), pos2(inner.right(), y)], Stroke::new(1.0, palette::TRACK));
        }
        // Gain reduction only where there is some, so a quiet compressor draws no line along the top.
        let mut run: Vec<Pos2> = Vec::new();
        for (index, reading) in self.levels.iter().enumerate() {
            if reading.compressor_db > VISIBLE_REDUCTION_DB {
                let x = inner.left() + (offset + index) as f32 * column + 0.5 * column;
                run.push(pos2(x, inner.top() + (reading.compressor_db / REDUCTION_RANGE_DB).clamp(0.0, 1.0) * inner.height()));
            } else if !run.is_empty() {
                painter.add(Shape::line(std::mem::take(&mut run), Stroke::new(2.0, scale_color(0.95))));
            }
        }
        painter.add(Shape::line(run, Stroke::new(2.0, scale_color(0.95))));
        let params = &self.params;
        if params.compressor_on.value() {
            dashed(&painter, inner, y_of_db(params.threshold_db.value()), palette::TEXT, "THRESHOLD");
        }
        if params.gate_on.value() {
            dashed(&painter, inner, y_of_db(params.gate_threshold_db.value()), palette::TEXT_DIM, "GATE");
        }
        // dB labels last, on a card-coloured backing, so no threshold line runs through them.
        for db in GRAPH_LINES_DB {
            let label = painter.layout_no_wrap(format!("{db:.0}"), theme::regular(size::SMALL), palette::TEXT_DIM);
            let top_left = pos2(inner.left() + 2.0, y_of_db(db) - 2.0 - label.size().y);
            painter.rect_filled(Rect::from_min_size(top_left, label.size()).expand(1.0), CornerRadius::same(2), palette::CARD);
            painter.galley(top_left, label, palette::TEXT_DIM);
        }
        painter.text(
            pos2(inner.right(), inner.top()),
            Align2::RIGHT_TOP,
            "dark: in · light: out · line: gain reduction",
            theme::regular(size::SMALL),
            palette::TEXT_DIM,
        );
    }

    /// The compressor's settled input → output curve with the current output level as a dot.
    fn transfer_curve(&self, ui: &egui::Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let inner = rect.shrink(12.0);
        let to_screen = |input_db: f32, output_db: f32| {
            let x = inner.left() + (input_db - GRAPH_BOTTOM_DB) / -GRAPH_BOTTOM_DB * inner.width();
            let y = inner.bottom() - ((output_db - GRAPH_BOTTOM_DB) / -GRAPH_BOTTOM_DB).clamp(0.0, 1.0) * inner.height();
            pos2(x, y)
        };
        painter.line_segment([to_screen(GRAPH_BOTTOM_DB, GRAPH_BOTTOM_DB), to_screen(0.0, 0.0)], Stroke::new(1.0, palette::TRACK));
        let s = self.params.settings().compressor;
        let output_of = |input_db: f32| input_db - static_reduction_db(s.style, input_db as f64, s.threshold_db, s.ratio) as f32;
        let points: Vec<Pos2> = (0..=60).map(|step| GRAPH_BOTTOM_DB + step as f32).map(|db| to_screen(db, output_of(db))).collect();
        let color = if s.enabled { palette::TEXT } else { palette::TEXT_DIM };
        painter.add(Shape::line(points, Stroke::new(2.0, color)));
        if let Some(last) = self.levels.back()
            && last.input > 1e-4
        {
            let input_db = 20.0 * last.input.log10();
            painter.circle_filled(to_screen(input_db, output_of(input_db)), 4.0, scale_color(0.95));
        }
        painter.text(inner.left_top(), Align2::LEFT_TOP, "CURVE", theme::bold(size::SMALL), palette::TEXT_DIM);
        painter.text(inner.right_bottom(), Align2::RIGHT_BOTTOM, "in →", theme::regular(size::SMALL), palette::TEXT_DIM);
    }

    fn module_cards(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let spacing = ui.spacing().item_spacing.x;
        let row_width = |knobs: usize| knobs as f32 * controls::KNOB_MIN_WIDTH + (knobs - 1) as f32 * spacing;
        let needed: f32 = CARD_KNOBS_PER_ROW.iter().map(|&knobs| row_width(knobs) + CARD_FRAME_WIDTH).sum();
        let extra = ((ui.available_width() - 2.0 * GAP - needed) / CARD_KNOBS_PER_ROW.len() as f32).max(0.0);
        let width = |card: usize| row_width(CARD_KNOBS_PER_ROW[card]) + extra;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            ui.vertical(|ui| {
                ui.set_width(width(0));
                self.gate_card(ui, setter);
            });
            ui.vertical(|ui| {
                ui.set_width(width(1));
                self.shaper_card(ui, setter);
            });
            ui.vertical(|ui| {
                ui.set_width(width(2));
                self.compressor_card(ui, setter);
            });
        });
    }

    fn gate_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        let on = params.gate_on.value();
        accent_card(ui, widgets::module_strip(on), |ui| {
            ui.horizontal(|ui| {
                controls::panel_title(ui, "GATE", palette::TEXT, "Turns bleed and room down between hits.");
                on_off(ui, &params.gate_on, setter);
            });
            ui.add_enabled_ui(on, |ui| {
                ui.horizontal_top(|ui| {
                    neutral_knob(ui, &params.gate_threshold_db, setter, "Threshold");
                    neutral_knob(ui, &params.gate_range_db, setter, "Range").on_hover_text("How far the closed gate turns down");
                    neutral_knob(ui, &params.gate_hold_ms, setter, "Hold");
                });
                ui.horizontal_top(|ui| {
                    neutral_knob(ui, &params.gate_attack_ms, setter, "Attack");
                    neutral_knob(ui, &params.gate_release_ms, setter, "Release");
                });
                controls::compact_slider(ui, "Key HP", &params.gate_key_high_pass_hz, setter, SLIDER_LABEL_WIDTH).on_hover_text("Key ignores lows (snare: 150 Hz)");
                controls::compact_slider(ui, "Key LP", &params.gate_key_low_pass_hz, setter, SLIDER_LABEL_WIDTH).on_hover_text("Key ignores highs (kick: 2 kHz)");
                ui.horizontal(|ui| {
                    section_label(ui, "Key");
                    controls::segmented(ui, &params.gate_key, setter, SELECTED);
                    let open = self.levels.back().is_some_and(|reading| reading.gate_open);
                    ui.add_space(8.0);
                    gate_lamp(ui, open);
                });
            });
        });
    }

    fn shaper_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        let on = params.shaper_on.value();
        accent_card(ui, widgets::module_strip(on), |ui| {
            ui.horizontal(|ui| {
                controls::panel_title(ui, "TRANSIENT", palette::TEXT, "Sharper or softer hits, longer or shorter tails.");
                on_off(ui, &params.shaper_on, setter);
            });
            ui.add_enabled_ui(on, |ui| {
                ui.horizontal_top(|ui| {
                    Knob::new(&params.shaper_attack_db, setter, "Attack", palette::TEXT_DIM).large().bipolar().show(ui);
                    Knob::new(&params.shaper_sustain_db, setter, "Sustain", palette::TEXT_DIM).large().bipolar().show(ui);
                });
                controls::compact_slider(ui, "Output", &params.shaper_output_db, setter, SLIDER_LABEL_WIDTH).on_hover_text("Trims what Attack adds to the peaks");
                let shaped = self.levels.iter().rev().take(15).map(|reading| reading.shaper_db).fold(0.0f32, |a, b| if b.abs() > a.abs() { b } else { a });
                stat(ui, "Change now", format!("{shaped:+.1} dB"));
            });
        });
    }

    fn compressor_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        let on = params.compressor_on.value();
        let reduction = self.levels.iter().rev().take(15).map(|reading| reading.compressor_db).fold(0.0, f32::max);
        accent_card(ui, widgets::module_strip(on), |ui| {
            ui.horizontal(|ui| {
                controls::panel_title(ui, "COMPRESSOR", palette::TEXT, "Evens out the level; the style sets its character.");
                on_off(ui, &params.compressor_on, setter);
            });
            ui.add_enabled_ui(on, |ui| {
                controls::segmented(ui, &params.style, setter, SELECTED);
                ui.add_space(4.0);
                ui.horizontal_top(|ui| {
                    neutral_knob(ui, &params.threshold_db, setter, "Threshold");
                    neutral_knob(ui, &params.ratio, setter, "Ratio");
                    neutral_knob(ui, &params.attack_ms, setter, "Attack");
                    neutral_knob(ui, &params.release_ms, setter, "Release");
                });
                ui.horizontal_top(|ui| {
                    Knob::new(&params.makeup_db, setter, "Makeup", palette::TEXT_DIM).bipolar().show(ui);
                    Knob::new(&params.mix, setter, "Mix", scale_color(params.mix.unmodulated_normalized_value())).show(ui);
                    ui.vertical(|ui| {
                        let auto = params.auto_makeup.value();
                        if toggle_button(ui, "AUTO", auto, SELECTED, true).on_hover_text("Keeps the output at the input's level").clicked() {
                            set(setter, &params.auto_makeup, !auto);
                        }
                    });
                });
                controls::compact_slider(ui, "SC HP", &params.sidechain_high_pass_hz, setter, SLIDER_LABEL_WIDTH).on_hover_text("Detector ignores lows (mix bus: 90 Hz)");
                ui.horizontal(|ui| {
                    section_label(ui, "Key");
                    controls::segmented(ui, &params.compressor_key, setter, SELECTED);
                    if params.compressor_key.value() == Key::Sidechain && !self.shared.sidechain_active.load(Ordering::Relaxed) {
                        ui.label(RichText::new("no sidechain signal").font(theme::regular(size::SMALL)).color(palette::WARN));
                    }
                });
                ui.horizontal(|ui| {
                    section_label(ui, "Reduction");
                    widgets::gain_reduction_bar(ui, reduction, scale_color(reduction / 12.0));
                });
                if reduction > REDUCTION_WARN_DB {
                    ui.label(RichText::new("Over 10 dB: likely overdone").font(theme::regular(size::SMALL)).color(palette::WARN));
                }
            });
        });
    }

    fn side_column(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let meters = self.shared.meters();
        editor::level_card(ui, (meters.input_peak_db, meters.input_rms_db), (meters.output_peak_db, meters.output_rms_db), METER_FLOOR_DB);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.vertical_centered(|ui| {
                Knob::new(&self.params.output_db, setter, "Output", palette::TEXT_DIM).bipolar().show(ui);
            });
            ui.label(RichText::new("Latency 2 ms (gate look-ahead).").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        });
    }
}

fn demo() -> bool {
    editor::demo_mode("DYNAMICS").is_some()
}

/// A small round lamp with OPEN or SHUT beside it: a state, not a button.
fn gate_lamp(ui: &mut egui::Ui, open: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(GATE_LAMP_SIZE), Sense::hover());
    if open {
        ui.painter().circle_filled(rect.center(), GATE_LAMP_SIZE / 2.0, family::TURQUOISE);
    } else {
        ui.painter().circle_stroke(rect.center(), GATE_LAMP_SIZE / 2.0 - 1.0, Stroke::new(1.5, palette::TEXT_DIM));
    }
    let (text, color) = if open { ("OPEN", palette::TEXT) } else { ("SHUT", palette::TEXT_DIM) };
    ui.label(RichText::new(text).font(theme::bold(size::SMALL)).color(color)).on_hover_text("Whether the gate is open right now");
}

fn dashed(painter: &egui::Painter, inner: Rect, y: f32, color: Color32, label: &str) {
    painter.extend(Shape::dashed_line(&[pos2(inner.left(), y), pos2(inner.right(), y)], Stroke::new(1.0, color), 6.0, 4.0));
    painter.text(pos2(inner.right() - 2.0, y - 2.0), Align2::RIGHT_BOTTOM, label, theme::bold(size::SMALL), color);
}


fn source_name(preset: &Preset) -> String {
    use nice_plug::prelude::Enum;
    crate::assistant::Source::variants()[preset.source.to_index()].to_owned()
}

/// Dynamics' presets grouped by source.
fn preset_bar() -> PresetBar {
    editor::preset_bar("dynamics", BUILT_IN.iter().map(|preset| (source_name(preset), preset.name.to_owned())), NO_PRESET)
}

/// Debug start state for screenshots (`POLISH_DYNAMICS_DEMO=1`): drum hits being compressed.
fn demo_levels() -> Vec<PeakReading> {
    (0..HISTORY_LENGTH)
        .map(|n| {
            let phase = (n % 15) as f32;
            let input = 0.5 * (-phase / 4.0).exp() + 0.01;
            let reduction = (6.0 * (-phase / 6.0).exp()).max(0.0);
            PeakReading { input, output: input * 10f32.powf(-reduction / 20.0), compressor_db: reduction, gate_db: 0.0, shaper_db: 2.0, gate_open: phase < 8.0 }
        })
        .collect()
}
