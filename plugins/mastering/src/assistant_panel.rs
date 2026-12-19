//! Assistant panel, and writing a proposal into the plugin's parameters.

use polish_dsp::units::db_to_gain_f32;
use polish_ui::editor::set;
use crate::assistant_params::{AssistantMode, AssistantResult, Macros, StoredMask};
use crate::assistant_worker::{ANALYSIS_SECONDS, AssistantControl};
use crate::editor::widgets::{self, AssistantButton, AssistantStep};
use nice_plug::context::gui::GuiContext;
use polish_ui::history::{self, AssistantUndo, ParamValues};
use std::time::Instant;

const SUGGESTION_BADGE_WIDTH: f32 = 90.0;
/// What is left under the settings and macros in the fixed-size window.
const RESULTS_HEIGHT: f32 = 150.0;
/// What is left in the toolbar beside bypass, REFERENCE, DETAILS and the history controls.
const TOOLBAR_GROUP_WIDTH: f32 = 400.0;

use crate::controls::{self, Knob};
use crate::editor::{module_card, palette, section_label, toggle_button};
use crate::module_writer::{self, ModuleScope};
use crate::theme::{self, module_color, size};
use crate::equalizer_params::EqShape;
use crate::exciter_imager_params::ExciterCurve;
use crate::{MaximizerCharacter, MasteringParams};
use egui::RichText;
use nice_plug::prelude::*;
use polish_dsp::assistant::targets::LoudnessTarget;
use polish_dsp::assistant::{LoudnessChoice, MAX_DRIVE_DB, ModuleMask, Request, propose};
use polish_dsp::assistant::suggestions::{Importance, Suggestion};
use polish_dsp::chain::ChainSettings;
use polish_dsp::equalizer::BandShape;
use polish_dsp::exciter::Curve;
use polish_dsp::maximizer::Character;

const MAX_RATIO: f32 = 20.0;
const MAX_WIDTH: f32 = 2.0;
/// At 150% Punch, attacks are this much longer so transients pass the multiband.
const PUNCH_MAX_ATTACK_STRETCH: f32 = 2.0;

pub struct AssistantPanelState {
    seen_results: u64,
    applied_macros: Option<Macros>,
    /// A result Suggest hasn't applied yet.
    pending: bool,
    undo: AssistantUndo,
}

impl AssistantPanelState {
    pub fn new(control: &AssistantControl) -> Self {
        Self {
            seen_results: control.result_count(),
            applied_macros: None,
            pending: false,
            undo: AssistantUndo::default(),
        }
    }
}

/// Runs every GUI frame, whichever panel is open: applies new results and macro moves.
pub fn sync(state: &mut AssistantPanelState, params: &MasteringParams, setter: &ParamSetter, control: &AssistantControl, current: &ParamValues) {
    state.undo.observe(current, Instant::now());
    let assistant = &params.assistant;
    let macros = assistant.macros();
    let new_result = control.result_count() != state.seen_results;
    state.seen_results = control.result_count();
    state.pending |= new_result;
    let macros_moved = state.applied_macros.is_some_and(|applied| applied != macros);
    if applies_automatically(assistant.mode.value(), new_result, macros_moved) {
        if new_result {
            state.undo.remember(current.clone(), Instant::now());
        }
        apply_current(state, params, setter);
    }
}

/// Only Apply writes on its own; Suggest waits for APPLY.
fn applies_automatically(mode: AssistantMode, new_result: bool, macros_moved: bool) -> bool {
    mode == AssistantMode::SetThenTweak && (new_result || macros_moved)
}

fn apply_current(state: &mut AssistantPanelState, params: &MasteringParams, setter: &ParamSetter) {
    let result = params.assistant.result.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if let Some(result) = result {
        let macros = params.assistant.macros();
        apply(params, setter, &result, macros);
        state.applied_macros = Some(macros);
        state.pending = false;
    }
}

