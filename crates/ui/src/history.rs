//! A/B/C/D snapshots and undo/redo, both over every parameter's normalized value.
//!
//! Undo watches the parameters from the GUI: once they have stopped changing for a moment, the
//! previous state becomes an undo step. That catches every kind of edit (sliders, the assistant,
//! snapshots, host automation) without hooking each widget.

use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::*;
use serde::{Deserialize, Serialize};
use crate::theme::{self, palette, size};
use crate::widgets::toggle_button;
use egui::RichText;
use std::collections::BTreeMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

pub type ParamValues = BTreeMap<String, f32>;
const SNAPSHOT_SLOTS: usize = 4;
const SLOT_NAMES: [&str; SNAPSHOT_SLOTS] = ["A", "B", "C", "D"];
const UNDO_LIMIT: usize = 100;
/// Edits closer together than this merge into one undo step (a slider drag is one step).
const SETTLE_TIME: Duration = Duration::from_millis(400);

/// Saved with the project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshots {
    pub slots: [Option<ParamValues>; SNAPSHOT_SLOTS],
    #[serde(deserialize_with = "slot_index")]
    pub active: usize,
}

/// A saved slot index, clamped so a damaged project can't index past the slots.
fn slot_index<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    Ok(usize::deserialize(deserializer)?.min(SNAPSHOT_SLOTS - 1))
}

impl Snapshots {
    /// Stores `current` in the active slot and returns the state to load for `slot`
    /// (an empty slot starts as a copy of the current settings).
    pub fn switch(&mut self, slot: usize, current: ParamValues) -> ParamValues {
        self.slots[self.active] = Some(current.clone());
        self.active = slot;
        self.slots[slot].get_or_insert(current).clone()
    }
}

pub fn capture(params: &impl Params) -> ParamValues {
    params
        .param_map()
        .into_iter()
        // Safety: the pointers come from `params`, which outlives this call.
        .map(|(id, pointer, _)| (id, unsafe { pointer.unmodulated_normalized_value() }))
        .collect()
}

/// Every parameter at its default, for RESET (`restore` it to apply; UNDO brings the old values back).
pub fn defaults(params: &impl Params) -> ParamValues {
    params
        .param_map()
        .into_iter()
        // Safety: the pointers come from `params`, which outlives this call.
        .map(|(id, pointer, _)| (id, unsafe { pointer.default_normalized_value() }))
        .collect()
}

/// Sets every parameter whose value differs, each as its own host gesture.
pub fn restore(params: &impl Params, gui: &GuiContext, values: &ParamValues) {
    for (id, pointer, _) in params.param_map() {
        let Some(&value) = values.get(&id) else {
            continue;
        };
        // Safety: the pointers come from `params`, which outlives this call.
        unsafe {
            if pointer.unmodulated_normalized_value() != value {
                gui.raw_begin_set_parameter(pointer);
                gui.raw_set_parameter_normalized(pointer, value);
                gui.raw_end_set_parameter(pointer);
            }
        }
    }
}

#[derive(Default)]
pub struct History {
    undo: Vec<ParamValues>,
    redo: Vec<ParamValues>,
    committed: Option<ParamValues>,
    changed_at: Option<Instant>,
}

