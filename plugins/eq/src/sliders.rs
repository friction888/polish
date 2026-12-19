//! The graphic EQ's 31 vertical sliders: a track with a fill from 0 dB in the band's scale colour,
//! a thumb, the value above and the frequency below. Drag (Shift finer), scroll, double-click resets.

use crate::graph::band_color;
use crate::graphic::{self, BAND_COUNT, GAIN_RANGE_DB};
use crate::params::EqParams;
use egui::{Align2, CornerRadius, Rect, Sense, Stroke, pos2, vec2};
use nice_plug::prelude::*;
use polish_ui::theme::{self, palette, size};
use polish_ui::widgets::{section_label, toggle_button};

const TRACK_WIDTH: f32 = 4.0;
const THUMB_SIZE: egui::Vec2 = egui::Vec2::new(18.0, 10.0);
const LABEL_HEIGHT: f32 = 16.0;
const FINE_DRAG_DIVISOR: f32 = 10.0;
const SCROLL_STEP_DB: f32 = 0.5;
const POINTS_PER_SCROLL_NOTCH: f32 = 50.0;

pub fn show(ui: &mut egui::Ui, params: &EqParams, setter: &ParamSetter, height: f32) {
    ui.horizontal(|ui| {
        section_label(ui, "Graphic EQ · 31 bands, 1/3 octave");
        ui.label(
            egui::RichText::new("Overlap between bands is compensated: the curve follows the sliders within 1 dB.")
                .font(theme::regular(size::SMALL))
                .color(palette::TEXT_DIM),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_button(ui, "FLAT", false, palette::TEXT, true).on_hover_text("Set every slider to 0 dB").clicked() {
                for band in &params.graphic {
                    setter.begin_set_parameter(&band.gain);
                    setter.set_parameter(&band.gain, 0.0);
                    setter.end_set_parameter(&band.gain);
                }
            }
        });
    });
    let width = ui.available_width() / BAND_COUNT as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (band, param) in params.graphic.iter().enumerate() {
            slider(ui, band, &param.gain, setter, vec2(width, height));
        }
    });
}

fn slider(ui: &mut egui::Ui, band: usize, gain: &FloatParam, setter: &ParamSetter, size: egui::Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let track = Rect::from_min_max(
        pos2(rect.center().x - TRACK_WIDTH / 2.0, rect.top() + LABEL_HEIGHT + THUMB_SIZE.y / 2.0),
        pos2(rect.center().x + TRACK_WIDTH / 2.0, rect.bottom() - LABEL_HEIGHT - THUMB_SIZE.y / 2.0),
    );
    let y_of = |db: f32| track.bottom() - (db + GAIN_RANGE_DB) / (2.0 * GAIN_RANGE_DB) * track.height();

    if response.double_clicked() {
        setter.begin_set_parameter(gain);
        setter.set_parameter(gain, 0.0);
        setter.end_set_parameter(gain);
    } else {
        if response.drag_started() {
            setter.begin_set_parameter(gain);
        }
        if response.dragged() {
            let fine = if ui.input(|input| input.modifiers.shift) { FINE_DRAG_DIVISOR } else { 1.0 };
            let delta_db = -response.drag_delta().y / track.height() * 2.0 * GAIN_RANGE_DB / fine;
            if delta_db != 0.0 {
                setter.set_parameter(gain, (gain.value() + delta_db).clamp(-GAIN_RANGE_DB, GAIN_RANGE_DB));
            }
        }
        if response.drag_stopped() {
            setter.end_set_parameter(gain);
        }
    }
    if response.hovered() {
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        if scroll != 0.0 {
            setter.begin_set_parameter(gain);
            let value = gain.value() + scroll / POINTS_PER_SCROLL_NOTCH * SCROLL_STEP_DB;
            setter.set_parameter(gain, value.clamp(-GAIN_RANGE_DB, GAIN_RANGE_DB));
            setter.end_set_parameter(gain);
        }
    }

    let value = gain.value();
    let color = band_color(graphic::centre_hz(band));
    let active = response.hovered() || response.dragged();
    let painter = ui.painter();
    painter.rect_filled(track, CornerRadius::same(2), palette::TRACK);
    let (zero, thumb_y) = (y_of(0.0), y_of(value));
    let fill = Rect::from_min_max(pos2(track.left(), zero.min(thumb_y)), pos2(track.right(), zero.max(thumb_y)));
    painter.rect_filled(fill, CornerRadius::same(2), color);
    painter.hline(track.left() - 3.0..=track.right() + 3.0, zero, Stroke::new(1.0, palette::CARD_BORDER));
    let thumb = Rect::from_center_size(pos2(track.center().x, thumb_y), THUMB_SIZE);
    let border = if active { color } else { palette::CARD_BORDER };
    painter.rect(thumb, CornerRadius::same(3), palette::RAISED, Stroke::new(1.5, border), egui::StrokeKind::Inside);
    painter.hline(thumb.x_range().shrink(4.0), thumb_y, Stroke::new(1.5, palette::TEXT));

    let value_color = if value == 0.0 { palette::TEXT_DIM } else { palette::TEXT };
    painter.text(pos2(rect.center().x, rect.top()), Align2::CENTER_TOP, format!("{value:.1}"), theme::bold(size::SMALL - 2.0), value_color);
    painter.text(pos2(rect.center().x, rect.bottom()), Align2::CENTER_BOTTOM, graphic::LABELS[band], theme::regular(size::SMALL - 2.0), palette::TEXT_DIM);
    response.on_hover_text(format!("{} Hz: drag or scroll, Shift for fine steps, double-click for 0 dB", graphic::LABELS[band]));
}
