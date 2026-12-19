//! Cards, buttons, readouts and meters every Polish plugin uses.

use crate::theme::{self, palette, scale_color, size};
use egui::{Align2, Color32, CornerRadius, Margin, Mesh, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2};

/// Coloured strip along the top of an accent card.
const ACCENT_STRIP_HEIGHT: f32 = 3.0;
const CARD_RADIUS: u8 = 10;
const GAIN_REDUCTION_RANGE_DB: f32 = 12.0;
const LEVEL_METER_SIZE: Vec2 = Vec2::new(22.0, 170.0);
/// The LEVEL card's bars: shorter, so the card and the output card under it fit every side column.
const LEVEL_CARD_BAR_SIZE: Vec2 = Vec2::new(22.0, 140.0);

/// Small uppercase caption above a group of controls.
pub fn section_label(ui: &mut Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text.to_uppercase()).font(theme::bold(size::SMALL)).color(palette::TEXT_DIM))
}

/// A text button that shows an on/off state by filling with `color`. No border: small buttons
/// read by their fill; the thick border is for the big module chips (user 2026-11-19).
pub fn toggle_button(ui: &mut Ui, text: &str, on: bool, color: Color32, enabled: bool) -> egui::Response {
    let label = RichText::new(text)
        .font(theme::bold(size::SMALL + 0.5))
        .color(if on { palette::BACKGROUND } else { palette::TEXT });
    let button = egui::Button::new(label)
        .fill(if on { color } else { palette::RAISED })
        .stroke(Stroke::NONE)
        .min_size(Vec2::new(0.0, 28.0));
    ui.add_enabled(enabled, button)
}

pub fn card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(palette::CARD)
        .stroke(Stroke::new(1.0, palette::CARD_BORDER))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// Room between two chips of a module chain for its arrow, and between two rows for the return arrow.
pub const CHAIN_GAP: f32 = 26.0;
pub const CHAIN_ROW_GAP: f32 = 22.0;
const ARROW_LINE_WIDTH: f32 = 2.5;
/// The head is an open chevron (two strokes), like a hand-drawn arrow.
const ARROW_HEAD_LENGTH: f32 = 7.0;
const ARROW_HEAD_HALF_WIDTH: f32 = 6.0;
/// Clearance between an arrow and the chips it joins.
const ARROW_CLEARANCE: f32 = 4.0;
const ARROW_BEND_RADIUS: f32 = 6.0;
const ARROW_BEND_STEPS: usize = 8;

/// Arrows joining a module chain's chips (in signal order): straight across within a row, and from
/// a row's last chip down, back along the gap and into the next row's first chip, bends rounded.
pub fn chain_arrows(painter: &egui::Painter, chips: &[Rect]) {
    for pair in chips.windows(2) {
        flow_arrow(painter, &rounded(&chain_path(pair[0], pair[1]), ARROW_BEND_RADIUS), palette::FLOW);
    }
}

fn chain_path(from: Rect, to: Rect) -> Vec<egui::Pos2> {
    if (from.center().y - to.center().y).abs() < 1.0 {
        let y = from.center().y;
        return vec![pos2(from.right() + ARROW_CLEARANCE, y), pos2(to.left() - ARROW_CLEARANCE, y)];
    }
    let gap_middle = (from.bottom() + to.top()) / 2.0;
    vec![
        pos2(from.center().x, from.bottom() + ARROW_CLEARANCE),
        pos2(from.center().x, gap_middle),
        pos2(to.center().x, gap_middle),
        pos2(to.center().x, to.top() - ARROW_CLEARANCE),
    ]
}

/// Replaces each inner corner of a polyline with a curve of about `radius`.
fn rounded(points: &[egui::Pos2], radius: f32) -> Vec<egui::Pos2> {
    let mut out = vec![points[0]];
    for corner in points.windows(3) {
        let [before, at, after] = [corner[0], corner[1], corner[2]];
        let reach = radius.min((before - at).length() / 2.0).min((after - at).length() / 2.0);
        let start = at + (before - at).normalized() * reach;
        let end = at + (after - at).normalized() * reach;
        for step in 0..=ARROW_BEND_STEPS {
            let t = step as f32 / ARROW_BEND_STEPS as f32;
            // Quadratic Bézier with the corner as control point.
            let point = start.to_vec2() * (1.0 - t) * (1.0 - t) + at.to_vec2() * 2.0 * t * (1.0 - t) + end.to_vec2() * t * t;
            out.push(point.to_pos2());
        }
    }
    out.push(*points.last().expect("at least one point"));
    out
}

