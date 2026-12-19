//! Frequency graphs shared by the family: log-frequency axis, grid, and the spectrum view with the
//! input (before) and output (after) shades from DESIGN.md "Spectrum view".

use crate::theme::{self, palette, size};
use egui::{Align2, Color32, Mesh, Painter, Rect, Shape, Stroke, pos2};
use polish_dsp::spectrum::{DISPLAY_MAX_HZ, DISPLAY_MIN_HZ, display_frequencies};

const GRID_FREQUENCIES: [f32; 9] = [50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0];
/// Spectrum levels drawn between these, in dBFS.
pub const SPECTRUM_TOP_DB: f32 = 0.0;
pub const SPECTRUM_BOTTOM_DB: f32 = -90.0;
/// Height of a grid label, so the top one can move below its line.
const LABEL_HEIGHT: f32 = 14.0;
/// Input is a dark slate, output a light grey solid enough that "after only" and "both" read the same:
/// cuts show as dark areas above the output, boosts as light areas above the input.
const INPUT_FILL: Color32 = Color32::from_rgba_premultiplied(0x29, 0x30, 0x3c, 0xb3);
const OUTPUT_FILL: Color32 = Color32::from_rgba_premultiplied(0x4c, 0x51, 0x5b, 0x8c);

/// Which spectrum a shade shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shade {
    /// Before processing: darker fill.
    Input,
    /// After processing: lighter fill, drawn on top.
    Output,
    /// Another track (sidechain): outline only.
    External,
}

/// A graph area with a log-frequency x axis (20 Hz–20 kHz) and a linear dB y axis.
#[derive(Clone, Copy, Debug)]
pub struct FrequencyAxes {
    pub rect: Rect,
    pub bottom_db: f32,
    pub top_db: f32,
}

impl FrequencyAxes {
    pub fn new(rect: Rect, bottom_db: f32, top_db: f32) -> Self {
        Self { rect, bottom_db, top_db }
    }

    pub fn frequency_x(&self, frequency_hz: f32) -> f32 {
        let span = (DISPLAY_MAX_HZ / DISPLAY_MIN_HZ).ln();
        let normalized = (frequency_hz.max(DISPLAY_MIN_HZ) / DISPLAY_MIN_HZ).ln() / span;
        self.rect.left() + normalized * self.rect.width()
    }

    pub fn frequency_at(&self, x: f32) -> f32 {
        let normalized = (x - self.rect.left()) / self.rect.width();
        DISPLAY_MIN_HZ * ((DISPLAY_MAX_HZ / DISPLAY_MIN_HZ).ln() * normalized).exp()
    }

    pub fn db_y(&self, db: f32) -> f32 {
        let normalized = (db - self.bottom_db) / (self.top_db - self.bottom_db);
        self.rect.bottom() - normalized.clamp(0.0, 1.0) * self.rect.height()
    }

    pub fn db_at(&self, y: f32) -> f32 {
        let normalized = (self.rect.bottom() - y) / self.rect.height();
        self.bottom_db + normalized * (self.top_db - self.bottom_db)
    }

    /// The same area with another dB range, e.g. spectrum levels behind an EQ's gain scale.
    pub fn with_db_range(self, bottom_db: f32, top_db: f32) -> Self {
        Self { bottom_db, top_db, ..self }
    }
}

/// Position on the family scale (0 = 20 Hz yellow, 1 = 20 kHz pink) for a frequency.
pub fn frequency_scale_position(frequency_hz: f32) -> f32 {
    ((frequency_hz.max(DISPLAY_MIN_HZ) / DISPLAY_MIN_HZ).ln() / (DISPLAY_MAX_HZ / DISPLAY_MIN_HZ).ln()).clamp(0.0, 1.0)
}

/// Frequency lines with labels along the bottom, and dB lines (0 dB stronger) with labels on the left.
pub fn draw_grid(painter: &Painter, axes: &FrequencyAxes, db_lines: &[f32]) {
    let grid = Stroke::new(1.0, palette::CARD);
    for frequency in GRID_FREQUENCIES {
        let x = axes.frequency_x(frequency);
        painter.vline(x, axes.rect.y_range(), grid);
        let label = if frequency >= 1_000.0 { format!("{}k", frequency / 1_000.0) } else { format!("{frequency}") };
        let galley = painter.layout_no_wrap(label, theme::regular(size::SMALL), palette::TEXT_DIM);
        // A label that would run past the right edge (20k) goes on the line's left instead.
        let left = if x + 3.0 + galley.size().x > axes.rect.right() { x - 3.0 - galley.size().x } else { x + 3.0 };
        painter.galley(pos2(left, axes.rect.bottom() - 3.0 - galley.size().y), galley, palette::TEXT_DIM);
    }
    for &db in db_lines {
        let stroke = if db == 0.0 { Stroke::new(1.0, palette::CARD_BORDER) } else { grid };
        painter.hline(axes.rect.x_range(), axes.db_y(db), stroke);
    }
    let lines: Vec<(f32, f32)> = db_lines.iter().map(|&db| (db, axes.db_y(db))).collect();
    for (db, label_top) in db_labels(axes.rect.top(), axes.rect.bottom(), &lines) {
        painter.text(pos2(axes.rect.left() + 3.0, label_top), Align2::LEFT_TOP, format!("{db:+.0}"), theme::regular(size::SMALL), palette::TEXT_DIM);
    }
}

