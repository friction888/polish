//! Writes the spectral and character modules' settings (from the assistant or a preset) into the plugin's parameters.
//! `None` switches a module off and leaves its knobs where they are.

use polish_ui::editor::set;
use crate::character_params::{
    BassControlParams, CharacterParams, HighAttenFrequency, HighBoostFrequency, ImpactParams, LowEndFocusParams,
    LowFrequency, TapeParams, TapeSpeedParam, TimingParam, VintageCompParams, VintageEqParams, VintageLimiterParams,
};
use crate::spectral_params::{AdaptiveBalanceParams, ResonanceTamerParams, SpectralParams, SpectralShaperParams};
use nice_plug::prelude::*;
use polish_dsp::character::{
    BassControlSettings, CharacterSettings, ImpactSettings, LowEndFocusSettings, TapeSettings, TapeSpeed,
    VintageCompSettings, VintageEqSettings, VintageLimiterSettings, VintageTiming, vintage_eq,
};
use polish_dsp::spectral::{AdaptiveBalanceSettings, ResonanceTamerSettings, SpectralSettings, SpectralShaperSettings};

/// Which spectral and character modules a write may change.
#[derive(Clone, Copy)]
pub struct ModuleScope {
    /// Resonance tamer and bass harmonics (the assistant's "tone" switch).
    pub tone: bool,
    /// Low-end focus and Impact (the assistant's "dynamics" switch).
    pub punch: bool,
    /// Colour and slow-tone modules: Vintage, Tape, Spectral shaper, Tonal balance. Presets only.
    pub colour: bool,
}

pub fn write(spectral: &SpectralParams, character: &CharacterParams, setter: &ParamSetter, settings: (&SpectralSettings, &CharacterSettings), scope: ModuleScope) {
    let (s, c) = settings;
    if scope.tone {
        resonance_tamer(&spectral.resonance_tamer, setter, s.resonance_tamer.as_ref());
        bass_control(&character.bass_control, setter, c.bass_control.as_ref());
    }
    if scope.punch {
        low_end_focus(&character.low_end_focus, setter, c.low_end_focus.as_ref());
        impact(&character.impact, setter, c.impact.as_ref());
    }
    if scope.colour {
        shaper(&spectral.shaper, setter, s.shaper.as_ref());
        adaptive(&spectral.adaptive, setter, s.adaptive.as_ref());
        vintage_eq(&character.vintage_eq, setter, c.vintage_eq.as_ref());
        vintage_comp(&character.vintage_comp, setter, c.vintage_comp.as_ref());
        tape(&character.tape, setter, c.tape.as_ref());
        vintage_limiter(&character.vintage_limiter, setter, c.vintage_limiter.as_ref());
    }
}

/// Switches the module and, when on, lets `values` set its knobs.
fn module<T>(setter: &ParamSetter, enabled: &BoolParam, settings: Option<&T>, values: impl FnOnce(&T)) {
    set(setter, enabled, settings.is_some());
    if let Some(settings) = settings {
        values(settings);
    }
}

fn nearest(table: &[f32], value: f32) -> usize {
    (0..table.len()).min_by(|&a, &b| (table[a] - value).abs().total_cmp(&(table[b] - value).abs())).unwrap_or(0)
}

fn resonance_tamer(p: &ResonanceTamerParams, setter: &ParamSetter, s: Option<&ResonanceTamerSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.depth, s.depth * 100.0);
        set(setter, &p.selectivity, s.selectivity_db);
        set(setter, &p.low, s.low_hz);
        set(setter, &p.high, s.high_hz);
        set(setter, &p.speed, s.speed);
        set(setter, &p.delta, s.delta);
    });
}

fn shaper(p: &SpectralShaperParams, setter: &ParamSetter, s: Option<&SpectralShaperSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.amount, s.amount * 100.0);
        set(setter, &p.tilt, s.tilt_db_per_octave);
        set(setter, &p.low, s.low_hz);
    });
}