/// The toolbar's assistant: LISTEN → listening (STOP) → APPLY (Suggest) → UNDO. Returns true
/// when LISTEN was pressed, so the editor opens the panel with the settings and macros.
pub fn toolbar_group(ui: &mut egui::Ui, state: &mut AssistantPanelState, params: &MasteringParams, gui: &GuiContext, control: &AssistantControl) -> bool {
    let listen_hint = format!("Play the song's loudest part; the assistant listens for {ANALYSIS_SECONDS:.0} s and sets every module");
    let status = control.status();
    let result = params.assistant.result.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let sentence = match &result {
        _ if control.is_capturing() => format!("Listening… {:.0} of {ANALYSIS_SECONDS:.0} s", control.captured_seconds()),
        Some(result) if state.pending => format!("Ready: {}, {:.0} LUFS.", result.proposal.genre.target().name, result.proposal.target_lufs),
        _ => String::new(),
    };
    let step = if control.is_capturing() {
        AssistantStep::say(&sentence)
            .listening(control.captured_seconds() / ANALYSIS_SECONDS)
            .button(AssistantButton::Stop, "Stop listening and use what was heard (5 s at least)")
    } else if control.is_computing() {
        AssistantStep::say("Working out the settings…")
    } else if state.undo.can_undo() {
        AssistantStep::say("Settings applied.").button(AssistantButton::Undo, "Put the settings from before the assistant back")
    } else if state.pending && result.is_some() {
        AssistantStep::say(&sentence).button(AssistantButton::Apply, "Set every module the assistant may change")
    } else if control.failed() {
        AssistantStep::say(&status).warn().button(AssistantButton::Listen, &listen_hint)
    } else {
        AssistantStep::say("Play the song's loudest part.").button(AssistantButton::Listen, &listen_hint)
    };
    match widgets::assistant_group(ui, TOOLBAR_GROUP_WIDTH, step) {
        Some(AssistantButton::Listen) => {
            state.undo.forget();
            control.start();
            return true;
        }
        Some(AssistantButton::Stop) => control.finish(),
        Some(AssistantButton::Apply) => {
            state.undo.remember(history::capture(params), Instant::now());
            apply_current(state, params, &gui.param_setter());
        }
        Some(AssistantButton::Undo) => {
            state.undo.undo(params, gui);
            // The macros go back too; don't let Apply re-apply over the undo.
            state.applied_macros = None;
        }
        Some(AssistantButton::StartOver) | None => {}
    }
    false
}

/// Settings, macros and the last result. LISTEN, APPLY and UNDO are in the toolbar.
pub fn show(ui: &mut egui::Ui, params: &MasteringParams, setter: &ParamSetter) {
    let assistant = &params.assistant;
    let color = module_color("Assistant");
    module_card(ui, "Assistant", |ui| {
        controls::panel_title(
            ui,
            "ASSISTANT",
            color,
            "Listens to your song, compares it with a genre target or your reference, and sets every module.",
        );
        ui.add_space(12.0);
        egui::Grid::new("assistant-settings").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
            setting_label(ui, "Mode");
            controls::segmented(ui, &assistant.mode, setter, color);
            ui.end_row();
            setting_label(ui, "Target");
            controls::segmented(ui, &assistant.target, setter, color);
            ui.end_row();
            setting_label(ui, "Genre");
            controls::dropdown(ui, "assistant-genre", &assistant.genre, setter);
            ui.end_row();
            setting_label(ui, "Loudness");
            controls::segmented(ui, &assistant.loudness, setter, color);
            ui.end_row();
            setting_label(ui, "May change");
            module_mask(ui, &mut assistant.mask.write().unwrap_or_else(std::sync::PoisonError::into_inner), color);
            ui.end_row();
        });
        ui.add_space(14.0);
        section_label(ui, "Macros");
        ui.horizontal_top(|ui| {
            Knob::new(&assistant.loudness_macro, setter, "Loudness", color).large().bipolar().show(ui);
            Knob::new(&assistant.tone_macro, setter, "Tone", color).large().bipolar().show(ui);
            Knob::new(&assistant.width_macro, setter, "Width", color).large().bipolar().show(ui);
            Knob::new(&assistant.punch_macro, setter, "Punch", color).large().bipolar().show(ui);
        });
        ui.add_space(14.0);
        match assistant.result.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
            // The results outgrow the fixed window, so they scroll; their width stays the card's.
            Some(result) => {
                // The default bar only shows on hover; here it must tell that there is more below.
                ui.spacing_mut().scroll = egui::style::ScrollStyle { foreground_color: true, ..egui::style::ScrollStyle::solid() };
                egui::ScrollArea::vertical()
                    .max_height(RESULTS_HEIGHT)
                    .auto_shrink([false, true])
                    .show(ui, |ui| results(ui, &result));
            }
            None => {
                ui.label(
                    RichText::new("No analysis yet: play your song and press LISTEN.")
                        .font(theme::regular(size::BODY))
                        .color(palette::TEXT_DIM),
                );
            }
        }
    });
}