/// Where dB labels go (their top edge), given each line's y: above their line, or below it at the very
/// top. 0 dB is placed first, then the lines nearest it; a label that would overlap one already placed,
/// or the frequency labels along the bottom, is left out, so short graphs never stack text.
fn db_labels(top: f32, bottom: f32, lines: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut order: Vec<&(f32, f32)> = lines.iter().collect();
    order.sort_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
    let mut placed: Vec<(f32, f32)> = Vec::new();
    for &(db, y) in order {
        let label_top = if y - 2.0 - LABEL_HEIGHT < top { y + 2.0 } else { y - 2.0 - LABEL_HEIGHT };
        let clear_of_bottom = label_top + LABEL_HEIGHT <= bottom - LABEL_HEIGHT;
        let clear_of_others = placed.iter().all(|&(_, other)| (label_top - other).abs() >= LABEL_HEIGHT);
        if clear_of_bottom && clear_of_others {
            placed.push((db, label_top));
        }
    }
    placed
}

/// A spectrum measured at `polish_dsp::spectrum::display_frequencies()`, drawn with the given shade.
/// Uses `axes`' dB range, so pass `axes.with_db_range(SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB)` behind
/// a gain scale.
pub fn draw_spectrum(painter: &Painter, axes: &FrequencyAxes, spectrum_db: &[f32], shade: Shade) {
    let points = display_frequencies()
        .iter()
        .zip(spectrum_db)
        .map(|(&frequency, &level)| pos2(axes.frequency_x(frequency), axes.db_y(level)))
        .collect::<Vec<_>>();
    let fill = match shade {
        Shade::Input => INPUT_FILL,
        Shade::Output => OUTPUT_FILL,
        Shade::External => {
            painter.add(Shape::line(points, Stroke::new(1.0, palette::TEXT_DIM)));
            return;
        }
    };
    let bottom = axes.rect.bottom();
    let mut mesh = Mesh::default();
    for point in &points {
        mesh.colored_vertex(pos2(point.x, bottom), fill);
        mesh.colored_vertex(*point, fill);
    }
    for pair in 1..points.len() as u32 {
        let (previous, current) = (2 * (pair - 1), 2 * pair);
        mesh.add_triangle(previous, previous + 1, current + 1);
        mesh.add_triangle(previous, current + 1, current);
    }
    painter.add(Shape::mesh(mesh));
}

/// The last value computed from a key, so a drawing is recomputed only when what it shows changes.
pub struct Memo<K, V> {
    last: Option<(K, V)>,
}

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self { last: None }
    }
}

impl<K: PartialEq, V> Memo<K, V> {
    pub fn get(&mut self, key: K, compute: impl FnOnce(&K) -> V) -> &V {
        if self.last.as_ref().is_none_or(|(last, _)| *last != key) {
            let value = compute(&key);
            self.last = Some((key, value));
        }
        &self.last.as_ref().expect("set above").1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_map_both_ways() {
        let axes = FrequencyAxes::new(Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 100.0)), -12.0, 12.0);
        assert!((axes.frequency_at(axes.frequency_x(1_000.0)) - 1_000.0).abs() < 0.5);
        assert!((axes.db_at(axes.db_y(6.0)) - 6.0).abs() < 1e-4);
        assert_eq!(axes.db_y(-12.0), 100.0);
        assert_eq!(frequency_scale_position(20.0), 0.0);
        assert_eq!(frequency_scale_position(20_000.0), 1.0);
    }

    #[test]
    fn labels_on_a_short_graph_never_overlap_and_zero_is_kept() {
        let axes = FrequencyAxes::new(Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 80.0)), -18.0, 18.0);
        let lines: Vec<(f32, f32)> = [-18.0, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0].iter().map(|&db| (db, axes.db_y(db))).collect();
        let labels = db_labels(0.0, 80.0, &lines);
        assert!(labels.iter().any(|&(db, _)| db == 0.0));
        for (i, a) in labels.iter().enumerate() {
            for b in &labels[i + 1..] {
                assert!((a.1 - b.1).abs() >= LABEL_HEIGHT, "{a:?} and {b:?} overlap");
            }
            assert!(a.1 >= 0.0 && a.1 + LABEL_HEIGHT <= 80.0 - LABEL_HEIGHT, "{a:?} off the graph or on the frequency labels");
        }
    }

    #[test]
    fn memo_recomputes_only_when_the_key_changes() {
        let mut memo = Memo::default();
        let mut runs = 0;
        for key in [1, 1, 2, 2, 1] {
            memo.get(key, |&key| {
                runs += 1;
                key * 10
            });
        }
        assert_eq!(runs, 3);
        assert_eq!(*memo.get(1, |_| unreachable!()), 10);
    }
}
