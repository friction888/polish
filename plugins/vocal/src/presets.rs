//! Built-in presets: genre leads and vocal roles. Settings follow RESEARCH.md (practice ranges per genre,
//! tempo-synced delays, reverb amounts kept "clear"). Thresholds assume a vocal recorded near −18 dBFS
//! RMS; the assistant fits them to the actual take. The tests keep every preset's saturation out of the
//! "heavy" band, and each reverb level is solved (`print_presets`) so the dry path + delay + reverb hits
//! the preset's C50 target within 1 dB: +6 dB for sung leads and stacks, +12 dB for the dry styles
//! (Polish Reverb's targets, accepted by the user 2026-11-09). Output is level-matched: the standard
//! test voice leaves each preset within 1.5 LU of its input loudness (BS.1770).

use crate::dsp::{Note, SaturationStyle, Settings, Space};

pub struct Preset {
    pub name: &'static str,
    pub group: &'static str,
    pub settings: Settings,
}

/// Clarity targets (C50, dB), Polish Reverb's bands.
pub const CLEAR_DB: f64 = 6.0;
pub const SUBTLE_DB: f64 = 12.0;

impl Preset {
    /// The C50 the preset's space is tuned to, if it has delay or reverb.
    pub fn target_c50_db(&self) -> Option<f64> {
        let s = &self.settings;
        if !(s.reverb.on || s.delay.on) {
            return None;
        }
        Some(if DRY_STYLES.contains(&self.name) { SUBTLE_DB } else { CLEAR_DB })
    }
}

/// Styles whose vocal sits up front and nearly dry (practice: rap and speech).
const DRY_STYLES: [&str; 4] = ["Hip-hop hook", "Hard tune", "Rap verse", "Spoken word"];

const LEAD: &str = "Lead by genre";
const ROLE: &str = "By role";

fn preset(name: &'static str, group: &'static str, edit: impl FnOnce(&mut Settings)) -> Preset {
    let mut settings = Settings::default();
    // Every preset starts from the cleaned-up lead chain: breaths turned down, EQ, compressor, de-esser.
    settings.breath.on = true;
    edit(&mut settings);
    Preset { name, group, settings }
}

/// The compressor in the order a preset table reads: threshold, ratio, attack, release, makeup.
fn compress(s: &mut Settings, threshold_db: f64, ratio: f64, attack_ms: f64, release_ms: f64, makeup_db: f64) {
    s.compressor = crate::dsp::CompressorSettings { on: true, threshold_db, ratio, attack_ms, release_ms, makeup_db, macro_amount: 0.0 };
}

fn saturate(s: &mut Settings, style: SaturationStyle, drive: f64) {
    s.saturation.on = true;
    s.saturation.style = style;
    s.saturation.drive = drive;
}

fn echo(s: &mut Settings, note: Note, feedback: f64, level_db: f64) {
    s.delay = crate::dsp::DelaySettings { on: true, note, feedback, level_db };
}

fn space(s: &mut Settings, space: Space, decay_s: f64, pre_delay_ms: f64, level_db: f64) {
    s.reverb = crate::dsp::ReverbSettings { on: true, space, decay_s, pre_delay_ms, level_db };
}

