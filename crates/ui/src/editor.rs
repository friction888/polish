//! The shell every Polish editor shares: opening and closing the window, the window frame, the
//! toolbar's bypass and history controls, the knob colours and the preset bar. Restyle the family
//! here, in one place.

use crate::controls::Knob;
use crate::history::{self, History, Snapshots};
use crate::presets::{BuiltIn, PresetBar, PresetStore};
use crate::theme::{self, palette, scale_color};
use crate::widgets::{self, LevelCard, MeterScale, PEAK_AND_AVERAGE, toggle_button};
use atomic_float::AtomicF32;
use egui::{Color32, Margin, Ui, Vec2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use nice_plug_egui::resizable_window::ResizableWindow;
use nice_plug_egui::{Frame, NiceEguiApp};
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How often an open editor redraws its meters.
pub const REFRESH: Duration = Duration::from_millis(33);
/// Space between the window edge and its content.
pub const OUTER_MARGIN: i8 = 14;
/// Space between cards and columns.
pub const GAP: f32 = 14.0;
/// Space under the header and under the toolbar.
pub const ROW_GAP: f32 = 10.0;
/// Space between groups inside the toolbar.
pub const GROUP_GAP: f32 = 16.0;
/// Input/output level meters in dBFS.
pub const LEVEL_METER: MeterScale = MeterScale { bottom_db: -60.0, top_db: 0.0, target_db: None, ceiling_db: Some(0.0) };
/// Neutral selection colour for switches (the family accents carry amounts, not choices).
pub const SELECTED: Color32 = palette::TEXT;

/// What a plugin draws inside the shared [`Editor`].
pub trait Body: Send + 'static {
    /// The saved window scale.
    fn ui_scale(&self) -> &AtomicF32;
    /// Set while the window is open, so the analysis thread can skip display-only work.
    fn editor_open(&self) -> &AtomicBool;
    /// Runs each time the window opens (debug start states, file lists).
    fn opened(&mut self, _gui: &GuiContext) {}
    /// Draws one frame.
    fn show(&mut self, ui: &mut Ui, gui: &GuiContext);
}

/// A plugin's editor: installs the family theme and scale on open, draws the body while open.
pub struct Editor<B> {
    body: B,
    gui: Option<GuiContext>,
}

impl<B> Editor<B> {
    pub fn new(body: B) -> Self {
        Self { body, gui: None }
    }
}

impl<B: Body> NiceEguiApp for Editor<B> {
    fn build(&mut self, egui_ctx: egui::Context, gui: GuiContext, _frame: &mut Frame) -> Result<(), nice_plug_egui::baseview::HandlerError> {
        theme::install(&egui_ctx);
        egui_ctx.set_zoom_factor(crate::window::saved_scale(self.body.ui_scale()));
        self.body.opened(&gui);
        self.body.editor_open().store(true, Ordering::Relaxed);
        self.gui = Some(gui);
        Ok(())
    }

    fn editor_closed(&mut self) {
        self.body.editor_open().store(false, Ordering::Relaxed);
        self.gui = None;
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut Frame) {
        let Some(gui) = self.gui.clone() else {
            return;
        };
        ui.ctx().request_repaint_after(REFRESH);
        self.body.show(ui, &gui);
    }
}

/// The resizable window with the family background and margin; never smaller than the layout, so
/// nothing is cut off (SCALE shrinks it on screen).
pub fn window(ui: &mut Ui, id: &str, size: LogicalSize<f32>, contents: impl FnOnce(&mut Ui)) {
    ResizableWindow::new(id).min_size(Vec2::new(size.width, size.height)).show(ui, |ui| {
        egui::Frame::new().fill(palette::BACKGROUND).inner_margin(Margin::same(OUTER_MARGIN)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            contents(ui);
        });
    });
}

/// The main column and a fixed-width side column, with only [`GAP`] between them so the right
/// margin matches the left. `state` is handed to both, so both may borrow the editor.
pub fn columns<T>(ui: &mut Ui, state: &mut T, side_width: f32, main: impl FnOnce(&mut Ui, &mut T), side: impl FnOnce(&mut Ui, &mut T)) {
    ui.horizontal_top(|ui| {
        let item_spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = 0.0;
        let main_width = ui.available_width() - side_width - GAP;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = item_spacing;
            ui.set_width(main_width);
            main(ui, state);
        });
        ui.add_space(GAP);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = item_spacing;
            ui.set_width(side_width);
            side(ui, state);
        });
    });
}

