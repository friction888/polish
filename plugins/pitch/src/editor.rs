//! The editor window (mock-up version 3, approved 2026-11-26): transport and capture on top, the mint
//! assistant bar with in-key harmony buttons and FIX TUNING, the tool row, then voices | note grid | note card.

use crate::engine::{Loading, Shared, View};
use crate::reaper::Clip;
use crate::key::{self, Key, Scale};
use crate::notes::{self, FRAME_SECONDS, hz_to_midi};
use crate::params::PitchParams;
use crate::session::{FORMANT_LIMIT_CENTS, NoteEdit, Session, VoiceNote};
use atomic_float::AtomicF32;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use nice_plug::context::gui::{AsyncExecutor, GuiContext};
use nice_plug::editor::dpi::LogicalSize;
use polish_ui::controls::value_knob;
use polish_ui::editor::{self, Body, GAP, ROW_GAP, SELECTED};
use polish_ui::header::header;
use polish_ui::theme::{self, family, palette, size};
use polish_ui::widgets::{assistant_label, card, section_label, toggle_button};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1240.0, 780.0);
const VOICES_WIDTH: f32 = 250.0;
/// Two knob columns (84 each) plus the card frame (34).
const CARD_WIDTH: f32 = 2.0 * polish_ui::controls::KNOB_MIN_WIDTH + 34.0;
const KEYS_WIDTH: f32 = 46.0;
const RULER_HEIGHT: f32 = 18.0;
/// The strip under the notes that shows and moves the zoomed view.
const SCROLLBAR_HEIGHT: f32 = 12.0;
/// The grid shows the notes with this many semitones of room, and at least an octave.
const PITCH_MARGIN: f64 = 3.0;
const SHORTEST_PITCH_RANGE: f64 = 12.0;
/// A note within 10 cents of its target counts as in tune (expert tolerance, Polish Vocal research).
const IN_TUNE_SEMITONES: f64 = 0.10;
/// Drag scales: pixels per unit change.
const PIXELS_PER_AMOUNT: f64 = 100.0;
const CENTS_PER_PIXEL: f64 = 5.0;
const DB_PER_PIXEL: f64 = 0.1;
/// Recording red (Pierre's red, DESIGN.md).
const CAPTURE_COLOR: Color32 = palette::OVER;
/// Lead turquoise, then pink and mustard as in the mock-up, then lavender and green.
const VOICE_COLORS: [Color32; 5] = [family::TURQUOISE, family::PINK, family::MUSTARD, palette::FLOW, Color32::from_rgb(0x8f, 0xd1, 0x6a)];
const SHORTEST_VIEW_SECONDS: f64 = 0.5;
/// Drawn curves kept between frames; cleared past this (a drag makes a new curve every frame).
const MEMO_LIMIT: usize = 4_000;
/// The start screen asks REAPER for the track's clips this often, so new or moved clips show up.
const CLIPS_ASK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// How often Pitch reads REAPER's edit cursor, so its line follows REAPER's yellow one.
const CURSOR_READ_EVERY: std::time::Duration = std::time::Duration::from_millis(100);
/// Start screen: the column of clips, and each clip card's height.
const START_COLUMN_WIDTH: f32 = 620.0;
const CLIP_CARD_HEIGHT: f32 = 56.0;
const START_SHOWN_CLIPS: usize = 6;
/// Loading screen: the progress card, and the analysis speed assumed until progress is known (all cores).
const LOADING_CARD_WIDTH: f32 = 520.0;
const ESTIMATE_SECONDS_PER_SECOND: f64 = 0.05;

/// Harmony buttons: label and scale steps (`harmony.md` §3: thirds and sixths, a quiet fifth, octave).
const HARMONIES: [(&str, &str, i64); 5] =
    [("3RD ABOVE", "3rd above", 2), ("5TH ABOVE", "5th above", 4), ("6TH ABOVE", "6th above", 5), ("3RD BELOW", "3rd below", -2), ("OCTAVE", "Octave", 7)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pitch,
    Drift,
    Vibrato,
    Formant,
    Level,
    Time,
    Split,
    Draw,
}

const TOOLS: [(Tool, &str, &str); 8] = [
    (Tool::Pitch, "PITCH", "Drag notes up or down"),
    (Tool::Drift, "DRIFT", "Drag up to keep the slow pitch drift, down to flatten it"),
    (Tool::Vibrato, "VIBRATO", "Drag up for more vibrato, down for less"),
    (Tool::Formant, "FORMANT", "Drag up or down to make the voice smaller or bigger"),
    (Tool::Level, "LEVEL", "Drag up or down to make notes louder or quieter"),
    (Tool::Time, "TIME", "Drag notes earlier or later"),
    (Tool::Split, "SPLIT", "Click a note where it should split in two"),
    (Tool::Draw, "DRAW NOTE", "Drag across a harmony voice to sing a new note there (only where the take has singing)"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Snap {
    Key,
    Semitone,
    Off,
}

/// A drag in progress: where it started and the dragged notes' edits at that moment.
struct Drag {
    origin: Pos2,
    edits: Vec<(usize, NoteEdit)>,
}

/// What the grid maps: seconds from the take's start → x, MIDI pitch → y.
#[derive(Clone, Copy)]
struct Frame {
    notes: Rect,
    from: f64,
    seconds: f64,
    low: f64,
    high: f64,
}

impl Frame {
    fn x(&self, seconds: f64) -> f32 {
        self.notes.left() + ((seconds - self.from) / self.seconds) as f32 * self.notes.width()
    }

    fn seconds_at(&self, x: f32) -> f64 {
        self.from + ((x - self.notes.left()) / self.notes.width()) as f64 * self.seconds
    }

    fn y(&self, pitch: f64) -> f32 {
        self.notes.bottom() - ((pitch - self.low) / (self.high - self.low)) as f32 * self.notes.height()
    }

    fn pitch_at(&self, y: f32) -> f64 {
        self.low + ((self.notes.bottom() - y) / self.notes.height()) as f64 * (self.high - self.low)
    }

    fn row_height(&self) -> f32 {
        self.notes.height() / (self.high - self.low) as f32
    }
}

pub struct PitchEditor {
    params: Arc<PitchParams>,
    shared: Arc<Shared>,
    executor: AsyncExecutor<crate::PolishPitch>,
    /// When the start screen last asked REAPER for the track's clips.
    clips_asked: Option<std::time::Instant>,
    cursor_read: Option<std::time::Instant>,
    /// REAPER's edit cursor as last followed, so only REAPER's own moves move Pitch's line.
    followed_cursor: Option<f64>,
    /// The track's only clip was opened by itself once; never again in this window.
    opened_single_clip: bool,
    voice: usize,
    selected: BTreeSet<usize>,
    tool: Tool,
    snap: Snap,
    by_tuning: bool,
    hear_while_dragging: bool,
    /// Session history: every finished gesture is one step.
    undo: Vec<Session>,
    redo: Vec<Session>,
    committed: Session,
    /// The other of A/B, and whether B is the one playing.
    other: Option<Session>,
    on_b: bool,
    /// Visible time range (seconds from the take's start); `None` fits the take.
    zoom: Option<(f64, f64)>,
    drag: Option<Drag>,
    /// Where a loop drag on the ruler started (seconds).
    loop_drag: Option<f64>,
    /// Notes copied with Ctrl+C, pasted at the line with Ctrl+V.
    clipboard: Vec<VoiceNote>,
    /// A right-button drag selecting notes.
    box_select: polish_ui::box_select::BoxSelect,
    /// A note being drawn: start and end (seconds from the take's start) and pitch (MIDI).
    drawing: Option<(f64, f64, f64)>,
    /// A one-line message from the last action (empty when none).
    notice: String,
    /// Files CLEAN UP found; the next press deletes them.
    cleanup: Option<Vec<std::path::PathBuf>>,
    /// Shift-CAPTURE was pressed once over a take; the next press arms a new take.
    confirm_capture: bool,
    /// LOAD WAV… was pressed once over a take; the next press picks the file.
    confirm_load: bool,
    /// The plugin's transport before HEAR WHILE DRAGGING took it over.
    saved_transport: Option<(bool, bool, i64, i64)>,
    /// The take the history belongs to.
    take: Option<Arc<View>>,
    /// Drawn pitch curves by note and edit (Hz per frame).
    curves: std::cell::RefCell<std::collections::HashMap<u64, Arc<Vec<f64>>>>,
}

impl PitchEditor {
    pub fn new(params: Arc<PitchParams>, shared: Arc<Shared>, executor: AsyncExecutor<crate::PolishPitch>) -> Self {
        let committed = params.session.read().unwrap().clone();
        Self {
            params,
            shared,
            executor,
            clips_asked: None,
            cursor_read: None,
            followed_cursor: None,
            opened_single_clip: false,
            voice: 0,
            selected: BTreeSet::new(),
            tool: Tool::Pitch,
            snap: Snap::Key,
            by_tuning: false,
            hear_while_dragging: false,
            undo: Vec::new(),
            redo: Vec::new(),
            committed,
            other: None,
            on_b: false,
            zoom: None,
            drag: None,
            loop_drag: None,
            clipboard: Vec::new(),
            box_select: Default::default(),
            drawing: None,
            notice: String::new(),
            confirm_capture: false,
            confirm_load: false,
            cleanup: None,
            saved_transport: None,
            curves: Default::default(),
            take: None,
        }
    }

    fn selection(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    /// FIX TUNING on notes `selected` of the selected voice (all of them when empty).
    fn fix_tuning(&self, session: &mut Session, selected: &[usize]) {
        let key = session.key;
        let snap_to_key = self.snap == Snap::Key;
        session.fix_tuning(self.voice, selected, IN_TUNE_SEMITONES, |pitch| if snap_to_key { key.nearest(pitch) as f64 } else { pitch.round() });
    }

    /// The pitch FIX TUNING and snapping aim for.
    fn target(&self, key: Key, pitch: f64) -> f64 {
        match self.snap {
            Snap::Key => key.nearest(pitch) as f64,
            Snap::Semitone | Snap::Off => pitch.round(),
        }
    }

    fn status(&self, session: &Session, view: Option<&View>) -> String {
        let shared = &self.shared;
        if shared.no_position.load(Ordering::Relaxed) {
            return "no song position from the host".into();
        }
        if shared.capturing.load(Ordering::Relaxed) {
            return format!("capturing… {:.1} s", shared.capture_seconds.load(Ordering::Relaxed));
        }
        if shared.armed.load(Ordering::Relaxed) {
            return "play the vocal in REAPER".into();
        }
        match view {
            Some(view) => format!("take {} · {}", clock(view.seconds()), session.key.name()),
            None => "no take yet".into(),
        }
    }
}

/// m:ss.s
fn clock(seconds: f64) -> String {
    let minutes = (seconds / 60.0).floor();
    format!("{minutes:.0}:{:04.1}", seconds - minutes * 60.0)
}

fn voice_color(index: usize) -> Color32 {
    VOICE_COLORS[index % VOICE_COLORS.len()]
}

/// "G4 +12 c"
fn pitch_text(pitch: f64) -> String {
    let nearest = pitch.round();
    let cents = ((pitch - nearest) * 100.0).round();
    if cents == 0.0 { key::note_name(nearest as i64) } else { format!("{} {cents:+.0} c", key::note_name(nearest as i64)) }
}

fn small_button(ui: &mut Ui, text: &str, on: bool, color: Color32) -> egui::Response {
    let label = RichText::new(text).font(theme::bold(size::SMALL)).color(if on { palette::BACKGROUND } else { palette::TEXT });
    ui.add(egui::Button::new(label).fill(if on { color } else { palette::RAISED }).stroke(Stroke::NONE).min_size(vec2(22.0, 20.0)))
}

impl Body for PitchEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn opened(&mut self, _gui: &GuiContext) {
        // Debug start state for screenshots: the mock-up's selection, loop and playhead.
        let demo = polish_ui::editor::demo_mode("PITCH");
        if demo.as_deref() == Some("editor-tuning") {
            self.by_tuning = true;
            self.selected = BTreeSet::from([3]);
        }
        if demo.as_deref() == Some("editor") {
            self.voice = 1;
            self.selected = BTreeSet::from([3]);
        }
        if demo.is_some_and(|demo| demo.starts_with("editor")) {
            let rate = 48_000.0;
            self.shared.loop_start.store((1.8 * rate) as i64, Ordering::Relaxed);
            self.shared.loop_end.store((5.4 * rate) as i64, Ordering::Relaxed);
            self.shared.looping.store(true, Ordering::Relaxed);
            self.shared.playhead.store((3.2 * rate) as i64, Ordering::Relaxed);
            self.committed = self.params.session.read().unwrap().clone();
            self.take = self.shared.view();
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, _gui: &GuiContext) {
        let mut session = self.params.session.read().unwrap().clone();
        let before = session.clone();
        if self.curves.borrow().len() > MEMO_LIMIT {
            self.curves.borrow_mut().clear();
        }
        let view = self.shared.view();
        self.voice = self.voice.min(session.voices.len().saturating_sub(1));
        self.selected.retain(|&index| session.voices.get(self.voice).is_some_and(|voice| index < voice.notes.len()));
        let same_take = match (&view, &self.take) {
            (Some(view), Some(take)) => Arc::ptr_eq(view, take),
            (None, None) => true,
            _ => false,
        };
        if !same_take {
            // A new take (or the project's take loaded): its session is the starting point, not an undo step.
            self.take = view.clone();
            self.committed = session.clone();
            self.undo.clear();
            self.redo.clear();
            self.other = None;
            self.on_b = false;
            self.selected.clear();
            self.zoom = None;
        }

        editor::window(ui, "polish-pitch-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.top_row(ui, &mut session, view.as_deref());
            ui.add_space(ROW_GAP);
            self.assistant_bar(ui, &mut session);
            ui.add_space(ROW_GAP);
            self.tool_row(ui);
            ui.add_space(ROW_GAP);
            // Room for the bottom row (a 28 pt button), its gap, and the note card frame that grows past the row.
            let height = (ui.available_height() - 28.0 - ROW_GAP - 8.0).max(200.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(VOICES_WIDTH, height), egui::Layout::top_down(egui::Align::Min), |ui| self.voices_card(ui, &mut session));
                ui.add_space(GAP - ui.spacing().item_spacing.x);
                let grid_width = (ui.available_width() - CARD_WIDTH - GAP).max(200.0);
                self.grid(ui, &mut session, view.as_deref(), vec2(grid_width, height));
                ui.add_space(GAP - ui.spacing().item_spacing.x);
                ui.allocate_ui_with_layout(vec2(CARD_WIDTH, height), egui::Layout::top_down(egui::Align::Min), |ui| self.note_card(ui, &mut session));
            });
            ui.add_space(ROW_GAP);
            self.bottom_row(ui, &mut session, view.as_deref());
        });

        if session != before {
            *self.params.session.write().unwrap() = session.clone();
        }
        // One undo step per finished gesture: commit once no button is held.
        if session != self.committed && !ui.input(|input| input.pointer.any_down()) {
            self.undo.push(std::mem::replace(&mut self.committed, session));
            self.redo.clear();
        }
    }
}

