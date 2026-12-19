//! Measurements that tune the plugin instead of ears: the level-match trim (BS.1770 loudness of a
//! guitar-level test signal before and after) and the multitone distortion readout.
//!
//! ponytail: the trim is measured at one input level (−18 dBFS RMS); a much hotter or quieter
//! instrument is matched less exactly because distortion is level-dependent. The header's
//! level-matched bypass compares live levels, so A/B stays honest either way.

use polish_dsp::filters::Filter;
use polish_dsp::units::db_to_gain;
use super::{Engine, Settings, Trim};
use polish_dsp::loudness::{LoudnessMeter, SILENCE_LUFS};

/// Test signal: pink noise band-limited to 80 Hz–5 kHz at −18 dBFS RMS (≈ 0.13 V, a single coil).
pub const REFERENCE_RMS_DB: f64 = -18.0;
const REFERENCE_LOW_HZ: f64 = 80.0;
const REFERENCE_HIGH_HZ: f64 = 5_000.0;
const REFERENCE_SECONDS: f64 = 1.6;
/// Skipped before measuring, so filters and envelopes have settled.
const SETTLE_SECONDS: f64 = 0.4;
const MAX_TRIM_DB: f64 = 40.0;

/// Deterministic pink noise (Paul Kellet's filter on an LCG), band-limited and scaled.
pub fn reference_signal(rate: f64) -> Vec<f32> {
    let length = (REFERENCE_SECONDS * rate) as usize;
    let mut seed: u32 = 0x1234_5678;
    let mut white = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0
    };
    let mut pink_state = [0.0f64; 3];
    let mut high_pass = Filter::high_pass(REFERENCE_LOW_HZ, std::f64::consts::FRAC_1_SQRT_2, rate);
    let mut low_pass = Filter::low_pass(REFERENCE_HIGH_HZ, std::f64::consts::FRAC_1_SQRT_2, rate);
    let mut signal: Vec<f64> = (0..length)
        .map(|_| {
            let w = white();
            pink_state[0] = 0.99765 * pink_state[0] + w * 0.0990460;
            pink_state[1] = 0.96300 * pink_state[1] + w * 0.2965164;
            pink_state[2] = 0.57000 * pink_state[2] + w * 1.0526913;
            let pink = pink_state.iter().sum::<f64>() + w * 0.1848;
            low_pass.process(high_pass.process(pink))
        })
        .collect();
    let rms = (signal.iter().map(|s| s * s).sum::<f64>() / length as f64).sqrt();
    let scale = db_to_gain(REFERENCE_RMS_DB) / rms;
    signal.iter_mut().for_each(|s| *s *= scale);
    signal.into_iter().map(|s| s as f32).collect()
}

/// Integrated loudness of a mono signal played on both channels.
pub fn loudness_lufs(signal: &[f32], rate: f64) -> f64 {
    let mut meter = LoudnessMeter::new(rate as u32);
    let interleaved: Vec<f32> = signal.iter().flat_map(|&s| [s, s]).collect();
    meter.add_interleaved(&interleaved);
    meter.reading().integrated_lufs
}

/// Loudness change (output − input, LU) of `engine` on the reference signal, at its current trim.
pub fn loudness_change_lu(engine: &mut Engine, settings: &Settings, rate: f64) -> f64 {
    let input = reference_signal(rate);
    let mut left = input.clone();
    let mut right = input.clone();
    engine.process(&mut left, &mut right, settings);
    let skip = (SETTLE_SECONDS * rate) as usize;
    let output_lufs = loudness_lufs(&left[skip..], rate);
    let input_lufs = loudness_lufs(&input[..input.len() - skip], rate);
    if output_lufs <= SILENCE_LUFS {
        return -MAX_TRIM_DB;
    }
    output_lufs - input_lufs
}

/// The trims that make `settings` as loud as its input: first the wet signal alone, then the dry/wet
/// sum. Level is left out, so the Level knob stays the user's own. `new_engine` gives a fresh engine
/// (with the user's IR, if any) at `rate`.
pub fn trim(settings: &Settings, rate: f64, new_engine: impl Fn() -> Engine) -> Trim {
    let clamp = |db: f64| db.clamp(-MAX_TRIM_DB, MAX_TRIM_DB);
    let wet_only = Settings { level_db: 0.0, mix: 1.0, ..*settings };
    let wet_db = clamp(-loudness_change_lu(&mut new_engine(), &wet_only, rate));
    let wet = Trim { wet_db, mix_db: 0.0 };
    if settings.mix >= 1.0 {
        return wet;
    }
    let mut engine = new_engine();
    engine.set_trim(wet);
    let mix_db = clamp(-loudness_change_lu(&mut engine, &Settings { level_db: 0.0, ..*settings }, rate));
    Trim { wet_db, mix_db }
}

/// Multitone distortion (Tan, Moore & Zacharov) of the whole chain, at 48 kHz.
pub fn distortion_percent(settings: &Settings, engine: &mut Engine) -> f64 {
    let measured = Settings { mix: 1.0, ..*settings };
    polish_dsp::distortion::multitone_percent(|frame| engine.process_frame(frame, &measured))
}

/// Amplitude of one frequency (single-bin DFT).
pub fn tone_amplitude(samples: &[f32], hz: f64, rate: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &s) in samples.iter().enumerate() {
        let phase = std::f64::consts::TAU * hz * n as f64 / rate;
        re += s as f64 * phase.cos();
        im += s as f64 * phase.sin();
    }
    2.0 * (re * re + im * im).sqrt() / samples.len() as f64
}

