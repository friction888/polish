//! Dragging with the right mouse button draws a selection box, in any Polish editor that holds many items to
//! select (Pierre, 2026-11-27; Pitch's notes today). The editor decides what the box selects.

use crate::theme::palette;
use egui::{CornerRadius, Painter, PointerButton, Pos2, Rect, Response, Stroke, StrokeKind, Ui};

/// A box smaller than this on both sides is a right-click, not a selection.
const SMALLEST_BOX: f32 = 3.0;

/// Where a right-button drag started; keep one per editor.
#[derive(Clone, Copy, Debug, Default)]
pub struct BoxSelect {
    origin: Option<Pos2>,
}

/// What the box is doing this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BoxState {
    Dragging(Rect),
    /// Released this frame: select what this box covers.
    Finished(Rect),
}

impl BoxSelect {
    /// Follows the right button over `response`'s area.
    pub fn update(&mut self, ui: &Ui, response: &Response) -> Option<BoxState> {
        let (down, released, pointer) = ui.input(|input| {
            (input.pointer.button_down(PointerButton::Secondary), input.pointer.button_released(PointerButton::Secondary), input.pointer.latest_pos())
        });
        if down && self.origin.is_none() {
            self.origin = ui.input(|input| input.pointer.press_origin()).filter(|origin| response.rect.contains(*origin));
        }
        let (origin, pointer) = (self.origin?, pointer?);
        let rect = Rect::from_two_pos(origin, pointer).intersect(response.rect);
        if released || !down {
            self.origin = None;
            let big_enough = rect.width() >= SMALLEST_BOX || rect.height() >= SMALLEST_BOX;
            return big_enough.then_some(BoxState::Finished(rect));
        }
        Some(BoxState::Dragging(rect))
    }

    /// A right-button drag is under way (editors skip their left-button gestures meanwhile).
    pub fn is_active(&self) -> bool {
        self.origin.is_some()
    }
}

/// The box as the family draws it: a faint fill and a thin outline.
pub fn paint(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::same(2), palette::TEXT.gamma_multiply(0.08));
    painter.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, palette::TEXT_DIM), StrokeKind::Inside);
}
