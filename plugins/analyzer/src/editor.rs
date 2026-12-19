use crate::analysis::{Shared, Snapshot};
use crate::genres::{self, GenreChoice, median_lufs, width_words};
use crate::measure::Reading;
use crate::presets::{Preset, built_in};
use crate::reference_library;
use crate::tone::{BAND_COUNT, BAND_NAMES, NORMALIZATION_BAND, genre_curve};
use crate::verdict::{self, Comparison, Line, Mode, Status};
use egui::{Align2, Color32, CornerRadius, Mesh, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use atomic_float::AtomicF32;
use std::sync::atomic::AtomicBool;
use polish_dsp::assistant::features::grid_frequencies;
use polish_dsp::assistant::targets::{BAND_EDGES_HZ, Genre};
use polish_dsp::loudness::SILENCE_LUFS;
use polish_ui::controls;
use polish_ui::graph::{self, FrequencyAxes, SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB, Shade};
use polish_ui::header::header;
use polish_ui::editor::{self, Body, GAP, GROUP_GAP, ROW_GAP, SELECTED};
use polish_ui::history::{self, History};
use polish_ui::presets::PresetBar;
use polish_ui::theme::{self, palette, size};
use polish_ui::widgets::{self, AssistantButton, AssistantStep, MeterScale, card, section_label};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Mastering's size: the tone graph, two readout cards, the meters and a five-line verdict.
pub const DEFAULT_WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1180.0, 781.0);

/// A card's frame adds its padding (16 each side) and border around the width it is given.
const CARD_FRAME: f32 = 34.0;
const SIDE_COLUMN_WIDTH: f32 = 270.0;
/// Two level meters (22 each) and the gap between them.
const METER_COLUMN_WIDTH: f32 = 60.0;
const CHIP_HEIGHT: f32 = 58.0;
/// Readout rows in the side cards, and the gap between them, so both cards fit beside the graph.
const READOUT_HEIGHT: f32 = 18.0;
const READOUT_SPACING: f32 = 4.0;
const CHIP_GAP: f32 = 8.0;
/// Five verdict lines (the most `verdict` writes) plus the caption row.
const VERDICT_LINES: usize = 5;
const VERDICT_LINE_HEIGHT: f32 = 24.0;
const STATUS_WORD_WIDTH: f32 = 64.0;
/// Tone graph scale, dB relative to the 500 Hz–2 kHz level: targets run from about +22 (20 Hz) to −30 (16 kHz).
const TONE_TOP_DB: f32 = 30.0;
const TONE_BOTTOM_DB: f32 = -36.0;
const TONE_LINES_DB: [f32; 5] = [-24.0, -12.0, 0.0, 12.0, 24.0];
/// Loudness meters: −40…0 LUFS, the streaming reference line at −14.
const LOUDNESS_METER: MeterScale = MeterScale { bottom_db: -40.0, top_db: 0.0, target_db: Some(-14.0), ceiling_db: None };
const MIX_LOUDNESS_METER: MeterScale = MeterScale { target_db: None, ..LOUDNESS_METER };
const NO_PRESET: &str = "Streaming master";
const NO_REFERENCE: &str = "No reference";
const IMPORT_ITEM: &str = "Import a song…";
const REFERENCE_MENU_WIDTH: f32 = 170.0;
const GENRE_MENU_WIDTH: f32 = 150.0;
/// The toolbar's assistant group: what is left beside the settings and the history controls.
const ASSISTANT_WIDTH: f32 = 340.0;
const CORRELATION_LABEL_WIDTH: f32 = 22.0;
const TUNNEL_FILL: Color32 = Color32::from_rgba_premultiplied(0x2a, 0x33, 0x40, 0x80);
/// A band outside the target: a faint orange wash (full-height amber read as brown blocks) and a
/// thin orange bar along the top.
const OUTSIDE_WASH_OPACITY: f32 = 0.10;
const OUTSIDE_BAR_HEIGHT: f32 = 3.0;

