//! Polish Rig's window: the pedalboard (blocks in signal order, drag a block to move it, click its
//! footswitch to turn it on), the selected block's panel under it (an amp faceplate for the amp, a
//! stompbox for a pedal), and the level meters with input and output on the right.

use crate::analysis::{METER_FLOOR_DB, MeterSnapshot, Shared};
use crate::dsp::amps::{AmpModel, Knob as AmpKnob};
use crate::dsp::{BLOCKS, Block, LATENCY_SAMPLES, order_from_positions};
use crate::params::{RigParams, band_name};
use crate::presets::built_in;
use atomic_float::AtomicF32;
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use polish_ui::controls::{self, Knob};
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED, amount_knob, neutral_knob, set};
use polish_ui::header::header;
use polish_ui::history::{self, History};
use polish_ui::presets::PresetBar;
use polish_ui::theme::{self, family, palette, size};
use polish_ui::widgets::{self, CHAIN_GAP, CHAIN_ROW_GAP, accent_card, card, section_label};
use crate::dsp::cabinet::Cabinet;
use polish_dsp::impulse::ImpulseResponse;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1240.0, 765.0);

const SIDE_PANEL_WIDTH: f32 = 190.0;
const CHIPS_PER_ROW: usize = 8;
const CHIP_HEIGHT: f32 = 78.0;
const CHIP_RADIUS: u8 = 10;
const FOOTSWITCH_RADIUS: f32 = 9.0;
const LED_RADIUS: f32 = 4.0;
/// How much of the job colour tints a chip's body when on and off.
const BODY_TINT_ON: f32 = 0.22;
const BODY_TINT_OFF: f32 = 0.07;
/// Pedal panels are stompbox-narrow; the amp gets the full width.
const STOMPBOX_WIDTH: f32 = 560.0;
const NO_PRESET: &str = "Default";
/// Sample rate for an IR loaded before the host has given one.
const FALLBACK_RATE: f64 = 48_000.0;

/// Rig-only colour for the time-and-space blocks (modulation, delays, reverbs); Pierre's purple, kept
/// apart from the family's three job colours and from the lavender chain arrows.
const PURPLE: Color32 = Color32::from_rgb(0x9b, 0x6b, 0xe0);

/// Colour by job, as in Mastering's chain (DESIGN.md "Module accents"): shape the tone turquoise, add
/// colour mustard, set the level pink, time and space purple.
fn job_color(block: Block) -> Color32 {
    match block {
        Block::Wah | Block::AutoWah | Block::Eq | Block::Cabinet => family::TURQUOISE,
        Block::Overdrive | Block::Drive | Block::Amp => family::MUSTARD,
        Block::Compressor | Block::Gate => family::PINK,
        _ => PURPLE,
    }
}

fn description(block: Block) -> &'static str {
    match block {
        Block::Wah => "Rocking wah: a sweeping resonant peak.",
        Block::AutoWah => "Envelope filter: the wah follows how hard you play, or an LFO.",
        Block::Compressor => "Squeezes loud notes, lifts the tail: more sustain.",
        Block::Overdrive => "Mid-hump overdrive: pushes an amp into breakup.",
        Block::Drive => "Distortion and fuzz circuits from Polish Distortion.",
        Block::Gate => "Mutes the hiss between notes.",
        Block::Eq => "Seven-band graphic EQ, ±15 dB.",
        Block::Amp => "The amplifier.",
        Block::Cabinet => "The speaker cabinet.",
        Block::Phaser => "Sweeping notches.",
        Block::Flanger => "Jet-like comb sweep.",
        Block::Chorus => "Detuned double: thicker and wider.",
        Block::Delay => "Clean digital repeats.",
        Block::Echo => "Tape echo: repeats that wobble and darken.",
        Block::Spring => "Spring tank: the drippy amp reverb.",
        Block::Reverb => "Room, plate or hall.",
    }
}

pub struct RigEditor {
    params: Arc<RigParams>,
    shared: Arc<Shared>,
    history: History,
    preset_bar: PresetBar,
    selected: Block,
    dragging: Option<Block>,
    /// Set by the loader thread when an IR arrived, so the next frame selects "Your IR".
    impulse_loaded: Arc<AtomicBool>,
    impulse_loading: Arc<Mutex<bool>>,
}

