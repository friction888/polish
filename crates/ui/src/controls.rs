//! Polish's own controls: a rotary knob with a coloured value arc, a segmented switch for
//! enum parameters, and a dropdown for long enum lists.

use crate::theme::{self, palette, size};
use egui::{Color32, Key, Pos2, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use nice_plug::prelude::*;

/// Large knobs for the settings that matter most, medium for the rest of a panel.
const KNOB_LARGE: f32 = 64.0;
const KNOB_MEDIUM: f32 = 50.0;
/// Room for the label and value text around a knob.
/// Width a knob takes in a row (its label and value need more than the dial).
pub const KNOB_MIN_WIDTH: f32 = 84.0;
/// 7 o'clock to 5 o'clock, clockwise (screen angles, y down).
const START_ANGLE: f32 = 135.0_f32.to_radians();
const SWEEP: f32 = 270.0_f32.to_radians();
const TRACK_WIDTH: f32 = 4.0;
const ARC_WIDTH: f32 = 5.0;
const ARC_SEGMENTS: usize = 48;
/// Pixels of vertical drag for the full range; Shift makes it ten times finer.
const DRAG_PIXELS_FULL_RANGE: f32 = 220.0;
const FINE_DRAG_DIVISOR: f32 = 10.0;
const SCROLL_STEP: f32 = 0.01;
const POINTS_PER_SCROLL_NOTCH: f32 = 50.0;

pub struct Knob<'a, P: Param> {
    param: &'a P,
    setter: &'a ParamSetter<'a>,
    label: &'a str,
    color: Color32,
    diameter: f32,
    bipolar: bool,
    /// Shown instead of the parameter's value, when something else sets it (Delay's TIME under SYNC).
    shown_value: Option<String>,
}

impl<'a, P: Param> Knob<'a, P> {
    pub fn new(param: &'a P, setter: &'a ParamSetter<'a>, label: &'a str, color: Color32) -> Self {
        Self {
            param,
            setter,
            label,
            color,
            diameter: KNOB_MEDIUM,
            bipolar: false,
            shown_value: None,
        }
    }

    pub fn large(mut self) -> Self {
        self.diameter = KNOB_LARGE;
        self
    }

    /// Fill from the default value, for ± parameters such as gain.
    pub fn bipolar(mut self) -> Self {
        self.bipolar = true;
        self
    }

    /// Shows `text` under the knob instead of its own value; typing a value is off.
    pub fn showing(mut self, text: String) -> Self {
        self.shown_value = Some(text);
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let width = self.diameter.max(KNOB_MIN_WIDTH);
        ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(self.label.to_uppercase()).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
            // Every knob takes the large slot height, so values line up across mixed sizes.
            let slot = vec2(self.diameter, KNOB_LARGE.max(self.diameter));
            let (rect, response) = ui.allocate_exact_size(slot, Sense::click_and_drag());
            self.interact(ui, &response);
            let normalized = self.param.unmodulated_normalized_value();
            self.paint(ui, rect, normalized, response.hovered() || response.dragged());
            match &self.shown_value {
                Some(text) => {
                    ui.label(egui::RichText::new(text).font(theme::bold(size::BODY)).color(palette::TEXT));
                }
                None => self.value_text(ui, response.id.with("typed"), normalized, width),
            }
            response.on_hover_text(format!(
                "{}: drag, scroll or arrow keys to change, Shift for fine steps, double-click to reset, click the value to type it",
                self.param.name()
            ))
        })
        .inner
    }

    fn interact(&self, ui: &Ui, response: &Response) {
        let (param, setter) = (self.param, self.setter);
        let set = |normalized: f32| setter.set_parameter_normalized(param, normalized.clamp(0.0, 1.0));
        if response.double_clicked() {
            setter.begin_set_parameter(param);
            set(param.default_normalized_value());
            setter.end_set_parameter(param);
            return;
        }
        if response.drag_started() {
            setter.begin_set_parameter(param);
        }
        if response.dragged() {
            let fine = ui.input(|input| input.modifiers.shift);
            let pixels = DRAG_PIXELS_FULL_RANGE * if fine { FINE_DRAG_DIVISOR } else { 1.0 };
            let delta = -response.drag_delta().y / pixels;
            if delta != 0.0 {
                set(param.unmodulated_normalized_value() + delta);
            }
        }
        if response.drag_stopped() {
            setter.end_set_parameter(param);
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll != 0.0 {
                setter.begin_set_parameter(param);
                set(param.unmodulated_normalized_value() + scroll / POINTS_PER_SCROLL_NOTCH * SCROLL_STEP);
                setter.end_set_parameter(param);
            }
            let (up, down, fine) =
                ui.input(|input| (input.key_pressed(Key::ArrowUp), input.key_pressed(Key::ArrowDown), input.modifiers.shift));
            if up || down {
                let from = param.unmodulated_normalized_value();
                let to = if up { param.next_normalized_step(from, fine) } else { param.previous_normalized_step(from, fine) };
                setter.begin_set_parameter(param);
                set(to);
                setter.end_set_parameter(param);
            }
        }
    }

    /// The value under the knob; clicking it turns it into a text field (Enter sets, Escape cancels).
    fn value_text(&self, ui: &mut Ui, id: egui::Id, normalized: f32, width: f32) {
        let font = theme::bold(size::BODY);
        let Some(mut typed) = ui.data(|data| data.get_temp::<String>(id)) else {
            let value = self.param.normalized_value_to_string(normalized, true);
            let label = ui.add(egui::Label::new(egui::RichText::new(value).font(font).color(palette::TEXT)).sense(Sense::click()));
            if label.on_hover_cursor(egui::CursorIcon::Text).clicked() {
                ui.data_mut(|data| data.insert_temp(id, self.param.normalized_value_to_string(normalized, false)));
            }
            return;
        };
        let edit = ui.add(
            egui::TextEdit::singleline(&mut typed).id(id).font(font).desired_width(width).align(egui::Align2::CENTER_CENTER),
        );
        if !edit.has_focus() && !edit.lost_focus() {
            edit.request_focus();
        }
        if edit.lost_focus() {
            ui.data_mut(|data| data.remove::<String>(id));
            let entered = ui.input(|input| input.key_pressed(Key::Enter));
            if let Some(value) = self.param.string_to_normalized_value(&typed).filter(|_| entered) {
                self.setter.begin_set_parameter(self.param);
                self.setter.set_parameter_normalized(self.param, value);
                self.setter.end_set_parameter(self.param);
            }
        } else {
            ui.data_mut(|data| data.insert_temp(id, typed));
        }
    }

    fn paint(&self, ui: &Ui, rect: egui::Rect, normalized: f32, highlighted: bool) {
        // Bipolar knobs fill from their default (0 dB, 100%), wherever that sits on the range.
        let from = if self.bipolar { self.param.default_normalized_value() } else { 0.0 };
        paint_knob(ui, rect, self.color, from, normalized, highlighted);
    }
}