/// A loaded reference: its library name and tone on the grid.
struct LoadedReference {
    name: String,
    tone_db: Vec<f64>,
    integrated_lufs: Option<f64>,
}

pub struct AnalyzerEditor {
    params: Arc<AnalyzerParams>,
    shared: Arc<Shared>,
    history: History,
    preset_bar: PresetBar,
    presets: Vec<Preset>,
    reference: Option<LoadedReference>,
    references: Vec<String>,
    /// Import result from the file-dialog thread.
    import: Arc<Mutex<Option<Result<String, String>>>>,
    status: String,
    /// Height of the verdict card as last drawn; starts at the estimate.
    verdict_height: f32,
}

use crate::params::AnalyzerParams;

impl AnalyzerEditor {
    pub fn new(params: Arc<AnalyzerParams>, shared: Arc<Shared>) -> Self {
        let presets = built_in();
        Self {
            params,
            shared,
            history: History::default(),
            preset_bar: editor::preset_bar("analyzer", presets.iter().map(|preset| (preset.group.to_owned(), preset.name.clone())), NO_PRESET),
            presets,
            reference: None,
            references: Vec::new(),
            import: Arc::default(),
            status: String::new(),
            verdict_height: verdict_card_height(),
        }
    }
}

/// What every panel draws from in one frame.
struct View {
    reading: Reading,
    spectrum_db: [f32; polish_dsp::spectrum::DISPLAY_POINTS],
    tone_db: Option<Vec<f64>>,
    /// The genre compared with (chosen, or nearest when Auto).
    genre: Option<Genre>,
    /// The curve the tone is compared with, and the comparison, once the tone is measured.
    target_db: Option<Vec<f64>>,
    comparison: Option<Comparison>,
    lines: Vec<Line>,
    mode: Mode,
}

impl Body for AnalyzerEditor {
    fn ui_scale(&self) -> &AtomicF32 {
        &self.params.ui_scale
    }

    fn editor_open(&self) -> &AtomicBool {
        &self.shared.editor_open
    }

    fn opened(&mut self, _gui: &GuiContext) {
        self.references = reference_library::list();
    }

    fn show(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        self.history.observe(history::capture(&*self.params), Instant::now());
        self.collect_import();
        self.sync_reference();
        let view = self.view();

        editor::window(ui, "polish-analyzer-window", DEFAULT_WINDOW_SIZE, |ui| {
            self.header(ui, gui);
            ui.add_space(ROW_GAP);
            self.toolbar(ui, gui, &view);
            ui.add_space(ROW_GAP);
            let item_spacing = ui.spacing().item_spacing;
            // Explicit gaps from here on, so the row and the verdict card fill the window exactly.
            ui.spacing_mut().item_spacing.y = 0.0;
            let row_height = ui.available_height() - self.verdict_height - GAP;
            ui.horizontal_top(|ui| {
                ui.set_height(row_height);
                ui.spacing_mut().item_spacing.x = 0.0;
                let tone_width = ui.available_width() - SIDE_COLUMN_WIDTH - METER_COLUMN_WIDTH - CARD_FRAME - 2.0 * GAP;
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = item_spacing;
                    ui.set_width(tone_width);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.tone_graph(ui, &view, row_height - CHIP_HEIGHT - CHIP_GAP);
                    ui.add_space(CHIP_GAP);
                    band_chips(ui, &view);
                });
                ui.add_space(GAP);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = item_spacing;
                    ui.set_width(SIDE_COLUMN_WIDTH);
                    self.loudness_card(ui, &view);
                    ui.add_space(GAP - item_spacing.y);
                    stereo_card(ui, &view);
                });
                ui.add_space(GAP);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = item_spacing;
                    ui.set_width(METER_COLUMN_WIDTH + CARD_FRAME);
                    meters_card(ui, &view);
                });
            });
            ui.add_space(GAP);
            // The card's real height (frame included) sizes the row above it next frame.
            self.verdict_height = ui.scope(|ui| verdict_card(ui, &view)).response.rect.height();
        });
    }
}

