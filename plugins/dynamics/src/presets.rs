//! Built-in presets per source. Times follow each style's spec (RESEARCH.md "Compressor"); thresholds
//! assume a track near −18 dBFS RMS (the assistant fits them to the real take). Auto makeup keeps the
//! compressor level-matched; the transient shaper's Output trim is measured per preset so the test drum
//! loop leaves within ±1.5 dB of its input (`print_preset_levels`).

use crate::assistant::Source;
use crate::dsp::compressor::SIDECHAIN_OFF_HZ;
use crate::dsp::gate::{KEY_HIGH_PASS_OFF_HZ, KEY_LOW_PASS_OFF_HZ};
use crate::dsp::{CompressorSettings, GateSettings, Settings, ShaperSettings, Style};

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub name: &'static str,
    pub source: Source,
    pub settings: Settings,
}

const GATE_OFF: GateSettings = gate(false, -40.0, 40.0, 50.0, 150.0, KEY_HIGH_PASS_OFF_HZ, KEY_LOW_PASS_OFF_HZ);
const SHAPER_OFF: ShaperSettings = shaper(false, 0.0, 0.0);
const COMPRESSOR_OFF: CompressorSettings = CompressorSettings { enabled: false, ..comp(Style::Clean, -20.0, 3.0, 10.0, 150.0) };
/// Bus compressors listen above the kick and bass (practice 60–150 Hz).
const BUS_SIDECHAIN_HZ: f64 = 90.0;

const fn gate(enabled: bool, threshold_db: f64, range_db: f64, hold_ms: f64, release_ms: f64, key_high_pass_hz: f64, key_low_pass_hz: f64) -> GateSettings {
    GateSettings { enabled, threshold_db, range_db, attack_ms: 0.5, hold_ms, release_ms, key_high_pass_hz, key_low_pass_hz, external: false }
}

const fn shaper(enabled: bool, attack_db: f64, sustain_db: f64) -> ShaperSettings {
    ShaperSettings { enabled, attack_db, sustain_db, output_db: 0.0 }
}

const fn comp(style: Style, threshold_db: f64, ratio: f64, attack_ms: f64, release_ms: f64) -> CompressorSettings {
    CompressorSettings {
        enabled: true,
        style,
        threshold_db,
        ratio,
        attack_ms,
        release_ms,
        makeup_db: 0.0,
        auto_makeup: true,
        mix: 1.0,
        external: false,
        sidechain_hz: SIDECHAIN_OFF_HZ,
    }
}

const fn patch(gate: GateSettings, shaper: ShaperSettings, compressor: CompressorSettings, output_db: f64) -> Settings {
    Settings { gate, shaper, compressor, output_db }
}

