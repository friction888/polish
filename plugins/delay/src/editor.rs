use crate::dsp::Settings;
use crate::analysis::{METER_FLOOR_DB, MeterSnapshot, Shared};
use crate::dsp::measure::{self, Clarity, TARGET_C50_DB};

/// The picture's loop numbers are taken at this rate (filters at 1 kHz barely depend on it).
const PICTURE_RATE: f64 = 48_000.0;
use crate::dsp::wobble::MAX_PITCH_SWING;
use crate::params::DelayParams;
use crate::presets::BUILT_IN;
use egui::{Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use polish_ui::controls::{self, KNOB_MIN_WIDTH, Knob};
use polish_ui::header::header;
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED, amount_knob, neutral_knob, set};
use polish_ui::history::{self, AssistantUndo, History};
use polish_ui::presets::PresetBar;
use polish_ui::theme::{self, family, palette, size};
use polish_ui::graph::Memo;
use polish_ui::widgets::{self, ASSISTANT_GROUP_WIDTH, AssistantButton, AssistantStep, CHAIN_GAP, accent_card, card, toggle_button};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1100.0, 712.0);

// Two fixed peak columns (150) plus the card frame (34) and a little slack (Dynamics' width).
const SIDE_PANEL_WIDTH: f32 = 190.0;
const PICTURE_HEIGHT: f32 = 160.0;
/// The echo picture's level axis, dB against the dry signal.
const PICTURE_FLOOR_DB: f32 = -60.0;
const PICTURE_GRID_DB: [f32; 3] = [-20.0, -40.0, -60.0];
/// It shows at least four repeats and at most this many bars.
const PICTURE_MIN_REPEATS: f64 = 4.0;
const PICTURE_MAX_REPEATS: usize = 64;
const BAR_WIDTH: f32 = 6.0;
/// Room for the picture's dB labels ("-60") left of the plot.
const DB_LABEL_WIDTH: f32 = 32.0;
/// C50's early window.
const CLARITY_WINDOW_S: f64 = 0.05;
const NO_PRESET: &str = "Default";
/// Clarity bands (Polish Reverb's, accepted 2026-11-09).
const SUBTLE_C50_DB: f64 = 10.0;
const CLEAR_C50_DB: f64 = 3.0;
const SPACIOUS_C50_DB: f64 = 0.0;
/// FIT LEVEL counts as done within this of the fitted level.
const FIT_TOLERANCE_DB: f64 = 0.1;
/// Tails longer than this pile into the next phrase (RESEARCH.md "Tail").
const LONG_TAIL_BARS: f64 = 4.0;
/// Wobble bands, as peak pitch swing (RESEARCH.md "Wobble").
const AUDIBLE_WOBBLE: f64 = 0.0035;
const SEASICK_WOBBLE: f64 = 0.01;
const CARDS_HEIGHT: f32 = 376.0;
/// An accent card's frame: padding 16 each side (18 on top) and a 1 pt border.
const CARD_FRAME_WIDTH: f32 = 34.0;
const CARD_FRAME_HEIGHT: f32 = 36.0;
/// Card content height, so all four cards end on one line.
const CARD_CONTENT_HEIGHT: f32 = CARDS_HEIGHT - CARD_FRAME_HEIGHT;
/// Chain arrows run between the cards at this height below their top.
const ARROW_Y: f32 = 140.0;
const NOTE_MENU_WIDTH: f32 = 90.0;
const QUARTERS_PER_BAR: f64 = 4.0;

pub struct DelayEditor {
    params: Arc<DelayParams>,
    shared: Arc<Shared>,
    history: History,
    assistant_undo: AssistantUndo,
    preset_bar: PresetBar,
    /// Duck dip shown in the picture and the DUCK card.
    duck_db: f32,
    /// Repeat loss and tone level (dB) for the echo picture, keyed on the settings.
    picture_levels: Memo<Settings, (f64, f64)>,
}