/// The genre, target curve and comparison, but only once enough is heard for a verdict: before that a
/// chosen genre or reference still shows its curve, and Auto shows no genre at all.
fn compare_when_heard(tone_db: Option<&[f64]>, seconds_heard: f64, choice: GenreChoice, reference_tone: Option<&[f64]>) -> (Option<Genre>, Option<Vec<f64>>, Option<Comparison>) {
    match tone_db {
        Some(tone) if seconds_heard >= verdict::MIN_SECONDS => {
            let (genre, comparison) = genres::compare(tone, choice, reference_tone);
            let target = reference_tone.map(<[f64]>::to_vec).unwrap_or_else(|| genre_curve(genre));
            (Some(genre), Some(target), Some(comparison))
        }
        _ => {
            let genre = choice.genre();
            let target = reference_tone.map(<[f64]>::to_vec).or_else(|| genre.map(genre_curve));
            (genre, target, None)
        }
    }
}

/// The assistant listens all the time: its sentence, and listening progress until the verdict is ready.
fn assistant_sentence(reading: &Reading, lines: &[Line]) -> (String, Option<f32>) {
    if reading.seconds_heard < verdict::MIN_SECONDS {
        let sentence = format!("Heard {:.0} of {:.0} s", reading.seconds_heard.floor(), verdict::MIN_SECONDS);
        return (sentence, Some((reading.seconds_heard / verdict::MIN_SECONDS) as f32));
    }
    let sentence = match lines.iter().filter(|line| line.status >= Status::Check).count() {
        0 => "Nothing to fix.".to_owned(),
        1 => "One thing to check.".to_owned(),
        problems => format!("{problems} things to check."),
    };
    (sentence, None)
}

/// First estimate: card padding 16 + 16 and border 2 + 2 around the caption row and the lines.
fn verdict_card_height() -> f32 {
    36.0 + VERDICT_LINE_HEIGHT * (VERDICT_LINES + 1) as f32
}

impl AnalyzerEditor {
    fn snapshot(&self) -> Snapshot {
        if demo() { demo_snapshot() } else { self.shared.snapshot() }
    }

    fn view(&self) -> View {
        let Snapshot { reading, tone_db, spectrum_db } = self.snapshot();
        let mode = self.params.mode.value();
        let choice = self.params.genre.value();
        let reference_tone = self.reference.as_ref().map(|r| r.tone_db.as_slice());
        let tone_db = tone_db.filter(|_| reading.seconds_heard >= verdict::MIN_SECONDS);
        let (genre, target_db, comparison) = compare_when_heard(tone_db.as_deref(), reading.seconds_heard, choice, reference_tone);
        let lines = verdict::verdict(&reading, comparison.as_ref(), mode);
        View { reading, spectrum_db, tone_db, genre, target_db, comparison, lines, mode }
    }

    /// Loads the reference the project names, once.
    fn sync_reference(&mut self) {
        let wanted = self.params.reference.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if self.reference.as_ref().map(|r| &r.name) == wanted.as_ref() {
            return;
        }
        self.reference = None;
        let Some(name) = wanted else {
            return;
        };
        match reference_library::load(&name) {
            Ok(entry) => {
                self.reference = Some(LoadedReference { tone_db: crate::tone::reference_tone_db(&entry.analysis), integrated_lufs: entry.analysis.integrated_lufs, name });
            }
            Err(error) => {
                self.status = error;
                *self.params.reference.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            }
        }
    }

    fn collect_import(&mut self) {
        let Some(result) = self.import.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() else {
            return;
        };
        match result {
            Ok(name) => {
                self.references = reference_library::list();
                self.status = format!("Imported \"{name}\"");
                *self.params.reference.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(name);
            }
            Err(error) => self.status = error,
        }
    }