fn adaptive(p: &AdaptiveBalanceParams, setter: &ParamSetter, s: Option<&AdaptiveBalanceSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.genre, crate::assistant_params::GenreParam::from_genre(s.genre));
        set(setter, &p.amount, s.amount * 100.0);
    });
}

fn vintage_eq(p: &VintageEqParams, setter: &ParamSetter, s: Option<&VintageEqSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.low_frequency, LowFrequency::from_index(nearest(&vintage_eq::LOW_FREQUENCIES_HZ, s.low_frequency_hz)));
        set(setter, &p.low_boost, s.low_boost_db);
        set(setter, &p.low_atten, s.low_atten_db);
        let high = nearest(&vintage_eq::HIGH_BOOST_FREQUENCIES_HZ, s.high_boost_frequency_hz);
        set(setter, &p.high_boost_frequency, HighBoostFrequency::from_index(high));
        set(setter, &p.high_boost, s.high_boost_db);
        set(setter, &p.high_bandwidth, s.high_bandwidth_q);
        let atten = nearest(&vintage_eq::HIGH_ATTEN_FREQUENCIES_HZ, s.high_atten_frequency_hz);
        set(setter, &p.high_atten_frequency, HighAttenFrequency::from_index(atten));
        set(setter, &p.high_atten, s.high_atten_db);
    });
}

fn vintage_comp(p: &VintageCompParams, setter: &ParamSetter, s: Option<&VintageCompSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.peak_reduction, s.peak_reduction);
        set(setter, &p.gain, s.gain_db);
        set(setter, &p.limit, s.limit);
        set(setter, &p.mix, s.mix * 100.0);
    });
}

fn impact(p: &ImpactParams, setter: &ParamSetter, s: Option<&ImpactSettings>) {
    module(setter, &p.enabled, s, |s| {
        for (band, amount) in p.bands.iter().zip(s.amounts) {
            set(setter, &band.amount, amount * 100.0);
        }
    });
}

fn low_end_focus(p: &LowEndFocusParams, setter: &ParamSetter, s: Option<&LowEndFocusSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.cutoff, s.cutoff_hz);
        set(setter, &p.contrast, s.contrast * 100.0);
        set(setter, &p.gain, s.gain_db);
    });
}

fn bass_control(p: &BassControlParams, setter: &ParamSetter, s: Option<&BassControlSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.frequency, s.frequency_hz);
        set(setter, &p.shelf, s.shelf_db);
        set(setter, &p.tighten, s.tighten * 100.0);
        set(setter, &p.harmonics, s.harmonics * 100.0);
        set(setter, &p.harmonics_source, s.harmonics_source_hz);
    });
}

fn tape(p: &TapeParams, setter: &ParamSetter, s: Option<&TapeSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.drive, s.drive_db);
        set(setter, &p.speed, match s.speed {
            TapeSpeed::Ips7_5 => TapeSpeedParam::Ips7_5,
            TapeSpeed::Ips15 => TapeSpeedParam::Ips15,
            TapeSpeed::Ips30 => TapeSpeedParam::Ips30,
        });
        set(setter, &p.color, s.color * 100.0);
        set(setter, &p.mix, s.mix * 100.0);
    });
}

fn vintage_limiter(p: &VintageLimiterParams, setter: &ParamSetter, s: Option<&VintageLimiterSettings>) {
    module(setter, &p.enabled, s, |s| {
        set(setter, &p.input, s.input_db);
        set(setter, &p.threshold, s.threshold_db);
        set(setter, &p.timing, match s.timing {
            VintageTiming::Fast => TimingParam::Fast,
            VintageTiming::Medium => TimingParam::Medium,
            VintageTiming::Slow => TimingParam::Slow,
            VintageTiming::Auto => TimingParam::Auto,
        });
        set(setter, &p.tube, s.tube * 100.0);
        set(setter, &p.output, s.output_db);
    });
}