/// A long result for screenshots without audio (`POLISH_MASTERING_DEMO=1`): every list line the
/// assistant can write, so nothing can hide below the card or widen it.
pub fn load_demo_result(params: &MasteringParams) {
    const DEMO_RATE: f32 = 48_000.0;
    const DEMO_FRAMES: usize = 48_000;
    const DEMO_LINES: usize = 12;
    let audio: Vec<[f32; 2]> = (0..DEMO_FRAMES).map(|index| [0.3 * (index as f32 * 0.05).sin(); 2]).collect();
    let request = Request {
        genre: None,
        reference: None,
        loudness: LoudnessChoice::Fixed(LoudnessTarget::Streaming),
        mask: ModuleMask::default(),
    };
    let (features, mut proposal) = propose(&audio, DEMO_RATE, &request);
    proposal.notes = (1..=DEMO_LINES).map(|line| format!("Note {line}: crest factor 16.6 dB is above the range, gentle 1.5:1 compression")).collect();
    proposal.suggestions = (1..=DEMO_LINES)
        .map(|line| Suggestion {
            module: format!("Module {line}"),
            importance: Importance::Helpful,
            reason: "a long reason that does not fit on one line of the card, so it has to wrap onto the next line instead of pushing the meters off the window".to_owned(),
        })
        .collect();
    let result = AssistantResult { features, proposal, mask: StoredMask::default(), used_reference: false };
    *params.assistant.result.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(result);
}

fn setting_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).font(theme::bold(size::SMALL)).color(palette::TEXT_DIM));
}

fn module_mask(ui: &mut egui::Ui, mask: &mut StoredMask, color: egui::Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (name, allowed) in [
            ("EQ", &mut mask.eq),
            ("DYNAMICS", &mut mask.dynamics),
            ("EXCITER", &mut mask.exciter),
            ("IMAGER", &mut mask.imager),
            ("MAXIMIZER", &mut mask.maximizer),
        ] {
            if toggle_button(ui, name, *allowed, color, true).clicked() {
                *allowed = !*allowed;
            }
        }
    });
}

fn results(ui: &mut egui::Ui, result: &AssistantResult) {
    let features = &result.features;
    let proposal = &result.proposal;
    let line = |ui: &mut egui::Ui, text: String| {
        ui.label(RichText::new(text).font(theme::bold(size::BODY)).color(palette::TEXT));
    };
    line(
        ui,
        format!(
            "Suggested genre: {} · input {:.1} LUFS, {:.1} dBTP · crest {:.1} dB · stereo {:.1} dB",
            features.suggested_genre.target().name,
            features.integrated_lufs,
            features.true_peak_dbtp,
            features.crest_db,
            features.side_to_mid_db
        ),
    );
    line(
        ui,
        format!(
            "Target: {} · {:.0} LUFS, ceiling {:.1} dBTP · reached {:.1} LUFS",
            proposal.genre.target().name,
            proposal.target_lufs,
            proposal.ceiling_dbtp,
            proposal.achieved_lufs
        ),
    );
    for note in &proposal.notes {
        ui.label(RichText::new(format!("· {note}")).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM));
    }
    if !proposal.suggestions.is_empty() {
        ui.add_space(10.0);
        section_label(ui, "Extra modules for this song");
        for suggestion in &proposal.suggestions {
            suggestion_row(ui, suggestion);
        }
    }
}

/// Importance badge, module and reason; only Needed and Helpful are switched on by Apply.
fn suggestion_row(ui: &mut egui::Ui, suggestion: &Suggestion) {
    let (badge_color, text_color) = match suggestion.importance {
        Importance::Needed => (palette::WARN, palette::TEXT),
        Importance::Helpful => (palette::ACCENT, palette::TEXT),
        Importance::Optional | Importance::NotNeeded => (palette::TEXT_DIM, palette::TEXT_DIM),
    };
    ui.horizontal(|ui| {
        let badge = RichText::new(suggestion.importance.label().to_uppercase()).font(theme::bold(size::SMALL)).color(badge_color);
        ui.add_sized([SUGGESTION_BADGE_WIDTH, 0.0], egui::Label::new(badge));
        ui.label(RichText::new(&suggestion.module).font(theme::bold(size::SMALL)).color(text_color));
        // A row doesn't wrap by itself: a long reason would widen the card and push the meters off the window.
        let reason = RichText::new(&suggestion.reason).font(theme::regular(size::SMALL)).color(palette::TEXT_DIM);
        ui.add(egui::Label::new(reason).wrap());
    });
}