/// A thick arrow along `points` (at least two) with round ends and joints and a chevron head.
fn flow_arrow(painter: &egui::Painter, points: &[egui::Pos2], color: Color32) {
    let [.., before_tip, tip] = points else { return };
    let direction = (*tip - *before_tip).normalized();
    let back = *tip - direction * ARROW_HEAD_LENGTH;
    let side = direction.rot90() * ARROW_HEAD_HALF_WIDTH;
    let stroke = Stroke::new(ARROW_LINE_WIDTH, color);
    painter.add(egui::Shape::line(points.to_vec(), stroke));
    painter.add(egui::Shape::line(vec![back + side, *tip, back - side], stroke));
    for point in points.iter().chain([back + side, back - side].iter()) {
        painter.circle_filled(*point, ARROW_LINE_WIDTH / 2.0, color);
    }
}

const ASSISTANT_BORDER: f32 = 2.0;
const ASSISTANT_GROUP_RADIUS: u8 = 8;

/// The card that holds an assistant's results: mint border on a mint-tinted fill, so the assistant
/// looks the same in every plugin.
pub fn assistant_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(palette::ASSISTANT_FILL)
        .stroke(Stroke::new(ASSISTANT_BORDER, palette::ASSISTANT))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// The "ASSISTANT" caption in mint.
pub fn assistant_label(ui: &mut Ui) {
    ui.label(RichText::new("ASSISTANT").font(theme::bold(size::SMALL)).color(palette::ASSISTANT));
}

/// The one button an assistant group shows, with the same word in every plugin: LISTEN → APPLY → UNDO,
/// STOP while listening, START OVER where the assistant listens all the time (Polish Analyzer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssistantButton {
    Listen,
    Stop,
    Apply,
    Undo,
    StartOver,
}

impl AssistantButton {
    pub fn label(self) -> &'static str {
        match self {
            Self::Listen => "LISTEN",
            Self::Stop => "STOP",
            Self::Apply => "APPLY",
            Self::Undo => "UNDO",
            Self::StartOver => "START OVER",
        }
    }
}

/// What the assistant group says this frame: one plain sentence (inside a progress bar while
/// listening) and at most one button.
pub struct AssistantStep<'a> {
    pub sentence: &'a str,
    /// 0–1 while listening; the sentence is then the bar's text.
    pub progress: Option<f32>,
    pub button: Option<AssistantButton>,
    /// The sentence is a problem (nothing heard, no level fits): WARN.
    pub warn: bool,
    /// Hover text on the button.
    pub hint: &'a str,
}

impl<'a> AssistantStep<'a> {
    pub fn say(sentence: &'a str) -> Self {
        Self { sentence, progress: None, button: None, warn: false, hint: "" }
    }

    pub fn button(self, button: AssistantButton, hint: &'a str) -> Self {
        Self { button: Some(button), hint, ..self }
    }

    pub fn listening(self, progress: f32) -> Self {
        Self { progress: Some(progress.clamp(0.0, 1.0)), ..self }
    }

    pub fn warn(self) -> Self {
        Self { warn: true, ..self }
    }
}

/// Usual outer width of the assistant group in a toolbar.
pub const ASSISTANT_GROUP_WIDTH: f32 = 440.0;
const ASSISTANT_GROUP_HEIGHT: f32 = 28.0;
const LISTENING_BAR_HEIGHT: f32 = 4.0;
const LISTENING_BAR_GAP: f32 = 3.0;

/// The assistant in a toolbar, the same three parts in every plugin: the mint "ASSISTANT" label, one
/// plain sentence and one button. Measurements and extra settings stay outside it. The group keeps
/// `width` whatever it says (a long sentence is cut with "…", full on hover), so the toolbar never
/// moves. Returns the button if it was clicked.
pub fn assistant_group(ui: &mut Ui, width: f32, step: AssistantStep) -> Option<AssistantButton> {
    let mut clicked = None;
    egui::Frame::new()
        .fill(palette::ASSISTANT_FILL)
        .stroke(Stroke::new(ASSISTANT_BORDER, palette::ASSISTANT))
        .corner_radius(CornerRadius::same(ASSISTANT_GROUP_RADIUS))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            let inner = width - 2.0 * (8.0 + ASSISTANT_BORDER);
            ui.allocate_ui_with_layout(Vec2::new(inner, ASSISTANT_GROUP_HEIGHT), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.set_width(inner);
                if let Some(button) = step.button {
                    // The forward steps are mint-filled; STOP and UNDO step back, so they stay plain.
                    let forward = !matches!(button, AssistantButton::Undo | AssistantButton::Stop);
                    let response = toggle_button(ui, button.label(), forward, palette::ASSISTANT, true);
                    let response = if step.hint.is_empty() { response } else { response.on_hover_text(step.hint) };
                    if response.clicked() {
                        clicked = Some(button);
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    assistant_label(ui);
                    match step.progress {
                        Some(progress) => {
                            // Text above a thin bar: egui draws at least a height-wide round fill, which
                            // covered the start of text drawn inside a full-height bar.
                            let text = RichText::new(step.sentence).font(theme::regular(size::SMALL)).color(palette::TEXT);
                            let width = ui.available_width();
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = LISTENING_BAR_GAP;
                                ui.add(egui::Label::new(text).truncate()).on_hover_text(step.sentence);
                                ui.add(egui::ProgressBar::new(progress).desired_width(width).desired_height(LISTENING_BAR_HEIGHT));
                            });
                        }
                        None => {
                            let color = if step.warn { palette::WARN } else { palette::TEXT };
                            let text = RichText::new(step.sentence).font(theme::regular(size::SMALL + 0.5)).color(color);
                            ui.add(egui::Label::new(text).truncate()).on_hover_text(step.sentence);
                        }
                    }
                });
            });
        });
    clicked
}

