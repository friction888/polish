//! Built-in starting points per instrument (RESEARCH.md "Per-instrument") and the user's own presets,
//! saved as JSON in `~/.local/share/polish/eq/presets/`.

use polish_ui::editor::set;
use crate::assistant::Suggestion;
use crate::filters::{BandType, Placement, Slope};
use crate::params::{AssistantMode, BandParams, DEFAULT_Q, DEFAULT_RANGE_DB, DEFAULT_THRESHOLD_DB, EqParams, default_frequency};
use nice_plug::prelude::*;

/// High-pass corner as a fraction of the instrument's lowest fundamental: a 12 dB/oct Butterworth is
/// then only −0.8 dB at that fundamental.
const HIGH_PASS_FRACTION: f32 = 2.0 / 3.0;
const LOWEST_HZ: f32 = 20.0;
/// Sibilance band for the vocal de-esser (fricative /s/ energy 4–10 kHz).
const SIBILANCE_HZ: f32 = 6_500.0;
const SIBILANCE_Q: f32 = 2.0;
/// Within Polish Mastering's 6 dB resonance cap.
const DE_ESS_RANGE_DB: f32 = -6.0;
const DE_ESS_THRESHOLD_DB: f32 = -30.0;

/// One band of a preset.
#[derive(Clone, Copy, Debug)]
pub struct BandSpec {
    pub band_type: BandType,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
    pub slope: Slope,
    /// (threshold, range) for a dynamic band.
    pub dynamics: Option<(f32, f32)>,
}

impl BandSpec {
    fn high_pass_below(lowest_fundamental_hz: f32) -> Self {
        Self {
            band_type: BandType::LowCut,
            frequency_hz: (lowest_fundamental_hz * HIGH_PASS_FRACTION).max(LOWEST_HZ),
            gain_db: 0.0,
            q: DEFAULT_Q,
            slope: Slope::Twelve,
            dynamics: None,
        }
    }

    fn de_esser() -> Self {
        Self {
            band_type: BandType::Bell,
            frequency_hz: SIBILANCE_HZ,
            gain_db: 0.0,
            q: SIBILANCE_Q,
            slope: Slope::Twelve,
            dynamics: Some((DE_ESS_THRESHOLD_DB, DE_ESS_RANGE_DB)),
        }
    }

    pub fn from_suggestion(suggestion: &Suggestion) -> Self {
        Self {
            band_type: BandType::Bell,
            frequency_hz: suggestion.frequency_hz,
            gain_db: suggestion.gain_db,
            q: suggestion.q,
            slope: Slope::Twelve,
            dynamics: None,
        }
    }
}

pub struct BuiltIn {
    pub name: &'static str,
    pub bands: Vec<BandSpec>,
}

/// Lowest fundamentals (A4 = 440 Hz): E1 bass, E2 guitar and low voice, F3 high voice; kick and
/// snare from drum acoustics.
pub fn built_in() -> Vec<BuiltIn> {
    let high_pass = |name, lowest_hz| BuiltIn { name, bands: vec![BandSpec::high_pass_below(lowest_hz)] };
    vec![
        BuiltIn { name: "Clean slate", bands: Vec::new() },
        BuiltIn { name: "Vocal, low voice", bands: vec![BandSpec::high_pass_below(82.4), BandSpec::de_esser()] },
        BuiltIn { name: "Vocal, high voice", bands: vec![BandSpec::high_pass_below(174.6), BandSpec::de_esser()] },
        high_pass("Electric guitar", 82.4),
        high_pass("Acoustic guitar", 82.4),
        high_pass("Bass", 41.2),
        high_pass("Kick", 40.0),
        high_pass("Snare", 150.0),
        high_pass("Piano", 27.5),
    ]
}

/// Turns `band` into `spec` (and switches it on).
pub fn write_band(setter: &ParamSetter, band: &BandParams, spec: &BandSpec) {
    set(setter, &band.band_type, spec.band_type);
    set(setter, &band.frequency, spec.frequency_hz);
    set(setter, &band.gain, spec.gain_db);
    set(setter, &band.q, spec.q);
    set(setter, &band.slope, spec.slope);
    set(setter, &band.placement, Placement::Stereo);
    set(setter, &band.dynamic, spec.dynamics.is_some());
    let (threshold, range) = spec.dynamics.unwrap_or((DEFAULT_THRESHOLD_DB, DEFAULT_RANGE_DB));
    set(setter, &band.threshold, threshold);
    set(setter, &band.range, range);
    set(setter, &band.enabled, true);
}