fn paint_knob(ui: &Ui, rect: egui::Rect, color: Color32, from: f32, normalized: f32, highlighted: bool) {
    let painter = ui.painter();
    let center = rect.center();
    let radius = rect.width() / 2.0 - ARC_WIDTH / 2.0 - 1.0;
    let angle_of = |value: f32| START_ANGLE + SWEEP * value;

    arc(painter, center, radius, angle_of(0.0), angle_of(1.0), TRACK_WIDTH, palette::TRACK);
    // A switched-off module's knobs lose their colour entirely, not just fade.
    let arc_color = match (ui.is_enabled(), highlighted) {
        (false, _) => palette::TEXT_DIM,
        (true, true) => theme::mix(Color32::WHITE, color, 0.25),
        (true, false) => color,
    };
    arc(painter, center, radius, angle_of(from), angle_of(normalized), ARC_WIDTH, arc_color);

    let body_radius = radius - ARC_WIDTH - 3.0;
    let border = if highlighted { color } else { palette::CARD_BORDER };
    painter.circle(center, body_radius, palette::RAISED, Stroke::new(1.0, border));
    let direction = Vec2::angled(angle_of(normalized));
    painter.line_segment([center + direction * body_radius * 0.3, center + direction * (body_radius - 3.0)], Stroke::new(3.0, palette::TEXT));
}

/// A medium knob for a plain value that is not a host parameter (Polish Pitch's note knobs): drag or
/// scroll to change (Shift for fine steps), double-click to reset. It fills from `default`; `text` shows the value. The response
/// is marked changed whenever `value` changes; `drag_stopped` ends a gesture.
pub fn value_knob(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    default: f64,
    color: Color32,
    text: impl Fn(f64) -> String,
) -> Response {
    let (low, high) = (*range.start(), *range.end());
    let normal = |value: f64| ((value - low) / (high - low)).clamp(0.0, 1.0) as f32;
    let width = KNOB_MEDIUM.max(KNOB_MIN_WIDTH);
    ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.label(egui::RichText::new(label.to_uppercase()).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        let slot = vec2(KNOB_MEDIUM, KNOB_LARGE);
        let (rect, mut response) = ui.allocate_exact_size(slot, Sense::click_and_drag());
        let before = *value;
        if response.double_clicked() {
            *value = default;
        }
        let fine = ui.input(|input| input.modifiers.shift);
        let pixels = DRAG_PIXELS_FULL_RANGE * if fine { FINE_DRAG_DIVISOR } else { 1.0 };
        if response.dragged() {
            *value -= response.drag_delta().y as f64 / pixels as f64 * (high - low);
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            *value += (scroll / POINTS_PER_SCROLL_NOTCH * SCROLL_STEP) as f64 * (high - low);
        }
        *value = value.clamp(low, high);
        if *value != before {
            response.mark_changed();
        }
        paint_knob(ui, rect, color, normal(default), normal(*value), response.hovered() || response.dragged());
        ui.label(egui::RichText::new(text(*value)).font(theme::bold(size::BODY)).color(palette::TEXT));
        response.on_hover_text(format!("{label}: drag or scroll to change, Shift for fine steps, double-click to reset"))
    })
    .inner
}