impl RigEditor {
    pub fn new(params: Arc<RigParams>, shared: Arc<Shared>) -> Self {
        Self { params, shared, history: History::default(), preset_bar: preset_bar(), selected: Block::Amp, dragging: None, impulse_loaded: Arc::default(), impulse_loading: Arc::default() }
    }
}

impl Body for RigEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    /// Debug builds: `POLISH_RIG_DEMO=<block>` opens on that block, `=<preset name>` loads the preset.
    fn opened(&mut self, gui: &GuiContext) {
        let Some(name) = editor::demo_mode("RIG") else {
            return;
        };
        if let Some(block) = Block::ALL.iter().find(|block| block.name().eq_ignore_ascii_case(&name)) {
            self.selected = *block;
        }
        if let Some(preset) = built_in().iter().find(|preset| preset.name.eq_ignore_ascii_case(&name)) {
            self.params.apply(&gui.param_setter(), &preset.settings);
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        self.history.observe(history::capture(&*self.params), Instant::now());
        if self.impulse_loaded.swap(false, Ordering::Relaxed) {
            set(&setter, &self.params.cabinet, Cabinet::YourIr);
        }
        editor::window(ui, "polish-rig-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            ui.horizontal(|ui| {
                editor::bypass_button(ui, &self.shared.bypass, self.shared.bypass_gain_db.load(Ordering::Relaxed), "the board's loudness");
                ui.add_space(GROUP_GAP);
                editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui, SELECTED, |_| {});
            });
            ui.add_space(ROW_GAP);
            editor::columns(
                ui,
                self,
                SIDE_PANEL_WIDTH,
                |ui, editor| {
                    editor.board(ui, &setter);
                    ui.add_space(GAP);
                    editor.block_panel(ui, &setter);
                },
                |ui, editor| editor.side_column(ui, &setter),
            );
        });
    }
}