    fn start_import(&mut self) {
        self.status = "Choose a song…".to_owned();
        let result = self.import.clone();
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new().add_filter("Audio", &["wav", "flac", "mp3", "ogg", "m4a", "aif", "aiff"]).pick_file() else {
                *result.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Err("Import cancelled".to_owned()));
                return;
            };
            *result.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reference_library::import(&path));
        });
    }

    fn header(&mut self, ui: &mut egui::Ui, gui: &GuiContext) {
        let ui_scale = self.params.ui_scale.clone();
        header(ui, "Analyzer", &ui_scale, DEFAULT_WINDOW_SIZE, |ui| {
            if let Some(index) = self.preset_bar.show(ui, &*self.params, gui) {
                self.params.apply(&gui.param_setter(), &self.presets[index]);
            }
        });
    }

    /// What to judge against (master or mix, genre, reference), then the assistant on the left;
    /// snapshots and undo on the right.
    fn toolbar(&mut self, ui: &mut egui::Ui, gui: &GuiContext, view: &View) {
        let setter = gui.param_setter();
        ui.horizontal(|ui| {
            controls::segmented(ui, &self.params.mode, &setter, SELECTED);
            ui.allocate_ui(Vec2::new(GENRE_MENU_WIDTH, ui.available_height()), |ui| controls::dropdown(ui, "genre", &self.params.genre, &setter));
            self.reference_menu(ui);
            ui.add_space(GROUP_GAP);
            let (sentence, progress) = assistant_sentence(&view.reading, &view.lines);
            let step = AssistantStep::say(&sentence).button(AssistantButton::StartOver, "Measure from now on (also happens when playback starts)");
            let step = match progress {
                Some(progress) => step.listening(progress),
                None => step,
            };
            if widgets::assistant_group(ui, ASSISTANT_WIDTH, step).is_some() {
                self.shared.reset.store(true, Ordering::Relaxed);
            }
            let status = self.status.clone();
            editor::history_controls(ui, &mut self.history, &*self.params, &self.params.snapshots, gui, SELECTED, |ui| {
                widgets::status_line(ui, &status, palette::TEXT_DIM);
            });
        });
    }

    fn reference_menu(&mut self, ui: &mut egui::Ui) {
        let current = self.params.reference.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let mut chosen: Option<Option<String>> = None;
        let mut import = false;
        egui::ComboBox::from_id_salt("reference")
            .width(REFERENCE_MENU_WIDTH)
            .selected_text(current.clone().unwrap_or_else(|| NO_REFERENCE.to_owned()))
            .truncate()
            .show_ui(ui, |ui| {
                if ui.selectable_label(current.is_none(), NO_REFERENCE).clicked() {
                    chosen = Some(None);
                }
                for name in &self.references {
                    if ui.selectable_label(current.as_ref() == Some(name), name).clicked() {
                        chosen = Some(Some(name.clone()));
                    }
                }
                ui.separator();
                import = ui.selectable_label(false, IMPORT_ITEM).clicked();
            })
            .response
            .on_hover_text("Compare the tone with a song you like (shared with Polish Mastering's references)");
        if let Some(choice) = chosen {
            *self.params.reference.write().unwrap_or_else(std::sync::PoisonError::into_inner) = choice;
        }
        if import {
            self.start_import();
        }
    }

    fn tone_graph(&self, ui: &mut egui::Ui, view: &View, height: f32) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), palette::CARD);
        let inner = Rect::from_min_max(rect.min + Vec2::new(10.0, 30.0), rect.max - Vec2::new(10.0, 8.0));
        let axes = FrequencyAxes::new(inner, TONE_BOTTOM_DB, TONE_TOP_DB);
        graph::draw_spectrum(&painter, &axes.with_db_range(SPECTRUM_BOTTOM_DB, SPECTRUM_TOP_DB), &view.spectrum_db, Shade::Input);
        if let Some(comparison) = &view.comparison {
            for band in (0..BAND_COUNT).filter(|&band| comparison.outside(band)) {
                let (low, high) = BAND_EDGES_HZ[band];
                let band_rect = Rect::from_x_y_ranges(axes.frequency_x(low as f32)..=axes.frequency_x(high as f32), inner.y_range());
                painter.rect_filled(band_rect, 0, palette::WARN.gamma_multiply(OUTSIDE_WASH_OPACITY));
                let bar = Rect::from_min_max(band_rect.min, pos2(band_rect.right(), band_rect.top() + OUTSIDE_BAR_HEIGHT));
                painter.rect_filled(bar, 0, palette::WARN);
            }
        }
        graph::draw_grid(&painter, &axes, &TONE_LINES_DB);
        let tunnel = view.genre.map_or(0.0, |genre| genre.target().tunnel_db);
        if let Some(target) = &view.target_db {
            draw_tunnel(&painter, &axes, target, tunnel);
        }
        if let Some(tone) = &view.tone_db {
            let points = grid_frequencies().iter().zip(tone).map(|(&f, &db)| pos2(axes.frequency_x(f as f32), axes.db_y(db as f32))).collect();
            painter.add(Shape::line(points, Stroke::new(2.0, palette::TEXT)));
        } else {
            painter.text(inner.center(), Align2::CENTER_CENTER, format!("Play the song: the tone line appears after {:.0} s", verdict::MIN_SECONDS), theme::regular(size::BODY), palette::TEXT_DIM);
        }
        let title = match (&self.reference, view.genre) {
            (Some(reference), _) => format!("TONE  vs the reference \"{}\"", reference.name),
            (None, Some(genre)) if self.params.genre.value() == GenreChoice::Auto => format!("TONE  vs {} (closest genre)", genre.target().name),
            (None, Some(genre)) => format!("TONE  vs {}", genre.target().name),
            (None, None) => "TONE".to_owned(),
        };
        let title_rect = Rect::from_min_max(rect.min + Vec2::new(12.0, 8.0), pos2(rect.right() - 170.0, rect.top() + 26.0));
        let galley = painter.layout(title, theme::bold(size::SMALL), palette::TEXT, f32::INFINITY);
        painter.with_clip_rect(title_rect).galley(title_rect.min, galley, palette::TEXT);
        painter.text(
            pos2(rect.right() - 12.0, rect.top() + 8.0),
            Align2::RIGHT_TOP,
            format!("line: song · band: where 80 % sit · heard {}", minutes(view.reading.seconds_heard)),
            theme::regular(size::SMALL),
            palette::TEXT_DIM,
        );
    }

    fn loudness_card(&self, ui: &mut egui::Ui, view: &View) {
        let r = &view.reading;
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = READOUT_SPACING;
            section_label(ui, "Loudness");
            ui.horizontal(|ui| {
                ui.label(RichText::new(lufs_number(r.integrated_lufs)).font(theme::extra_bold(size::READOUT)).color(palette::TEXT));
                ui.label(RichText::new("LUFS\nINTEGRATED").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
            });
            readout(ui, "Short-term", format!("{} LUFS", lufs_number(r.short_term_lufs)), palette::TEXT);
            readout(ui, "Loudness range", format!("{:.1} LU", r.range_lu), palette::TEXT).on_hover_text("LRA: how much the loudness moves between quiet and loud parts");
            let ceiling = verdict::ceiling_dbtp(view.mode, r.integrated_lufs);
            let peak_color = if r.true_peak_dbtp > 0.0 {
                palette::OVER_TEXT
            } else if r.true_peak_dbtp > ceiling {
                palette::WARN
            } else {
                palette::TEXT
            };
            readout(ui, "True peak", format!("{} dBTP", lufs_number(r.true_peak_dbtp)), peak_color);
            readout(ui, "Punch now", optional_db(r.psr_db), palette::TEXT).on_hover_text(PSR_HELP);
            let psr_color = if r.lowest_loud_psr_db.is_some_and(|psr| psr < 8.0) { palette::WARN } else { palette::TEXT };
            readout(ui, "Punch, loudest part", optional_db(r.lowest_loud_psr_db), psr_color).on_hover_text(PSR_HELP);
            readout(ui, "Peak over loudness", optional_db(r.plr_db), palette::TEXT)
                .on_hover_text("PLR: the song's highest peak above its average loudness; low means squashed");
            let (name, typical) = match (&self.reference, view.genre) {
                (Some(reference), _) => ("Reference", reference.integrated_lufs.map_or("–".to_owned(), |lufs| format!("{lufs:.1} LUFS"))),
                (None, Some(genre)) => ("Genre typical", format!("{:.1} LUFS", median_lufs(genre))),
                (None, None) => ("Genre typical", "–".to_owned()),
            };
            readout(ui, name, typical, palette::TEXT_DIM);
        });
    }
}

