use crate::analysis::{METER_FLOOR_DB, Shared};
use crate::dsp::cabinet::ImpulseResponse;
use crate::dsp::{Cabinet, Source};
use crate::params::DistortionParams;
use crate::presets::{BUILT_IN, Preset};
use polish_ui::presets::PresetBar;
use egui::{Align2, CornerRadius, Rect, RichText, Sense, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use atomic_float::AtomicF32;
use polish_dsp::distortion::{self, Verdict};
use polish_ui::controls::{self, Knob};
use polish_ui::graph::{self, FrequencyAxes, SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB, Shade};
use polish_ui::header::header;
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED, amount_knob, neutral_knob, set};
use polish_ui::history::{self, History};
use polish_ui::theme::{self, palette, scale_color, size};
use polish_ui::widgets::{self, CHAIN_GAP, accent_card, card, section_label, stat, toggle_button};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1100.0, 789.0);

const SIDE_PANEL_WIDTH: f32 = 220.0;
const GRAPH_HEIGHT: f32 = 214.0;
const GRAPH_DB_LINES: [f32; 4] = [-72.0, -48.0, -24.0, 0.0];
const NO_PRESET: &str = "Default";
/// Height of a card's title row, where the chain arrows run (as in Polish Modulation).
const TITLE_ROW_HEIGHT: f32 = 52.0;

pub struct DistortionEditor {
    params: Arc<DistortionParams>,
    shared: Arc<Shared>,
    history: History,
    /// Built-in presets in menu order (grouped by source).
    built_in: Vec<Preset>,
    preset_bar: PresetBar,
    status: String,
    /// Set by the file-dialog thread once a new IR is on its way to the audio thread.
    impulse_loaded: Arc<AtomicBool>,
    impulse_loading: Arc<Mutex<bool>>,
}

impl DistortionEditor {
    pub fn new(params: Arc<DistortionParams>, shared: Arc<Shared>) -> Self {
        Self {
            params,
            shared,
            history: History::default(),
            built_in: built_in_by_source(),
            preset_bar: preset_bar(&built_in_by_source()),
            status: String::new(),
            impulse_loaded: Arc::default(),
            impulse_loading: Arc::default(),
        }
    }
}

impl Body for DistortionEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let setter = gui.param_setter();
        self.history.observe(history::capture(&*self.params), Instant::now());
        if self.impulse_loaded.swap(false, Ordering::Relaxed) {
            set(&setter, &self.params.cabinet, Cabinet::YourIr.index());
        }
        editor::window(ui, "polish-distortion-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui);
            ui.add_space(ROW_GAP);
            editor::columns(ui, self, SIDE_PANEL_WIDTH, |ui, editor| editor.main_column(ui, &setter), |ui, editor| editor.side_column(ui, &setter));
        });
    }
}