#[cfg(test)]
mod tests {
    use super::super::{AmpSettings, Cabinet, Model, Quality};
    use super::*;

    const RATE: f64 = 48_000.0;
    const ALL_MODELS: [Model; 14] = [
        Model::Chief,
        Model::Mice,
        Model::YellowDrive,
        Model::TubeLouder,
        Model::BigQuilt,
        Model::GritBox,
        Model::Obsidian,
        Model::BigPillow,
        Model::Cramped,
        Model::MiceBass,
        Model::WarmTube,
        Model::Tape,
        Model::Telephone,
        Model::FuzzCrush,
    ];

    fn circuit_only(model: Model) -> Settings {
        Settings {
            model,
            amp: AmpSettings { enabled: false, ..Settings::default().amp },
            cabinet: Cabinet::Off,
            ..Settings::default()
        }
    }

    #[test]
    fn reference_signal_has_its_level() {
        let signal = reference_signal(RATE);
        let rms = (signal.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / signal.len() as f64).sqrt();
        assert!((20.0 * rms.log10() - REFERENCE_RMS_DB).abs() < 0.01);
    }

    #[test]
    fn trim_matches_loudness_for_every_model() {
        for model in ALL_MODELS {
            for mix in [1.0, 0.5] {
                let settings = Settings { model, mix, ..Settings::default() };
                let trim = trim(&settings, RATE, || Engine::new(RATE));
                let mut engine = Engine::new(RATE);
                engine.set_trim(trim);
                let change = loudness_change_lu(&mut engine, &settings, RATE);
                assert!(change.abs() < 0.5, "{model:?} at mix {mix}: {trim:?} leaves {change:.2} LU");
            }
        }
    }

    /// Prints each circuit's multitone distortion at default settings (drive and tone at noon,
    /// no amp, no cabinet) for RESEARCH.md; run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_distortion_per_model() {
        for model in ALL_MODELS {
            let percent = distortion_percent(&circuit_only(model), &mut Engine::new(RATE));
            println!("{model:?}: {percent:.1} %");
        }
    }

    #[test]
    fn every_model_distorts_and_warm_ones_less() {
        let measure = |model| distortion_percent(&circuit_only(model), &mut Engine::new(RATE));
        for model in ALL_MODELS {
            assert!(measure(model) > polish_dsp::distortion::CLEAN_PERCENT, "{model:?}");
        }
        assert!(measure(Model::Tape) < measure(Model::FuzzCrush));
        assert!(measure(Model::TubeLouder) < measure(Model::BigQuilt));
    }

    /// Energy between the harmonics of `hz` below 18 kHz, relative to the harmonics (Hann-windowed FFT).
    /// The halfband filters' fold around Nyquist (~23.5 kHz here) is inaudible and left out.
    fn alias_ratio_db(samples: &[f32], hz: f64, rate: f64) -> f64 {
        let size = samples.len();
        let fft = realfft::RealFftPlanner::<f64>::new().plan_fft_forward(size);
        let mut input: Vec<f64> = samples
            .iter()
            .enumerate()
            .map(|(n, &s)| s as f64 * (0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / size as f64).cos()))
            .collect();
        let mut spectrum = fft.make_output_vec();
        fft.process(&mut input, &mut spectrum).unwrap();
        let bin_hz = rate / size as f64;
        let (mut harmonics, mut aliases) = (0.0, 0.0);
        for (bin, value) in spectrum.iter().enumerate().take((18_000.0 / bin_hz) as usize).skip(1) {
            let frequency = bin as f64 * bin_hz;
            let nearest_harmonic = (frequency / hz).round().max(1.0) * hz;
            if (frequency - nearest_harmonic).abs() <= 3.0 * bin_hz {
                harmonics += value.norm_sqr();
            } else {
                aliases += value.norm_sqr();
            }
        }
        10.0 * (aliases / harmonics).log10()
    }

    #[test]
    fn four_times_oversampling_keeps_aliases_down() {
        // The guitar's highest note (E6, 1319 Hz) at full drive into the hardest clipper: a near
        // square wave, the worst case for aliasing.
        let measure = |quality, hz: f64, rate: f64| {
            let settings = Settings { drive: 1.0, quality, tone: 1.0, ..circuit_only(Model::Mice) };
            let mut engine = Engine::new(rate);
            // The same 0.34 s analysis window at any rate.
            let window = if rate > RATE { 32_768 } else { 16_384 };
            let out: Vec<f32> = (0..2 * window)
                .map(|n| engine.process_frame([0.3 * (std::f64::consts::TAU * hz * n as f64 / rate).sin() as f32; 2], &settings)[0])
                .collect();
            alias_ratio_db(&out[window..], hz, rate)
        };
        for rate in [RATE, 96_000.0] {
            for hz in [1_319.0, 3_500.0] {
                let (standard, high) = (measure(Quality::Standard, hz, rate), measure(Quality::High, hz, rate));
                println!("aliasing at {rate} Hz, {hz} Hz: Standard {standard:.1} dB, High {high:.1} dB");
            }
        }
        let (standard, high) = (measure(Quality::Standard, 1_319.0, RATE), measure(Quality::High, 1_319.0, RATE));
        assert!(high < -40.0 && high < standard, "2x {standard:.1} dB, 4x {high:.1} dB");
        // High at 96 kHz runs at the same internal rate as High at 48 kHz, so it keeps the same target.
        let high_96k = measure(Quality::High, 1_319.0, 96_000.0);
        assert!(high_96k < -40.0, "High at 96 kHz {high_96k:.1} dB");
    }
}