impl History {
    /// Call every GUI frame with the current values.
    pub fn observe(&mut self, current: ParamValues, now: Instant) {
        let Some(committed) = &self.committed else {
            self.committed = Some(current);
            return;
        };
        if *committed == current {
            self.changed_at = None;
            return;
        }
        let changed_at = *self.changed_at.get_or_insert(now);
        if now.duration_since(changed_at) >= SETTLE_TIME {
            let previous = self.committed.replace(current).expect("checked above");
            self.undo.push(previous);
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.changed_at = None;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Returns the state to restore.
    pub fn undo(&mut self, current: ParamValues) -> Option<ParamValues> {
        let previous = self.undo.pop()?;
        self.redo.push(current);
        self.committed = Some(previous.clone());
        self.changed_at = None;
        Some(previous)
    }

    pub fn redo(&mut self, current: ParamValues) -> Option<ParamValues> {
        let next = self.redo.pop()?;
        self.undo.push(current);
        self.committed = Some(next.clone());
        self.changed_at = None;
        Some(next)
    }
}

/// The assistant button's UNDO after APPLY: the settings from just before it. Once the applied values
/// have settled and something else changes them (a knob, a preset, automation), the UNDO is dropped,
/// so it can never throw away later edits.
#[derive(Default)]
pub struct AssistantUndo {
    before: Option<ParamValues>,
    applied_at: Option<Instant>,
    /// The settings once APPLY has landed (the host may take a few frames to set them).
    after: Option<ParamValues>,
}

impl AssistantUndo {
    /// Call just before the assistant writes its settings.
    pub fn remember(&mut self, current: ParamValues, now: Instant) {
        *self = Self { before: Some(current), applied_at: Some(now), after: None };
    }

    /// Call every GUI frame with the current values.
    pub fn observe(&mut self, current: &ParamValues, now: Instant) {
        let Some(applied_at) = self.applied_at else {
            return;
        };
        match &self.after {
            None if now.duration_since(applied_at) >= SETTLE_TIME => self.after = Some(current.clone()),
            Some(after) if after != current => *self = Self::default(),
            _ => {}
        }
    }

    pub fn can_undo(&self) -> bool {
        self.before.is_some()
    }

    /// Puts the settings from before APPLY back.
    pub fn undo(&mut self, params: &impl Params, gui: &GuiContext) {
        if let Some(before) = std::mem::take(self).before {
            restore(params, gui, &before);
        }
    }

    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// The A/B/C/D slots with their COMPARE caption. Made for a right-to-left row: the slots are drawn
/// D → A and the caption last, so it reads "COMPARE A B C D" (user 2026-11-19: the letters alone said
/// nothing).
pub fn compare_slots(ui: &mut egui::Ui, params: &impl Params, snapshots: &RwLock<Snapshots>, gui: &GuiContext, color: egui::Color32) {
    let active = snapshots.read().unwrap_or_else(std::sync::PoisonError::into_inner).active;
    for slot in (0..SLOT_NAMES.len()).rev() {
        let clicked = toggle_button(ui, SLOT_NAMES[slot], slot == active, color, true).on_hover_text(COMPARE_HELP).clicked();
        if clicked && slot != active {
            let target = snapshots.write().unwrap_or_else(std::sync::PoisonError::into_inner).switch(slot, capture(params));
            restore(params, gui, &target);
        }
    }
    ui.label(RichText::new("COMPARE").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM)).on_hover_text(COMPARE_HELP);
}

const COMPARE_HELP: &str = "Four slots to try different settings. Click one to switch; your changes stay in the slot you leave.";

#[cfg(test)]
mod tests {
    use super::*;

    fn values(gain: f32) -> ParamValues {
        BTreeMap::from([("output_gain".to_owned(), gain), ("max_gain".to_owned(), 0.0)])
    }

    #[test]
    fn a_drag_becomes_one_undo_step_and_redo_brings_it_back() {
        let start = Instant::now();
        let mut history = History::default();
        history.observe(values(0.5), start);
        // A drag: many changes in quick succession.
        for step in 1..=10 {
            history.observe(values(0.5 + step as f32 * 0.01), start + Duration::from_millis(step * 20));
        }
        history.observe(values(0.6), start + Duration::from_millis(1_000));
        assert!(history.can_undo());

        let restored = history.undo(values(0.6)).unwrap();
        assert_eq!(restored, values(0.5));
        assert!(!history.can_undo());
        assert_eq!(history.redo(values(0.5)).unwrap(), values(0.6));
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let start = Instant::now();
        let mut history = History::default();
        history.observe(values(0.1), start);
        history.observe(values(0.2), start);
        history.observe(values(0.2), start + SETTLE_TIME);
        history.undo(values(0.2));
        assert!(history.can_redo());
        history.observe(values(0.3), start + 2 * SETTLE_TIME);
        history.observe(values(0.3), start + 4 * SETTLE_TIME);
        assert!(!history.can_redo());
    }

    #[test]
    fn assistant_undo_waits_for_apply_to_land_then_drops_on_a_later_edit() {
        let start = Instant::now();
        let mut undo = AssistantUndo::default();
        undo.remember(values(0.1), start);
        // The host sets the applied values a frame later: not an edit.
        undo.observe(&values(0.1), start);
        undo.observe(&values(0.4), start + Duration::from_millis(20));
        undo.observe(&values(0.4), start + SETTLE_TIME);
        assert!(undo.can_undo());
        undo.observe(&values(0.4), start + 2 * SETTLE_TIME);
        assert!(undo.can_undo());
        undo.observe(&values(0.5), start + 3 * SETTLE_TIME);
        assert!(!undo.can_undo());
    }

    #[test]
    fn snapshots_switch_and_survive_a_project_reload() {
        let mut snapshots = Snapshots::default();
        // B is empty, so it starts as a copy; A keeps what was playing.
        assert_eq!(snapshots.switch(1, values(0.3)), values(0.3));
        assert_eq!(snapshots.switch(0, values(0.7)), values(0.3));
        assert_eq!(snapshots.slots[1], Some(values(0.7)));

        // nice-plug saves `#[persist]` fields with serde; a JSON round trip stands in for a reload.
        let saved = serde_json::to_string(&snapshots).unwrap();
        let reloaded: Snapshots = serde_json::from_str(&saved).unwrap();
        assert_eq!(reloaded, snapshots);
    }

    #[test]
    fn a_saved_slot_index_past_the_slots_is_clamped() {
        let mut snapshots: Snapshots = serde_json::from_str(r#"{"slots":[null,null,null,null],"active":9}"#).unwrap();
        assert_eq!(snapshots.active, SNAPSHOT_SLOTS - 1);
        snapshots.switch(0, values(0.1));
    }
}
