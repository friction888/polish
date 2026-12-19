//! Built-in presets per source and space. Decay, pre-delay and damping come from the space data in
//! RESEARCH.md; Mix is solved per preset so its measured C50 lands on the preset's clarity target
//! (`print_presets` prints the solved mix; the test keeps each preset within 1 dB, one C50 JND).

use crate::dsp::{Settings, Space};

/// Clarity targets (C50, dB) by how the preset is meant to sit (RESEARCH.md readout bands).
const SUBTLE_DB: f64 = 12.0;
const CLEAR_DB: f64 = 6.0;
const SPACIOUS_DB: f64 = 2.0;

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub name: &'static str,
    pub group: &'static str,
    pub settings: Settings,
    pub target_c50_db: f64,
}

/// Settings in the order a preset table reads; width stays at 100 %.
#[allow(clippy::too_many_arguments)]
const fn patch(space: Space, pre_delay_ms: f64, decay_s: f64, damping: f64, size: f64, low_cut_hz: f64, high_cut_hz: f64, mix: f64) -> Settings {
    Settings { space, pre_delay_ms, decay_s, damping, size, low_cut_hz, high_cut_hz, width: 1.0, mix }
}

const fn preset(name: &'static str, group: &'static str, target_c50_db: f64, settings: Settings) -> Preset {
    Preset { name, group, settings, target_c50_db }
}

use Space::{Hall, Plate, Room};

pub const BUILT_IN: [Preset; 14] = [
    // Vocals: pre-delay 10–40 ms keeps the words ahead of the tail.
    preset("Vocal plate", "Vocal", CLEAR_DB, patch(Plate, 30.0, 1.6, 0.25, 0.5, 200.0, 8_000.0, 0.30)),
    preset("Ballad hall", "Vocal", CLEAR_DB, patch(Hall, 40.0, 2.2, 0.3, 0.6, 200.0, 7_000.0, 0.28)),
    preset("Vocal room", "Vocal", CLEAR_DB, patch(Room, 10.0, 0.6, 0.4, 0.4, 200.0, 9_000.0, 0.34)),
    // Drums.
    preset("Snare plate", "Drums", CLEAR_DB, patch(Plate, 5.0, 1.2, 0.2, 0.4, 200.0, 10_000.0, 0.32)),
    preset("Drum room", "Drums", CLEAR_DB, patch(Room, 0.0, 0.5, 0.4, 0.5, 100.0, 10_000.0, 0.37)),
    preset("Big drum hall", "Drums", CLEAR_DB, patch(Hall, 10.0, 1.8, 0.4, 0.6, 150.0, 8_000.0, 0.30)),
    // Guitar.
    preset("Guitar room", "Guitar", CLEAR_DB, patch(Room, 15.0, 0.8, 0.35, 0.5, 150.0, 8_000.0, 0.32)),
    preset("Ambient guitar", "Guitar", SPACIOUS_DB, patch(Hall, 25.0, 3.5, 0.3, 0.8, 200.0, 7_000.0, 0.42)),
    // Keys: Beranek's concert and chamber halls.
    preset("Concert hall", "Keys", SPACIOUS_DB, patch(Hall, 20.0, 2.0, 0.3, 0.6, 100.0, 9_000.0, 0.42)),
    preset("Chamber hall", "Keys", CLEAR_DB, patch(Hall, 15.0, 1.5, 0.3, 0.3, 100.0, 9_000.0, 0.29)),
    preset("Long plate", "Keys", SPACIOUS_DB, patch(Plate, 20.0, 3.0, 0.2, 0.7, 150.0, 8_000.0, 0.43)),
    // Mix bus: a short room just ties the parts together.
    preset("Mix glue room", "Mix bus", SUBTLE_DB, patch(Room, 0.0, 0.4, 0.4, 0.4, 200.0, 8_000.0, 0.21)),
    preset("Mix ambience", "Mix bus", SUBTLE_DB, patch(Hall, 10.0, 1.2, 0.4, 0.3, 200.0, 8_000.0, 0.16)),
    // Large church, 3–8 s.
    preset("Cathedral", "Spaces", SPACIOUS_DB, patch(Hall, 40.0, 6.0, 0.5, 1.0, 150.0, 6_000.0, 0.41)),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::measure;

    const RATE: f64 = 48_000.0;
    /// One C50 JND (ISO 3382-1).
    const TOLERANCE_DB: f64 = 1.0;

    #[test]
    fn presets_hit_their_clarity_targets() {
        for preset in BUILT_IN {
            let c50 = measure::c50_db(&preset.settings, RATE);
            assert!((c50 - preset.target_c50_db).abs() < TOLERANCE_DB, "{}: C50 {c50:.1} dB, target {} dB", preset.name, preset.target_c50_db);
        }
    }

    #[test]
    fn default_settings_read_clear() {
        let c50 = measure::c50_db(&Settings::default(), RATE);
        assert!((3.0..=10.0).contains(&c50), "default C50 {c50:.1} dB");
    }

    /// For RESEARCH.md: the mix that hits each target, and the measured T30. Run with
    /// `cargo test -p polish-reverb --release -- --ignored --nocapture print_presets`.
    #[test]
    #[ignore]
    fn print_presets() {
        for preset in BUILT_IN {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..14 {
                let mix = 0.5 * (low + high);
                let c50 = measure::c50_db(&Settings { mix, ..preset.settings }, RATE);
                if c50 > preset.target_c50_db { low = mix } else { high = mix }
            }
            let wet = Settings { mix: 1.0, ..preset.settings };
            let t30 = measure::t30_mid(&wet, RATE);
            let c50 = measure::c50_db(&preset.settings, RATE);
            println!(
                "{:<16} mix for target {:.3} · set mix {:.2} → C50 {c50:+.1} dB · T30 mid {t30:.2} s (set {:.2} s)",
                preset.name,
                0.5 * (low + high),
                preset.settings.mix,
                preset.settings.decay_s
            );
        }
        println!("Default C50 {:+.1} dB", measure::c50_db(&Settings::default(), RATE));
    }
}
