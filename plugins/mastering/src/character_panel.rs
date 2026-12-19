//! Panels for the Phase 2 modules: Spectral (resonance tamer, shaper, tonal balance), Vintage
//! (EQ, comp, limiter), Impact, Low End (focus + bass control) and Tape.

use crate::character_params::CharacterParams;
use crate::controls::{self, Knob};
use crate::dynamics_panel::power;
use crate::dynamics_params::DYNAMICS_BAND_NAMES;
use crate::editor::{gain_reduction_bar, module_card, palette, section_label, toggle_button};
use crate::spectral_curves;
use crate::spectral_params::SpectralParams;
use crate::theme::{self, module_color, size};
use egui::{Color32, RichText, Vec2};
use nice_plug::prelude::*;
use polish_dsp::character::{BassControl, Tape, VintageLimiter};
use polish_dsp::crossover::BAND_COUNT;
use polish_dsp::distortion::{self, Verdict};

const COLUMN_GAP: f32 = 10.0;
const CURVE_HEIGHT: f32 = 110.0;
/// The combined spectral change is capped at ±6 dB.
const CURVE_RANGE_DB: f32 = 6.0;

/// Sub-module heading with its own ON switch.
fn heading(ui: &mut egui::Ui, title: &str, enabled: &BoolParam, setter: &ParamSetter, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title.to_uppercase()).font(theme::extra_bold(size::BODY)).color(color));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| power(ui, enabled, setter, color));
    });
    ui.add_space(8.0);
}

/// A labelled on/off option (not the module's power switch).
fn switch(ui: &mut egui::Ui, label: &str, param: &BoolParam, setter: &ParamSetter, color: Color32) {
    let on = param.value();
    if toggle_button(ui, label, on, color, true).on_hover_text(param.name()).clicked() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, !on);
        setter.end_set_parameter(param);
    }
}

fn knob_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        add(ui);
    });
}

pub fn show_spectral(ui: &mut egui::Ui, params: &SpectralParams, setter: &ParamSetter, curves: &[[f32; spectral_curves::POINTS]; 3]) {
    let color = module_color("Spectral");
    module_card(ui, "Spectral", |ui| {
        controls::panel_title(ui, "SPECTRAL", color, "Fine-grained tone control in one FFT stage, right after Match EQ.");
        ui.add_space(14.0);
        ui.columns(3, |columns| {
            let tamer = &params.resonance_tamer;
            heading(&mut columns[0], "Resonance tamer", &tamer.enabled, setter, color);
            knob_row(&mut columns[0], |ui| {
                Knob::new(&tamer.depth, setter, "Depth", color).large().show(ui);
                Knob::new(&tamer.selectivity, setter, "Select", color).show(ui)
                    .on_hover_text("How far a frequency must stick out before it is pulled down");
            });
            knob_row(&mut columns[0], |ui| {
                Knob::new(&tamer.low, setter, "Low", color).show(ui);
                Knob::new(&tamer.high, setter, "High", color).show(ui);
                Knob::new(&tamer.speed, setter, "Speed", color).show(ui);
            });
            columns[0].add_space(6.0);
            switch(&mut columns[0], "DELTA · HEAR WHAT'S REMOVED", &tamer.delta, setter, color);

            let shaper = &params.shaper;
            heading(&mut columns[1], "Spectral shaper", &shaper.enabled, setter, color);
            knob_row(&mut columns[1], |ui| {
                Knob::new(&shaper.amount, setter, "Amount", color).large().show(ui);
                Knob::new(&shaper.tilt, setter, "Tilt", color).bipolar().show(ui)
                    .on_hover_text("Target slope relative to pink noise. Typical commercial music: about -2.7 pop/rock, -1.5 electronic/hip-hop, -4.5 acoustic/jazz");
            });
            knob_row(&mut columns[1], |ui| {
                Knob::new(&shaper.low, setter, "From", color).show(ui);
            });
            hint(&mut columns[1], "Evens out the spectrum above the From frequency toward a smooth slope.");

            let adaptive = &params.adaptive;
            heading(&mut columns[2], "Tonal balance", &adaptive.enabled, setter, color);
            knob_row(&mut columns[2], |ui| {
                Knob::new(&adaptive.amount, setter, "Amount", color).large().show(ui);
            });
            section_label(&mut columns[2], "Genre target");
            controls::dropdown(&mut columns[2], "adaptive-genre", &adaptive.genre, setter);
            hint(&mut columns[2], "Slowly steers six tone bands toward the genre's curve while the song plays. Auto uses Pop.");
        });
        ui.add_space(12.0);
        gain_curves(ui, curves);
    });
}