impl PitchEditor {
    fn top_row(&mut self, ui: &mut Ui, session: &mut Session, view: Option<&View>) {
        let status = self.status(session, view);
        let params = self.params.clone();
        header(ui, "Pitch", &params.ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            let shared = self.shared.clone();
            let armed = shared.armed.load(Ordering::Relaxed);
            let label = if self.confirm_capture { "● NEW TAKE?" } else { "● CAPTURE" };
            let shift = ui.input(|input| input.modifiers.shift);
            let response = toggle_button(ui, label, armed || self.confirm_capture, CAPTURE_COLOR, true).on_hover_text(
                "Press, then play the vocal in REAPER; stopping REAPER ends the capture. Over a take, what you sing replaces that stretch and edits elsewhere stay. Shift-click starts a new take (all edits go).",
            );
            if response.clicked() {
                if armed {
                    shared.armed.store(false, Ordering::Relaxed);
                } else if self.confirm_capture {
                    // Second press of NEW TAKE?: the next capture replaces the take and its edits.
                    shared.replace_take.store(true, Ordering::Relaxed);
                    shared.armed.store(true, Ordering::Relaxed);
                    self.confirm_capture = false;
                    self.notice.clear();
                } else if shift && view.is_some() {
                    self.confirm_capture = true;
                    self.notice = "Press NEW TAKE? again to start a new take; this take's edits will be lost.".into();
                } else {
                    shared.replace_take.store(false, Ordering::Relaxed);
                    shared.armed.store(true, Ordering::Relaxed);
                }
            }
            self.load_button(ui, view.is_some());
            ui.label(RichText::new(status).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
            ui.add_space(12.0);
            let playing = shared.play.load(Ordering::Relaxed);
            if toggle_button(ui, "▶ PLAY", playing, SELECTED, view.is_some()).on_hover_text("Play inside the plugin while REAPER is stopped").clicked() {
                shared.play.store(!playing, Ordering::Relaxed);
            }
            let looping = shared.looping.load(Ordering::Relaxed);
            if toggle_button(ui, "LOOP", looping, SELECTED, view.is_some()).on_hover_text("Drag on the time ruler to set the loop").clicked() {
                if !looping && shared.loop_end.load(Ordering::Relaxed) <= shared.loop_start.load(Ordering::Relaxed) {
                    self.loop_selection(session, view);
                }
                shared.looping.store(!looping, Ordering::Relaxed);
            }
            if toggle_button(ui, "HEAR WHILE DRAGGING", self.hear_while_dragging, SELECTED, true).clicked() {
                self.hear_while_dragging = !self.hear_while_dragging;
            }
            ui.add_space(16.0);
            let bypass = shared.bypass.load(Ordering::Relaxed);
            if toggle_button(ui, "BYPASS", bypass, SELECTED, true).on_hover_text("Hear the take as sung").clicked() {
                shared.bypass.store(!bypass, Ordering::Relaxed);
            }
            for (label, is_b) in [("A", false), ("B", true)] {
                if toggle_button(ui, label, self.on_b == is_b, SELECTED, true).on_hover_text("Compare two versions of the edits").clicked() && self.on_b != is_b {
                    let other = self.other.take().unwrap_or_else(|| session.clone());
                    self.other = Some(std::mem::replace(session, other));
                    self.on_b = is_b;
                }
            }
            if toggle_button(ui, "UNDO", false, SELECTED, !self.undo.is_empty()).clicked() {
                self.step_history(session, true);
            }
            if toggle_button(ui, "REDO", false, SELECTED, !self.redo.is_empty()).clicked() {
                self.step_history(session, false);
            }
        });
        let (undo, redo) = editor::undo_keys(ui);
        if undo {
            self.step_history(session, true);
        } else if redo {
            self.step_history(session, false);
        }
    }

    fn step_history(&mut self, session: &mut Session, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(previous) = from.pop() {
            to.push(std::mem::replace(session, previous.clone()));
            self.committed = previous;
        }
    }

    /// Loop the selected notes, or the whole take.
    fn loop_selection(&self, session: &Session, view: Option<&View>) {
        let Some(view) = view else {
            return;
        };
        let notes = &session.voices.get(self.voice).map(|voice| &voice.notes[..]).unwrap_or(&[]);
        let chosen: Vec<&VoiceNote> = notes.iter().enumerate().filter(|(index, _)| self.selected.contains(index)).map(|(_, note)| note).collect();
        let (start, end) = match (chosen.iter().map(|n| n.note.start).min(), chosen.iter().map(|n| n.note.end).max()) {
            (Some(start), Some(end)) => (start, end),
            _ => (0, view.f0.len()),
        };
        let to_sample = |frame: usize| view.start + (frame as f64 * FRAME_SECONDS * view.rate as f64) as i64;
        self.shared.loop_start.store(to_sample(start), Ordering::Relaxed);
        self.shared.loop_end.store(to_sample(end), Ordering::Relaxed);
    }