/// Writes the proposal, scaled by the macros, into every module the analysis was allowed to change.
pub fn apply(params: &MasteringParams, setter: &ParamSetter, result: &AssistantResult, macros: Macros) {
    let scope = ApplyScope {
        mask: result.mask,
        use_reference: result.used_reference,
        full_chain: false,
    };
    apply_chain(params, setter, &result.proposal.settings, scope, macros);
}

/// Which parts of the plugin a chain of settings may overwrite.
#[derive(Clone, Copy)]
pub struct ApplyScope {
    pub mask: StoredMask,
    /// Keep the EQ and drive the Match EQ amounts instead (reference mode).
    pub use_reference: bool,
    /// Presets set everything, including Dynamic EQ and the colour modules (Tape, Vintage, Spectral
    /// shaper, Tonal balance); the assistant leaves those to the user.
    pub full_chain: bool,
}

/// Writes `settings`, scaled by the macros, into every parameter `scope` allows.
pub fn apply_chain(params: &MasteringParams, setter: &ParamSetter, settings: &ChainSettings, scope: ApplyScope, macros: Macros) {
    let mask = scope.mask;
    if scope.full_chain {
        write_dynamic_eq(params, setter, settings);
    }
    if scope.use_reference {
        write_reference_match(params, setter, macros);
    } else if mask.eq {
        write_equalizer(params, setter, settings, macros);
    }
    if mask.dynamics {
        write_dynamics(params, setter, settings, macros);
    }
    if mask.exciter {
        write_exciter(params, setter, settings);
    }
    if mask.imager {
        write_imager(params, setter, settings, macros);
    }
    let modules = ModuleScope { tone: mask.eq, punch: mask.dynamics, colour: scope.full_chain };
    module_writer::write(&params.spectral, &params.character, setter, (&settings.spectral, &settings.character), modules);
    if mask.maximizer {
        write_maximizer(params, setter, settings, macros);
    }
}

/// The dynamic EQ bands, as proposed.
fn write_dynamic_eq(params: &MasteringParams, setter: &ParamSetter, settings: &ChainSettings) {
    for (band, proposed) in params.dynamic_eq_bands.iter().zip(&settings.dynamic_eq) {
        set(setter, &band.enabled, proposed.enabled);
        set(setter, &band.frequency, proposed.frequency_hz);
        set(setter, &band.q, proposed.q);
        set(setter, &band.threshold, proposed.threshold_db);
        set(setter, &band.ratio, proposed.ratio);
        set(setter, &band.range, proposed.range_db);
        set(setter, &band.attack, proposed.attack_ms);
        set(setter, &band.release, proposed.release_ms);
    }
}

/// Match EQ on, at the Tone and Width macros.
fn write_reference_match(params: &MasteringParams, setter: &ParamSetter, macros: Macros) {
    let match_eq = &params.match_eq;
    set(setter, &match_eq.enabled, true);
    set(setter, &match_eq.tone, (macros.tone * 100.0).min(100.0));
    set(setter, &match_eq.width, (macros.width * 100.0).min(100.0));
}

/// The EQ bands, gains scaled by the Tone macro.
fn write_equalizer(params: &MasteringParams, setter: &ParamSetter, settings: &ChainSettings, macros: Macros) {
    for (band, proposed) in params.equalizer_bands.iter().zip(&settings.eq) {
        set(setter, &band.enabled, proposed.enabled);
        set(setter, &band.shape, eq_shape(proposed.shape));
        set(setter, &band.frequency, proposed.frequency_hz);
        set(setter, &band.gain, proposed.gain_db * macros.tone);
        set(setter, &band.q, proposed.q);
    }
}