/// Top-strip colour of a card for a module that can be switched off: turquoise while on, the border
/// colour while off. The strip means on/off and nothing else (DESIGN.md); cards without a switch use
/// CARD_BORDER.
pub fn module_strip(on: bool) -> Color32 {
    if on { theme::family::TURQUOISE } else { palette::CARD_BORDER }
}

/// A card with a strip of `accent` along its top edge; sliders and bars inside take the accent.
pub fn accent_card(ui: &mut Ui, accent: Color32, add_contents: impl FnOnce(&mut Ui)) {
    let response = egui::Frame::new()
        .fill(palette::CARD)
        .stroke(Stroke::new(1.0, palette::CARD_BORDER))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 16 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.visuals_mut().selection.bg_fill = theme::mix(accent, palette::CARD, 0.7);
            add_contents(ui);
        })
        .response;
    let rect = response.rect;
    let strip = Rect::from_min_max(rect.left_top(), pos2(rect.right(), rect.top() + ACCENT_STRIP_HEIGHT));
    let corner = CornerRadius { nw: CARD_RADIUS, ne: CARD_RADIUS, sw: 0, se: 0 };
    ui.painter().rect_filled(strip, corner, accent);
}

/// Horizontal gain-reduction bar, 0–12 dB, with the value printed on the right.
pub fn gain_reduction_bar(ui: &mut Ui, gain_reduction_db: f32, color: Color32) {
    let size = Vec2::new(ui.available_width(), 18.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), palette::BACKGROUND);
    let fraction = (gain_reduction_db / GAIN_REDUCTION_RANGE_DB).clamp(0.0, 1.0);
    let fill = Rect::from_min_max(rect.left_top(), pos2(rect.left() + fraction * rect.width(), rect.bottom()));
    painter.rect_filled(fill, CornerRadius::same(4), color);
    painter.text(
        rect.right_center() - Vec2::new(6.0, 0.0),
        Align2::RIGHT_CENTER,
        if gain_reduction_db < 0.05 { "0.0 dB".to_owned() } else { format!("−{gain_reduction_db:.1} dB") },
        theme::bold(size::SMALL),
        palette::TEXT,
    );
}

/// Caption and bold value, stacked.
pub fn stat(ui: &mut Ui, name: &str, value: String) -> egui::Response {
    stat_colored(ui, name, value, palette::TEXT)
}

pub fn stat_colored(ui: &mut Ui, name: &str, value: String, color: Color32) -> egui::Response {
    ui.label(RichText::new(name.to_uppercase()).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    ui.label(RichText::new(value).font(theme::bold(size::BODY)).color(color))
}

/// The widest peak readout (the font is monospaced, so any digits measure the same).
const WIDEST_PEAK_TEXT: &str = "-88.8 dB";
const LEVEL_COLUMN_GAP: f32 = 10.0;
/// The LEVEL card's caption when the numbers are sample peaks and the bars RMS.
pub const PEAK_AND_AVERAGE: &str = "numbers: peak\nbars: average";

/// What a LEVEL card shows: how its numbers and bars are measured, and their limits.
pub struct LevelCard<'a> {
    /// True for what is shown, e.g. [`PEAK_AND_AVERAGE`].
    pub caption: &'a str,
    /// At or below this the number reads "–∞".
    pub floor_db: f32,
    /// Above this the number turns OVER red.
    pub peak_ceiling_db: f32,
    pub scale: &'a MeterScale,
}

