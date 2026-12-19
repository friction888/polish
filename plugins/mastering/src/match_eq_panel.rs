//! Match EQ panel: pick references from the library, Learn from playback, set the amounts.

use crate::controls::{self, Knob};
use crate::dynamics_panel::power;
use crate::editor::{module_card, palette, section_label, toggle_button};
use crate::theme::{self, module_color, size};
use crate::match_eq_params::MatchEqParams;
use crate::match_worker::{LEARN_SECONDS, LearnControl};
use crate::reference_library;
use egui::{Align2, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use nice_plug::prelude::*;
use polish_dsp::match_eq::{MAX_CORRECTION_DB, curve_gain};
use polish_dsp::spectrum::{DISPLAY_MAX_HZ, DISPLAY_MIN_HZ};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "flac", "mp3", "ogg", "m4a", "aif", "aiff", "caf"];
const CURVE_HEIGHT: f32 = 150.0;
const CURVE_STEP_PX: f32 = 2.0;
const LIST_HEIGHT: f32 = 150.0;

/// Import runs on its own thread; it reports back through these.
#[derive(Default)]
struct ImportJob {
    running: AtomicBool,
    finished: AtomicBool,
    status: Mutex<Option<String>>,
}

pub struct MatchEqPanelState {
    library: Vec<String>,
    import: Arc<ImportJob>,
}

impl Default for MatchEqPanelState {
    fn default() -> Self {
        Self {
            library: reference_library::list(),
            import: Arc::default(),
        }
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut MatchEqPanelState,
    params: &MatchEqParams,
    setter: &ParamSetter,
    learn: &LearnControl,
) {
    if state.import.finished.swap(false, Ordering::Relaxed) {
        state.library = reference_library::list();
    }
    let color = module_color("Match EQ");
    module_card(ui, "Match EQ", |ui| {
        ui.horizontal(|ui| {
            controls::panel_title(ui, "MATCH EQ", color, "Master like a reference: tick references, play your loudest section, press Learn.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| power(ui, &params.enabled, setter, color));
        });
        ui.add_space(12.0);
        ui.columns(2, |columns| {
            references(&mut columns[0], state, params);
            learning(&mut columns[1], params, setter, learn);
        });
        ui.add_space(10.0);
        curve_view(ui, params);
    });
}

fn references(ui: &mut egui::Ui, state: &mut MatchEqPanelState, params: &MatchEqParams) {
    section_label(ui, "References");
    let mut selected = params.references.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let mut removed = None;
    egui::ScrollArea::vertical()
        .max_height(LIST_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if state.library.is_empty() {
                ui.label(RichText::new("Library is empty: add a song you want to sound like.").color(palette::TEXT_DIM));
            }
            for name in &state.library {
                ui.horizontal(|ui| {
                    let mut ticked = selected.contains(name);
                    if ui.checkbox(&mut ticked, name.as_str()).changed() {
                        if ticked {
                            selected.push(name.clone());
                        } else {
                            selected.retain(|other| other != name);
                        }
                    }
                    if ui.small_button("✕").on_hover_text("Remove from the library").clicked() {
                        removed = Some(name.clone());
                    }
                });
            }
        });
    if let Some(name) = removed {
        selected.retain(|other| other != &name);
        let status = match reference_library::remove(&name) {
            Ok(()) => format!("Removed {name}"),
            Err(error) => error,
        };
        *state.import.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(status);
        state.library = reference_library::list();
    }
    *params.references.write().unwrap_or_else(std::sync::PoisonError::into_inner) = selected;

    ui.add_space(6.0);
    let importing = state.import.running.load(Ordering::Relaxed);
    let label = if importing { "Analysing…" } else { "Add reference…" };
    if toggle_button(ui, label, false, palette::TEXT, !importing).clicked() {
        start_import(state.import.clone());
    }
    if let Some(status) = state.import.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_deref() {
        ui.label(RichText::new(status).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    }
}

/// Opens a file picker and analyses the chosen files, all off the GUI thread.
fn start_import(job: Arc<ImportJob>) {
    job.running.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        let files = rfd::FileDialog::new()
            .set_title("Add reference tracks")
            .add_filter("Audio", &AUDIO_EXTENSIONS)
            .pick_files()
            .unwrap_or_default();
        let mut added = Vec::new();
        let mut errors = Vec::new();
        for file in files {
            *job.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(format!("Analysing {}…", file.display()));
            match reference_library::import(&file) {
                Ok(name) => added.push(name),
                Err(error) => errors.push(error),
            }
        }
        let status = match (added.is_empty(), errors.is_empty()) {
            (true, true) => None,
            (false, true) => Some(format!("Added {}", added.join(", "))),
            _ => Some(errors.join("; ")),
        };
        *job.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = status;
        job.running.store(false, Ordering::Relaxed);
        job.finished.store(true, Ordering::Relaxed);
    });
}

