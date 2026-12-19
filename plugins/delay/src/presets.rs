//! Built-in presets per source. Times, feedback and filters follow studio practice (RESEARCH.md "Presets");
//! the echo level is solved so each preset's measured C50 lands on `TARGET_C50_DB` (+9.5 dB: the top of
//! "clear", user 2026-11-21). `print_presets` prints the solved levels; the test keeps each within 0.5 dB of the target.
//! Send presets keep 0 dB: there the send fader sets the amount.

use crate::dsp::loop_tone::ToneSettings;
use crate::dsp::time::{Feel, Note, TimeSettings};
use crate::dsp::{Mode, Settings};

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub name: &'static str,
    pub group: &'static str,
    pub settings: Settings,
}

const fn synced(note: Note, feel: Feel) -> TimeSettings {
    TimeSettings { sync: true, note, feel, free_ms: 300.0 }
}

const fn free(ms: f64) -> TimeSettings {
    TimeSettings { sync: false, note: Note::Quarter, feel: Feel::Straight, free_ms: ms }
}

const fn tone(low_cut_hz: f64, high_cut_hz: f64, drive: f64) -> ToneSettings {
    ToneSettings { low_cut_hz, high_cut_hz, drive }
}

/// Settings in the order the GUI reads; duck threshold −30 dBFS (a track near −18 dBFS RMS), width 100 %.
#[allow(clippy::too_many_arguments)]
const fn patch(time: TimeSettings, feedback: f64, ping_pong: bool, tone: ToneSettings, wobble: f64, duck: f64, echo_level_db: f64, mode: Mode) -> Settings {
    Settings { time, feedback, ping_pong, width: 1.0, tone, wobble, duck, duck_threshold_db: -30.0, echo_level_db, mode }
}

const fn preset(name: &'static str, group: &'static str, settings: Settings) -> Preset {
    Preset { name, group, settings }
}

use Feel::{Dotted, Straight};
use Mode::{Insert, Send};
use Note::{Eighth, Quarter};

/// Wobble 15 % = 0.3 % pitch swing (just under audible), 25 % = 0.5 % (tape band); RESEARCH.md.
pub const BUILT_IN: [Preset; 9] = [
    // Vocals: slapback 60–180 ms, or a note value with the echoes ducked under the words.
    preset("Vocal slap", "Vocal", patch(free(110.0), 0.0, false, tone(200.0, 4_500.0, 0.0), 0.0, 0.0, -9.3, Insert)),
    preset("Vocal 1/4 ducked", "Vocal", patch(synced(Quarter, Straight), 0.25, false, tone(200.0, 4_500.0, 0.0), 0.0, 0.5, -9.6, Insert)),
    preset("Vocal dotted 1/8 ping-pong", "Vocal", patch(synced(Eighth, Dotted), 0.3, true, tone(200.0, 5_000.0, 0.0), 0.0, 0.5, -6.7, Insert)),
    // Guitar.
    preset("Guitar slapback (tape)", "Guitar", patch(free(120.0), 0.1, false, tone(150.0, 3_000.0, 0.3), 0.15, 0.0, -9.2, Insert)),
    preset("Guitar dotted 1/8", "Guitar", patch(synced(Eighth, Dotted), 0.45, false, tone(250.0, 5_000.0, 0.0), 0.1, 0.0, -10.2, Insert)),
    // Keys and synths.
    preset("Ping-pong 1/8", "Keys", patch(synced(Eighth, Straight), 0.35, true, tone(200.0, 6_000.0, 0.0), 0.0, 0.0, -6.9, Insert)),
    // Character: tape (each repeat darker and rounder) and bucket-brigade (down to 1.5 kHz, Raffel & Smith).
    preset("Tape echo", "Character", patch(synced(Quarter, Straight), 0.4, false, tone(150.0, 3_000.0, 0.4), 0.25, 0.0, -9.9, Insert)),
    preset("Dark analog", "Character", patch(synced(Quarter, Straight), 0.4, false, tone(100.0, 1_500.0, 0.2), 0.0, 0.0, -8.8, Insert)),
    preset("Dub throw (send)", "Character", patch(synced(Quarter, Dotted), 0.7, false, tone(300.0, 2_500.0, 0.3), 0.15, 0.0, 0.0, Send)),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::measure::{TARGET_C50_DB, clarity};
    use crate::dsp::test_signals::RATE;

    const TEMPO_BPM: f64 = 120.0;

    #[test]
    #[ignore]
    fn print_presets() {
        for preset in BUILT_IN.iter().filter(|p| p.settings.mode == Insert) {
            let found = clarity(&preset.settings, TEMPO_BPM, RATE);
            println!("{:28} C50 {:+.2} dB, fit level {:?}, tail {:.2} s", preset.name, found.c50_db, found.fit_level_db.map(|db| (db * 10.0).round() / 10.0), found.tail_seconds);
        }
    }

    #[test]
    fn insert_presets_sit_on_the_clarity_target() {
        for preset in BUILT_IN.iter().filter(|p| p.settings.mode == Insert) {
            let c50 = clarity(&preset.settings, TEMPO_BPM, RATE).c50_db;
            assert!((c50 - TARGET_C50_DB).abs() <= 0.5, "{}: C50 {c50:+.2} dB", preset.name);
        }
    }
}
