//! Test signals, generated in f64 (LESSONS 2026-11-03: f32 phase smears long tones).

pub const RATE: f64 = 48_000.0;

/// Uniform white noise in −1…1 from a fixed seed.
pub fn white_noise(frames: usize, seed: u64) -> Vec<f64> {
    let mut state = seed;
    (0..frames)
        .map(|_| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((state >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        })
        .collect()
}

/// Pink noise from Paul Kellet's filter (within ±0.5 dB of −3 dB/octave above 10 Hz), about −20 dBFS RMS.
pub fn pink_noise(frames: usize, seed: u64) -> Vec<f64> {
    let mut b = [0.0f64; 7];
    white_noise(frames, seed)
        .into_iter()
        .map(|white| {
            b[0] = 0.99886 * b[0] + white * 0.0555179;
            b[1] = 0.99332 * b[1] + white * 0.0750759;
            b[2] = 0.96900 * b[2] + white * 0.1538520;
            b[3] = 0.86650 * b[3] + white * 0.3104856;
            b[4] = 0.55000 * b[4] + white * 0.5329522;
            b[5] = -0.7616 * b[5] - white * 0.0168980;
            let pink = b.iter().sum::<f64>() + white * 0.5362;
            b[6] = white * 0.115926;
            0.05 * pink
        })
        .collect()
}

pub fn sine(frequency_hz: f64, peak_dbfs: f64, seconds: f64, phase: f64) -> Vec<f64> {
    let amplitude = 10f64.powf(peak_dbfs / 20.0);
    (0..(seconds * RATE) as usize).map(|n| amplitude * (std::f64::consts::TAU * frequency_hz * n as f64 / RATE + phase).sin()).collect()
}

/// Two channels interleaved as f32, the form the analysis thread receives.
pub fn interleave(left: &[f64], right: &[f64]) -> Vec<f32> {
    left.iter().zip(right).flat_map(|(l, r)| [*l as f32, *r as f32]).collect()
}