/// A thick arc between two angles with round ends.
fn arc(painter: &egui::Painter, center: Pos2, radius: f32, from: f32, to: f32, width: f32, color: Color32) {
    if (to - from).abs() < 1e-3 {
        painter.circle_filled(center + Vec2::angled(from) * radius, width / 2.0, color);
        return;
    }
    let points: Vec<Pos2> = (0..=ARC_SEGMENTS)
        .map(|step| {
            let angle = from + (to - from) * step as f32 / ARC_SEGMENTS as f32;
            center + Vec2::angled(angle) * radius
        })
        .collect();
    painter.circle_filled(points[0], width / 2.0, color);
    painter.circle_filled(*points.last().expect("at least two points"), width / 2.0, color);
    painter.add(Shape::line(points, Stroke::new(width, color)));
}

/// One button per option, the selected one filled with `color`. For short enum lists.
pub fn segmented<T: Enum + PartialEq + 'static>(ui: &mut Ui, param: &EnumParam<T>, setter: &ParamSetter, color: Color32) {
    let selected = param.value().to_index();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (index, name) in T::variants().iter().enumerate() {
            let is_selected = index == selected;
            let text = egui::RichText::new(*name).font(theme::bold(size::SMALL + 0.5)).color(if is_selected {
                palette::BACKGROUND
            } else {
                palette::TEXT
            });
            let button = egui::Button::new(text)
                .fill(if is_selected { color } else { palette::RAISED })
                .stroke(Stroke::NONE);
            if ui.add(button).clicked() && !is_selected {
                setter.begin_set_parameter(param);
                setter.set_parameter(param, T::from_index(index));
                setter.end_set_parameter(param);
            }
        }
    });
}

/// Dropdown for long enum lists (genres).
pub fn dropdown<T: Enum + PartialEq + 'static>(ui: &mut Ui, id: &str, param: &EnumParam<T>, setter: &ParamSetter) {
    let selected = param.value().to_index();
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width().min(240.0))
        .selected_text(T::variants()[selected])
        .show_ui(ui, |ui| {
            for (index, name) in T::variants().iter().enumerate() {
                if ui.selectable_label(index == selected, *name).clicked() && index != selected {
                    setter.begin_set_parameter(param);
                    setter.set_parameter(param, T::from_index(index));
                    setter.end_set_parameter(param);
                }
            }
        });
}

/// Panel title in the module's colour with a short description underneath.
pub fn panel_title(ui: &mut Ui, title: &str, color: Color32, description: &str) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(title).font(theme::extra_bold(size::HEADING + 1.0)).color(color));
        ui.label(egui::RichText::new(description).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    });
}

/// Letter spacing of the small "POLISH" brand line above the plugin name.
const BRAND_LETTER_SPACING: f32 = 5.0;
const NAME_LETTER_SPACING: f32 = 1.0;
/// The name's galley has leading above its capitals; the brand line sits in part of it.
const NAME_OVERLAP: f32 = 6.0;

/// The plugin's title: a small, letter-spaced "POLISH" in TEXT_DIM just above the plugin name, which
/// is the loud thing (LOGO size, white), so five open Polish windows tell themselves apart (2026-11-24).
pub fn plugin_title(ui: &mut Ui, plugin_name: &str) {
    let brand = spaced_galleys(ui, "POLISH", theme::bold(size::SMALL), palette::TEXT_DIM);
    let name = spaced_galleys(ui, plugin_name, theme::extra_bold(size::LOGO), palette::TEXT);
    let brand_size = spaced_size(&brand, BRAND_LETTER_SPACING);
    let name_size = spaced_size(&name, NAME_LETTER_SPACING);
    let size = vec2(brand_size.x.max(name_size.x), brand_size.y + name_size.y - NAME_OVERLAP);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_spaced(ui, brand, rect.left_top(), BRAND_LETTER_SPACING);
    paint_spaced(ui, name, pos2(rect.left(), rect.top() + brand_size.y - NAME_OVERLAP), NAME_LETTER_SPACING);
}