pub fn built_in() -> Vec<Preset> {
    use Note::*;
    use SaturationStyle::*;
    use Space::*;
    vec![
        preset("Pop lead", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 4.9;
            s.eq.high_pass_hz = 100.0;
            s.eq.presence_db = 2.0;
            s.eq.air_db = 2.0;
            compress(s, -24.0, 4.0, 5.0, 80.0, 4.0);
            s.deesser.frequency_hz = 6_500.0;
            saturate(s, Tube, 0.3);
            echo(s, EighthDotted, 0.25, -20.0);
            space(s, Plate, 1.6, 30.0, -6.0);
        }),
        preset("Rock lead", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 6.9;
            s.eq.high_pass_hz = 100.0;
            s.eq.body_hz = 350.0;
            s.eq.body_db = -2.0;
            s.eq.presence_hz = 2_500.0;
            s.eq.presence_db = 3.0;
            compress(s, -26.0, 5.0, 3.0, 60.0, 5.0);
            saturate(s, Tube, 0.45);
            echo(s, Eighth, 0.15, -22.0);
            space(s, Plate, 1.2, 20.0, -5.5);
        }),
        preset("Hip-hop hook", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 3.9;
            s.eq.high_pass_hz = 90.0;
            s.eq.presence_db = 2.0;
            s.eq.air_db = 2.5;
            compress(s, -24.0, 4.0, 5.0, 60.0, 4.0);
            saturate(s, Tape, 0.35);
            s.doubler.on = true;
            s.doubler.amount = 0.35;
            echo(s, Quarter, 0.2, -22.0);
            space(s, Room, 0.8, 15.0, -12.0);
        }),
        preset("Hard tune", LEAD, |s| {
            // The hip-hop hook chain with Hard pitch correction: the "snap" effect. Key and scale are
            // the song's (presets leave them); the assistant's LISTEN sets them.
            s.pitch.on = true;
            s.pitch.style = crate::dsp::Style::Hard;
            s.pitch.speed_ms = 0.0;
            s.output_db = 3.9;
            s.eq.high_pass_hz = 90.0;
            s.eq.presence_db = 2.0;
            s.eq.air_db = 2.5;
            compress(s, -24.0, 4.0, 5.0, 60.0, 4.0);
            saturate(s, Tape, 0.35);
            s.doubler.on = true;
            s.doubler.amount = 0.35;
            echo(s, Quarter, 0.2, -22.0);
            space(s, Room, 0.8, 15.0, -12.0);
        }),
        preset("R&B lead", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 4.6;
            s.eq.high_pass_hz = 90.0;
            s.eq.body_db = -1.5;
            s.eq.air_hz = 12_000.0;
            s.eq.air_db = 3.0;
            compress(s, -24.0, 3.0, 10.0, 100.0, 3.0);
            saturate(s, Tube, 0.25);
            echo(s, Quarter, 0.3, -18.0);
            space(s, Hall, 2.2, 40.0, -7.0);
        }),
        preset("Country lead", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 4.2;
            s.eq.high_pass_hz = 100.0;
            s.eq.presence_db = 2.0;
            compress(s, -24.0, 3.0, 8.0, 80.0, 3.0);
            saturate(s, Tape, 0.3);
            // Slapback: 1/16 at 120 BPM = 125 ms, one repeat.
            echo(s, Sixteenth, 0.05, -16.0);
            space(s, Plate, 1.4, 25.0, -6.0);
        }),
        preset("Indie / folk lead", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 2.9;
            s.eq.high_pass_hz = 80.0;
            compress(s, -22.0, 2.5, 15.0, 120.0, 2.0);
            saturate(s, Tape, 0.25);
            space(s, Room, 0.7, 10.0, -5.0);
        }),
        preset("Metal lead", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 7.2;
            s.eq.high_pass_hz = 120.0;
            s.eq.body_hz = 400.0;
            s.eq.body_db = -3.0;
            s.eq.presence_hz = 2_500.0;
            s.eq.presence_db = 3.0;
            compress(s, -28.0, 6.0, 2.0, 50.0, 6.0);
            saturate(s, Tube, 0.55);
            s.doubler.on = true;
            s.doubler.amount = 0.4;
            echo(s, Quarter, 0.25, -22.0);
            space(s, Plate, 1.8, 30.0, -6.0);
        }),
        preset("Jazz lead", LEAD, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 2.6;
            s.eq.high_pass_hz = 70.0;
            s.breath.amount_db = 4.0;
            compress(s, -22.0, 2.0, 20.0, 150.0, 1.5);
            space(s, Hall, 1.9, 25.0, -6.5);
        }),
        preset("Backing / choir", ROLE, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 4.6;
            s.eq.high_pass_hz = 150.0;
            s.eq.body_db = -2.0;
            s.eq.presence_db = -1.0;
            s.eq.air_db = 2.0;
            s.breath.amount_db = 12.0;
            compress(s, -26.0, 4.0, 10.0, 100.0, 4.0);
            // Stacked voices add up their "s" sounds.
            s.deesser.range_db = 8.0;
            s.doubler.on = true;
            space(s, Hall, 2.0, 20.0, -6.0);
        }),
        preset("Doubles", ROLE, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 6.7;
            s.eq.high_pass_hz = 150.0;
            s.eq.body_db = -2.0;
            s.breath.amount_db = 14.0;
            compress(s, -26.0, 5.0, 5.0, 80.0, 5.0);
            s.deesser.range_db = 9.0;
            // The lead's reverb carries the doubles.
            s.reverb.on = false;
        }),
        preset("Rap verse", ROLE, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 3.2;
            s.eq.high_pass_hz = 100.0;
            s.eq.presence_hz = 3_500.0;
            s.eq.presence_db = 2.0;
            s.gate.on = true;
            s.gate.range_db = 10.0;
            compress(s, -24.0, 4.0, 5.0, 50.0, 5.0);
            saturate(s, Tape, 0.4);
            space(s, Room, 0.5, 10.0, -11.0);
        }),
        preset("Spoken word", ROLE, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 4.7;
            s.eq.high_pass_hz = 80.0;
            s.noise.on = true;
            s.noise.amount_db = 10.0;
            s.gate.on = true;
            s.gate.range_db = 10.0;
            s.breath.amount_db = 6.0;
            compress(s, -24.0, 3.0, 10.0, 120.0, 3.0);
            space(s, Room, 0.4, 0.0, -10.0);
        }),
        preset("Podcast", ROLE, |s| {
            // Level-matched on the standard test voice (`print_presets`).
            s.output_db = 4.2;
            s.eq.high_pass_hz = 80.0;
            s.eq.presence_db = 2.0;
            s.noise.on = true;
            s.gate.on = true;
            s.breath.amount_db = 6.0;
            compress(s, -24.0, 3.0, 10.0, 150.0, 4.0);
            s.reverb.on = false;
        }),
    ]
}