impl RigEditor {
    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Rig", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            if let Some(index) = self.preset_bar.show(ui, &*self.params, gui) {
                self.params.apply(&gui.param_setter(), &built_in()[index].settings);
            }
        });
    }

    fn meters(&self) -> MeterSnapshot {
        self.shared.meters()
    }

    /// The pedalboard: every block as a chip in signal order, two rows joined by the family's arrows.
    fn board(&mut self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let settings = self.params.settings();
        let order = order_from_positions(self.params.positions());
        let width = ui.available_width();
        let chip_width = (width - (CHIPS_PER_ROW - 1) as f32 * CHAIN_GAP) / CHIPS_PER_ROW as f32;
        let height = 2.0 * CHIP_HEIGHT + CHAIN_ROW_GAP;
        let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let slot = |position: usize| {
            let (row, column) = (position / CHIPS_PER_ROW, position % CHIPS_PER_ROW);
            Rect::from_min_size(pos2(area.left() + column as f32 * (chip_width + CHAIN_GAP), area.top() + row as f32 * (CHIP_HEIGHT + CHAIN_ROW_GAP)), vec2(chip_width, CHIP_HEIGHT))
        };
        let slots: [Rect; BLOCKS] = std::array::from_fn(slot);
        let painter = ui.painter_at(area.expand(4.0));
        widgets::chain_arrows(&painter, &slots);
        let pointer = ui.input(|input| input.pointer.interact_pos());
        for (position, &block) in order.iter().enumerate() {
            let rect = slots[position];
            let response = ui.interact(rect, ui.scope_id().with(("chip", block.index())), Sense::click_and_drag());
            let footswitch = footswitch_center(rect);
            if response.clicked() {
                let on_switch = pointer.is_some_and(|p| p.distance(footswitch) <= FOOTSWITCH_RADIUS + 6.0);
                if on_switch {
                    let param = enabled_param(&self.params, block);
                    set(setter, param, !param.value());
                } else {
                    self.selected = block;
                }
            }
            if response.drag_started() {
                self.dragging = Some(block);
                self.selected = block;
            }
            let hovered = response.hovered() && self.dragging.is_none();
            let ghost = self.dragging == Some(block);
            paint_chip(&painter, rect, block, settings.enabled(block), block == self.selected, hovered, ghost);
            response.on_hover_text(format!("{}: click to edit, click the footswitch to turn on or off, drag to move", block.name()));
        }
        if let Some(block) = self.dragging {
            let target = pointer.and_then(|p| slots.iter().position(|rect| rect.expand(CHAIN_GAP / 2.0).contains(p)));
            if let Some(target) = target {
                painter.rect_stroke(slots[target].expand(3.0), CornerRadius::same(CHIP_RADIUS + 2), Stroke::new(2.0, palette::FLOW), StrokeKind::Outside);
            }
            if let Some(p) = pointer {
                let floating = Rect::from_center_size(p, slots[0].size() * 0.9);
                paint_chip(ui.painter(), floating, block, settings.enabled(block), true, false, false);
            }
            if ui.input(|input| input.pointer.any_released()) {
                if let Some(target) = target {
                    self.params.move_block(setter, block, target);
                }
                self.dragging = None;
            }
        }
    }

    fn block_panel(&mut self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let block = self.selected;
        match block {
            Block::Amp => self.amp_panel(ui, setter),
            _ => {
                let width = STOMPBOX_WIDTH.min(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        self.stompbox(ui, setter, block);
                    });
                    ui.add_space(GAP);
                    ui.vertical(|ui| self.signal_note(ui));
                });
            }
        }
    }

    /// The text beside a stompbox: where it sits in the chain and what that means.
    fn signal_note(&self, ui: &mut egui::Ui) {
        let order = order_from_positions(self.params.positions());
        let position = order.iter().position(|&b| b == self.selected).unwrap_or(0);
        section_label(ui, "In the chain");
        let before = if position == 0 { "the guitar".to_owned() } else { order[position - 1].name().to_owned() };
        let after = if position + 1 == BLOCKS { "the output".to_owned() } else { order[position + 1].name().to_owned() };
        ui.label(RichText::new(format!("{} → {} → {}", before, self.selected.name(), after)).font(theme::bold(size::BODY)).color(palette::TEXT));
        let mono = if self.selected.stereo() { "Stereo: keeps left and right apart." } else { "Mono: plays the sum of both sides, like a pedal on a guitar cable." };
        ui.label(RichText::new(mono).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        ui.add_space(ROW_GAP);
        ui.label(RichText::new("Drag a block on the board to move it.").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    }

    /// The amp as a faceplate: model, its own front-panel knobs, the cabinet it plays through.
    fn amp_panel(&mut self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = Arc::clone(&self.params);
        let model = params.amp_model.value();
        accent_card(ui, widgets::module_strip(params.amp_on.value()), |ui| {
            ui.horizontal(|ui| {
                controls::panel_title(ui, &AmpModel::variants()[model.to_index()].to_uppercase(), family::MUSTARD, model.description());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    controls::on_off(ui, &params.amp_on, setter, SELECTED);
                    ui.add_space(GROUP_GAP);
                    controls::dropdown(ui, "rig-amp-model", &params.amp_model, setter);
                    section_label(ui, "Model");
                });
            });
            ui.add_space(ROW_GAP);
            faceplate(ui, |ui| {
                ui.add_enabled_ui(params.amp_on.value(), |ui| {
                    ui.horizontal_top(|ui| {
                        for knob in model.knobs() {
                            let (param, label) = match knob {
                                AmpKnob::Volume => (&params.amp_volume, if model == AmpModel::EightyLead { "Pre-amp" } else { "Volume" }),
                                AmpKnob::Treble => (&params.amp_treble, "Treble"),
                                AmpKnob::Middle => (&params.amp_middle, "Middle"),
                                AmpKnob::Bass => (&params.amp_bass, "Bass"),
                                AmpKnob::Master => (&params.amp_master, "Master"),
                                AmpKnob::Cut => (&params.amp_cut, if model == AmpModel::Chime15 { "Top cut" } else { "Cut" }),
                            };
                            let color = if matches!(knob, AmpKnob::Volume | AmpKnob::Master) { theme::scale_color(param.value()) } else { palette::TEXT_DIM };
                            Knob::new(param, setter, label, color).large().show(ui);
                        }
                    });
                });
            });
            ui.add_space(ROW_GAP);
            ui.horizontal(|ui| {
                section_label(ui, "Cabinet");
                controls::on_off(ui, &params.cabinet_on, setter, SELECTED);
            });
            self.cabinet_controls(ui, setter);
        });
    }

    /// A pedal: LED and name plate, its knobs, its switches, a footswitch at the bottom.
    fn stompbox(&mut self, ui: &mut egui::Ui, setter: &ParamSetter, block: Block) {
        let params = Arc::clone(&self.params);
        let on_param = enabled_param(&params, block);
        let on = on_param.value();
        accent_card(ui, widgets::module_strip(on), |ui| {
            ui.horizontal(|ui| {
                let (led, _) = ui.allocate_exact_size(vec2(2.0 * LED_RADIUS + 4.0, 24.0), Sense::hover());
                ui.painter().circle_filled(led.center(), LED_RADIUS, if on { job_color(block) } else { palette::RAISED });
                controls::panel_title(ui, &block.name().to_uppercase(), job_color(block), description(block));
            });
            ui.add_space(ROW_GAP);
            ui.add_enabled_ui(on, |ui| match block {
                Block::Wah => {
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.wah_position, setter, "Pedal").on_hover_text("Heel (440 Hz) to toe (2.2 kHz); automate it to rock the pedal");
                    });
                }
                Block::AutoWah => {
                    ui.horizontal(|ui| {
                        section_label(ui, "Sweep");
                        controls::segmented(ui, &params.auto_wah_sweep, setter, SELECTED);
                    });
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.auto_wah_sensitivity_db, setter, "Sense").on_hover_text("How far your playing opens the filter");
                        neutral_knob(ui, &params.auto_wah_release_ms, setter, "Decay");
                        neutral_knob(ui, &params.auto_wah_rate_hz, setter, "Rate").on_hover_text("LFO speed (LFO sweep only)");
                    });
                }
                Block::Compressor => {
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.compressor_sustain, setter, "Sustain");
                        neutral_knob(ui, &params.compressor_release_ms, setter, "Release");
                        neutral_knob(ui, &params.compressor_level_db, setter, "Level");
                    });
                }
                Block::Overdrive => {
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.overdrive_drive, setter, "Drive");
                        neutral_knob(ui, &params.overdrive_tone, setter, "Tone");
                        neutral_knob(ui, &params.overdrive_level_db, setter, "Level");
                    });
                }
                Block::Drive => {
                    ui.horizontal(|ui| {
                        section_label(ui, "Circuit");
                        controls::segmented(ui, &params.drive_model, setter, SELECTED);
                    });
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.drive_drive, setter, "Drive");
                        neutral_knob(ui, &params.drive_tone, setter, "Tone");
                        neutral_knob(ui, &params.drive_level_db, setter, "Level");
                    });
                }
                Block::Gate => {
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.gate_threshold_db, setter, "Threshold").on_hover_text("Start low, turn up until the hiss between notes goes");
                        neutral_knob(ui, &params.gate_release_ms, setter, "Release");
                    });
                }
                Block::Eq => eq_sliders(ui, &params, setter),
                Block::Cabinet => self.cabinet_controls(ui, setter),
                Block::Phaser => {
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.phaser_rate_hz, setter, "Rate");
                        amount_knob(ui, &params.phaser_depth_octaves, setter, "Depth");
                        amount_knob(ui, &params.phaser_mix, setter, "Mix");
                    });
                }
                Block::Flanger => {
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.flanger_rate_hz, setter, "Rate");
                        amount_knob(ui, &params.flanger_depth_ms, setter, "Depth");
                        Knob::new(&params.flanger_feedback, setter, "Feedback", palette::TEXT_DIM).bipolar().show(ui);
                        amount_knob(ui, &params.flanger_mix, setter, "Mix");
                    });
                }
                Block::Chorus => {
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.chorus_rate_hz, setter, "Rate");
                        amount_knob(ui, &params.chorus_depth_ms, setter, "Depth");
                        amount_knob(ui, &params.chorus_mix, setter, "Mix");
                    });
                }
                Block::Delay => {
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.delay_time_ms, setter, "Time");
                        amount_knob(ui, &params.delay_feedback, setter, "Repeats");
                        neutral_knob(ui, &params.delay_level_db, setter, "Level");
                    });
                }
                Block::Echo => {
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.echo_time_ms, setter, "Time").on_hover_text("Glides like a tape motor when you turn it");
                        amount_knob(ui, &params.echo_feedback, setter, "Repeats");
                        neutral_knob(ui, &params.echo_level_db, setter, "Level");
                    });
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.echo_wobble, setter, "Wobble");
                        Knob::new(&params.echo_tone, setter, "Tone", palette::TEXT_DIM).bipolar().show(ui);
                    });
                }
                Block::Spring => {
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.spring_decay_s, setter, "Decay");
                        amount_knob(ui, &params.spring_mix, setter, "Mix");
                    });
                }
                Block::Reverb => {
                    ui.horizontal(|ui| {
                        section_label(ui, "Space");
                        controls::segmented(ui, &params.reverb_space, setter, SELECTED);
                    });
                    ui.horizontal_top(|ui| {
                        neutral_knob(ui, &params.reverb_decay_s, setter, "Decay");
                        amount_knob(ui, &params.reverb_mix, setter, "Mix");
                    });
                }
                Block::Amp => {}
            });
            ui.add_space(ROW_GAP);
            ui.vertical_centered(|ui| {
                if footswitch_button(ui, on, job_color(block)).clicked() {
                    set(setter, on_param, !on);
                }
            });
        });
    }

    /// Cabinet choice, LOAD IR…, the loaded IR's name, and where the chosen cabinet's curve comes from.
    fn cabinet_controls(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        ui.horizontal(|ui| {
            controls::segmented(ui, &self.params.cabinet, setter, SELECTED);
            ui.add_space(GROUP_GAP);
            let loading = *self.impulse_loading.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let button = widgets::toggle_button(ui, if loading { "LOADING…" } else { "LOAD IR…" }, false, SELECTED, !loading)
                .on_hover_text("Load a WAV impulse response of a cabinet (first channel used, up to 2 s)");
            if button.clicked() {
                self.load_impulse();
            }
        });
        let name = self.shared.impulse_name().unwrap_or_else(|| "none loaded".to_owned());
        let source = if self.params.cabinet.value() == Cabinet::YourIr { format!("Your IR: {name}") } else { self.params.cabinet.value().source().to_owned() };
        ui.label(RichText::new(source).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        let status = self.shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if !status.is_empty() {
            ui.label(RichText::new(status).font(theme::regular(size::SMALL)).color(palette::WARN));
        }
    }

    /// Opens a file dialog and loads the IR on its own thread (Polish Distortion's loader).
    fn load_impulse(&self) {
        let (shared, params, loaded, loading) = (self.shared.clone(), self.params.clone(), self.impulse_loaded.clone(), self.impulse_loading.clone());
        *loading.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        std::thread::spawn(move || {
            let picked: Option<PathBuf> = rfd::FileDialog::new().add_filter("WAV impulse response", &["wav", "WAV"]).pick_file();
            if let Some(path) = picked {
                // Before the host has started the plugin there is no rate yet; the next activate reloads the file.
                let rate = match shared.sample_rate.load(Ordering::Relaxed) as f64 {
                    rate if rate > 0.0 => rate,
                    _ => FALLBACK_RATE,
                };
                match ImpulseResponse::load(&path, rate) {
                    Ok(impulse) => {
                        shared.send_impulse(Some(impulse));
                        *params.impulse_path.write().unwrap_or_else(std::sync::PoisonError::into_inner) = path.to_string_lossy().into_owned();
                        shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
                        loaded.store(true, Ordering::Relaxed);
                    }
                    Err(error) => *shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = error,
                }
            }
            *loading.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        });
    }

    fn side_column(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let meters = self.meters();
        editor::level_card(ui, (meters.input_peak_db, meters.input_rms_db), (meters.output_peak_db, meters.output_rms_db), METER_FLOOR_DB);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.vertical_centered(|ui| {
                Knob::new(&self.params.input_db, setter, "Input", palette::TEXT_DIM).bipolar().show(ui).on_hover_text("Guitar level into the first pedal: 0 dB treats a full-scale input as 1 V");
                Knob::new(&self.params.output_db, setter, "Output", palette::TEXT_DIM).bipolar().show(ui);
            });
            let rate = self.shared.sample_rate.load(Ordering::Relaxed).max(1.0);
            ui.label(RichText::new(format!("Latency {:.2} ms ({LATENCY_SAMPLES} samples).", LATENCY_SAMPLES as f32 / rate * 1e3)).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        });
    }
}