fn stereo_card(ui: &mut egui::Ui, view: &View) {
    let r = &view.reading;
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = READOUT_SPACING;
        section_label(ui, "Stereo");
        correlation_bar(ui, r.correlation as f32);
        readout(ui, "Out of phase", format!("{:.0} % of the time", 100.0 * r.out_of_phase_share), if r.out_of_phase_share > 0.01 { palette::OVER_TEXT } else { palette::TEXT });
        let mono = r.mono_loss_db.map_or("–".to_owned(), |loss| if loss <= SILENCE_LUFS + 1.0 { "cancels".to_owned() } else { format!("{loss:+.1} dB") });
        readout(ui, "In mono", mono, if r.mono_loss_db.is_some_and(|loss| loss < -3.0) { palette::WARN } else { palette::TEXT });
        let bass = r.bass_correlation.map_or("–".to_owned(), |c| format!("{c:+.2}"));
        readout(ui, "Bass < 120 Hz", bass, if r.bass_correlation.is_some_and(|c| c < 0.5) { palette::WARN } else { palette::TEXT });
        let width = match (r.side_to_mid_db, view.genre) {
            (Some(side), Some(genre)) => format!("{} {}", width_words(side, genre), short_genre(genre)),
            (Some(side), None) => format!("side {side:.1} dB"),
            _ => "–".to_owned(),
        };
        readout(ui, "Width", width, palette::TEXT);
    });
}