    fn assistant_bar(&mut self, ui: &mut Ui, session: &mut Session) {
        egui::Frame::new()
            .fill(palette::ASSISTANT_FILL)
            .stroke(Stroke::new(1.5, palette::ASSISTANT))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    assistant_label(ui);
                    let has_notes = session.voices.get(self.voice).is_some_and(|voice| !voice.notes.is_empty());
                    let what = if self.selected.is_empty() { "this voice's notes" } else { "the selected notes" };
                    ui.label(RichText::new(format!("Add a harmony to {what}, in")).color(palette::TEXT));
                    key_picker(ui, &mut session.key);
                    for (label, name, steps) in HARMONIES {
                        let button = egui::Button::new(RichText::new(label).font(theme::bold(size::SMALL)).color(palette::ASSISTANT))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, palette::ASSISTANT));
                        if ui.add_enabled(has_notes, button).clicked() {
                            self.voice = session.add_harmony(name, steps, self.voice, &self.selection());
                            self.selected.clear();
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let fix = egui::Button::new(RichText::new("FIX TUNING").font(theme::bold(size::SMALL)).color(palette::BACKGROUND))
                            .fill(palette::ASSISTANT)
                            .stroke(Stroke::NONE);
                        let hint = "Moves notes more than 10 cents off to the nearest key note (or semitone, by the snap switch); vibrato and drift stay";
                        if ui.add_enabled(has_notes, fix).on_hover_text(format!("{hint}. Ctrl+Q on the selected notes")).clicked() {
                            self.fix_tuning(session, &self.selection());
                        }
                    });
                });
            });
    }

    fn tool_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (tool, label, hint) in TOOLS {
                if toggle_button(ui, label, self.tool == tool, SELECTED, true).on_hover_text(hint).clicked() {
                    self.tool = tool;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (snap, label) in [(Snap::Off, "OFF"), (Snap::Semitone, "SEMITONE"), (Snap::Key, "KEY")] {
                    if toggle_button(ui, label, self.snap == snap, SELECTED, true).clicked() {
                        self.snap = snap;
                    }
                }
                ui.label(RichText::new("snap").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
            });
        });
    }

    fn voices_card(&mut self, ui: &mut Ui, session: &mut Session) {
        card(ui, |ui| {
            ui.set_width(VOICES_WIDTH - 34.0);
            ui.horizontal(|ui| {
                section_label(ui, "Voices");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!session.voices.is_empty(), egui::Button::new(RichText::new("+ VOICE").font(theme::bold(size::SMALL)))).on_hover_text("A copy of the lead to write a new melody on").clicked() {
                        self.voice = session.add_copy();
                        self.selected.clear();
                    }
                });
            });
            let mut remove = None;
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                for index in 0..session.voices.len() {
                    let selected = index == self.voice;
                    let color = voice_color(session.voices[index].color);
                    egui::Frame::new()
                        .fill(palette::BACKGROUND)
                        .stroke(Stroke::new(1.0, if selected { color } else { palette::CARD_BORDER }))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let voice = &mut session.voices[index];
                            ui.horizontal(|ui| {
                                let (swatch, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                                ui.painter().rect_filled(swatch, CornerRadius::same(3), color);
                                let name = ui.add(egui::Label::new(RichText::new(&voice.name).font(theme::bold(size::SMALL)).color(palette::TEXT)).sense(Sense::click()));
                                if name.clicked() && !selected {
                                    self.voice = index;
                                    self.selected.clear();
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if index > 0 && small_button(ui, "✕", false, SELECTED).on_hover_text("Remove this voice").clicked() {
                                        remove = Some(index);
                                    }
                                    if small_button(ui, "S", voice.solo, family::MUSTARD).clicked() {
                                        voice.solo = !voice.solo;
                                    }
                                    if small_button(ui, "M", voice.muted, palette::TEXT_DIM).clicked() {
                                        voice.muted = !voice.muted;
                                    }
                                });
                            });
                            slider_row(ui, "level", &mut voice.level_db, -24.0..=6.0, |v| format!("{v:+.1} dB"));
                            slider_row(ui, "pan", &mut voice.pan, -1.0..=1.0, |pan| {
                                if pan.abs() < 0.005 { "C".into() } else { format!("{} {:.0}", if pan < 0.0 { "L" } else { "R" }, pan.abs() * 100.0) }
                            });
                            if index > 0 {
                                slider_row(ui, "loosen", &mut voice.loosen, 0.0..=1.0, |v| format!("{:.0} %", v * 100.0))
                                    .on_hover_text("Moves each note's timing and pitch a little, so the voice sounds like a second singer");
                            }
                        });
                    ui.add_space(4.0);
                }
            });
            if let Some(index) = remove {
                session.voices.remove(index);
                self.voice = self.voice.min(session.voices.len() - 1);
                self.selected.clear();
            }
        });
    }

    fn note_card(&mut self, ui: &mut Ui, session: &mut Session) {
        card(ui, |ui| {
            ui.set_width(CARD_WIDTH - 34.0);
            let Some(voice) = session.voices.get_mut(self.voice) else {
                section_label(ui, "Note");
                return;
            };
            let color = voice_color(voice.color);
            let Some(&first) = self.selected.first() else {
                section_label(ui, "Note");
                ui.label(RichText::new("Click a note to edit it. Shift-click adds more.").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
                return;
            };
            let shown = voice.notes[first].clone();
            ui.label(RichText::new(format!("NOTE · {}", pitch_text(shown.pitch()))).font(theme::extra_bold(size::BODY)).color(color));
            let count = if self.selected.len() > 1 { format!(" · {} notes", self.selected.len()) } else { String::new() };
            ui.label(RichText::new(format!("{} · {:.2} s{count}", voice.name, shown.note.seconds())).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
            ui.add_space(6.0);
            let mut edit = shown.edit;
            let mut changed = false;
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.horizontal_top(|ui| {
                // Fine pitch here (cents); dragging the note on the grid snaps.
                changed |= value_knob(ui, "Pitch", &mut edit.shift, -12.0..=12.0, 0.0, color, |shift| pitch_text(shown.note.pitch + shift)).changed();
                changed |= value_knob(ui, "Vibrato", &mut edit.vibrato, 0.0..=2.0, 1.0, color, |v| format!("{:.0} %", v * 100.0)).changed();
            });
            ui.horizontal_top(|ui| {
                changed |= value_knob(ui, "Formant", &mut edit.formant_cents, -FORMANT_LIMIT_CENTS..=FORMANT_LIMIT_CENTS, 0.0, color, |v| format!("{v:+.0} ct")).changed();
                changed |= value_knob(ui, "Level", &mut edit.gain_db, -24.0..=12.0, 0.0, color, |v| format!("{v:+.1} dB")).changed();
            });
            ui.horizontal_top(|ui| {
                changed |= value_knob(ui, "Time", &mut edit.time_ms, -200.0..=200.0, 0.0, color, |v| format!("{v:+.0} ms")).changed();
                changed |= value_knob(ui, "Drift", &mut edit.drift, 0.0..=1.0, 1.0, color, |v| format!("{:.0} %", v * 100.0)).changed();
            });
            if changed {
                // Pitch moves every selected note by the same amount; the other knobs set one value for all.
                let shift_delta = edit.shift - shown.edit.shift;
                for &index in &self.selected {
                    let note = &mut voice.notes[index].edit;
                    *note = NoteEdit { shift: note.shift + shift_delta, ..edit };
                }
            }
        });
    }

    fn bottom_row(&mut self, ui: &mut Ui, session: &mut Session, view: Option<&View>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("colour by").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
            if toggle_button(ui, "VOICE", !self.by_tuning, SELECTED, true).clicked() {
                self.by_tuning = false;
            }
            if toggle_button(ui, "TUNING", self.by_tuning, SELECTED, true)
                .on_hover_text("Mustard flat, turquoise in tune (within 10 cents), pink sharp; dashed outlines show where FIX TUNING would move them")
                .clicked()
            {
                self.by_tuning = true;
            }
            ui.add_space(16.0);
            let grid = view.and_then(|view| view.grid.clone());
            let hint = if grid.is_some() {
                "Moves note starts more than the timing JND (6 ms, Friberg & Sundberg 1995) off a 1/16 note onto it"
            } else {
                "Needs the host's tempo: capture the take in REAPER with the transport running"
            };
            if toggle_button(ui, "QUANTIZE TIME", false, SELECTED, grid.is_some()).on_hover_text(hint).clicked()
                && let Some(grid) = &grid
                && session.voices.get(self.voice).is_some()
            {
                let moved = session.quantize_time(self.voice, &self.selection(), grid);
                self.notice = format!("QUANTIZE TIME moved {moved} notes onto 1/16 notes.");
            }
            ui.add_space(16.0);
            self.clean_up_button(ui);
            ui.add_space(16.0);
            let problem = self.shared.problem.lock().unwrap().clone();
            let dropped = self.shared.dropped.load(Ordering::Relaxed);
            let (text, color) = if !problem.is_empty() {
                (problem, palette::WARN)
            } else if dropped > 0 {
                (format!("{dropped} samples were lost while capturing: capture again."), palette::WARN)
            } else if !self.notice.is_empty() {
                (self.notice.clone(), palette::TEXT_DIM)
            } else if self.shared.rendering.load(Ordering::Relaxed) {
                ("working… (finding notes or rendering)".into(), palette::TEXT_DIM)
            } else {
                (String::new(), palette::TEXT_DIM)
            };
            ui.label(RichText::new(text).font(theme::regular(size::SMALL)).color(color));
        });
    }
}

/// The shift a pitch drag of `raw` semitones gives a note sung at `sung` with shift `from`: whole scale notes
/// (keeping how far off the note was) with KEY, whole semitones with SEMITONE, free with OFF.
fn snapped_shift(snap: Snap, key: Key, sung: f64, from: f64, raw: f64) -> f64 {
    match snap {
        Snap::Off => from + raw,
        Snap::Semitone => from + raw.round(),
        Snap::Key => {
            let scale_note = key.nearest(sung + from) as f64;
            from + key.nearest(scale_note + raw) as f64 - scale_note
        }
    }
}