pub fn show_vintage(ui: &mut egui::Ui, params: &CharacterParams, setter: &ParamSetter, reduction_db: [f32; 2]) {
    let color = module_color("Vintage");
    module_card(ui, "Vintage", |ui| {
        controls::panel_title(ui, "VINTAGE", color, "Classic tube EQ, opto compressor and vari-mu limiter colours.");
        ui.add_space(14.0);
        ui.columns(3, |columns| {
            let eq = &params.vintage_eq;
            heading(&mut columns[0], "Vintage EQ", &eq.enabled, setter, color);
            controls::dropdown(&mut columns[0], "veq-low", &eq.low_frequency, setter);
            knob_row(&mut columns[0], |ui| {
                Knob::new(&eq.low_boost, setter, "Boost", color).show(ui);
                Knob::new(&eq.low_atten, setter, "Atten", color).show(ui)
                    .on_hover_text("Boost and attenuate together for the classic bump-and-dip");
            });
            columns[0].horizontal_top(|ui| {
                let half = Vec2::new((ui.available_width() - ui.spacing().item_spacing.x) / 2.0, 0.0);
                ui.allocate_ui(half, |ui| controls::dropdown(ui, "veq-high", &eq.high_boost_frequency, setter));
                ui.allocate_ui(half, |ui| controls::dropdown(ui, "veq-atten", &eq.high_atten_frequency, setter));
            });
            knob_row(&mut columns[0], |ui| {
                Knob::new(&eq.high_boost, setter, "Hi boost", color).show(ui);
                Knob::new(&eq.high_bandwidth, setter, "Q", color).show(ui);
                Knob::new(&eq.high_atten, setter, "Hi atten", color).show(ui);
            });

            let comp = &params.vintage_comp;
            heading(&mut columns[1], "Vintage comp", &comp.enabled, setter, color);
            knob_row(&mut columns[1], |ui| {
                Knob::new(&comp.peak_reduction, setter, "Reduction", color).large().show(ui);
                Knob::new(&comp.gain, setter, "Gain", color).bipolar().show(ui);
                Knob::new(&comp.mix, setter, "Mix", color).show(ui);
            });
            switch(&mut columns[1], "LIMIT", &comp.limit, setter, color);
            columns[1].add_space(8.0);
            section_label(&mut columns[1], "Gain reduction");
            gain_reduction_bar(&mut columns[1], reduction_db[0], color);

            let limiter = &params.vintage_limiter;
            heading(&mut columns[2], "Vintage limiter", &limiter.enabled, setter, color);
            knob_row(&mut columns[2], |ui| {
                Knob::new(&limiter.input, setter, "Input", color).bipolar().show(ui);
                Knob::new(&limiter.threshold, setter, "Thresh", color).show(ui);
                Knob::new(&limiter.tube, setter, "Tube", color).show(ui);
            });
            knob_row(&mut columns[2], |ui| {
                Knob::new(&limiter.output, setter, "Output", color).bipolar().show(ui);
            });
            controls::segmented(&mut columns[2], &limiter.timing, setter, color);
            columns[2].add_space(8.0);
            section_label(&mut columns[2], "Gain reduction");
            gain_reduction_bar(&mut columns[2], reduction_db[1], color);
            distortion_readout(&mut columns[2], "vintage-limiter", params.settings().vintage_limiter, |s| {
                let mut limiter = VintageLimiter::new(distortion::SAMPLE_RATE);
                distortion::multitone_percent(|frame| limiter.process(frame, s))
            });
        });
    });
}