fn meters_card(ui: &mut egui::Ui, view: &View) {
    let scale = if view.mode == Mode::Master { &LOUDNESS_METER } else { &MIX_LOUDNESS_METER };
    card(ui, |ui| {
        section_label(ui, "LUFS");
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = METER_COLUMN_WIDTH - 2.0 * 22.0;
            widgets::level_meter(ui, "M", view.reading.momentary_lufs, scale);
            widgets::level_meter(ui, "S", view.reading.short_term_lufs, scale);
        });
    });
}

fn verdict_card(ui: &mut egui::Ui, view: &View) {
    widgets::assistant_card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_height(VERDICT_LINE_HEIGHT * (VERDICT_LINES + 1) as f32);
        ui.horizontal(|ui| {
            ui.set_height(VERDICT_LINE_HEIGHT);
            widgets::assistant_label(ui);
            let question = match view.mode {
                Mode::Master => "Is this master ready for streaming?",
                Mode::Mix => "Is this mix ready for mastering?",
            };
            ui.label(RichText::new(question).font(theme::bold(size::SMALL)).color(palette::TEXT));
        });
        for line in view.lines.iter().take(VERDICT_LINES) {
            ui.horizontal(|ui| {
                ui.set_height(VERDICT_LINE_HEIGHT);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(STATUS_WORD_WIDTH, VERDICT_LINE_HEIGHT), Sense::hover());
                ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, line.status.word(), theme::bold(size::SMALL), status_color(line.status));
                let text = RichText::new(&line.text).font(theme::regular(size::BODY)).color(palette::TEXT);
                ui.add(egui::Label::new(text).truncate()).on_hover_text(&line.text);
            });
        }
    });
}