fn enabled_param(params: &RigParams, block: Block) -> &BoolParam {
    match block {
        Block::Wah => &params.wah_on,
        Block::AutoWah => &params.auto_wah_on,
        Block::Compressor => &params.compressor_on,
        Block::Overdrive => &params.overdrive_on,
        Block::Drive => &params.drive_on,
        Block::Gate => &params.gate_on,
        Block::Eq => &params.eq_on,
        Block::Amp => &params.amp_on,
        Block::Cabinet => &params.cabinet_on,
        Block::Phaser => &params.phaser_on,
        Block::Flanger => &params.flanger_on,
        Block::Chorus => &params.chorus_on,
        Block::Delay => &params.delay_on,
        Block::Echo => &params.echo_on,
        Block::Spring => &params.spring_on,
        Block::Reverb => &params.reverb_on,
    }
}

fn footswitch_center(rect: Rect) -> Pos2 {
    pos2(rect.center().x, rect.bottom() - FOOTSWITCH_RADIUS - 8.0)
}

/// One chip: a stompbox for a pedal (LED, name, footswitch), a head with a grille strip for the amp, a
/// grille cloth for the cabinet.
fn paint_chip(painter: &egui::Painter, rect: Rect, block: Block, on: bool, selected: bool, hovered: bool, ghost: bool) {
    let color = job_color(block);
    let alpha = if ghost { 0.35 } else { 1.0 };
    let body = theme::mix(color, palette::CARD, if on { BODY_TINT_ON } else { BODY_TINT_OFF }).gamma_multiply(alpha);
    let (width, border) = if selected { (2.5, color) } else if hovered { (1.5, palette::TEXT_DIM) } else { (1.0, palette::CARD_BORDER) };
    painter.rect(rect, CornerRadius::same(CHIP_RADIUS), body, Stroke::new(width, border.gamma_multiply(alpha)), StrokeKind::Inside);
    let text_color = if on { palette::TEXT } else { palette::TEXT_DIM }.gamma_multiply(alpha);
    match block {
        Block::Amp => {
            // A head: grille strip across the top, the name below it.
            let grille = Rect::from_min_max(rect.left_top() + vec2(8.0, 8.0), pos2(rect.right() - 8.0, rect.top() + 26.0));
            painter.rect_filled(grille, CornerRadius::same(3), palette::BACKGROUND.gamma_multiply(alpha));
            for line in 1..4 {
                let y = grille.top() + line as f32 * grille.height() / 4.0;
                painter.line_segment([pos2(grille.left() + 3.0, y), pos2(grille.right() - 3.0, y)], Stroke::new(1.0, color.gamma_multiply(0.5 * alpha)));
            }
        }
        Block::Cabinet => {
            let grille = rect.shrink(8.0);
            painter.rect_filled(grille, CornerRadius::same(4), palette::BACKGROUND.gamma_multiply(alpha));
            painter.circle_stroke(grille.center() + vec2(0.0, -6.0), 14.0, Stroke::new(1.5, color.gamma_multiply(0.6 * alpha)));
        }
        _ => {}
    }
    let name_y = match block {
        Block::Amp => rect.top() + 34.0,
        Block::Cabinet => rect.bottom() - 22.0,
        _ => rect.top() + 12.0,
    };
    painter.text(pos2(rect.center().x, name_y), Align2::CENTER_TOP, block.name().to_uppercase(), theme::bold(size::SMALL), text_color);
    // LED (top-left) and footswitch (bottom), on every chip so every block switches the same way.
    painter.circle_filled(rect.left_top() + vec2(12.0, 12.0), LED_RADIUS, if on { color } else { palette::RAISED }.gamma_multiply(alpha));
    if block != Block::Cabinet {
        let center = footswitch_center(rect);
        // Filled in the block's colour while it's on, so the board reads at a glance.
        let fill = if on { color } else { palette::RAISED };
        painter.circle_filled(center, FOOTSWITCH_RADIUS, fill.gamma_multiply(alpha));
        painter.circle_stroke(center, FOOTSWITCH_RADIUS, Stroke::new(1.5, palette::TRACK.gamma_multiply(alpha)));
    }
}