impl DistortionEditor {
    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Distortion", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            if let Some(index) = self.preset_bar.show(ui, &*self.params, gui) {
                self.params.apply(&gui.param_setter(), &self.built_in[index].settings);
            }
        });
    }

    /// Listening comparison, quality and source on the left, snapshots and undo on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        ui.horizontal(|ui| {
            editor::bypass_button(ui, &self.shared.bypass, self.shared.bypass_gain_db.load(Ordering::Relaxed), "the processed loudness");
            ui.add_space(GROUP_GAP);
            ui.label(RichText::new("QUALITY").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM)).on_hover_text(
                "Standard: 2× oversampling. High: 4× below 88.2 kHz (about 4 dB less aliasing on the hardest settings), 2× at 88.2 kHz and above. Bounces always use High.",
            );
            controls::segmented(ui, &self.params.quality, &gui.param_setter(), SELECTED);
            ui.add_space(GROUP_GAP);
            section_label(ui, "Source");
            controls::segmented(ui, &self.params.source, &gui.param_setter(), SELECTED);

            editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui, SELECTED, |ui| {
                widgets::status_line(ui, &self.status, palette::WARN);
            });
        });
    }

    fn main_column(&mut self, ui: &mut egui::Ui, setter: &ParamSetter) {
        self.spectrum(ui);
        ui.add_space(GAP);
        // PEDAL → AMP → CABINET is the signal order, so the cards sit CHAIN_GAP apart with arrows between.
        let spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = CHAIN_GAP;
        let cards = ui.columns(3, |columns| {
            columns.iter_mut().for_each(|column| column.spacing_mut().item_spacing.x = spacing);
            self.pedal_card(&mut columns[0], setter);
            self.amp_card(&mut columns[1], setter);
            self.cabinet_card(&mut columns[2], setter);
            columns.iter().map(|column| column.min_rect()).collect::<Vec<Rect>>()
        });
        ui.spacing_mut().item_spacing.x = spacing;
        let title_rows: Vec<Rect> = cards.iter().map(|card| Rect::from_min_size(card.min, Vec2::new(card.width(), TITLE_ROW_HEIGHT))).collect();
        widgets::chain_arrows(ui.painter(), &title_rows);
    }

    fn spectrum(&self, ui: &mut egui::Ui) {
        let meters = self.shared.meters();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), GRAPH_HEIGHT), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let axes = FrequencyAxes::new(rect.shrink(1.0), SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB);
        graph::draw_spectrum(&painter, &axes, &meters.input_spectrum_db, Shade::Input);
        graph::draw_spectrum(&painter, &axes, &meters.output_spectrum_db, Shade::Output);
        graph::draw_grid(&painter, &axes, &GRAPH_DB_LINES);
        let percent = self.shared.distortion_percent.load(Ordering::Relaxed) as f64;
        let verdict = match distortion::verdict(percent) {
            Verdict::Clean => "clean",
            Verdict::Warm => "warm",
            Verdict::Heavy => "heavy",
        };
        painter.text(
            pos2(rect.right() - 12.0, rect.top() + 10.0),
            Align2::RIGHT_TOP,
            format!("DISTORTION {percent:.0} % · {verdict}"),
            theme::bold(size::SMALL),
            palette::TEXT,
        );
        painter.text(
            pos2(rect.right() - 12.0, rect.top() + 28.0),
            Align2::RIGHT_TOP,
            "dark: input · light: output",
            theme::regular(size::SMALL),
            palette::TEXT_DIM,
        );
    }

    fn pedal_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            controls::panel_title(ui, "PEDAL", palette::TEXT, "Gain into the circuit, its tone control.");
            ui.add_space(8.0);
            // The circuit belongs to the pedal, so it is chosen here; the list follows SOURCE.
            match params.source.value() {
                Source::Guitar => controls::dropdown(ui, "circuit-guitar", &params.guitar, setter),
                Source::Bass => controls::dropdown(ui, "circuit-bass", &params.bass, setter),
                Source::Vocal => controls::dropdown(ui, "circuit-vocal", &params.vocal, setter),
            }
            ui.add_space(4.0);
            ui.horizontal_top(|ui| {
                Knob::new(&params.drive, setter, "Drive", scale_color(params.drive.unmodulated_normalized_value())).large().show(ui);
                neutral_knob(ui, &params.tone, setter, "Tone");
            });
            match params.source.value() {
                Source::Bass => {
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.blend, setter, "Clean low")
                            .on_hover_text("Level of the undistorted low band, so the bass keeps its weight");
                        neutral_knob(ui, &params.crossover_hz, setter, "Crossover")
                            .on_hover_text("Below this the bass stays clean (150 Hz keeps every open-string fundamental)");
                    });
                }
                Source::Vocal => {
                    ui.horizontal_top(|ui| {
                        amount_knob(ui, &params.deess, setter, "De-ess")
                            .on_hover_text("Tames 's' sounds before the distortion, so they don't turn into hiss");
                    });
                }
                Source::Guitar => {}
            }
        });
    }

    fn amp_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        let enabled = params.amp_enabled.value();
        accent_card(ui, widgets::module_strip(enabled), |ui| {
            ui.horizontal(|ui| {
                controls::panel_title(ui, "AMP", palette::TEXT, "Tube preamp and tone stack.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    controls::on_off(ui, &params.amp_enabled, setter, SELECTED).on_hover_text("Switch off if you use your own amp simulator");
                });
            });
            ui.add_space(6.0);
            ui.add_enabled_ui(enabled, |ui| {
                controls::segmented(ui, &params.voicing, setter, SELECTED);
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    amount_knob(ui, &params.amp_gain, setter, "Gain");
                    neutral_knob(ui, &params.amp_bass, setter, "Bass");
                });
                ui.horizontal_top(|ui| {
                    neutral_knob(ui, &params.amp_mid, setter, "Mid");
                    neutral_knob(ui, &params.amp_treble, setter, "Treble");
                });
            });
        });
    }

    fn cabinet_card(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let params = &self.params;
        accent_card(ui, palette::CARD_BORDER, |ui| {
            controls::panel_title(ui, "CABINET", palette::TEXT, "Speaker filters, or your own IR file.");
            ui.add_space(8.0);
            cabinet_menu(ui, &params.cabinet, setter);
            ui.add_space(10.0);
            let loading = *self.impulse_loading.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let button = toggle_button(ui, if loading { "LOADING…" } else { "LOAD IR…" }, false, SELECTED, !loading)
                .on_hover_text("Load a WAV impulse response (first channel used, up to 2 s)");
            if button.clicked() {
                self.load_impulse();
            }
            ui.add_space(6.0);
            let name = self.shared.impulse_name().unwrap_or_else(|| "No IR loaded".to_owned());
            stat(ui, "Your IR", name);
            let status = self.shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            if !status.is_empty() {
                ui.label(RichText::new(status).font(theme::regular(size::SMALL)).color(palette::WARN));
            }
        });
    }

    /// Opens a file dialog and loads the IR on its own thread.
    fn load_impulse(&self) {
        let (shared, params, loaded, loading) = (self.shared.clone(), self.params.clone(), self.impulse_loaded.clone(), self.impulse_loading.clone());
        *loading.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        std::thread::spawn(move || {
            let picked: Option<PathBuf> = rfd::FileDialog::new().add_filter("WAV impulse response", &["wav", "WAV"]).pick_file();
            if let Some(path) = picked {
                let rate = shared.sample_rate.load(Ordering::Relaxed) as f64;
                match ImpulseResponse::load(&path, rate) {
                    Ok(impulse) => {
                        shared.send_impulse(Some(impulse));
                        *params.impulse_path.write().unwrap_or_else(std::sync::PoisonError::into_inner) = path.to_string_lossy().into_owned();
                        shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
                        loaded.store(true, Ordering::Relaxed);
                    }
                    Err(error) => *shared.impulse_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = error,
                }
            }
            *loading.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        });
    }

    fn side_column(&self, ui: &mut egui::Ui, setter: &ParamSetter) {
        let meters = self.shared.meters();
        editor::level_card(ui, (meters.input_peak_db, meters.input_rms_db), (meters.output_peak_db, meters.output_rms_db), METER_FLOOR_DB);
        ui.add_space(GAP);
        card(ui, |ui| {
            ui.label(
                RichText::new("Output is level-matched to the input; Level changes it on purpose.")
                    .font(theme::regular(size::SMALL))
                    .color(palette::TEXT_DIM),
            );
            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                ui.horizontal_top(|ui| {
                    Knob::new(&self.params.input_db, setter, "Input", palette::TEXT_DIM).bipolar().show(ui);
                    Knob::new(&self.params.level_db, setter, "Level", palette::TEXT_DIM).bipolar().show(ui);
                });
                amount_knob(ui, &self.params.mix, setter, "Mix");
            });
        });
    }
}

