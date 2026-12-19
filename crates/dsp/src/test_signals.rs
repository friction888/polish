//! Test tones and measurements shared by the plugins' tests (feature `test-support`). Phases are
//! computed in `f64`: `f32` tones smear into fake distortion (LESSONS 2026-11-03).

use std::f64::consts::TAU;

pub const RATE: f64 = 48_000.0;

pub type Frame = [f64; 2];

/// Sample `n` of a sine at [`RATE`].
pub fn sine_sample(hz: f64, amplitude: f64, n: usize) -> f64 {
    amplitude * (TAU * hz * n as f64 / RATE).sin()
}

/// A stereo sine (both channels equal) at [`RATE`].
pub fn sine(hz: f64, amplitude: f64, seconds: f64) -> Vec<Frame> {
    (0..(seconds * RATE) as usize)
        .map(|n| {
            let x = sine_sample(hz, amplitude, n);
            [x, x]
        })
        .collect()
}

/// RMS level of the left channel, dB.
pub fn rms_db(frames: &[Frame]) -> f64 {
    let power = frames.iter().map(|f| f[0] * f[0]).sum::<f64>() / frames.len().max(1) as f64;
    10.0 * power.max(1e-30).log10()
}

/// Amplitude of the `hz` component of the left channel, dB (a single DFT bin over whole periods).
pub fn tone_db(frames: &[Frame], hz: f64) -> f64 {
    let periods = (frames.len() as f64 * hz / RATE).floor();
    let length = (periods * RATE / hz).round() as usize;
    let (mut re, mut im) = (0.0, 0.0);
    for (n, frame) in frames[..length].iter().enumerate() {
        let angle = TAU * hz * n as f64 / RATE;
        re += frame[0] * angle.cos();
        im += frame[0] * angle.sin();
    }
    20.0 * (2.0 * (re * re + im * im).sqrt() / length as f64).max(1e-15).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_scale_sine_reads_its_level() {
        let tone = sine(1_000.0, 1.0, 1.0);
        assert!((rms_db(&tone) + 3.01).abs() < 0.01);
        assert!(tone_db(&tone, 1_000.0).abs() < 0.01);
        assert!(tone_db(&tone, 3_000.0) < -100.0);
    }
}