/// BYPASS · LEVEL-MATCHED: the toolbar's first button. `matched_to` names the loudness the input is
/// matched to, e.g. "the processed loudness".
pub fn bypass_button(ui: &mut Ui, bypass: &AtomicBool, gain_db: f32, matched_to: &str) {
    let on = bypass.load(Ordering::Relaxed);
    let tooltip = format!("Hear the unprocessed input at {matched_to} ({gain_db:+.1} dB), so louder doesn't fool your ears");
    if toggle_button(ui, "BYPASS · LEVEL-MATCHED", on, SELECTED, true).on_hover_text(tooltip).clicked() {
        bypass.store(!on, Ordering::Relaxed);
    }
}

/// The toolbar's right end: REDO, UNDO and the A/B/C/D slots (in `selected`), then `extra` (a status
/// line) to their left.
pub fn history_controls(
    ui: &mut Ui,
    history: &mut History,
    params: &impl Params,
    snapshots: &RwLock<Snapshots>,
    gui: &GuiContext,
    selected: Color32,
    extra: impl FnOnce(&mut Ui),
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let (undo_key, redo_key) = undo_keys(ui);
        let redo = toggle_button(ui, "REDO", false, palette::TEXT, history.can_redo()).on_hover_text("Ctrl+Shift+Z").clicked() || redo_key;
        if redo && let Some(values) = history.redo(history::capture(params)) {
            history::restore(params, gui, &values);
        }
        let undo = toggle_button(ui, "UNDO", false, palette::TEXT, history.can_undo()).on_hover_text("Ctrl+Z").clicked() || undo_key;
        if undo && let Some(values) = history.undo(history::capture(params)) {
            history::restore(params, gui, &values);
        }
        ui.add_space(GROUP_GAP);
        history::compare_slots(ui, params, snapshots, gui, selected);
        extra(ui);
    });
}

/// Ctrl+Z (undo) and Ctrl+Shift+Z or Ctrl+Y (redo) this frame, unless a text field is being typed in. The window
/// library keeps these keys from the host (`vendor/baseview`), so only the plugin undoes.
pub fn undo_keys(ui: &Ui) -> (bool, bool) {
    if ui.ctx().egui_wants_keyboard_input() {
        return (false, false);
    }
    ui.input(|input| {
        let (command, shift) = (input.modifiers.command, input.modifiers.shift);
        let undo = command && !shift && input.key_pressed(egui::Key::Z);
        let redo = command && (shift && input.key_pressed(egui::Key::Z) || input.key_pressed(egui::Key::Y));
        (undo, redo)
    })
}

/// One complete host gesture.
pub fn set<P: Param>(setter: &ParamSetter, param: &P, value: P::Plain) {
    setter.begin_set_parameter(param);
    setter.set_parameter(param, value);
    setter.end_set_parameter(param);
}

/// Knob whose arc follows the family scale as its value rises.
pub fn amount_knob<P: Param>(ui: &mut Ui, param: &P, setter: &ParamSetter, label: &str) -> egui::Response {
    Knob::new(param, setter, label, scale_color(param.unmodulated_normalized_value())).show(ui)
}

/// Knob for a setting that is a choice of value, not an amount.
pub fn neutral_knob<P: Param>(ui: &mut Ui, param: &P, setter: &ParamSetter, label: &str) -> egui::Response {
    Knob::new(param, setter, label, palette::TEXT_DIM).show(ui)
}

/// The shared preset bar with built-in presets as (group, name); user presets in
/// `~/.local/share/polish/<folder>/presets/`.
pub fn preset_bar(folder: &str, built_in: impl IntoIterator<Item = (String, String)>, no_preset: &str) -> PresetBar {
    let menu = built_in.into_iter().map(|(group, name)| BuiltIn { group, label: name.clone(), name }).collect();
    PresetBar::new(PresetStore::in_data_dir(&[folder, "presets"]), menu, no_preset)
}

/// The LEVEL card for sample peaks over RMS bars in dBFS; `floor_db` and below read "–∞".
pub fn level_card(ui: &mut Ui, input: (f32, f32), output: (f32, f32), floor_db: f32) {
    let spec = LevelCard { caption: PEAK_AND_AVERAGE, floor_db, peak_ceiling_db: 0.0, scale: &LEVEL_METER };
    widgets::level_card(ui, input, output, &spec);
}

/// The value of `POLISH_<PLUGIN>_DEMO` in debug builds (screenshots without audio); always `None` in
/// release builds. `plugin` is the upper-case plugin name, e.g. "DELAY".
pub fn demo_mode(plugin: &str) -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(format!("POLISH_{plugin}_DEMO")).ok()
}