fn slider_row(ui: &mut Ui, label: &str, value: &mut f64, range: std::ops::RangeInclusive<f64>, text: impl Fn(f64) -> String) -> egui::Response {
    ui.horizontal(|ui| {
        ui.add_sized(vec2(48.0, 16.0), egui::Label::new(RichText::new(label).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM)));
        ui.spacing_mut().slider_width = 90.0;
        let response = ui.add(egui::Slider::new(value, range).show_value(false));
        ui.label(RichText::new(text(*value)).font(theme::regular(size::SMALL)).color(palette::TEXT));
        response
    })
    .inner
}

/// The key as a dropdown of all 24 major and minor keys.
fn key_picker(ui: &mut Ui, key: &mut Key) {
    egui::ComboBox::from_id_salt("pitch-key").selected_text(RichText::new(key.name()).font(theme::bold(size::SMALL))).show_ui(ui, |ui| {
        for scale in [Scale::Major, Scale::Minor] {
            for tonic in 0..12 {
                let choice = Key { tonic, scale };
                ui.selectable_value(key, choice, choice.name());
            }
        }
    });
}

impl PitchEditor {
    /// REAPER's yellow edit cursor moves Pitch's line while both are stopped, and scrolls the grid to it when it
    /// lands outside the view (clicks in Pitch move REAPER's cursor the other way, in `grid_input`).
    fn follow_host_cursor(&mut self, ui: &Ui, view: &View, frame: &Frame) {
        if self.cursor_read.is_none_or(|read| read.elapsed() >= CURSOR_READ_EVERY) {
            self.cursor_read = Some(std::time::Instant::now());
            self.executor.execute_gui(crate::Task::ReadCursor);
        }
        ui.ctx().request_repaint_after(CURSOR_READ_EVERY);
        let Some(cursor) = *self.shared.host_cursor.lock().unwrap() else {
            self.followed_cursor = None;
            return;
        };
        if self.shared.play.load(Ordering::Relaxed) || self.followed_cursor.is_some_and(|followed| (followed - cursor).abs() < 1e-6) {
            return;
        }
        self.followed_cursor = Some(cursor);
        self.shared.playhead.store((cursor * view.rate as f64).round() as i64, Ordering::Relaxed);
        let at = cursor - view.start_seconds();
        if let Some((_, seconds)) = self.zoom
            && !(frame.from..frame.from + frame.seconds).contains(&at)
        {
            let total = view.seconds().max(SHORTEST_VIEW_SECONDS);
            self.zoom = Some(((at - seconds / 2.0).clamp(0.0, (total - seconds).max(0.0)), seconds));
        }
    }

    /// The empty window: the clips on this track (REAPER), each with OPEN, then LOAD WAV… and CAPTURE.
    fn start_screen(&mut self, ui: &mut Ui, rect: Rect) {
        if self.clips_asked.is_none_or(|asked| asked.elapsed() >= CLIPS_ASK_EVERY) {
            self.clips_asked = Some(std::time::Instant::now());
            self.executor.execute_gui(crate::Task::ListClips);
        }
        ui.ctx().request_repaint_after(CLIPS_ASK_EVERY);
        let clips = self.shared.clips.lock().unwrap().clone().unwrap_or_default();
        self.open_single_clip(&clips);
        let shown = clips.len().min(START_SHOWN_CLIPS);
        let height = 60.0 + shown as f32 * (CLIP_CARD_HEIGHT + 8.0) + 60.0;
        let column = Rect::from_center_size(rect.center(), vec2(START_COLUMN_WIDTH.min(rect.width() - 32.0), height.min(rect.height() - 16.0)));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(column).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut child;
        ui.spacing_mut().item_spacing.y = 8.0;
        if clips.is_empty() {
            ui.label(RichText::new("Load a vocal to see its notes").font(theme::bold(size::HEADING + 5.0)).color(palette::TEXT));
            ui.label(RichText::new("Pick a WAV, or press CAPTURE and play the vocal in REAPER.").font(theme::regular(size::BODY)).color(palette::TEXT_DIM));
        } else {
            ui.label(RichText::new("ON THIS TRACK").font(theme::bold(size::SMALL)).color(palette::TEXT_DIM));
            ui.label(RichText::new("Open a clip to see its notes").font(theme::bold(size::HEADING + 5.0)).color(palette::TEXT));
            egui::ScrollArea::vertical().max_height(START_SHOWN_CLIPS as f32 * (CLIP_CARD_HEIGHT + 8.0)).show(ui, |ui| {
                for clip in &clips {
                    self.clip_card(ui, clip);
                }
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if !clips.is_empty() {
                ui.label(RichText::new("or").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
            }
            self.load_button(ui, false);
            let hint = "Press, then play the vocal in REAPER; stopping REAPER ends the capture.";
            if toggle_button(ui, "● CAPTURE while REAPER plays", false, CAPTURE_COLOR, true).on_hover_text(hint).clicked() {
                self.shared.replace_take.store(false, Ordering::Relaxed);
                self.shared.armed.store(true, Ordering::Relaxed);
            }
        });
    }

    /// A track with one clip and no take yet: open it straight away, once per window.
    fn open_single_clip(&mut self, clips: &[Clip]) {
        if self.opened_single_clip || self.params.take.read().unwrap().is_some() || self.shared.armed.load(Ordering::Relaxed) {
            return;
        }
        if let [clip] = clips
            && clip.can_open()
        {
            self.opened_single_clip = true;
            *self.shared.load.lock().unwrap() = Some(clip.request());
        }
    }

    fn clip_card(&mut self, ui: &mut Ui, clip: &Clip) {
        let peaks = self.shared.clip_peaks.lock().unwrap().get(&clip.key()).cloned();
        egui::Frame::new().fill(palette::CARD).stroke(Stroke::new(1.0, palette::CARD_BORDER)).corner_radius(CornerRadius::same(6)).inner_margin(10.0).show(ui, |ui| {
            ui.set_min_height(CLIP_CARD_HEIGHT - 20.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(180.0, CLIP_CARD_HEIGHT - 20.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(&clip.name).font(theme::bold(size::BODY)).color(palette::TEXT));
                    let time = format!("{} – {}", clock(clip.position), clock(clip.position + clip.length));
                    ui.label(RichText::new(time).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
                });
                let button_width = 76.0;
                let wave_width = (ui.available_width() - button_width - 12.0).max(40.0);
                let (wave, _) = ui.allocate_exact_size(vec2(wave_width, 32.0), Sense::hover());
                if let Some(peaks) = peaks.filter(|peaks| !peaks.is_empty()) {
                    paint_waveform(ui.painter(), wave, &peaks, family::TURQUOISE.gamma_multiply(0.75));
                }
                if clip.can_open() {
                    if toggle_button(ui, "OPEN", true, family::TURQUOISE, true).on_hover_text("Find this clip's notes; it stays where it is in the song").clicked() {
                        *self.shared.load.lock().unwrap() = Some(clip.request());
                    }
                } else {
                    let why = "Polish Pitch reads WAV clips at their own speed. Glue this clip first (Item > Glue items).";
                    toggle_button(ui, "GLUE FIRST", false, family::TURQUOISE, false).on_disabled_hover_text(why);
                }
            });
        });
    }

    /// While a clip loads: its waveform across the grid and a progress card with the time left and CANCEL.
    fn loading_screen(&mut self, ui: &mut Ui, rect: Rect, loading: &Loading) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        let wave = Rect::from_center_size(rect.center(), vec2(rect.width() - 32.0, (rect.height() * 0.5).min(240.0)));
        paint_waveform(ui.painter(), wave, &loading.peaks, palette::TEXT_DIM.gamma_multiply(0.4));
        let progress = self.shared.load_progress.load(Ordering::Relaxed).clamp(0.0, 1.0) as f64;
        let elapsed = loading.started.elapsed().as_secs_f64();
        let left = if progress > 0.05 { elapsed * (1.0 - progress) / progress } else { (loading.seconds * ESTIMATE_SECONDS_PER_SECOND - elapsed).max(1.0) };
        let width = LOADING_CARD_WIDTH.min(rect.width() - 32.0);
        let card_rect = Rect::from_min_size(pos2(rect.center().x - width / 2.0, rect.bottom() - 100.0), vec2(width, 76.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card_rect).layout(egui::Layout::top_down(egui::Align::Min)));
        egui::Frame::new().fill(palette::CARD).stroke(Stroke::new(1.0, palette::ASSISTANT)).corner_radius(CornerRadius::same(8)).inner_margin(12.0).show(&mut child, |ui| {
            ui.set_width(width - 24.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Finding notes…").font(theme::bold(size::BODY)).color(palette::ASSISTANT));
                let detail = format!("{} · about {:.0} s left", loading.name, left.ceil());
                ui.label(RichText::new(detail).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_button(ui, "CANCEL", false, palette::TEXT, true).clicked() {
                        self.shared.cancel_load.store(true, Ordering::Relaxed);
                    }
                });
            });
            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
            ui.painter().rect_filled(bar, CornerRadius::same(4), palette::BACKGROUND);
            let filled = Rect::from_min_size(bar.min, vec2(bar.width() * progress as f32, bar.height()));
            ui.painter().rect_filled(filled, CornerRadius::same(4), palette::ASSISTANT);
        });
    }

    /// LOAD WAV…: a sung take from a file, starting at REAPER's play cursor. Over a take it asks first, as
    /// NEW TAKE? does, because the take's edits go.
    fn load_button(&mut self, ui: &mut Ui, has_take: bool) {
        let label = if self.confirm_load { "REPLACE TAKE?" } else { "LOAD WAV…" };
        let hint = "Load a sung WAV instead of capturing it; it starts at REAPER's play cursor. In REAPER, the action \"Polish Pitch - edit clip\" loads a clip right where it sits.";
        if !toggle_button(ui, label, self.confirm_load, CAPTURE_COLOR, true).on_hover_text(hint).clicked() {
            return;
        }
        if has_take && !self.confirm_load {
            self.confirm_load = true;
            self.notice = "Press REPLACE TAKE? to pick a WAV; this take's edits will be lost.".into();
            return;
        }
        self.confirm_load = false;
        self.notice.clear();
        if let Some(path) = rfd::FileDialog::new().add_filter("WAV audio", &["wav", "WAV"]).pick_file() {
            *self.shared.load.lock().unwrap() = Some(crate::import::Request { path, position: None, offset: 0.0, length: None, tempo: None, beats: None });
        }
    }

    /// CLEAN UP: the first press lists old take files, the second deletes them.
    fn clean_up_button(&mut self, ui: &mut Ui) {
        let Some(folder) = crate::take::takes_folder() else {
            return;
        };
        let current = self.shared.take_id();
        let keep: Vec<&str> = current.iter().map(String::as_str).collect();
        let label = if self.cleanup.is_some() { "DELETE OLD TAKES?" } else { "CLEAN UP…" };
        let hint = "Lists take files Polish Pitch saved that no project has opened for 90 days; press again to delete them. A project that needs one asks you to capture again.";
        if !toggle_button(ui, label, self.cleanup.is_some(), palette::WARN, true).on_hover_text(hint).clicked() {
            return;
        }
        match self.cleanup.take() {
            Some(files) => {
                let removed = files.iter().filter(|path| std::fs::remove_file(path).is_ok()).count();
                self.notice = format!("Deleted {removed} old take files.");
            }
            None => {
                let files = crate::take::stale_files(&folder, &keep, crate::take::UNUSED_FOR, std::time::SystemTime::now());
                if files.is_empty() {
                    self.notice = "No take files unused for 90 days.".into();
                    return;
                }
                let bytes: u64 = files.iter().filter_map(|path| std::fs::metadata(path).ok()).map(|meta| meta.len()).sum();
                self.notice = format!("{} take files ({:.0} MB) unused for 90 days. Press DELETE OLD TAKES? to delete them.", files.len(), bytes as f64 / 1e6);
                self.cleanup = Some(files);
            }
        }
    }
}