pub fn show_impact(ui: &mut egui::Ui, params: &CharacterParams, setter: &ParamSetter) {
    let color = module_color("Impact");
    let impact = &params.impact;
    module_card(ui, "Impact", |ui| {
        ui.horizontal(|ui| {
            controls::panel_title(ui, "IMPACT", color, "Sharpen (+) or soften (−) the hits in each band. Bands follow the split set in Dynamics.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| power(ui, &impact.enabled, setter, color));
        });
        ui.add_space(14.0);
        ui.columns(BAND_COUNT, |columns| {
            for (index, column) in columns.iter_mut().enumerate() {
                column.label(RichText::new(DYNAMICS_BAND_NAMES[index].to_uppercase()).font(theme::extra_bold(size::BODY)).color(color));
                Knob::new(&impact.bands[index].amount, setter, "Amount", color).large().bipolar().show(column);
            }
        });
    });
}

pub fn show_low_end(ui: &mut egui::Ui, params: &CharacterParams, setter: &ParamSetter) {
    let color = module_color("Low End");
    module_card(ui, "Low End", |ui| {
        controls::panel_title(ui, "LOW END", color, "Punch, tightness and audibility of the bass.");
        ui.add_space(14.0);
        ui.columns(2, |columns| {
            let focus = &params.low_end_focus;
            heading(&mut columns[0], "Low-end focus", &focus.enabled, setter, color);
            knob_row(&mut columns[0], |ui| {
                Knob::new(&focus.contrast, setter, "Contrast", color).large().bipolar().show(ui)
                    .on_hover_text("+ punchier kick and bass attacks, − smoother, more even low end");
                Knob::new(&focus.cutoff, setter, "Cutoff", color).show(ui);
                Knob::new(&focus.gain, setter, "Gain", color).bipolar().show(ui);
            });

            let bass = &params.bass_control;
            heading(&mut columns[1], "Bass control", &bass.enabled, setter, color);
            knob_row(&mut columns[1], |ui| {
                Knob::new(&bass.shelf, setter, "Shelf", color).bipolar().show(ui);
                Knob::new(&bass.frequency, setter, "Freq", color).show(ui);
                Knob::new(&bass.tighten, setter, "Tighten", color).show(ui)
                    .on_hover_text("Compresses the bass below Freq so it sits still");
            });
            knob_row(&mut columns[1], |ui| {
                Knob::new(&bass.harmonics, setter, "Harmonics", color).show(ui)
                    .on_hover_text("Adds 2nd and 3rd harmonics so bass is heard on small speakers");
                Knob::new(&bass.harmonics_source, setter, "Source", color).show(ui);
            });
            distortion_readout(&mut columns[1], "bass-control", params.settings().bass_control, |s| {
                let mut bass = BassControl::new(distortion::SAMPLE_RATE);
                distortion::multitone_percent(|frame| bass.process(frame, s))
            });
        });
    });
}

pub fn show_tape(ui: &mut egui::Ui, params: &CharacterParams, setter: &ParamSetter) {
    let color = module_color("Tape");
    let tape = &params.tape;
    module_card(ui, "Tape", |ui| {
        ui.horizontal(|ui| {
            controls::panel_title(ui, "TAPE", color, "Tape saturation, head bump and high-frequency softening.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| power(ui, &tape.enabled, setter, color));
        });
        ui.add_space(14.0);
        knob_row(ui, |ui| {
            Knob::new(&tape.drive, setter, "Drive", color).large().show(ui);
            ui.add_space(COLUMN_GAP);
            Knob::new(&tape.color, setter, "Color", color).large().show(ui)
                .on_hover_text("Head bump and top-end loss; slower tape means more of both");
            ui.add_space(COLUMN_GAP);
            Knob::new(&tape.mix, setter, "Mix", color).show(ui);
        });
        ui.add_space(12.0);
        section_label(ui, "Speed");
        controls::segmented(ui, &tape.speed, setter, color);
        distortion_readout(ui, "tape", params.settings().tape, |s| {
            let mut tape = Tape::new(distortion::SAMPLE_RATE);
            distortion::multitone_percent(|frame| tape.process(frame, s))
        });
    });
}

/// What each module is doing right now, ±CURVE_RANGE_DB over 20 Hz–20 kHz.
fn gain_curves(ui: &mut egui::Ui, curves: &[[f32; spectral_curves::POINTS]; 3]) {
    let size = Vec2::new(ui.available_width(), CURVE_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::CornerRadius::same(6), palette::BACKGROUND);
    let y = |db: f32| rect.center().y - (db / CURVE_RANGE_DB).clamp(-1.0, 1.0) * rect.height() / 2.0;
    painter.hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, palette::TRACK));
    let x = |point: usize| rect.left() + rect.width() * point as f32 / (spectral_curves::POINTS - 1) as f32;
    // Three lines inside one turquoise card: the module colour plus the two text tones, so none reads as a warning.
    let shades = [module_color("Spectral"), palette::TEXT, palette::TEXT_DIM];
    for (curve, color) in curves.iter().zip(shades) {
        let line: Vec<egui::Pos2> = curve.iter().enumerate().map(|(point, db)| egui::pos2(x(point), y(*db))).collect();
        painter.add(egui::Shape::line(line, egui::Stroke::new(2.0, color)));
    }
    let labels = [("Tamer", shades[0]), ("Shaper", shades[1]), ("Tonal balance", shades[2])];
    let mut label_x = rect.left() + 8.0;
    for (name, color) in labels {
        let galley = painter.text(egui::pos2(label_x, rect.top() + 6.0), egui::Align2::LEFT_TOP, name, theme::bold(size::SMALL), color);
        label_x = galley.right() + 14.0;
    }
    painter.text(rect.right_top() + Vec2::new(-6.0, 6.0), egui::Align2::RIGHT_TOP, format!("±{CURVE_RANGE_DB:.0} dB"), theme::regular(size::SMALL), palette::TEXT_DIM);
}