fn status_color(status: Status) -> Color32 {
    match status {
        Status::Ok => palette::ASSISTANT,
        Status::Info => palette::TEXT_DIM,
        Status::Check => palette::WARN,
        Status::Fail => palette::OVER_TEXT,
    }
}

/// Six chips under the graph: each band's difference from the target, OK or CHECK.
fn band_chips(ui: &mut egui::Ui, view: &View) {
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), CHIP_HEIGHT), Sense::hover());
    let width = (row.width() - CHIP_GAP * (BAND_COUNT - 1) as f32) / BAND_COUNT as f32;
    let painter = ui.painter_at(row);
    for band in 0..BAND_COUNT {
        let left = row.left() + band as f32 * (width + CHIP_GAP);
        let chip = Rect::from_min_size(pos2(left, row.top()), Vec2::new(width, CHIP_HEIGHT));
        let (value, word, color) = match &view.comparison {
            _ if band == NORMALIZATION_BAND => ("0 dB".to_owned(), "LEVEL REF", palette::TEXT_DIM),
            Some(comparison) if comparison.outside(band) => (format!("{:+.1} dB", comparison.differences_db[band]), "CHECK", palette::WARN),
            Some(comparison) => (format!("{:+.1} dB", comparison.differences_db[band]), "OK", palette::TEXT),
            None => ("–".to_owned(), "", palette::TEXT_DIM),
        };
        painter.rect_filled(chip, CornerRadius::same(8), palette::CARD);
        if word == "CHECK" {
            painter.rect_stroke(chip, CornerRadius::same(8), Stroke::new(1.0, palette::WARN), egui::StrokeKind::Inside);
        }
        let x = chip.center().x;
        painter.text(pos2(x, chip.top() + 6.0), Align2::CENTER_TOP, BAND_NAMES[band].to_uppercase(), theme::regular(size::SMALL), palette::TEXT_DIM);
        painter.text(pos2(x, chip.center().y + 1.0), Align2::CENTER_CENTER, value, theme::bold(size::BODY), palette::TEXT);
        painter.text(pos2(x, chip.bottom() - 6.0), Align2::CENTER_BOTTOM, word, theme::bold(size::SMALL), color);
    }
}

/// The target curve ± tunnel as a filled band with thin edges.
fn draw_tunnel(painter: &egui::Painter, axes: &FrequencyAxes, target: &[f64], tunnel_db: f64) {
    let edge = |offset: f64| -> Vec<Pos2> {
        grid_frequencies().iter().zip(target).map(|(&f, &db)| pos2(axes.frequency_x(f as f32), axes.db_y((db + offset) as f32))).collect()
    };
    let (upper, lower) = (edge(tunnel_db), edge(-tunnel_db));
    let mut mesh = Mesh::default();
    for (top, bottom) in upper.iter().zip(&lower) {
        mesh.colored_vertex(*top, TUNNEL_FILL);
        mesh.colored_vertex(*bottom, TUNNEL_FILL);
    }
    for pair in 1..upper.len() as u32 {
        let (previous, current) = (2 * (pair - 1), 2 * pair);
        mesh.add_triangle(previous, previous + 1, current + 1);
        mesh.add_triangle(previous, current + 1, current);
    }
    painter.add(Shape::mesh(mesh));
    let stroke = Stroke::new(1.0, palette::TEXT_DIM);
    painter.add(Shape::line(upper, stroke));
    painter.add(Shape::line(lower, stroke));
}