/// Fill, stroke and dash colour of a note on the grid.
struct NoteLook {
    fill: Color32,
    stroke: Stroke,
    /// Where FIX TUNING would move it, when colouring by tuning.
    target: Option<f64>,
}

impl PitchEditor {
    fn grid(&mut self, ui: &mut Ui, session: &mut Session, view: Option<&View>, size: Vec2) {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(4), palette::BACKGROUND);
        let loading = self.shared.loading.lock().unwrap().clone();
        if let Some(loading) = loading {
            self.loading_screen(ui, rect, &loading);
            return;
        }
        let Some(view) = view else {
            self.start_screen(ui, rect);
            return;
        };
        let frame = self.frame(rect, session, view);
        self.follow_host_cursor(ui, view, &frame);
        self.zoom_and_scroll(ui, &response, &frame, view);
        paint_rows(&painter, rect, &frame, session.key);
        self.paint_ruler_and_loop(&painter, &frame, view);
        self.paint_notes(&painter, &frame, session, view);
        self.paint_scrollbar(&painter, &frame, view);
        if let Some((start, end, pitch)) = self.drawing {
            let half = frame.row_height() * 0.4;
            let y = frame.y(pitch.round());
            let rect = Rect::from_x_y_ranges(frame.x(start.min(end))..=frame.x(start.max(end)), y - half..=y + half);
            painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.5, palette::TEXT), StrokeKind::Inside);
        }
        let playhead = (self.shared.playhead.load(Ordering::Relaxed) - view.start) as f64 / view.rate as f64;
        if (frame.from..frame.from + frame.seconds).contains(&playhead) {
            let x = frame.x(playhead);
            painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.5, palette::TEXT));
        }
        // Note keys (Ctrl+A, Ctrl+C/V, Delete, Escape) work anywhere in the window, unless a text field is typed in.
        if !ui.ctx().egui_wants_keyboard_input() {
            self.keys(ui, session, view);
        }
        self.grid_input(ui, &response, &frame, session, view);
    }

    fn frame(&self, rect: Rect, session: &Session, view: &View) -> Frame {
        let total = view.seconds().max(SHORTEST_VIEW_SECONDS);
        let (from, seconds) = self.zoom.unwrap_or((0.0, total));
        let pitches: Vec<f64> = session.voices.iter().flat_map(|voice| voice.notes.iter().map(VoiceNote::pitch)).collect();
        let (lowest, highest) = if pitches.is_empty() {
            (48.0, 60.0)
        } else {
            (pitches.iter().copied().fold(f64::MAX, f64::min), pitches.iter().copied().fold(f64::MIN, f64::max))
        };
        let range = (highest - lowest + 2.0 * PITCH_MARGIN).max(SHORTEST_PITCH_RANGE).ceil();
        let low = ((lowest + highest) / 2.0 - range / 2.0).floor() - 0.5;
        let notes = Rect::from_min_max(pos2(rect.left() + KEYS_WIDTH, rect.top() + RULER_HEIGHT), rect.max - vec2(0.0, SCROLLBAR_HEIGHT));
        Frame { notes, from, seconds, low, high: low + range + 1.0 }
    }

    fn zoom_and_scroll(&mut self, ui: &Ui, response: &egui::Response, frame: &Frame, view: &View) {
        let total = view.seconds().max(SHORTEST_VIEW_SECONDS);
        let navigation = polish_ui::navigation::navigation(ui, response);
        let (from, seconds) = if !navigation.is_idle() {
            let anchor = navigation.anchor_x.map(|x| frame.seconds_at(x));
            polish_ui::navigation::apply(&navigation, (frame.from, frame.seconds), frame.notes.width(), anchor, total, SHORTEST_VIEW_SECONDS)
        } else if let Some(pointer) = Self::scrollbar_pointer(ui, response, frame) {
            let at = ((pointer.x - frame.notes.left()) / frame.notes.width()) as f64 * total;
            ((at - frame.seconds / 2.0).clamp(0.0, (total - frame.seconds).max(0.0)), frame.seconds)
        } else {
            return;
        };
        self.zoom = if seconds >= total { None } else { Some((from, seconds)) };
    }

    /// Where the pointer is while a press that began on the scrollbar is held.
    fn scrollbar_pointer(ui: &Ui, response: &egui::Response, frame: &Frame) -> Option<egui::Pos2> {
        let origin = ui.input(|input| input.pointer.press_origin())?;
        if origin.y <= frame.notes.bottom() || origin.x < frame.notes.left() || !response.is_pointer_button_down_on() {
            return None;
        }
        response.interact_pointer_pos()
    }

    fn paint_scrollbar(&self, painter: &egui::Painter, frame: &Frame, view: &View) {
        let Some((from, seconds)) = self.zoom else { return };
        let total = view.seconds().max(SHORTEST_VIEW_SECONDS);
        let track = Rect::from_min_max(pos2(frame.notes.left(), frame.notes.bottom()), pos2(frame.notes.right(), frame.notes.bottom() + SCROLLBAR_HEIGHT));
        painter.rect_filled(track, CornerRadius::ZERO, palette::PANEL);
        let x = |seconds: f64| track.left() + (seconds / total) as f32 * track.width();
        let thumb = Rect::from_x_y_ranges(x(from)..=x(from + seconds).max(x(from) + 6.0), track.top() + 2.0..=track.bottom() - 2.0);
        painter.rect_filled(thumb, CornerRadius::same(3), palette::TEXT_DIM);
    }

    fn paint_ruler_and_loop(&self, painter: &egui::Painter, frame: &Frame, view: &View) {
        let ruler = Rect::from_min_max(pos2(frame.notes.left(), frame.notes.top() - RULER_HEIGHT), pos2(frame.notes.right(), frame.notes.top()));
        painter.rect_filled(ruler, CornerRadius::ZERO, palette::PANEL);
        let step = if frame.seconds > 20.0 { 5.0 } else if frame.seconds > 6.0 { 1.0 } else { 0.5 };
        let song = view.start_seconds();
        // Ticks on whole song seconds, labelled in song time.
        let mut tick = ((song + frame.from) / step).ceil() * step;
        while tick < song + frame.from + frame.seconds {
            let x = frame.x(tick - song);
            painter.line_segment([pos2(x, ruler.top()), pos2(x, frame.notes.bottom())], Stroke::new(0.5, palette::CARD_BORDER));
            painter.text(pos2(x + 3.0, ruler.center().y), egui::Align2::LEFT_CENTER, clock(tick), theme::regular(size::SMALL - 1.0), palette::TEXT_DIM);
            tick += step;
        }
        // Beat lines when the host gave a tempo (QUANTIZE TIME's 1/16 grid sits between them).
        if let Some(grid) = &view.grid {
            let mut beat = grid.beats_at(frame.from).ceil();
            loop {
                let seconds = grid.seconds_at(beat);
                if seconds >= frame.from + frame.seconds {
                    break;
                }
                let x = frame.x(seconds);
                painter.line_segment([pos2(x, frame.notes.top()), pos2(x, frame.notes.bottom())], Stroke::new(1.0, palette::TRACK.gamma_multiply(0.35)));
                beat += 1.0;
            }
        }
        let shared = &self.shared;
        let to_seconds = |sample: i64| (sample - view.start) as f64 / view.rate as f64;
        let (start, end) = (to_seconds(shared.loop_start.load(Ordering::Relaxed)), to_seconds(shared.loop_end.load(Ordering::Relaxed)));
        if end > start {
            let on = shared.looping.load(Ordering::Relaxed);
            let band = Rect::from_x_y_ranges(frame.x(start).max(ruler.left())..=frame.x(end).min(ruler.right()), ruler.y_range());
            let mint = palette::ASSISTANT;
            painter.rect_filled(band, CornerRadius::ZERO, mint.gamma_multiply(if on { 0.35 } else { 0.12 }));
            if on {
                painter.rect_filled(Rect::from_x_y_ranges(band.x_range(), frame.notes.y_range()), CornerRadius::ZERO, mint.gamma_multiply(0.04));
                painter.text(pos2(band.left() + 4.0, frame.notes.top() + 3.0), egui::Align2::LEFT_TOP, "LOOP", theme::bold(size::SMALL - 1.0), mint);
            }
        }
    }

    fn note_rect(frame: &Frame, voice_note: &VoiceNote, scatter: (f64, f64)) -> Rect {
        let offset = (voice_note.edit.time_ms + scatter.0) / 1000.0;
        let pitch = voice_note.pitch() + scatter.1 / 100.0;
        let height = (frame.row_height() * 0.8).max(4.0);
        let y = frame.y(pitch);
        Rect::from_x_y_ranges(
            frame.x(voice_note.note.start as f64 * FRAME_SECONDS + offset)..=frame.x(voice_note.note.end as f64 * FRAME_SECONDS + offset),
            y - height / 2.0..=y + height / 2.0,
        )
    }

    fn look(&self, session: &Session, voice: usize, index: usize) -> NoteLook {
        let voice_note = &session.voices[voice].notes[index];
        let active = voice == self.voice;
        let mut color = voice_color(session.voices[voice].color);
        let mut target = None;
        if self.by_tuning && active {
            let pitch = voice_note.pitch();
            let goal = self.target(session.key, pitch);
            let off = pitch - goal;
            color = if off.abs() <= IN_TUNE_SEMITONES {
                family::TURQUOISE
            } else if off < 0.0 {
                family::MUSTARD
            } else {
                family::PINK
            };
            if off.abs() > IN_TUNE_SEMITONES {
                target = Some(goal);
            }
        }
        let audible = session.audible(voice);
        let fill = color.gamma_multiply(match (active, audible) {
            (true, _) => 0.35,
            (false, true) => 0.15,
            (false, false) => 0.06,
        });
        let stroke = if active && self.selected.contains(&index) {
            Stroke::new(2.0, palette::TEXT)
        } else {
            Stroke::new(1.2, color.gamma_multiply(if active { 1.0 } else { 0.5 }))
        };
        NoteLook { fill, stroke, target }
    }

    fn paint_notes(&self, painter: &egui::Painter, frame: &Frame, session: &Session, view: &View) {
        let order = (0..session.voices.len()).filter(|&index| index != self.voice).chain(std::iter::once(self.voice));
        for voice_index in order {
            let Some(voice) = session.voices.get(voice_index) else {
                continue;
            };
            for (index, voice_note) in voice.notes.iter().enumerate() {
                let scatter = voice.scatter(index);
                let rect = Self::note_rect(frame, voice_note, scatter);
                if !rect.intersects(frame.notes) {
                    continue;
                }
                let look = self.look(session, voice_index, index);
                painter.rect(rect, CornerRadius::same(4), look.fill, look.stroke, StrokeKind::Inside);
                if let Some(goal) = look.target {
                    let y = frame.y(goal);
                    let half = rect.height() / 2.0;
                    let outline = Rect::from_x_y_ranges(rect.x_range(), y - half..=y + half);
                    let corners = [outline.left_top(), outline.right_top(), outline.right_bottom(), outline.left_bottom(), outline.left_top()];
                    painter.extend(Shape::dashed_line(&corners, Stroke::new(1.0, family::TURQUOISE), 4.0, 3.0));
                }
                if voice_index == self.voice && voice_note.note.end <= view.f0.len() {
                    // The pitch curve the note will sing: the renderer's own curve (shift, drift, vibrato,
                    // Loosen), memoised per edit.
                    let edit = voice.sung_edit(index);
                    let lead = voice_index == 0;
                    let key = crate::render::cache_key(&voice_note.note, &edit, scatter, lead);
                    let curve = self
                        .curves
                        .borrow_mut()
                        .entry(key)
                        .or_insert_with(|| Arc::new(crate::render::edited_f0(&view.f0, &voice_note.note, &edit, scatter.1, lead)))
                        .clone();
                    let offset = (voice_note.edit.time_ms + scatter.0) / 1000.0;
                    let points: Vec<Pos2> = curve
                        .iter()
                        .enumerate()
                        .filter(|(_, hz)| **hz > 0.0)
                        .map(|(i, &hz)| pos2(frame.x((voice_note.note.start + i) as f64 * FRAME_SECONDS + offset), frame.y(hz_to_midi(hz))))
                        .collect();
                    if points.len() > 1 {
                        painter.add(Shape::line(points, Stroke::new(1.5, palette::TEXT.gamma_multiply(0.8))));
                    }
                }
            }
        }
    }

    fn note_at(&self, frame: &Frame, session: &Session, position: Pos2) -> Option<(usize, usize)> {
        let order = std::iter::once(self.voice).chain((0..session.voices.len()).filter(|&index| index != self.voice));
        for voice_index in order {
            let voice = session.voices.get(voice_index)?;
            for (index, voice_note) in voice.notes.iter().enumerate() {
                if Self::note_rect(frame, voice_note, voice.scatter(index)).expand(2.0).contains(position) {
                    return Some((voice_index, index));
                }
            }
        }
        None
    }

    /// The notes a selection box touches: in the selected voice when it has any there, else in the voice with the
    /// most. `None` when the box touches no note.
    fn notes_in_box(&self, frame: &Frame, session: &Session, rect: Rect) -> Option<(usize, BTreeSet<usize>)> {
        let hits: Vec<BTreeSet<usize>> = session
            .voices
            .iter()
            .map(|voice| (0..voice.notes.len()).filter(|&index| Self::note_rect(frame, &voice.notes[index], voice.scatter(index)).intersects(rect)).collect())
            .collect();
        if hits.get(self.voice).is_some_and(|notes| !notes.is_empty()) {
            return Some((self.voice, hits[self.voice].clone()));
        }
        hits.into_iter().enumerate().filter(|(_, notes)| !notes.is_empty()).max_by_key(|(_, notes)| notes.len())
    }

    fn timeline_sample(view: &View, seconds: f64) -> i64 {
        view.start + (seconds * view.rate as f64).round() as i64
    }

    fn grid_input(&mut self, ui: &Ui, response: &egui::Response, frame: &Frame, session: &mut Session, view: &View) {
        // The middle button pans the view (zoom_and_scroll); it never edits.
        if ui.input(|input| input.pointer.button_down(egui::PointerButton::Middle)) {
            return;
        }
        // The right button draws a selection box.
        match self.box_select.update(ui, response) {
            Some(polish_ui::box_select::BoxState::Dragging(rect)) => {
                polish_ui::box_select::paint(&ui.painter().with_clip_rect(frame.notes), rect);
                return;
            }
            Some(polish_ui::box_select::BoxState::Finished(rect)) => {
                let shift = ui.input(|input| input.modifiers.shift);
                match self.notes_in_box(frame, session, rect) {
                    Some((voice, notes)) if shift && voice == self.voice => self.selected.extend(notes),
                    Some((voice, notes)) => (self.voice, self.selected) = (voice, notes),
                    None if !shift => self.selected.clear(),
                    None => {}
                }
                return;
            }
            None => {}
        }
        if ui.input(|input| input.pointer.press_origin()).is_some_and(|origin| origin.y > frame.notes.bottom()) {
            return;
        }
        let shift_held = ui.input(|input| input.modifiers.shift);
        // Where the button went down, not where the pointer is once egui calls it a drag (a few pixels on, often
        // off a short note already): a press on a note always drags that note.
        if response.drag_started()
            && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        {
            let on_note = self.note_at(frame, session, origin);
            if origin.y < frame.notes.top() {
                self.loop_drag = Some(frame.seconds_at(origin.x));
            } else if self.tool == Tool::Draw && on_note.is_none() {
                let at = frame.seconds_at(origin.x);
                self.drawing = Some((at, at, frame.pitch_at(origin.y)));
            } else if let Some((voice, index)) = on_note {
                if voice != self.voice {
                    self.voice = voice;
                    self.selected.clear();
                }
                if !self.selected.contains(&index) {
                    if !shift_held {
                        self.selected.clear();
                    }
                    self.selected.insert(index);
                }
                let edits = self.selected.iter().map(|&i| (i, session.voices[self.voice].notes[i].edit)).collect();
                self.drag = Some(Drag { origin, edits });
                if self.hear_while_dragging {
                    self.start_hearing(session, view, index);
                }
            }
        }
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            if let Some((start, _, pitch)) = self.drawing {
                self.drawing = Some((start, frame.seconds_at(pointer.x), pitch));
            }
            if let Some(start) = self.loop_drag {
                let end = frame.seconds_at(pointer.x);
                self.shared.loop_start.store(Self::timeline_sample(view, start.min(end).max(0.0)), Ordering::Relaxed);
                self.shared.loop_end.store(Self::timeline_sample(view, start.max(end)), Ordering::Relaxed);
                self.shared.looping.store(true, Ordering::Relaxed);
            }
            if let Some(drag) = &self.drag {
                let delta = pointer - drag.origin;
                let up = -delta.y as f64;
                let key = session.key;
                let semitones = up / frame.row_height() as f64;
                let milliseconds = delta.x as f64 / frame.notes.width() as f64 * frame.seconds * 1000.0;
                for &(index, from) in &drag.edits {
                    let voice_note = &mut session.voices[self.voice].notes[index];
                    voice_note.edit = dragged(self.tool, self.snap, key, voice_note.note.pitch, from, up, semitones, milliseconds);
                }
            }
        }
        if response.drag_stopped() {
            if let Some(drawn) = self.drawing.take() {
                self.draw_note(session, view, drawn);
            }
            self.drag = None;
            self.loop_drag = None;
            self.stop_hearing();
        }
        if response.clicked()
            && let Some(position) = response.interact_pointer_pos()
        {
            match self.note_at(frame, session, position) {
                Some((voice, index)) if self.tool == Tool::Split && voice == self.voice => {
                    let offset = session.voices[voice].notes[index].edit.time_ms / 1000.0;
                    let at = ((frame.seconds_at(position.x) - offset) / FRAME_SECONDS).round() as usize;
                    split(session, voice, index, at, view);
                    self.selected.clear();
                }
                Some((voice, index)) => {
                    if voice != self.voice {
                        self.voice = voice;
                        self.selected.clear();
                    }
                    click_select(&mut self.selected, index, shift_held);
                }
                None => {
                    self.selected.clear();
                    let sample = Self::timeline_sample(view, frame.seconds_at(position.x).max(0.0));
                    self.shared.playhead.store(sample, Ordering::Relaxed);
                    self.shared.seek.store(sample, Ordering::Relaxed);
                    self.shared.seeking.store(true, Ordering::Release);
                    let song_seconds = sample as f64 / view.rate as f64;
                    self.followed_cursor = Some(song_seconds);
                    self.executor.execute_gui(crate::Task::SetCursor(song_seconds));
                }
            }
        }
    }

    /// DRAW NOTE: a new note in the selected harmony voice, sung from the take's frames under it.
    fn draw_note(&mut self, session: &mut Session, view: &View, (start, end, pitch): (f64, f64, f64)) {
        if self.voice == 0 {
            self.notice = "Draw notes on a harmony voice (+ VOICE or a harmony button); the lead is the take itself.".into();
            return;
        }
        let frames = (start.min(end) / FRAME_SECONDS).max(0.0) as usize..((start.max(end) / FRAME_SECONDS) as usize).min(view.f0.len());
        let Some(note) = notes::note_over(&view.f0, frames) else {
            self.notice = "Nothing sung there to make a note from.".into();
            return;
        };
        let target = match self.snap {
            Snap::Key => session.key.nearest(pitch) as f64,
            Snap::Semitone => pitch.round(),
            Snap::Off => pitch,
        };
        let voice = &mut session.voices[self.voice];
        let index = voice.notes.partition_point(|existing| existing.note.start < note.start);
        voice.notes.insert(index, VoiceNote { edit: NoteEdit { shift: target - note.pitch, ..NoteEdit::default() }, note });
        self.selected = BTreeSet::from([index]);
        self.notice.clear();
    }

    fn keys(&mut self, ui: &Ui, session: &mut Session, view: &View) {
        let (delete, all, escape, copy, paste, duplicate, cut, fix) = ui.input(|input| {
            (
                input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace),
                input.modifiers.command && input.key_pressed(egui::Key::A),
                input.key_pressed(egui::Key::Escape),
                input.modifiers.command && input.key_pressed(egui::Key::C),
                input.modifiers.command && input.key_pressed(egui::Key::V),
                input.modifiers.command && input.key_pressed(egui::Key::D),
                input.modifiers.command && input.key_pressed(egui::Key::X),
                input.modifiers.command && input.key_pressed(egui::Key::Q),
            )
        });
        if fix && !self.selected.is_empty() {
            self.fix_tuning(session, &self.selection());
        }
        if duplicate {
            let into_new_voice = self.voice == 0;
            if let Some((voice, copies)) = session.duplicate(self.voice, &self.selected) {
                (self.voice, self.selected) = (voice, copies);
                self.notice = if into_new_voice { "Duplicated into a new voice: the lead is the take itself.".into() } else { String::new() };
            }
        }
        if (copy || cut) && let Some(voice) = session.voices.get(self.voice) {
            self.clipboard = self.selected.iter().filter_map(|&index| voice.notes.get(index).cloned()).collect();
            if !self.clipboard.is_empty() {
                self.notice = format!("Copied {} notes. Ctrl+V pastes them at the line.", self.clipboard.len());
            }
        }
        // Cut removes harmony notes; the lead is the take itself, so cutting there only copies.
        if cut && !self.clipboard.is_empty() {
            if self.voice == 0 {
                self.notice = "Copied: the lead is the take itself, so its notes stay. Ctrl+V pastes them into a new voice.".into();
            } else {
                delete_selected(session, self.voice, &mut self.selected);
                self.notice = format!("Cut {} notes. Ctrl+V pastes them at the line.", self.clipboard.len());
            }
        }
        if paste && !self.clipboard.is_empty() {
            let at = ((self.shared.playhead.load(Ordering::Relaxed) - view.start) as f64 / view.rate as f64).max(0.0);
            let into_new_voice = self.voice == 0;
            (self.voice, self.selected) = session.paste(self.voice, &self.clipboard, at);
            self.notice = if into_new_voice { "Pasted into a new voice: the lead is the take itself.".into() } else { String::new() };
        }
        if all && let Some(voice) = session.voices.get(self.voice) {
            self.selected = (0..voice.notes.len()).collect();
        }
        if escape {
            self.selected.clear();
        }
        // Notes can be removed from harmony voices; the lead is the take itself.
        if delete {
            delete_selected(session, self.voice, &mut self.selected);
        }
    }

    /// HEAR WHILE DRAGGING: loop the dragged note on the plugin's own transport.
    fn start_hearing(&mut self, session: &Session, view: &View, index: usize) {
        let shared = &self.shared;
        let note = &session.voices[self.voice].notes[index].note;
        self.saved_transport = Some((
            shared.play.load(Ordering::Relaxed),
            shared.looping.load(Ordering::Relaxed),
            shared.loop_start.load(Ordering::Relaxed),
            shared.loop_end.load(Ordering::Relaxed),
        ));
        shared.loop_start.store(Self::timeline_sample(view, note.start as f64 * FRAME_SECONDS), Ordering::Relaxed);
        shared.loop_end.store(Self::timeline_sample(view, note.end as f64 * FRAME_SECONDS), Ordering::Relaxed);
        shared.looping.store(true, Ordering::Relaxed);
        shared.play.store(true, Ordering::Relaxed);
    }

    fn stop_hearing(&mut self) {
        if let Some((play, looping, start, end)) = self.saved_transport.take() {
            let shared = self.shared.clone();
            shared.play.store(play, Ordering::Relaxed);
            shared.looping.store(looping, Ordering::Relaxed);
            shared.loop_start.store(start, Ordering::Relaxed);
            shared.loop_end.store(end, Ordering::Relaxed);
        }
    }
}