fn learning(ui: &mut egui::Ui, params: &MatchEqParams, setter: &ParamSetter, learn: &LearnControl) {
    let color = module_color("Match EQ");
    section_label(ui, "Learn");
    if learn.is_capturing() {
        let seconds = learn.captured_seconds();
        ui.add(
            egui::ProgressBar::new(seconds / LEARN_SECONDS)
                .text(format!("{seconds:.0} / {LEARN_SECONDS:.0} s")),
        );
        if toggle_button(ui, "FINISH NOW", false, palette::TEXT, true).clicked() {
            learn.finish();
        }
    } else if toggle_button(ui, "LEARN", true, color, true)
        .on_hover_text("Play your song's loudest part while this listens")
        .clicked()
    {
        learn.start();
    }
    let status = learn.status();
    if !status.is_empty() {
        ui.label(RichText::new(status).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    } else if params.curves.read().unwrap_or_else(std::sync::PoisonError::into_inner).is_none() {
        ui.label(RichText::new("Nothing learned yet").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    }
    ui.add_space(10.0);
    ui.horizontal_top(|ui| {
        Knob::new(&params.tone, setter, "Tone", color).show(ui);
        Knob::new(&params.width, setter, "Width", color).show(ui);
        Knob::new(&params.level, setter, "Level", color).show(ui);
    });
}

/// The correction being applied: Mid (tone) in the module colour, Side (width) dimmed.
fn curve_view(ui: &mut egui::Ui, params: &MatchEqParams) {
    let size = Vec2::new(ui.available_width(), CURVE_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(6), palette::BACKGROUND);
    let zero_y = rect.center().y;
    painter.hline(rect.x_range(), zero_y, Stroke::new(1.0, palette::CARD_BORDER));
    for (label, db) in [("+12", MAX_CORRECTION_DB), ("-12", -MAX_CORRECTION_DB)] {
        painter.text(
            pos2(rect.left() + 3.0, db_to_y(rect, db as f32)),
            if db > 0.0 { Align2::LEFT_TOP } else { Align2::LEFT_BOTTOM },
            label,
            theme::regular(size::SMALL),
            palette::TEXT_DIM,
        );
    }
    let Some(curves) = params.curves.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone() else {
        painter.text(rect.center(), Align2::CENTER_CENTER, "Learn to see the match curve", theme::regular(size::BODY), palette::TEXT_DIM);
        return;
    };
    let amounts = params.amounts();
    let color = module_color("Match EQ");
    for (curve, amount, color) in [
        (&curves.side, amounts.width, theme::mix(color, palette::BACKGROUND, 0.5)),
        (&curves.mid, amounts.tone, color),
    ] {
        let points: Vec<Pos2> = (0..=(rect.width() / CURVE_STEP_PX) as usize)
            .map(|step| {
                let x = rect.left() + step as f32 * CURVE_STEP_PX;
                let normalized = (x - rect.left()) / rect.width();
                let frequency = DISPLAY_MIN_HZ * ((DISPLAY_MAX_HZ / DISPLAY_MIN_HZ).ln() * normalized).exp();
                let db = 20.0 * curve_gain(curve, frequency as f64).log10() * amount;
                pos2(x, db_to_y(rect, db as f32))
            })
            .collect();
        painter.add(Shape::line(points, Stroke::new(2.5, color)));
    }
}

fn db_to_y(rect: Rect, db: f32) -> f32 {
    let range = MAX_CORRECTION_DB as f32;
    rect.center().y - (db / range).clamp(-1.0, 1.0) * (rect.height() / 2.0 - 4.0)
}