pub const BUILT_IN: [Preset; 15] = [
    // Drums: gate the bleed, shape the hit, then compress (FET catches peaks at its slowest attack, 0.8 ms).
    Preset {
        name: "Kick — tight",
        source: Source::Drums,
        settings: patch(gate(true, -35.0, 30.0, 50.0, 120.0, KEY_HIGH_PASS_OFF_HZ, 2_000.0), ShaperSettings { output_db: -1.3, ..shaper(true, 4.0, -4.0) }, comp(Style::Fet, -18.0, 4.0, 0.8, 100.0), 0.0),
    },
    Preset {
        name: "Snare — crack",
        source: Source::Drums,
        settings: patch(gate(true, -30.0, 25.0, 80.0, 150.0, 150.0, KEY_LOW_PASS_OFF_HZ), ShaperSettings { output_db: -2.4, ..shaper(true, 5.0, 0.0) }, comp(Style::Clean, -20.0, 4.0, 5.0, 120.0), 0.0),
    },
    Preset {
        name: "Toms — clean",
        source: Source::Drums,
        settings: patch(gate(true, -35.0, 30.0, 150.0, 300.0, 60.0, KEY_LOW_PASS_OFF_HZ), ShaperSettings { output_db: -1.4, ..shaper(true, 3.0, 0.0) }, comp(Style::Clean, -20.0, 3.0, 10.0, 200.0), 0.0),
    },
    Preset {
        name: "Room — parallel crush",
        source: Source::Drums,
        settings: patch(GATE_OFF, SHAPER_OFF, CompressorSettings { mix: 0.5, ..comp(Style::Fet, -30.0, 12.0, 0.2, 100.0) }, 0.0),
    },
    Preset {
        name: "Drum bus glue",
        source: Source::Drums,
        settings: patch(GATE_OFF, SHAPER_OFF, CompressorSettings { sidechain_hz: BUS_SIDECHAIN_HZ, ..comp(Style::Clean, -16.0, 4.0, 10.0, 300.0) }, 0.0),
    },
    Preset { name: "Drum attack only", source: Source::Drums, settings: patch(GATE_OFF, ShaperSettings { output_db: -3.2, ..shaper(true, 6.0, 0.0) }, COMPRESSOR_OFF, 0.0) },
    Preset { name: "Less room (shorter tails)", source: Source::Drums, settings: patch(GATE_OFF, shaper(true, 0.0, -6.0), COMPRESSOR_OFF, 0.0) },
    // Bass and vocals: the opto's 10 ms / 60 ms + slow tail evens notes out; FET for an upfront sound.
    Preset { name: "Bass — even", source: Source::Bass, settings: patch(GATE_OFF, SHAPER_OFF, comp(Style::Opto, -24.0, 3.0, 10.0, 60.0), 0.0) },
    Preset { name: "Bass — punchy", source: Source::Bass, settings: patch(GATE_OFF, SHAPER_OFF, comp(Style::Fet, -22.0, 4.0, 0.4, 200.0), 0.0) },
    Preset { name: "Vocal — smooth", source: Source::Vocal, settings: patch(GATE_OFF, SHAPER_OFF, comp(Style::Opto, -24.0, 3.0, 10.0, 60.0), 0.0) },
    Preset { name: "Vocal — upfront", source: Source::Vocal, settings: patch(GATE_OFF, SHAPER_OFF, comp(Style::Fet, -22.0, 4.0, 0.4, 100.0), 0.0) },
    Preset { name: "Acoustic guitar", source: Source::Instrument, settings: patch(GATE_OFF, SHAPER_OFF, comp(Style::Opto, -22.0, 3.0, 10.0, 60.0), 0.0) },
    // Bus: gentle ratio, slow attack, sidechain above the low end (1–3 dB GR, master_me).
    Preset {
        name: "Mix bus glue",
        source: Source::Bus,
        settings: patch(GATE_OFF, SHAPER_OFF, CompressorSettings { sidechain_hz: BUS_SIDECHAIN_HZ, ..comp(Style::Clean, -14.0, 2.0, 30.0, 300.0) }, 0.0),
    },
    Preset {
        name: "Mix bus vari-mu",
        source: Source::Bus,
        settings: patch(GATE_OFF, SHAPER_OFF, CompressorSettings { sidechain_hz: BUS_SIDECHAIN_HZ, ..comp(Style::VariMu, -16.0, 1.5, 0.4, 800.0) }, 0.0),
    },
    // Ducking: the sidechain input (e.g. the kick or a voice) pushes this track down.
    Preset {
        name: "Duck under sidechain",
        source: Source::Instrument,
        settings: patch(GATE_OFF, SHAPER_OFF, CompressorSettings { external: true, auto_makeup: false, ..comp(Style::Clean, -30.0, 4.0, 1.0, 200.0) }, 0.0),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signals::{RATE, hits, rms_db};
    use crate::dsp::{Engine, Frame};

    /// Drum loop near −18 dBFS RMS: hits every 0.5 s with bleed 40 dB under them.
    fn drum_loop() -> Vec<Frame> {
        let bleed = hits(200, 2_400, 300.0, 0.004);
        hits(20, 24_000, 3_000.0, 0.9).iter().zip(bleed).map(|(hit, bleed)| [hit[0] + bleed[0], hit[1] + bleed[1]]).collect()
    }

    fn level_change_db(settings: &Settings) -> f64 {
        let input = drum_loop();
        let mut engine = Engine::new(RATE);
        let output: Vec<Frame> = input.iter().map(|f| engine.process(*f, None, settings).0).collect();
        let settled = 6 * RATE as usize..;
        rms_db(&output[settled.clone()]) - rms_db(&input[settled])
    }

    #[test]
    #[ignore]
    fn print_preset_levels() {
        println!("loop {:.1} dBFS RMS", rms_db(&drum_loop()));
        for preset in BUILT_IN.iter().filter(|p| !p.settings.compressor.external) {
            println!("{:28} {:+.2} dB", preset.name, level_change_db(&preset.settings));
        }
    }

    #[test]
    fn presets_are_level_matched() {
        for preset in BUILT_IN.iter().filter(|p| !p.settings.compressor.external) {
            let change = level_change_db(&preset.settings);
            assert!(change.abs() <= 1.5, "{}: {change:+.2} dB", preset.name);
        }
    }
}