/// Measured distortion of a colour module at its current settings (multitone, Tan et al. 2003),
/// re-measured only when the settings change.
fn distortion_readout<S: PartialEq + Clone + Send + Sync + 'static>(ui: &mut egui::Ui, id: &str, settings: Option<S>, measure: impl FnOnce(&S) -> f64) {
    let Some(settings) = settings else {
        return;
    };
    let id = ui.scope_id().with(("distortion", id));
    let cached: Option<(S, f64)> = ui.data(|data| data.get_temp(id));
    let percent = match cached {
        Some((previous, percent)) if previous == settings => percent,
        _ => {
            let percent = measure(&settings);
            ui.data_mut(|data| data.insert_temp(id, (settings, percent)));
            percent
        }
    };
    let (label, color) = match distortion::verdict(percent) {
        Verdict::Clean => ("CLEAN", palette::ACCENT),
        Verdict::Warm => ("WARM", palette::WARN),
        Verdict::Heavy => ("HEAVY · past real tape's limit", palette::OVER_TEXT),
    };
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("DISTORTION").font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
        ui.label(RichText::new(format!("{percent:.1} %")).font(theme::bold(size::SMALL)).color(palette::TEXT));
        ui.label(RichText::new(label).font(theme::bold(size::SMALL)).color(color));
    })
    .response
    .on_hover_text("Measured with test tones at mastering level. Under 1 % nobody hears it; warm is audible colour; above 3 % is beyond what a tape machine allows.");
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
}