/// Multiband dynamics and crossovers; Punch scales ratio and attack.
fn write_dynamics(params: &MasteringParams, setter: &ParamSetter, settings: &ChainSettings, macros: Macros) {
    let dynamics = &params.dynamics;
    set(setter, &dynamics.enabled, settings.dynamics.is_some());
    let [low, mid, high] = settings.crossovers_hz;
    set(setter, &dynamics.low_crossover, low);
    set(setter, &dynamics.mid_crossover, mid);
    set(setter, &dynamics.high_crossover, high);
    if let Some(bands) = &settings.dynamics {
        let attack_stretch = 1.0 + (macros.punch - 1.0).max(0.0) * 2.0 * (PUNCH_MAX_ATTACK_STRETCH - 1.0);
        for (band, proposed) in dynamics.bands.iter().zip(bands) {
            set(setter, &band.threshold, proposed.threshold_db);
            set(setter, &band.ratio, (1.0 + (proposed.ratio - 1.0) * macros.punch).clamp(1.0, MAX_RATIO));
            set(setter, &band.attack, proposed.attack_ms * attack_stretch);
            set(setter, &band.release, proposed.release_ms);
            set(setter, &band.makeup, proposed.makeup_db);
        }
    }
}

/// The exciter, or off when none is proposed.
fn write_exciter(params: &MasteringParams, setter: &ParamSetter, settings: &ChainSettings) {
    let exciter = &params.exciter;
    set(setter, &exciter.enabled, settings.exciter.is_some());
    if let Some(proposed) = &settings.exciter {
        set(setter, &exciter.curve, exciter_curve(proposed.curve));
        for ((band, drive), mix) in exciter.bands.iter().zip(proposed.drives_db).zip(proposed.mixes) {
            set(setter, &band.drive, drive);
            set(setter, &band.mix, mix * 100.0);
        }
    }
}

/// Imager widths scaled by the Width macro, and the mono-bass frequency.
fn write_imager(params: &MasteringParams, setter: &ParamSetter, settings: &ChainSettings, macros: Macros) {
    let imager = &params.imager;
    for (band, &width) in imager.bands.iter().zip(&settings.imager.widths) {
        let scaled = (1.0 + (width - 1.0) * macros.width).clamp(0.0, MAX_WIDTH);
        set(setter, &band.width, scaled * 100.0);
    }
    set(setter, &imager.mono_bass, settings.imager.mono_bass_hz);
}

/// Maximizer drive and output gain, shifted by the Loudness macro.
fn write_maximizer(params: &MasteringParams, setter: &ParamSetter, settings: &ChainSettings, macros: Macros) {
    let maximizer = &settings.maximizer;
    set(setter, &params.maximizer_character, maximizer_character(maximizer.character));
    set(setter, &params.maximizer_ceiling, maximizer.ceiling_db);
    // ponytail: the Loudness macro shifts gain dB-for-dB, which overshoots a little once the
    // limiter is working hard. Upgrade path: re-run the loudness simulation for the new target.
    let turned_down = maximizer.drive_db == 0.0 && settings.output_gain_db < 0.0;
    if turned_down {
        set(setter, &params.maximizer_gain, 0.0);
        set(setter, &params.output_gain, db_to_gain_f32((settings.output_gain_db + macros.loudness_lu).min(0.0)));
    } else {
        set(setter, &params.maximizer_gain, (maximizer.drive_db + macros.loudness_lu).clamp(0.0, MAX_DRIVE_DB));
        set(setter, &params.output_gain, db_to_gain_f32(settings.output_gain_db));
    }
}


fn eq_shape(shape: BandShape) -> EqShape {
    match shape {
        BandShape::LowCut => EqShape::LowCut,
        BandShape::LowShelf => EqShape::LowShelf,
        BandShape::Bell => EqShape::Bell,
        BandShape::HighShelf => EqShape::HighShelf,
        BandShape::HighCut => EqShape::HighCut,
    }
}

fn exciter_curve(curve: Curve) -> ExciterCurve {
    match curve {
        Curve::Tube => ExciterCurve::Tube,
        Curve::Tape => ExciterCurve::Tape,
        Curve::Soft => ExciterCurve::Soft,
    }
}

fn maximizer_character(character: Character) -> MaximizerCharacter {
    match character {
        Character::Transparent => MaximizerCharacter::Transparent,
        Character::Punchy => MaximizerCharacter::Punchy,
        Character::Warm => MaximizerCharacter::Warm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_only_never_applies_by_itself() {
        for (new_result, macros_moved) in [(true, false), (false, true), (true, true), (false, false)] {
            assert!(!applies_automatically(AssistantMode::SuggestOnly, new_result, macros_moved));
        }
        assert!(applies_automatically(AssistantMode::SetThenTweak, true, false));
        assert!(applies_automatically(AssistantMode::SetThenTweak, false, true));
        assert!(!applies_automatically(AssistantMode::SetThenTweak, false, false));
    }
}