/// One galley per character, since egui has no letter-spacing.
fn spaced_galleys(ui: &Ui, text: &str, font: egui::FontId, color: Color32) -> Vec<std::sync::Arc<egui::Galley>> {
    text.chars().map(|c| ui.painter().layout_no_wrap(c.to_string(), font.clone(), color)).collect()
}

fn spaced_size(galleys: &[std::sync::Arc<egui::Galley>], spacing: f32) -> Vec2 {
    let width = galleys.iter().map(|g| g.size().x + spacing).sum::<f32>() - spacing;
    vec2(width, galleys.iter().map(|g| g.size().y).fold(0.0, f32::max))
}

fn paint_spaced(ui: &Ui, galleys: Vec<std::sync::Arc<egui::Galley>>, top_left: Pos2, spacing: f32) {
    let mut x = top_left.x;
    for galley in galleys {
        let advance = galley.size().x + spacing;
        ui.painter().galley(pos2(x, top_left.y), galley, palette::TEXT);
        x += advance;
    }
}

/// Room for a compact slider's value text, and the narrowest the slider itself gets.
const COMPACT_VALUE_WIDTH: f32 = 64.0;
const COMPACT_MIN_SLIDER_WIDTH: f32 = 24.0;
const COMPACT_SPACING: f32 = 6.0;
/// The slider bar's height: a 24 pt target, like every other control (was ~17 pt, too small to hit).
const COMPACT_SLIDER_HEIGHT: f32 = 24.0;
/// nice-plug-egui draws the bar at 0.8 × the row, and the row at 0.8 × `interact_size.y`.
const PARAM_SLIDER_SHARE: f32 = 0.8;

/// Caption, slider and value on one row, for secondary settings (DESIGN.md). `label_width` is the
/// caption column, so rows in one card line up.
pub fn compact_slider(ui: &mut Ui, name: &str, param: &FloatParam, setter: &ParamSetter, label_width: f32) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = COMPACT_SPACING;
        ui.spacing_mut().interact_size.y = COMPACT_SLIDER_HEIGHT / PARAM_SLIDER_SHARE / PARAM_SLIDER_SHARE;
        // The caption is painted against the slider's own rect, so it is centred on it exactly.
        ui.add_space(label_width);
        let slider_width = (ui.available_width() - COMPACT_VALUE_WIDTH - COMPACT_SPACING).max(COMPACT_MIN_SLIDER_WIDTH);
        let slider = ui.add(nice_plug_egui::widgets::ParamSlider::for_param(param, setter).without_value().with_width(slider_width));
        let value = param.normalized_value_to_string(param.unmodulated_normalized_value(), true);
        ui.label(egui::RichText::new(value).font(theme::bold(size::SMALL)).color(palette::TEXT));
        let caption = pos2(slider.rect.left() - label_width, slider.rect.center().y);
        ui.painter().text(caption, egui::Align2::LEFT_CENTER, name.to_uppercase(), theme::regular(size::SMALL), palette::TEXT_DIM);
        slider
    })
    .inner
}

/// ON/OFF switch for a module, lit in `color` when on; one host gesture per click.
pub fn on_off(ui: &mut Ui, param: &BoolParam, setter: &ParamSetter, color: Color32) -> Response {
    let on = param.value();
    let response = crate::widgets::toggle_button(ui, if on { "ON" } else { "OFF" }, on, color, true);
    if response.clicked() {
        crate::editor::set(setter, param, !on);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::DirectGui;
    use std::sync::Arc;

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, show: &mut dyn FnMut(&mut Ui) -> Response) -> Response {
        let input = egui::RawInput { events, ..Default::default() };
        let mut knob = None;
        ctx.run_ui(input, |ui| knob = Some(show(ui))).textures_delta.clear();
        knob.expect("the knob was shown")
    }

    #[test]
    fn typed_value_sets_the_knob() {
        let param = FloatParam::new("Gain", 0.0, FloatRange::Linear { min: -24.0, max: 24.0 });
        let context = Arc::new(DirectGui);
        let setter = ParamSetter::new(context.as_ref());
        let ctx = egui::Context::default();
        let mut show = |ui: &mut Ui| Knob::new(&param, &setter, "Gain", palette::TEXT).show(ui);
        let knob = frame(&ctx, vec![], &mut show);
        let value_text = pos2(knob.rect.center().x, knob.rect.bottom() + 12.0);
        let click = |pressed| egui::Event::PointerButton {
            pos: value_text,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&ctx, vec![egui::Event::PointerMoved(value_text), click(true)], &mut show);
        frame(&ctx, vec![click(false)], &mut show);
        frame(&ctx, vec![], &mut show);
        let select_all = egui::Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        let enter = egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, vec![select_all, egui::Event::Text("-6".to_owned()), enter], &mut show);
        assert!((param.value() + 6.0).abs() < 1e-3, "typed -6, got {}", param.value());
    }
}