/// Switches a band off and puts it back where it started.
pub fn clear_band(setter: &ParamSetter, band: &BandParams, index: usize) {
    set(setter, &band.enabled, false);
    set(setter, &band.band_type, BandType::Bell);
    set(setter, &band.frequency, default_frequency(index));
    set(setter, &band.gain, 0.0);
    set(setter, &band.q, DEFAULT_Q);
    set(setter, &band.slope, Slope::Twelve);
    set(setter, &band.dynamic, false);
    set(setter, &band.threshold, DEFAULT_THRESHOLD_DB);
    set(setter, &band.range, DEFAULT_RANGE_DB);
    set(setter, &band.placement, Placement::Stereo);
}

pub fn first_free_band(params: &EqParams) -> Option<usize> {
    params.bands.iter().position(|band| !band.enabled.value())
}

/// Free bands paired with the suggestions they will hold, in order; extra suggestions are dropped.
pub fn planned_bands(params: &EqParams, found: &[Suggestion]) -> Vec<(usize, BandSpec)> {
    let free = params.bands.iter().enumerate().filter(|(_, band)| !band.enabled.value()).map(|(index, _)| index);
    free.zip(found).map(|(index, suggestion)| (index, BandSpec::from_suggestion(suggestion))).collect()
}

/// Bands to add without asking: every suggestion in Apply mode, none in Suggest mode.
pub fn automatic_bands(params: &EqParams, found: &[Suggestion]) -> Vec<(usize, BandSpec)> {
    match params.assistant_mode.value() {
        AssistantMode::Apply => planned_bands(params, found),
        AssistantMode::Suggest => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_passes_leave_the_lowest_note_within_a_decibel() {
        use crate::filters::{BandDesign, BandFilter};
        for (lowest_hz, preset) in [(82.4, "Electric guitar"), (41.2, "Bass"), (150.0, "Snare")] {
            let spec = built_in().into_iter().find(|p| p.name == preset).unwrap().bands[0];
            let design = BandDesign {
                enabled: true,
                band_type: spec.band_type,
                frequency_hz: spec.frequency_hz,
                gain_db: 0.0,
                q: spec.q,
                slope: spec.slope,
                placement: Placement::Stereo,
            };
            let at_fundamental = BandFilter::design(&design, 48_000.0).magnitude_db(lowest_hz, 48_000.0);
            assert!(at_fundamental > -1.0, "{preset}: {at_fundamental} dB");
        }
    }

    #[test]
    fn apply_mode_adds_every_suggestion_and_suggest_mode_adds_none() {
        use crate::assistant::Reason;
        let found = [
            Suggestion { reason: Reason::Resonance, frequency_hz: 2_500.0, gain_db: -2.0, q: 8.0 },
            Suggestion { reason: Reason::Clash, frequency_hz: 200.0, gain_db: -3.0, q: 1.4 },
        ];
        let params = EqParams::default();
        assert_eq!(params.assistant_mode.value(), AssistantMode::Suggest, "Suggest is the default");
        assert!(automatic_bands(&params, &found).is_empty());

        // As the host would set them: band 1 already in use, the assistant switched to Apply.
        // Safety: the pointers come from `params`, which outlives these calls.
        unsafe {
            params.bands[0].enabled.as_ptr()._internal_set_normalized_value(1.0);
            params.assistant_mode.as_ptr()._internal_set_normalized_value(1.0);
        }
        let added = automatic_bands(&params, &found);
        let slots: Vec<usize> = added.iter().map(|(index, _)| *index).collect();
        assert_eq!(slots, [1, 2], "free bands only, in order");
        assert_eq!(added[0].1.frequency_hz, 2_500.0);
        assert_eq!(added[1].1.gain_db, -3.0);
    }
}