/// A note's edit after a drag that started at `from`: `up` pixels upward, which is `semitones` on the grid, and
/// `milliseconds` sideways. Each tool changes one value, clamped to its range.
#[allow(clippy::too_many_arguments)]
fn dragged(tool: Tool, snap: Snap, key: Key, sung: f64, from: NoteEdit, up: f64, semitones: f64, milliseconds: f64) -> NoteEdit {
    let mut edit = from;
    match tool {
        Tool::Pitch => edit.shift = snapped_shift(snap, key, sung, from.shift, semitones),
        Tool::Time => edit.time_ms = from.time_ms + milliseconds,
        Tool::Drift => edit.drift = (from.drift + up / PIXELS_PER_AMOUNT).clamp(0.0, 1.0),
        Tool::Vibrato => edit.vibrato = (from.vibrato + up / PIXELS_PER_AMOUNT).clamp(0.0, 2.0),
        Tool::Formant => edit.formant_cents = (from.formant_cents + up * CENTS_PER_PIXEL).clamp(-FORMANT_LIMIT_CENTS, FORMANT_LIMIT_CENTS),
        Tool::Level => edit.gain_db = (from.gain_db + up * DB_PER_PIXEL).clamp(-24.0, 12.0),
        Tool::Split | Tool::Draw => {}
    }
    edit
}

