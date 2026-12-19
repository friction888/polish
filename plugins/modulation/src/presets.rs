//! Built-in presets, one module each, every number from RESEARCH.md. Rates come from the units named;
//! depths are solved for the wobble in the name (see `measure`). Output trims are measured on pink noise
//! so every preset leaves within ±1 dB of its input (`presets_are_level_matched`).

use crate::dsp::{ChorusSettings, FlangerSettings, PhaserSettings, Settings, Stages};

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub group: &'static str,
    pub name: &'static str,
    pub settings: Settings,
}

const PHASER_OFF: PhaserSettings = PhaserSettings { enabled: false, ..PHASER };
const FLANGER_OFF: FlangerSettings = FlangerSettings { enabled: false, ..FLANGER };
const CHORUS_OFF: ChorusSettings = ChorusSettings { enabled: false, ..CHORUS };

/// The defaults (RESEARCH.md), written out because `Default` isn't `const`.
const PHASER: PhaserSettings = PhaserSettings { enabled: true, rate_hz: 0.78, centre_hz: 670.0, depth_octaves: 2.0, feedback: 0.0, stages: Stages::Four, spread_degrees: 90.0, mix: 0.5 };
const FLANGER: FlangerSettings = FlangerSettings { enabled: true, rate_hz: 0.2, delay_ms: 1.0, depth_ms: 7.4, feedback: -0.71, spread_degrees: 0.0, mix: 0.5 };
const CHORUS: ChorusSettings = ChorusSettings { enabled: true, rate_hz: 0.5, delay_ms: 7.0, depth_ms: 1.47, spread_degrees: 90.0, mix: 0.39 };

const fn phaser(settings: PhaserSettings, output_db: f64) -> Settings {
    Settings { phaser: settings, flanger: FLANGER_OFF, chorus: CHORUS_OFF, output_db }
}

const fn flanger(settings: FlangerSettings, output_db: f64) -> Settings {
    Settings { phaser: PHASER_OFF, flanger: settings, chorus: CHORUS_OFF, output_db }
}

const fn chorus(settings: ChorusSettings, output_db: f64) -> Settings {
    Settings { phaser: PHASER_OFF, flanger: FLANGER_OFF, chorus: settings, output_db }
}

pub const BUILT_IN: [Preset; 10] = [
    // Default: ±8 ¢ at 0.5 Hz (Juno mode I), Dattorro's industry-chorus mix.
    Preset { group: "Chorus", name: "Chorus — clear", settings: chorus(CHORUS, 0.0) },
    // Doubling: Dattorro's 20 ms centre, ±4 ¢ (the low end of the 5–10 ¢ doubling range, under it), equal mix.
    Preset { group: "Chorus", name: "Chorus — double", settings: chorus(ChorusSettings { rate_hz: 0.3, delay_ms: 20.0, depth_ms: 1.22, spread_degrees: 180.0, mix: 0.5, ..CHORUS }, 0.0) },
    // Juno mode II rate 0.83 Hz at ±13 ¢, Dattorro's white-chorus wobble, wet over dry 1 : 0.7071.
    Preset { group: "Chorus", name: "Chorus — wide", settings: chorus(ChorusSettings { rate_hz: 0.83, delay_ms: 9.0, depth_ms: 1.44, mix: 0.61, ..CHORUS }, 0.0) },
    // Dattorro's vibrato: wet only, short delay; 5.5 Hz and ±50 ¢, half a singer's vibrato.
    Preset { group: "Chorus", name: "Vibrato", settings: chorus(ChorusSettings { rate_hz: 5.5, delay_ms: 3.0, depth_ms: 0.85, spread_degrees: 0.0, mix: 1.0, ..CHORUS }, 0.0) },
    // Default: Dattorro's flanger (feedback −0.71, equal mix), 1–8.4 ms at 0.2 Hz, ±8 ¢.
    Preset { group: "Flanger", name: "Flanger — classic", settings: flanger(FLANGER, -1.5) },
    // Jet: deeper troughs from feedback −0.9 (25.6 dB peak/notch), a slower 0.16 Hz sweep to 10 ms, ±7.8 ¢.
    Preset { group: "Flanger", name: "Flanger — jet", settings: flanger(FlangerSettings { rate_hz: 0.16, depth_ms: 9.0, feedback: -0.9, ..FLANGER }, -4.1) },
    // Subtle: no feedback, a quarter-wet mix, the classic sweep.
    Preset { group: "Flanger", name: "Flanger — subtle", settings: flanger(FlangerSettings { feedback: 0.0, mix: 0.3, ..FLANGER }, 0.0) },
    // Default: 4 stages like the Phase 90, its two-octave sweep, ±8 ¢.
    Preset { group: "Phaser", name: "Phaser — four stage", settings: phaser(PHASER, -1.5) },
    // Six stages (Phase 100, Bi-Phase): three notches, a slower 0.5 Hz.
    Preset { group: "Phaser", name: "Phaser — six stage", settings: phaser(PhaserSettings { rate_hz: 0.5, stages: Stages::Six, ..PHASER }, -1.2) },
    // Uni-Vibe listening-test speed 5 Hz with resonance; reads "vibrato".
    Preset { group: "Phaser", name: "Phaser — vibe", settings: phaser(PhaserSettings { rate_hz: 5.0, depth_octaves: 1.5, feedback: 0.3, ..PHASER }, -2.3) },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::Verdict;
    use crate::dsp::Engine;
    use crate::dsp::measure::{self, MEASURE_RATE, pink_noise};

    const LEVEL_TOLERANCE_DB: f64 = 1.0;

    fn level_change_db(settings: &Settings) -> f64 {
        let noise = pink_noise((4.0 * MEASURE_RATE) as usize);
        let mut engine = Engine::new(MEASURE_RATE);
        let skip = (0.5 * MEASURE_RATE) as usize;
        let (mut input, mut output) = (0.0, 0.0);
        for (n, &x) in noise.iter().enumerate() {
            let [left, right] = engine.process([x, x], settings);
            if n >= skip {
                input += 2.0 * x * x;
                output += left * left + right * right;
            }
        }
        10.0 * (output / input).log10()
    }

    #[test]
    fn presets_are_level_matched() {
        let changes: Vec<(&str, f64)> = BUILT_IN.iter().map(|preset| (preset.name, level_change_db(&preset.settings))).collect();
        for (name, change) in &changes {
            println!("{name:<22} {change:+.2} dB");
        }
        assert!(changes.iter().all(|(_, change)| change.abs() <= LEVEL_TOLERANCE_DB), "{changes:?}");
    }

    /// Each preset's wobble lands in the band its comment promises.
    #[test]
    fn presets_wobble_as_named() {
        let expected = [Verdict::Clear, Verdict::Subtle, Verdict::Clear, Verdict::Vibrato, Verdict::Clear, Verdict::Clear, Verdict::Clear, Verdict::Clear, Verdict::Clear, Verdict::Vibrato];
        for (preset, verdict) in BUILT_IN.iter().zip(expected) {
            let wobble = measure::wobble(&preset.settings).unwrap();
            println!("{:<22} ±{:.1} ¢", preset.name, wobble.cents);
            assert_eq!(Verdict::of(&wobble), verdict, "{}: ±{:.1} ¢", preset.name, wobble.cents);
        }
        assert_eq!(BUILT_IN[0].settings, Settings::default());
    }
}