/// The big round switch at the bottom of a stompbox panel.
fn footswitch_button(ui: &mut egui::Ui, on: bool, color: Color32) -> egui::Response {
    let radius = 20.0;
    let (rect, response) = ui.allocate_exact_size(vec2(2.0 * radius + 120.0, 2.0 * radius), Sense::click());
    let center = pos2(rect.left() + radius, rect.center().y);
    let hover = response.hovered();
    ui.painter().circle_filled(center, radius, palette::RAISED);
    ui.painter().circle_stroke(center, radius, Stroke::new(if hover { 2.5 } else { 1.5 }, if on { color } else { palette::TRACK }));
    ui.painter().circle_filled(center, radius * 0.55, if on { color.gamma_multiply(0.8) } else { palette::CARD_BORDER });
    let text = if on { "ON" } else { "OFF" };
    ui.painter().text(pos2(center.x + radius + 12.0, center.y), Align2::LEFT_CENTER, text, theme::bold(size::BODY), if on { palette::TEXT } else { palette::TEXT_DIM });
    response.on_hover_text("Footswitch: turn the pedal on or off")
}

/// Amp faceplate: a darker panel with piping along its edges, the knobs on it.
fn faceplate(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    let response = egui::Frame::new()
        .fill(palette::PANEL)
        .stroke(Stroke::new(1.5, theme::mix(family::MUSTARD, palette::CARD, 0.45)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 10 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contents(ui);
        })
        .response;
    // Pilot light, top right of the plate.
    ui.painter().circle_filled(response.rect.right_top() + vec2(-18.0, 16.0), 6.0, family::MUSTARD);
}