/// The family's LEVEL card, the same in every plugin: IN and OUT columns, each a peak number over an
/// average bar, and a caption that says which is which. `input` and `output` are (number, bar) in dB.
/// Each column is as wide as its widest possible number, so the card never grows when "–∞" turns
/// into numbers.
pub fn level_card(ui: &mut Ui, input: (f32, f32), output: (f32, f32), spec: &LevelCard) {
    card(ui, |ui| {
        section_label(ui, "Level");
        let format = |db: f32| if db <= spec.floor_db { "–∞".to_owned() } else { format!("{db:.1} dB") };
        let column_width = ui.painter().layout_no_wrap(WIDEST_PEAK_TEXT.to_owned(), theme::bold(size::BODY), palette::TEXT).size().x;
        let column = |ui: &mut Ui, name: &str, (peak_db, bar_db): (f32, f32)| {
            ui.allocate_ui_with_layout(Vec2::new(column_width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(column_width);
                let color = if peak_db > spec.peak_ceiling_db { palette::OVER_TEXT } else { palette::TEXT };
                stat_colored(ui, name, format(peak_db), color);
                level_bar(ui, bar_db as f64, spec.scale, LEVEL_CARD_BAR_SIZE);
            });
        };
        ui.horizontal_top(|ui| {
            // Only LEVEL_COLUMN_GAP between the columns, so the width is exactly what the caller expects.
            ui.spacing_mut().item_spacing.x = 0.0;
            column(ui, "In", input);
            ui.add_space(LEVEL_COLUMN_GAP);
            column(ui, "Out", output);
        });
        ui.label(RichText::new(spec.caption).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    });
}

/// A one-line message in a row of controls. Put it last inside a right-to-left layout: it takes the
/// room that is left and is cut with "…" (full text on hover), so a long message can never push the
/// row, and with it the whole window, wider.
pub fn status_line(ui: &mut Ui, text: &str, color: Color32) {
    if text.is_empty() {
        return;
    }
    ui.add_space(12.0);
    let label = RichText::new(text).font(theme::regular(size::SMALL)).color(color);
    ui.add(egui::Label::new(label).truncate()).on_hover_text(text);
}

/// The dB range a level meter shows, and where its target line and ceiling sit.
#[derive(Clone, Copy, Debug)]
pub struct MeterScale {
    pub bottom_db: f64,
    pub top_db: f64,
    /// White line, e.g. the loudness target.
    pub target_db: Option<f64>,
    /// Above this the bar turns OVER red.
    pub ceiling_db: Option<f64>,
}

impl MeterScale {
    fn position(&self, db: f64) -> f32 {
        ((db - self.bottom_db) / (self.top_db - self.bottom_db)).clamp(0.0, 1.0) as f32
    }
}

/// Vertical level bar coloured along the family scale (quiet mustard, nominal turquoise, loud pink),
/// OVER red above the ceiling, with a label underneath.
pub fn level_meter(ui: &mut Ui, label: &str, level_db: f64, scale: &MeterScale) {
    ui.vertical(|ui| {
        level_bar(ui, level_db, scale, LEVEL_METER_SIZE);
        ui.label(RichText::new(label).font(theme::bold(size::SMALL)).color(palette::TEXT_DIM));
    });
}

fn level_bar(ui: &mut Ui, level_db: f64, scale: &MeterScale, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), palette::BACKGROUND);
    let y_at = |position: f32| rect.bottom() - position * rect.height();
    let level = scale.position(level_db);
    if level > 0.0 {
        painter.add(gradient_bar(rect, level, &y_at));
    }
    if let Some(ceiling) = scale.ceiling_db
        && level_db > ceiling
    {
        let over = Rect::from_min_max(pos2(rect.left(), y_at(level)), pos2(rect.right(), y_at(scale.position(ceiling))));
        painter.rect_filled(over, CornerRadius::ZERO, palette::OVER);
    }
    if let Some(target) = scale.target_db {
        painter.hline(rect.x_range(), y_at(scale.position(target)), Stroke::new(2.0, palette::TEXT));
    }
}

/// Filled bar from the bottom up to `level` (0–1), each slice coloured by its height on the scale.
fn gradient_bar(rect: Rect, level: f32, y_at: &impl Fn(f32) -> f32) -> egui::Shape {
    const SLICES: usize = 24;
    let mut mesh = Mesh::default();
    for slice in 0..=SLICES {
        let position = level * slice as f32 / SLICES as f32;
        let color = scale_color(position);
        mesh.colored_vertex(pos2(rect.left(), y_at(position)), color);
        mesh.colored_vertex(pos2(rect.right(), y_at(position)), color);
    }
    for slice in 1..=SLICES as u32 {
        let (below, above) = (2 * (slice - 1), 2 * slice);
        mesh.add_triangle(below, below + 1, above + 1);
        mesh.add_triangle(below, above + 1, above);
    }
    egui::Shape::mesh(mesh)
}