/// Debug start state for the margin check (`POLISH_DELAY_DEMO=1`): the longest verdict, readouts and
/// status text the window can show.
const DEMO_CLARITY: Clarity = Clarity { c50_db: -12.4, fit_level_db: None, tail_seconds: 99.0 };
const DEMO_METERS: MeterSnapshot = MeterSnapshot { input_rms_db: -46.8, output_rms_db: -46.8, input_peak_db: -46.8, output_peak_db: -46.8 };
const DEMO_DUCK_DB: f32 = 7.5;

impl DelayEditor {
    pub fn new(params: Arc<DelayParams>, shared: Arc<Shared>) -> Self {
        Self {
            params,
            shared,
            history: History::default(),
            assistant_undo: AssistantUndo::default(),
            preset_bar: preset_bar(),
            duck_db: 0.0,
            picture_levels: Memo::default(),
        }
    }
}

impl Body for DelayEditor {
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
        self.duck_db = if demo() { DEMO_DUCK_DB } else { self.shared.duck_db.swap(0.0, Ordering::Relaxed) };
        editor::window(ui, "polish-delay-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui);
            ui.add_space(ROW_GAP);
            editor::columns(
                ui,
                self,
                SIDE_PANEL_WIDTH,
                |ui, editor| {
                    editor.echo_picture(ui);
                    ui.add_space(GAP);
                    editor.module_cards(ui, &setter);
                },
                |ui, editor| editor.side_column(ui, &setter),
            );
        });
    }
}

fn clarity_verdict(c50_db: f64) -> &'static str {
    match c50_db {
        db if db >= SUBTLE_C50_DB => "Subtle: felt more than heard",
        db if db >= CLEAR_C50_DB => "Clear: echoes sit apart from the dry sound",
        db if db >= SPACIOUS_C50_DB => "Spacious: echoes fill the gaps",
        _ => "Washed out: echoes blur the dry sound",
    }
}

fn wobble_verdict(swing: f64) -> &'static str {
    match swing {
        s if s <= 0.0 => "off",
        s if s < AUDIBLE_WOBBLE => "subtle",
        s if s <= SEASICK_WOBBLE => "tape",
        _ => "seasick",
    }
}

fn small(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text).font(theme::regular(size::SMALL)).color(color)
}

impl DelayEditor {
    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Delay", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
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

    /// No listening: the echoes' clarity is measured from the settings, so APPLY (FIT LEVEL) is offered
    /// as soon as the Echo level is off the target, then UNDO.
    fn assistant(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let clarity = self.clarity();
        let hint = format!("Sets Echo level so C50 is {TARGET_C50_DB:+.0} dB: echoes you feel more than hear, with room for a reverb");
        let current_db = self.params.echo_level_db.value() as f64;
        let sentence;
        let step = match clarity {
            _ if self.assistant_undo.can_undo() => {
                AssistantStep::say("Echo level set: felt more than heard. UNDO puts it back.").button(AssistantButton::Undo, "Put the Echo level from before APPLY back")
            }
            None => AssistantStep::say("Measuring the echoes…"),
            Some(Clarity { fit_level_db: None, .. }) => {
                AssistantStep::say("No echo level is that clear here: echoes under 50 ms always are, long feedback never is.").warn()
            }
            Some(Clarity { fit_level_db: Some(level), .. }) if (level - current_db).abs() < FIT_TOLERANCE_DB => {
                AssistantStep::say("Echo level fits: felt more than heard, clear of the dry sound.")
            }
            Some(Clarity { fit_level_db: Some(level), .. }) => {
                let direction = if level < current_db { "down" } else { "up" };
                sentence = format!("APPLY turns the echoes {direction} to {level:.1} dB, clear of the dry sound.");
                AssistantStep::say(&sentence).button(AssistantButton::Apply, &hint)
            }
        };
        match widgets::assistant_group(ui, ASSISTANT_GROUP_WIDTH, step) {
            Some(AssistantButton::Apply) => {
                if let Some(Clarity { fit_level_db: Some(level), .. }) = clarity {
                    self.assistant_undo.remember(history::capture(&*self.params), Instant::now());
                    set(&gui.param_setter(), &self.params.echo_level_db, level as f32);
                }
            }
            Some(AssistantButton::Undo) => self.assistant_undo.undo(&*self.params, gui),
            _ => {}
        }
    }