/// Centre-zero bar from −1 to +1: OVER red below zero.
fn correlation_bar(ui: &mut egui::Ui, correlation: f32) {
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    let painter = ui.painter_at(row);
    // "-1" sits outside the bar, so the bar's fill never runs under it.
    painter.text(row.left_center(), Align2::LEFT_CENTER, "-1", theme::regular(size::SMALL), palette::TEXT_DIM);
    let rect = Rect::from_min_max(pos2(row.left() + CORRELATION_LABEL_WIDTH, row.top()), row.max);
    painter.rect_filled(rect, CornerRadius::same(4), palette::BACKGROUND);
    let centre = rect.center().x;
    let x = centre + correlation.clamp(-1.0, 1.0) * rect.width() / 2.0;
    let fill = Rect::from_x_y_ranges(centre.min(x)..=centre.max(x), rect.y_range());
    painter.rect_filled(fill, CornerRadius::same(4), if correlation < 0.0 { palette::OVER } else { palette::TEXT_DIM });
    painter.vline(centre, rect.y_range(), Stroke::new(1.0, palette::CARD_BORDER));
    painter.text(rect.right_center() - Vec2::new(4.0, 0.0), Align2::RIGHT_CENTER, format!("{correlation:+.2}"), theme::bold(size::SMALL), palette::TEXT);
}

/// Caption on the left, value right-aligned, one fixed-height row: numbers never resize the card.
/// What the punch readouts measure, for their hover text.
const PSR_HELP: &str = "PSR: peaks above the short-term loudness; under 8 dB in the loudest part sounds squashed";

fn readout(ui: &mut egui::Ui, name: &str, value: String, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), READOUT_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.text(rect.left_center(), Align2::LEFT_CENTER, name.to_uppercase(), theme::regular(size::SMALL), palette::TEXT_DIM);
    painter.text(rect.right_center(), Align2::RIGHT_CENTER, value, theme::bold(size::SMALL + 1.0), color);
    response
}

fn lufs_number(value: f64) -> String {
    if value <= SILENCE_LUFS { "–∞".to_owned() } else { format!("{value:.1}") }
}

fn optional_db(value: Option<f64>) -> String {
    value.map_or("–".to_owned(), |db| format!("{db:.1} dB"))
}

fn minutes(seconds: f64) -> String {
    let whole = seconds as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

/// "most Indie rock" fits the Width row; long names keep their first part ("Alternative rock").
fn short_genre(genre: Genre) -> String {
    genre.target().name.split(" / ").next().unwrap_or_default().to_owned()
}

fn demo() -> bool {
    editor::demo_mode("ANALYZER").is_some()
}

/// Debug start state for screenshots (`POLISH_ANALYZER_DEMO=1`): worst-case numbers in every readout,
/// a bright, bass-heavy master and every kind of verdict line.
fn demo_snapshot() -> Snapshot {
    let mut tone = genre_curve(Genre::IndiePop);
    for (level, f) in tone.iter_mut().zip(grid_frequencies()) {
        if (60.0..150.0).contains(&f) {
            *level += 6.2;
        } else if f > 6_000.0 {
            *level -= 5.6;
        }
    }
    let spectrum = std::array::from_fn(|i| -30.0 - 40.0 * i as f32 / polish_dsp::spectrum::DISPLAY_POINTS as f32);
    Snapshot {
        reading: Reading {
            seconds_heard: 5_999.0,
            momentary_lufs: -10.8,
            short_term_lufs: -18.8,
            integrated_lufs: -18.8,
            range_lu: 18.8,
            true_peak_dbtp: 0.4,
            psr_db: Some(-18.8),
            lowest_loud_psr_db: Some(5.8),
            plr_db: Some(18.8),
            correlation: -0.88,
            out_of_phase_share: 0.04,
            mono_loss_db: Some(-18.8),
            bass_correlation: Some(-0.88),
            side_to_mid_db: Some(-2.0),
        },
        tone_db: Some(tone),
        spectrum_db: spectrum,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polish_dsp::assistant::targets::ALL_GENRES;

    #[test]
    fn no_genre_or_comparison_until_enough_is_heard() {
        let tone = genre_curve(ALL_GENRES[0]);
        let early = compare_when_heard(Some(&tone), 0.0, GenreChoice::Auto, None);
        assert_eq!((early.0, early.1, early.2), (None, None, None));
        let heard = compare_when_heard(Some(&tone), verdict::MIN_SECONDS, GenreChoice::Auto, None);
        assert!(heard.0.is_some() && heard.2.is_some());
    }
}