/// A click selects one note; Shift-click adds or removes it.
fn click_select(selected: &mut BTreeSet<usize>, index: usize, shift: bool) {
    if !shift {
        *selected = BTreeSet::from([index]);
    } else if !selected.remove(&index) {
        selected.insert(index);
    }
}

/// Delete: removes the selected notes from a harmony voice; the lead is the take itself and keeps its notes.
fn delete_selected(session: &mut Session, voice: usize, selected: &mut BTreeSet<usize>) {
    if voice == 0 || voice >= session.voices.len() {
        return;
    }
    let mut index = 0;
    session.voices[voice].notes.retain(|_| {
        index += 1;
        !selected.contains(&(index - 1))
    });
    selected.clear();
}

/// Splits note `index` of voice `voice` at frame `at`; both halves keep the pitch the note sang.
fn split(session: &mut Session, voice: usize, index: usize, at: usize, view: &View) {
    let notes = &mut session.voices[voice].notes;
    let old = notes[index].clone();
    let halves = (notes::note_over(&view.f0, old.note.start..at.min(old.note.end)), notes::note_over(&view.f0, at.max(old.note.start)..old.note.end));
    let (Some(first), Some(second)) = halves else {
        return;
    };
    let half = |note: notes::Note| VoiceNote { edit: NoteEdit { shift: old.pitch() - note.pitch, ..old.edit }, note };
    notes.splice(index..=index, [half(first), half(second)]);
}

/// Piano keys on the left, in-key rows lighter, a line between rows.
fn paint_rows(painter: &egui::Painter, rect: Rect, frame: &Frame, key: Key) {
    let row = frame.row_height();
    let mut pitch = frame.low.ceil() as i64;
    while (pitch as f64) < frame.high {
        let (top, bottom) = (frame.y(pitch as f64 + 0.5), frame.y(pitch as f64 - 0.5));
        let in_key = key.nearest(pitch as f64) == pitch;
        let lane = Rect::from_x_y_ranges(frame.notes.x_range(), top..=bottom);
        painter.rect_filled(lane, CornerRadius::ZERO, if in_key { palette::PANEL } else { palette::BACKGROUND });
        painter.line_segment([pos2(frame.notes.left(), bottom), pos2(frame.notes.right(), bottom)], Stroke::new(0.5, palette::CARD_BORDER));
        let black = [1, 3, 6, 8, 10].contains(&pitch.rem_euclid(12));
        let key_rect = Rect::from_x_y_ranges(rect.left()..=rect.left() + KEYS_WIDTH - 4.0, top + 0.5..=bottom - 0.5);
        painter.rect_filled(key_rect, CornerRadius::same(2), if black { Color32::from_rgb(0x1b, 0x26, 0x3b) } else { Color32::from_rgb(0xcf, 0xd7, 0xe6) });
        if !black && row >= 10.0 {
            painter.text(
                pos2(key_rect.right() - 3.0, key_rect.center().y),
                egui::Align2::RIGHT_CENTER,
                key::note_name(pitch),
                theme::bold((row * 0.75).min(size::SMALL - 2.0)),
                palette::BACKGROUND,
            );
        }
        pitch += 1;
    }
}

