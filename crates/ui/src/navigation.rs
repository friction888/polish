//! How every zoomable Polish view moves (Pierre, 2026-11-27): the mouse wheel zooms around the pointer, dragging
//! with the middle button pans, and Shift-wheel or a sideways wheel pans too. A view applies the result to its
//! own time or frequency range.

use egui::{Event, MouseWheelUnit, PointerButton, Response, Ui};

const POINTS_PER_WHEEL_LINE: f32 = 40.0;
const POINTS_PER_WHEEL_PAGE: f32 = 400.0;
/// One wheel notch zooms in or out by this factor.
const ZOOM_PER_NOTCH: f32 = 1.2;

/// This frame's navigation over a view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Navigation {
    /// How much narrower the view gets (above 1 zooms in, below 1 zooms out; 1 = no zoom).
    pub zoom: f32,
    /// Where the zoom is centred (screen x), when zooming.
    pub anchor_x: Option<f32>,
    /// How far the content moves right, in points (negative moves it left, showing later material).
    pub pan: f32,
}

impl Navigation {
    pub fn is_idle(&self) -> bool {
        self.zoom == 1.0 && self.pan == 0.0
    }
}

/// The wheel, trackpad and middle-button input over `response` this frame.
pub fn navigation(ui: &Ui, response: &Response) -> Navigation {
    let mut navigation = Navigation { zoom: 1.0, anchor_x: None, pan: 0.0 };
    let middle_drag = ui.input(|input| {
        input.pointer.button_down(PointerButton::Middle) && input.pointer.press_origin().is_some_and(|origin| response.rect.contains(origin))
    });
    if middle_drag {
        navigation.pan = ui.input(|input| input.pointer.delta().x);
    }
    if !response.hovered() {
        return navigation;
    }
    ui.input(|input| {
        for event in &input.events {
            match event {
                Event::MouseWheel { unit, delta, modifiers, .. } => {
                    let points = match unit {
                        MouseWheelUnit::Line => *delta * POINTS_PER_WHEEL_LINE,
                        MouseWheelUnit::Page => *delta * POINTS_PER_WHEEL_PAGE,
                        MouseWheelUnit::Point => *delta,
                    };
                    if modifiers.shift || points.x != 0.0 {
                        navigation.pan += if points.x != 0.0 { points.x } else { points.y };
                    } else {
                        navigation.zoom *= ZOOM_PER_NOTCH.powf(points.y / POINTS_PER_WHEEL_LINE);
                    }
                }
                Event::Zoom(factor) => navigation.zoom *= factor,
                _ => {}
            }
        }
    });
    if navigation.zoom != 1.0 {
        navigation.anchor_x = response.hover_pos().map(|pointer| pointer.x);
    }
    navigation
}

/// A view range (start, length) after `navigation`, kept inside `0..total` and at least `shortest` long. `width`
/// is the view's width in points; `anchor` is where the zoom centres, in the range's own units.
pub fn apply(navigation: &Navigation, (start, length): (f64, f64), width: f32, anchor: Option<f64>, total: f64, shortest: f64) -> (f64, f64) {
    let mut start = start - navigation.pan as f64 / width.max(1.0) as f64 * length;
    let mut length = length;
    if navigation.zoom != 1.0 {
        let new_length = (length / navigation.zoom as f64).clamp(shortest.min(total), total);
        let anchor = anchor.unwrap_or(start + length / 2.0);
        start = anchor - (anchor - start) * new_length / length;
        length = new_length;
    }
    (start.clamp(0.0, (total - length).max(0.0)), length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zoom(factor: f32) -> Navigation {
        Navigation { zoom: factor, anchor_x: None, pan: 0.0 }
    }

    #[test]
    fn zooming_keeps_the_anchor_under_the_pointer() {
        // 0–10 s shown; zoom in 2× at 8 s: 8 s stays at 80 % across.
        let (start, length) = apply(&zoom(2.0), (0.0, 10.0), 100.0, Some(8.0), 10.0, 0.5);
        assert!((length - 5.0).abs() < 1e-9 && ((8.0 - start) / length - 0.8).abs() < 1e-9, "{start} {length}");
    }

    #[test]
    fn panning_follows_the_mouse_and_stops_at_the_ends() {
        // 100 points wide showing 2 s: dragging 50 points left shows 1 s later.
        let pan_left = Navigation { zoom: 1.0, anchor_x: None, pan: -50.0 };
        assert_eq!(apply(&pan_left, (3.0, 2.0), 100.0, None, 10.0, 0.5), (4.0, 2.0));
        assert_eq!(apply(&pan_left, (7.9, 2.0), 100.0, None, 10.0, 0.5), (8.0, 2.0));
    }

    #[test]
    fn zoom_stays_between_the_shortest_view_and_everything() {
        assert_eq!(apply(&zoom(100.0), (0.0, 10.0), 100.0, Some(5.0), 10.0, 0.5).1, 0.5);
        assert_eq!(apply(&zoom(0.01), (2.0, 4.0), 100.0, None, 10.0, 0.5), (0.0, 10.0));
    }
}