/// Measurements shared by the tests and the RESEARCH.md printout.
#[cfg(test)]
pub mod measure {
    use crate::dsp::{Chain, DEFAULT_TEMPO_BPM, Settings, latency_samples};
    use polish_dsp::filters::Filter;
    use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};

    pub const RATE: f64 = 48_000.0;
    const C50_SECONDS: f64 = 0.05;
    /// ISO 3382-1 "mid": the 500 Hz and 1 kHz octaves.
    const MID_BANDS_HZ: [f64; 2] = [500.0, 1_000.0];

    /// Only the dry path plus the preset's delay and reverb sends, so C50 measures the space alone.
    fn space_only(s: &Settings) -> Settings {
        let mut only = Settings::default();
        only.eq.on = false;
        only.compressor.on = false;
        only.deesser.on = false;
        only.delay = s.delay;
        only.reverb = s.reverb;
        // C50 describes the space once the voice stops, so the sends are measured unducked.
        only.duck = 0.0;
        only
    }

    /// C50,mid of the dry path + delay + reverb at 120 BPM, averaged over both channels.
    pub fn c50_db(s: &Settings) -> f64 {
        let settings = space_only(s);
        let mut chain = Chain::new(RATE);
        chain.configure(&settings, DEFAULT_TEMPO_BPM);
        let latency = latency_samples(RATE, false);
        let length = latency + ((settings.reverb.decay_s * 1.5 + 2.5) * RATE) as usize;
        let response: Vec<[f64; 2]> = (0..length).map(|n| chain.process_frame(if n == 0 { [1.0; 2] } else { [0.0; 2] }, &settings)).collect();
        // The oversampler's impulse response starts half a filter before the latency.
        let start = latency - polish_dsp::oversampling::LATENCY_SAMPLES;
        let split = latency + (C50_SECONDS * RATE) as usize;
        let mut total = 0.0;
        for channel in 0..2 {
            for hz in MID_BANDS_HZ {
                let (mut high, mut low) = (Filter::high_pass(hz / SQRT_2, FRAC_1_SQRT_2, RATE), Filter::low_pass(hz * SQRT_2, FRAC_1_SQRT_2, RATE));
                let band: Vec<f64> = response.iter().map(|frame| low.process(high.process(frame[channel]))).collect();
                let early: f64 = band[start..split].iter().map(|x| x * x).sum();
                let late: f64 = band[split..].iter().map(|x| x * x).sum();
                total += 10.0 * (early / late.max(1e-30)).log10();
            }
        }
        total / (2 * MID_BANDS_HZ.len()) as f64
    }

    /// Integrated loudness change (BS.1770, LU) of the standard test voice through `s`.
    pub fn loudness_change_lu(s: &Settings) -> f64 {
        let voice = crate::dsp::test_signal::test_voice(LOUDNESS_SECONDS);
        let mut chain = Chain::new(RATE);
        chain.configure(s, DEFAULT_TEMPO_BPM);
        let (mut input, mut output) = (LoudnessMeter::new(RATE as u32), LoudnessMeter::new(RATE as u32));
        let dry: Vec<f32> = voice.samples.iter().flat_map(|&x| [x as f32; 2]).collect();
        let wet: Vec<f32> = voice.samples.iter().flat_map(|&x| chain.process_frame([x, x], s).map(|y| y as f32)).collect();
        input.add_interleaved(&dry);
        output.add_interleaved(&wet);
        output.reading().integrated_lufs - input.reading().integrated_lufs
    }

    const LOUDNESS_SECONDS: f64 = 15.0;
    use polish_dsp::loudness::LoudnessMeter;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::tone::multitone_percent as saturation_percent;
    use polish_dsp::distortion::HEAVY_PERCENT;

    /// Polish Reverb's "clear" band starts here.
    const CLEAR_C50_DB: f64 = 3.0;

    /// One C50 JND (ISO 3382-1).
    const TOLERANCE_DB: f64 = 1.0;

    #[test]
    fn presets_hit_their_clarity_and_stay_out_of_heavy() {
        for preset in built_in() {
            let s = &preset.settings;
            if s.saturation.on {
                let percent = saturation_percent(&s.saturation);
                assert!(percent < HEAVY_PERCENT, "{}: {percent:.2} %", preset.name);
            }
            if let Some(target) = preset.target_c50_db() {
                let c50 = measure::c50_db(s);
                assert!((c50 - target).abs() < TOLERANCE_DB, "{}: C50 {c50:.1} dB, target {target}", preset.name);
            }
        }
    }

    /// Polish Distortion's level-match tolerance for presets.
    const LEVEL_TOLERANCE_LU: f64 = 1.5;

    #[test]
    fn presets_are_level_matched() {
        for preset in built_in() {
            let change = measure::loudness_change_lu(&preset.settings);
            assert!(change.abs() < LEVEL_TOLERANCE_LU, "{}: {change:+.1} LU", preset.name);
        }
    }

    #[test]
    fn default_space_is_clear() {
        let c50 = measure::c50_db(&Settings::default());
        assert!(c50 >= CLEAR_C50_DB, "default C50 {c50:.1} dB");
    }

    /// For RESEARCH.md: the reverb level that hits each target, the measured C50 and saturation %.
    /// `cargo test -p polish-vocal --release -- --ignored --nocapture print_presets`.
    #[test]
    #[ignore]
    fn print_presets() {
        for preset in built_in() {
            let s = preset.settings;
            let saturation = if s.saturation.on { format!("{:.2} %", saturation_percent(&s.saturation)) } else { "off".into() };
            let Some(target) = preset.target_c50_db() else {
                println!("{:<18} no space · saturation {saturation}", preset.name);
                continue;
            };
            let (mut low, mut high) = (-40.0, 0.0);
            for _ in 0..12 {
                let level = 0.5 * (low + high);
                let mut trial = s;
                trial.reverb.level_db = level;
                if measure::c50_db(&trial) > target { low = level } else { high = level }
            }
            println!(
                "{:<18} level for {target:+} dB: {:.1} dB · set {:.1} dB → C50 {:+.1} dB · saturation {saturation}",
                preset.name,
                0.5 * (low + high),
                s.reverb.level_db,
                measure::c50_db(&s)
            );
        }
        println!("Default C50 {:+.1} dB", measure::c50_db(&Settings::default()));
        for preset in built_in() {
            let change = measure::loudness_change_lu(&preset.settings);
            println!("{:<18} loudness {change:+.1} LU → output {:+.1} dB", preset.name, preset.settings.output_db - change);
        }
    }

    #[test]
    fn preset_names_are_unique() {
        let presets = built_in();
        for (index, preset) in presets.iter().enumerate() {
            assert!(presets[index + 1..].iter().all(|other| other.name != preset.name), "{}", preset.name);
        }
    }
}