/// Mirror-image bars, one per peak, filling `rect`.
fn paint_waveform(painter: &egui::Painter, rect: Rect, peaks: &[f32], color: Color32) {
    let step = rect.width() / peaks.len().max(1) as f32;
    let loudest = peaks.iter().copied().fold(1e-6_f32, f32::max);
    for (index, &peak) in peaks.iter().enumerate() {
        let x = rect.left() + (index as f32 + 0.5) * step;
        let half = (peak / loudest).max(0.02) * rect.height() / 2.0;
        painter.line_segment([pos2(x, rect.center().y - half), pos2(x, rect.center().y + half)], Stroke::new((step * 0.7).max(1.0), color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::Note;

    const E_MINOR: Key = Key { tonic: 4, scale: Scale::Minor };

    #[test]
    fn pitch_drags_snap_to_the_key_and_keep_the_notes_own_tuning() {
        // E4 sung 20 cents flat, dragged up 1.6 semitones: KEY lands on F#4 (the next scale note) still
        // 20 cents flat, SEMITONE on F4, OFF moves exactly 1.6.
        let sung = 63.8;
        assert!((snapped_shift(Snap::Key, E_MINOR, sung, 0.0, 1.6) - 2.0).abs() < 1e-9);
        assert!((snapped_shift(Snap::Semitone, E_MINOR, sung, 0.0, 1.6) - 2.0).abs() < 1e-9);
        assert!((snapped_shift(Snap::Key, E_MINOR, sung, 0.0, 0.8) - 0.0).abs() < 1e-9, "F is not in E minor");
        assert!((snapped_shift(Snap::Off, E_MINOR, sung, 0.5, 1.6) - 2.1).abs() < 1e-9);
    }

    #[test]
    fn drawn_notes_sing_the_take_at_the_drawn_key_note() {
        let f0 = vec![notes::midi_to_hz(60.0); 200];
        let view = View { grid: None, f0, levels: vec![0.0; 200], start: 0, rate: 48_000 };
        let mut session = Session::from_notes(&[Note { start: 0, end: 100, pitch: 60.0 }]);
        session.add_copy();
        let mut editor = PitchEditor::new(Arc::default(), Arc::default(), AsyncExecutor::new(Arc::new(|_| {}), Arc::new(|_| {})));
        // On the lead: refused with a notice.
        editor.draw_note(&mut session, &view, (0.6, 0.8, 64.2));
        assert!(!editor.notice.is_empty() && session.voices[0].notes.len() == 1);
        // On the copy, dragged right to left at E4 +20 c: snaps to E4 (C major), frames 120..160.
        editor.voice = 1;
        editor.draw_note(&mut session, &view, (0.8, 0.6, 64.2));
        let drawn = &session.voices[1].notes[1];
        assert_eq!((drawn.note.start, drawn.note.end), (120, 160));
        assert!((drawn.pitch() - 64.0).abs() < 1e-9);
        assert_eq!(editor.selected, BTreeSet::from([1]));
    }

    fn grid_frame() -> Frame {
        // 1 000 px for 10 s, 400 px for 20 semitones (MIDI 50–70).
        Frame { notes: Rect::from_min_size(pos2(100.0, 50.0), vec2(1_000.0, 400.0)), from: 0.0, seconds: 10.0, low: 50.0, high: 70.0 }
    }

    #[test]
    fn grid_coordinates_round_trip() {
        let frame = grid_frame();
        assert_eq!((frame.x(0.0), frame.x(10.0)), (100.0, 1_100.0));
        assert!((frame.seconds_at(frame.x(3.7)) - 3.7).abs() < 1e-5);
        assert_eq!((frame.y(50.0), frame.y(70.0), frame.row_height()), (450.0, 50.0, 20.0));
        assert!((frame.pitch_at(frame.y(61.3)) - 61.3).abs() < 1e-5);
    }

    #[test]
    fn hit_testing_prefers_the_selected_voice_and_follows_time_edits() {
        let frame = grid_frame();
        // A lead note at 1–2 s on MIDI 60, and a harmony copy of it at the same place.
        let note = Note { start: 200, end: 400, pitch: 60.0 };
        let mut session = Session::from_notes(std::slice::from_ref(&note));
        session.add_copy();
        session.voices[1].loosen = 0.0;
        let mut editor = PitchEditor::new(Arc::default(), Arc::default(), AsyncExecutor::new(Arc::new(|_| {}), Arc::new(|_| {})));
        let on_note = pos2(frame.x(1.5), frame.y(60.0));
        assert_eq!(editor.note_at(&frame, &session, on_note), Some((0, 0)));
        editor.voice = 1;
        assert_eq!(editor.note_at(&frame, &session, on_note), Some((1, 0)), "the selected voice wins");
        // Moved 500 ms later and up 2 semitones: hit where it is drawn, not where it was sung.
        session.voices[1].notes[0].edit = NoteEdit { time_ms: 500.0, shift: 2.0, ..NoteEdit::default() };
        assert_eq!(editor.note_at(&frame, &session, pos2(frame.x(2.3), frame.y(62.0))), Some((1, 0)));
        assert_eq!(editor.note_at(&frame, &session, pos2(frame.x(1.2), frame.y(62.0))), None);
        assert_eq!(editor.note_at(&frame, &session, pos2(frame.x(5.0), frame.y(60.0))), None);
    }

    #[test]
    fn a_selection_box_takes_the_notes_it_touches() {
        let frame = grid_frame();
        // Lead notes at 1–2 s (MIDI 60), 2.5–3 s (62) and 4–5 s (64); a harmony note at 6–7 s (67).
        let notes = [Note { start: 200, end: 400, pitch: 60.0 }, Note { start: 500, end: 600, pitch: 62.0 }, Note { start: 800, end: 1000, pitch: 64.0 }];
        let mut session = Session::from_notes(&notes);
        session.add_copy();
        session.voices[1].loosen = 0.0;
        session.voices[1].notes.retain(|voice_note| voice_note.note.start == 200);
        session.voices[1].notes[0].edit = NoteEdit { time_ms: 5000.0, shift: 7.0, ..NoteEdit::default() };
        let editor = PitchEditor::new(Arc::default(), Arc::default(), AsyncExecutor::new(Arc::new(|_| {}), Arc::new(|_| {})));
        let first_two = Rect::from_two_pos(pos2(frame.x(1.8), frame.y(63.0)), pos2(frame.x(2.7), frame.y(59.0)));
        assert_eq!(editor.notes_in_box(&frame, &session, first_two), Some((0, BTreeSet::from([0, 1]))));
        let harmony_only = Rect::from_two_pos(pos2(frame.x(6.2), frame.y(68.0)), pos2(frame.x(6.5), frame.y(66.0)));
        assert_eq!(editor.notes_in_box(&frame, &session, harmony_only), Some((1, BTreeSet::from([0]))));
        let empty = Rect::from_two_pos(pos2(frame.x(3.2), frame.y(70.0)), pos2(frame.x(3.8), frame.y(69.0)));
        assert_eq!(editor.notes_in_box(&frame, &session, empty), None);
    }

    #[test]
    fn clicks_select_one_note_and_shift_clicks_toggle() {
        let mut selected = BTreeSet::new();
        click_select(&mut selected, 3, false);
        click_select(&mut selected, 5, true);
        assert_eq!(selected, BTreeSet::from([3, 5]));
        click_select(&mut selected, 3, true);
        assert_eq!(selected, BTreeSet::from([5]));
        click_select(&mut selected, 7, false);
        assert_eq!(selected, BTreeSet::from([7]));
    }

    #[test]
    fn each_tool_changes_its_own_value_within_its_range() {
        let from = NoteEdit::default();
        let drag = |tool, up: f64| dragged(tool, Snap::Off, E_MINOR, 64.0, from, up, up / 20.0, 30.0);
        assert_eq!(drag(Tool::Pitch, 30.0), NoteEdit { shift: 1.5, ..from });
        assert_eq!(drag(Tool::Time, 0.0), NoteEdit { time_ms: 30.0, ..from });
        assert_eq!(drag(Tool::Drift, -50.0).drift, 0.5);
        assert_eq!(drag(Tool::Drift, 500.0).drift, 1.0, "drift can't go above as sung");
        assert_eq!(drag(Tool::Vibrato, 500.0).vibrato, 2.0);
        assert_eq!(drag(Tool::Formant, 1_000.0).formant_cents, FORMANT_LIMIT_CENTS);
        assert_eq!(drag(Tool::Level, -1_000.0).gain_db, -24.0);
        assert_eq!(drag(Tool::Split, 100.0), from);
        // SEMITONE and KEY snapping through the drag.
        assert_eq!(dragged(Tool::Pitch, Snap::Semitone, E_MINOR, 64.0, from, 0.0, 1.4, 0.0).shift, 1.0);
        assert_eq!(dragged(Tool::Pitch, Snap::Key, E_MINOR, 64.0, from, 0.0, 1.4, 0.0).shift, 2.0, "E → F#, F is not in E minor");
    }

    #[test]
    fn delete_removes_harmony_notes_but_never_the_leads() {
        let notes: Vec<Note> = (0..4).map(|i| Note { start: i * 100, end: i * 100 + 50, pitch: 60.0 }).collect();
        let mut session = Session::from_notes(&notes);
        session.add_copy();
        let mut selected = BTreeSet::from([1, 3]);
        delete_selected(&mut session, 0, &mut selected);
        assert_eq!((session.voices[0].notes.len(), selected.len()), (4, 2));
        delete_selected(&mut session, 1, &mut selected);
        let starts: Vec<usize> = session.voices[1].notes.iter().map(|n| n.note.start).collect();
        assert_eq!((starts, selected.is_empty()), (vec![0, 200], true));
    }

    #[test]
    fn split_keeps_the_pitch_each_half_sang() {
        // A note that glides from 60 to 62 halfway, corrected up 30 cents.
        let f0: Vec<f64> = (0..100).map(|frame| notes::midi_to_hz(if frame < 50 { 60.0 } else { 62.0 })).collect();
        let mut session = Session::from_notes(&[Note { start: 0, end: 100, pitch: 61.0 }]);
        session.voices[0].notes[0].edit.shift = 0.3;
        let view = View { grid: None, f0, levels: vec![0.0; 100], start: 0, rate: 48_000 };
        split(&mut session, 0, 0, 50, &view);
        let notes = &session.voices[0].notes;
        assert_eq!(notes.len(), 2);
        assert_eq!((notes[0].note.start, notes[0].note.end, notes[1].note.start), (0, 50, 50));
        // Both halves keep singing what the whole note sang (61.3).
        assert!((notes[0].pitch() - 61.3).abs() < 1e-9 && (notes[1].pitch() - 61.3).abs() < 1e-9);
    }
}