/// Seven vertical sliders like a graphic EQ pedal, then the level.
fn eq_sliders(ui: &mut egui::Ui, params: &RigParams, setter: &ParamSetter) {
    ui.horizontal_top(|ui| {
        for (index, band) in params.eq_bands.iter().enumerate() {
            eq_slider(ui, &band.gain_db, setter, &band_name(index));
        }
        ui.add_space(GROUP_GAP);
        eq_slider(ui, &params.eq_level_db, setter, "Level");
    });
}

const EQ_SLIDER_SIZE: Vec2 = Vec2::new(44.0, 150.0);

fn eq_slider(ui: &mut egui::Ui, param: &FloatParam, setter: &ParamSetter, label: &str) {
    ui.vertical(|ui| {
        ui.set_width(EQ_SLIDER_SIZE.x);
        let (rect, response) = ui.allocate_exact_size(EQ_SLIDER_SIZE, Sense::click_and_drag());
        let track = Rect::from_center_size(rect.center(), vec2(6.0, rect.height() - 16.0));
        let painter = ui.painter();
        painter.rect_filled(track, CornerRadius::same(3), palette::TRACK);
        painter.line_segment([pos2(track.left() - 8.0, track.center().y), pos2(track.right() + 8.0, track.center().y)], Stroke::new(1.0, palette::TEXT_DIM));
        let normalized = param.unmodulated_normalized_value();
        let y = track.bottom() - normalized * track.height();
        let knob = Rect::from_center_size(pos2(track.center().x, y), vec2(30.0, 12.0));
        painter.rect_filled(knob, CornerRadius::same(3), if response.dragged() || response.hovered() { palette::TEXT } else { palette::TEXT_DIM });
        if response.double_clicked() {
            set(setter, param, param.default_plain_value());
        } else {
            if response.drag_started() {
                setter.begin_set_parameter(param);
            }
            if response.dragged()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                setter.set_parameter_normalized(param, ((track.bottom() - pointer.y) / track.height()).clamp(0.0, 1.0));
            }
            if response.drag_stopped() {
                setter.end_set_parameter(param);
            }
        }
        response.on_hover_text(format!("{}: drag, double-click for 0 dB", param.name()));
        ui.label(RichText::new(label).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        ui.label(RichText::new(format!("{:+.1}", param.value())).font(theme::bold(size::SMALL)).color(palette::TEXT));
    });
}

/// The shared preset bar, grouped by sound; user presets in `~/.local/share/polish/rig/presets/`.
fn preset_bar() -> PresetBar {
    editor::preset_bar("rig", built_in().iter().map(|preset| (preset.group.to_owned(), preset.name.to_owned())), NO_PRESET)
}
