//! How much distortion a module adds, measured the way Tan, Moore & Zacharov (JAES 2003) found best
//! predicts listener ratings: a multitone at programme level, then the energy that lands *between*
//! the tones relative to the total (their DS metric correlated −0.97 with ratings; plain THD did not).
//!
//! ponytail: one level and one tone set; the Rnonlin model (level-dependent, auditory filters) would
//! be better but its weights are paywalled. Thresholds follow tape: ~0.4 % at reference level is
//! normal colour, 3 % is a tape machine's maximum output level (TUNING_RESEARCH.md).

use realfft::RealFftPlanner;

pub const SAMPLE_RATE: f32 = 48_000.0;
const FFT_SIZE: usize = 8192;
/// Tone bins: about 100 Hz, 315 Hz, 1 kHz, 3.15 kHz and 8 kHz, each exactly on a bin (no leakage).
const TONE_BINS: [usize; 5] = [17, 54, 171, 537, 1365];
/// Each tone's peak level; together they average about −14 dBFS RMS, a mastered programme level.
const TONE_AMPLITUDE: f64 = 0.125;
const WARM_UP_SAMPLES: usize = 24_000;
/// Bins either side of a tone that still count as the tone (window main lobe).
const TONE_WIDTH_BINS: usize = 2;
/// Below this, nothing is generated that the ear could pick out.
pub const CLEAN_PERCENT: f64 = 1.0;
/// A tape machine's maximum output level is 3 % distortion; beyond it is deliberate grit.
pub const HEAVY_PERCENT: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    Warm,
    Heavy,
}

pub fn verdict(percent: f64) -> Verdict {
    if percent < CLEAN_PERCENT {
        Verdict::Clean
    } else if percent < HEAVY_PERCENT {
        Verdict::Warm
    } else {
        Verdict::Heavy
    }
}

/// Distortion added by `process`, in percent of the output's amplitude (left channel).
pub fn multitone_percent(mut process: impl FnMut([f32; 2]) -> [f32; 2]) -> f64 {
    let tone = |n: usize| -> f32 {
        TONE_BINS
            .iter()
            .map(|&bin| TONE_AMPLITUDE * (std::f64::consts::TAU * bin as f64 * n as f64 / FFT_SIZE as f64).sin())
            .sum::<f64>() as f32
    };
    for n in 0..WARM_UP_SAMPLES {
        let x = tone(n);
        process([x, x]);
    }
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
    let mut buffer = fft.make_input_vec();
    for (n, sample) in buffer.iter_mut().enumerate() {
        let x = tone(WARM_UP_SAMPLES + n);
        let window = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / FFT_SIZE as f64).cos();
        *sample = process([x, x])[0] as f64 * window;
    }
    let mut spectrum = fft.make_output_vec();
    fft.process(&mut buffer, &mut spectrum).expect("planner-sized buffers");
    let near_tone = |bin: usize| TONE_BINS.iter().any(|&t| bin.abs_diff(t) <= TONE_WIDTH_BINS);
    let lowest_audible_bin = (20.0 * FFT_SIZE as f32 / SAMPLE_RATE).ceil() as usize;
    let (mut tones, mut rest) = (0.0, 0.0);
    for (bin, value) in spectrum.iter().enumerate().skip(lowest_audible_bin) {
        if near_tone(bin) {
            tones += value.norm_sqr();
        } else {
            rest += value.norm_sqr();
        }
    }
    100.0 * (rest / (tones + rest).max(1e-30)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::{Tape, TapeSettings};

    #[test]
    fn a_wire_measures_zero() {
        assert!(multitone_percent(|frame| frame) < 0.01);
    }

    #[test]
    fn hard_clipping_is_heavy() {
        let clipped = multitone_percent(|frame| frame.map(|x| x.clamp(-0.2, 0.2)));
        assert_eq!(verdict(clipped), Verdict::Heavy, "{clipped:.2} %");
    }

    #[test]
    fn tape_distortion_grows_with_drive() {
        let measure = |drive_db| {
            let mut tape = Tape::new(SAMPLE_RATE);
            let settings = TapeSettings { drive_db, color: 0.0, ..Default::default() };
            multitone_percent(|frame| tape.process(frame, &settings))
        };
        let (gentle, hot) = (measure(3.0), measure(18.0));
        assert!(hot > 2.0 * gentle, "gentle {gentle:.2} %, hot {hot:.2} %");
        // Anchored to real tape: ~0.4 % at reference level, 3 % at +7.5 dB (maximum output level).
        assert!((0.3..0.7).contains(&measure(0.0)), "0 dB: {:.2} %", measure(0.0));
        assert!((2.0..4.0).contains(&measure(7.5)), "+7.5 dB: {:.2} %", measure(7.5));
    }
}