    fn clarity(&self) -> Option<Clarity> {
        if demo() { Some(DEMO_CLARITY) } else { self.shared.clarity() }
    }

    /// The measurement in the picture's corner: the clarity in words and the tail in bars (C50 on hover).
    fn clarity_readout(&self, painter: &egui::Painter, top_right: egui::Pos2) {
        let Some(found) = self.clarity() else {
            return;
        };
        let bars = found.tail_seconds / (QUARTERS_PER_BAR * 60.0 / self.shared.tempo());
        let color = if found.c50_db < SPACIOUS_C50_DB || bars > LONG_TAIL_BARS { palette::WARN } else { palette::TEXT };
        let text = format!("{} · tail {bars:.1} bars", clarity_verdict(found.c50_db));
        painter.text(top_right, Align2::RIGHT_TOP, text, theme::bold(size::SMALL), color);
    }

    /// Dry hit and each repeat as a bar on a time axis (left yellow, right pink, both green), the 50 ms
    /// clarity window, and the live duck dip as the part of each bar it takes away.
    fn echo_picture(&mut self, ui: &mut egui::Ui) {
        let settings = self.params.settings();
        let tempo = self.shared.tempo();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), PICTURE_HEIGHT), Sense::hover());
        if let Some(found) = self.clarity() {
            response.on_hover_text(format!(
                "C50 {:+.1} dB: echo energy in the first 50 ms against everything later. Below 0 dB the echoes blur the dry sound.",
                found.c50_db
            ));
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let inner = rect.shrink2(Vec2::new(14.0, 12.0));
        let plot = Rect::from_min_max(pos2(inner.left() + DB_LABEL_WIDTH, inner.top() + 18.0), pos2(inner.right(), inner.bottom() - 16.0));
        let period = settings.time.seconds(tempo);
        // The loop's loss per repeat and the tone's level, measured only when the settings change.
        let &(repeat_loss_db, tone_db) = self.picture_levels.get(settings, |settings| {
            (20.0 * measure::loop_gain(settings, PICTURE_RATE).max(1e-6).log10(), measure::loop_filter_db(settings, PICTURE_RATE))
        });
        let audible_repeats = if repeat_loss_db < -1e-3 { (PICTURE_FLOOR_DB as f64 / repeat_loss_db).ceil() } else { PICTURE_MAX_REPEATS as f64 };
        let repeats = audible_repeats.clamp(1.0, PICTURE_MAX_REPEATS as f64);
        let span = period * repeats.max(PICTURE_MIN_REPEATS) * 1.05;
        // The dry bar is centred on 0 s, so time starts one bar width in from the dB labels.
        let x = |seconds: f64| plot.left() + BAR_WIDTH + (plot.width() - BAR_WIDTH) * (seconds / span) as f32;
        let y = |db: f64| plot.top() + plot.height() * ((db as f32) / PICTURE_FLOOR_DB).clamp(0.0, 1.0);

        painter.rect_filled(Rect::from_min_max(pos2(x(0.0), plot.top()), pos2(x(CLARITY_WINDOW_S).max(x(0.0) + 2.0), plot.bottom())), CornerRadius::ZERO, palette::RAISED);
        for db in PICTURE_GRID_DB {
            painter.hline(plot.x_range(), y(db as f64), Stroke::new(1.0, palette::TRACK));
            painter.text(pos2(inner.left(), y(db as f64)), Align2::LEFT_CENTER, format!("{db:.0}"), theme::regular(size::SMALL), palette::TEXT_DIM);
        }
        let bar = |seconds: f64, db: f64, color: Color32| {
            let left = x(seconds) - BAR_WIDTH / 2.0;
            painter.rect_filled(Rect::from_min_max(pos2(left, y(db)), pos2(left + BAR_WIDTH, plot.bottom())), CornerRadius::same(2), color);
        };
        bar(0.0, 0.0, palette::TEXT);
        let first_db = settings.echo_level_db + tone_db;
        for n in 1..=repeats as usize {
            let level = first_db + repeat_loss_db * (n - 1) as f64;
            if level < PICTURE_FLOOR_DB as f64 || settings.echo_gain() == 0.0 {
                break;
            }
            let color = match (settings.ping_pong, n % 2) {
                (false, _) => family::TURQUOISE,
                (true, 1) => family::MUSTARD,
                (true, _) => family::PINK,
            };
            let seconds = period * n as f64;
            bar(seconds, level, theme::mix(color, palette::CARD, 0.35));
            bar(seconds, level + self.duck_db as f64, color);
        }
        let legend = if settings.ping_pong { "ECHOES  mustard: left · pink: right · faded: ducked" } else { "ECHOES  bars: each repeat · faded: ducked" };
        painter.text(plot.left_top() + Vec2::new(0.0, -16.0), Align2::LEFT_TOP, legend, theme::regular(size::SMALL), palette::TEXT_DIM);
        self.clarity_readout(&painter, plot.right_top() + Vec2::new(0.0, -16.0));
        painter.text(pos2(x(CLARITY_WINDOW_S) + 4.0, plot.top() + 2.0), Align2::LEFT_TOP, "50 ms", theme::regular(size::SMALL), palette::TEXT_DIM);
        let axis = if settings.time.sync { format!("{:.0} ms per repeat · {:.0} BPM", period * 1e3, tempo) } else { format!("{:.0} ms per repeat", period * 1e3) };
        painter.text(pos2(plot.right(), plot.bottom() + 3.0), Align2::RIGHT_TOP, format!("{axis} · {span:.1} s shown"), theme::regular(size::SMALL), palette::TEXT_DIM);
    }

    /// ECHO is as wide as its row of three knobs; TONE, TAPE and DUCK stack two knobs and share the rest. Each card is placed
    /// in an exact outer rect, so frames and arrows never push the row past the column.
    fn module_cards(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let free = ui.available_width() - CHAIN_GAP * 3.0;
        let echo_width = 3.0 * KNOB_MIN_WIDTH + 2.0 * ui.spacing().item_spacing.x + CARD_FRAME_WIDTH;
        let widths = [echo_width, (free - echo_width) / 3.0, (free - echo_width) / 3.0, (free - echo_width) / 3.0];
        let top_left = ui.cursor().min;
        let mut x = top_left.x;
        let mut rects = Vec::new();
        let cards: [&dyn Fn(&mut egui::Ui); 4] = [
            &|ui| self.echo_card(ui, setter),
            &|ui| self.tone_card(ui, setter),
            &|ui| self.tape_card(ui, setter),
            &|ui| self.duck_card(ui, setter),
        ];
        for (show, width) in cards.iter().zip(widths) {
            let slot = Rect::from_min_size(pos2(x, top_left.y), Vec2::new(width, CARDS_HEIGHT));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot).layout(egui::Layout::top_down(egui::Align::Min)));
            show(&mut child);
            rects.push(Rect::from_min_max(slot.min, pos2(slot.right(), slot.top() + ARROW_Y)));
            x += width + CHAIN_GAP;
        }
        ui.allocate_space(Vec2::new(free, CARDS_HEIGHT));
        let chips: Vec<Rect> = rects.iter().map(|r| Rect::from_min_max(pos2(r.left(), r.bottom() - 1.0), pos2(r.right(), r.bottom()))).collect();
        widgets::chain_arrows(ui.painter(), &chips);
    }

    fn echo_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            ui.set_min_height(CARD_CONTENT_HEIGHT);
            controls::panel_title(ui, "ECHO", palette::TEXT, "When the repeats come and how many.");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let sync = params.sync.value();
                if toggle_button(ui, "SYNC", sync, SELECTED, true).on_hover_text("Lock the time to the song's tempo").clicked() {
                    set(setter, &params.sync, !sync);
                }
                ui.add_enabled_ui(sync, |ui| {
                    ui.allocate_ui(Vec2::new(NOTE_MENU_WIDTH, ui.available_height()), |ui| controls::dropdown(ui, "note", &params.note, setter));
                });
            });
            ui.add_enabled_ui(params.sync.value(), |ui| controls::segmented(ui, &params.feel, setter, SELECTED));
            ui.add_space(4.0);
            ui.horizontal_top(|ui| {
                ui.add_enabled_ui(!params.sync.value(), |ui| {
                    let knob = Knob::new(&params.time_ms, setter, "Time", palette::TEXT_DIM);
                    let knob = if params.sync.value() { knob.showing(format!("{:.0} ms", self.params.settings().time.seconds(self.shared.tempo()) * 1e3)) } else { knob };
                    knob.show(ui).on_hover_text("Free time when SYNC is off (under SYNC it shows the synced time). Slapback 60–180 ms; under 40 ms it thickens instead of echoing");
                });
                amount_knob(ui, &params.feedback, setter, "Feedback").on_hover_text("How much of each echo comes back. 25 %: each repeat 12 dB quieter");
                amount_knob(ui, &params.width, setter, "Width").on_hover_text("0 % puts the echoes in the middle");
            });
            let on = params.ping_pong.value();
            if toggle_button(ui, "PING-PONG", on, SELECTED, true).on_hover_text("Repeats bounce left, right, left…").clicked() {
                set(setter, &params.ping_pong, !on);
            }
        });
    }

    fn tone_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            ui.set_min_height(CARD_CONTENT_HEIGHT);
            controls::panel_title(ui, "TONE", palette::TEXT, "Thinner, darker repeats.");
            ui.add_space(6.0);
            neutral_knob(ui, &params.low_cut_hz, setter, "Low cut").on_hover_text("Keeps the echoes out of the bass (usually 150–300 Hz)");
            neutral_knob(ui, &params.high_cut_hz, setter, "High cut").on_hover_text("Darker repeats sit behind the dry sound. Tape about 3 kHz, analog down to 1.5 kHz");
        });
    }

    fn tape_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        let swing = params.wobble.value() as f64 * MAX_PITCH_SWING;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            ui.set_min_height(CARD_CONTENT_HEIGHT);
            controls::panel_title(ui, "TAPE", palette::TEXT, "Soft peaks, bent pitch.");
            ui.add_space(6.0);
            amount_knob(ui, &params.drive, setter, "Drive").on_hover_text("Rounds off loud echoes like tape; quiet ones stay as they are");
            amount_knob(ui, &params.wobble, setter, "Wobble").on_hover_text("Wow and flutter: the echoes drift in pitch. Just audible from about 0.35 %");
            let color = if swing > SEASICK_WOBBLE { palette::WARN } else { palette::TEXT_DIM };
            ui.label(small(format!("±{:.2} % · {}", swing * 100.0, wobble_verdict(swing)), color));
        });
    }

    fn duck_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            ui.set_min_height(CARD_CONTENT_HEIGHT);
            controls::panel_title(ui, "DUCK", palette::TEXT, "Dips while you play.");
            ui.add_space(6.0);
            amount_knob(ui, &params.duck, setter, "Amount").on_hover_text("100 %: echoes 10 dB down while the input plays, back within 0.4 s of a gap");
            neutral_knob(ui, &params.duck_threshold_db, setter, "Threshold").on_hover_text("Input level where ducking is fully on; it starts 20 dB below");
            ui.label(small(format!("dip {:.1} dB", self.duck_db), palette::TEXT_DIM));
        });
    }

    fn side_column(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let meters = if demo() { DEMO_METERS } else { self.shared.meters() };
        editor::level_card(ui, (meters.input_peak_db, meters.input_rms_db), (meters.output_peak_db, meters.output_rms_db), METER_FLOOR_DB);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.vertical_centered(|ui| {
                Knob::new(&self.params.echo_level_db, setter, "Echo level", palette::TEXT_DIM)
                    .large()
                    .show(ui)
                    .on_hover_text("Loudness of the echoes against the dry sound; the assistant's APPLY sets it by measurement");
            });
            controls::segmented(ui, &self.params.mode, setter, SELECTED);
            ui.label(small("SEND: echoes only, for an effects track. Latency 0.", palette::TEXT_DIM));
        });
    }
}

fn demo() -> bool {
    editor::demo_mode("DELAY").is_some()
}

/// The shared preset bar grouped by source; user presets in `~/.local/share/polish/delay/presets/`.
fn preset_bar() -> PresetBar {
    editor::preset_bar("delay", BUILT_IN.iter().map(|preset| (preset.group.to_owned(), preset.name.to_owned())), NO_PRESET)
}