/// Every cabinet the table holds, so new ones show up without GUI changes.
fn cabinet_menu(ui: &mut egui::Ui, param: &IntParam, setter: &ParamSetter) {
    let current = param.value();
    egui::ComboBox::from_id_salt("cabinet")
        .width(ui.available_width().min(240.0))
        .selected_text(Cabinet::from_index(current).name())
        .show_ui(ui, |ui| {
            for index in 0..Cabinet::count() {
                if ui.selectable_label(index == current, Cabinet::from_index(index).name()).clicked() && index != current {
                    set(setter, param, index);
                }
            }
        });
}

fn source_name(source: Source) -> &'static str {
    match source {
        Source::Guitar => "Guitar",
        Source::Bass => "Bass",
        Source::Vocal => "Vocal",
    }
}


fn built_in_by_source() -> Vec<Preset> {
    [Source::Guitar, Source::Bass, Source::Vocal]
        .into_iter()
        .flat_map(|source| BUILT_IN.iter().copied().filter(move |preset| preset.source() == source))
        .collect()
}

/// The shared preset bar with Distortion's presets grouped by source; user presets in
/// `~/.local/share/polish/distortion/presets/`.
fn preset_bar(built_in: &[Preset]) -> PresetBar {
    editor::preset_bar("distortion", built_in.iter().map(|preset| (source_name(preset.source()).to_owned(), preset.name.to_owned())), NO_PRESET)
}
