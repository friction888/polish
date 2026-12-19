// Rust port of Matchering 2.0.6, Copyright (C) 2016-2022 Sergree, GPL-3.0-or-later.
// Changed from the original: rewritten in Rust.
//! Matchering's offline "Hyrax" brickwall limiter (limiter/hyrax.py), ported for the golden test.
//! The real-time maximizer has its own design; this one reproduces Matchering's output.

use super::{THRESHOLD, ms_to_samples};

const ATTACK_MS: f64 = 1.0;
const HOLD_MS: f64 = 1.0;
const RELEASE_MS: f64 = 3_000.0;
const ATTACK_FILTER_COEFFICIENT: f64 = -2.0;
const HOLD_FILTER_HZ: f64 = 7.0;
const RELEASE_FILTER_NUMERATOR: f64 = 800.0;
/// scipy.signal.filtfilt pads 3 * max(len(a), len(b)) samples with an odd extension.
const FILTFILT_PAD: usize = 6;

pub fn limit(left: &mut [f64], right: &mut [f64], sample_rate: f64) {
    let rectified: Vec<f64> = left
        .iter()
        .zip(right.iter())
        .map(|(l, r)| l.abs().max(r.abs()).max(THRESHOLD) / THRESHOLD)
        .collect();
    if rectified.iter().all(|&r| is_close(r, 1.0)) {
        return;
    }
    let hard_clip: Vec<f64> = rectified.iter().map(|r| 1.0 - 1.0 / r).collect();

    let attack = ms_to_samples(ATTACK_MS, sample_rate);
    let attack_window = 2 * make_odd(attack) - 1;
    let attack_slided = centred_max_reflect(&hard_clip, attack_window);
    let coefficient = (ATTACK_FILTER_COEFFICIENT / attack as f64).exp();
    let attack_gain = filtfilt_one_pole(&attack_slided, coefficient);

    let hold = ms_to_samples(HOLD_MS, sample_rate);
    let hold_slided = trailing_max(&attack_slided, hold);
    let hold_output = butterworth_first_order(&hold_slided, HOLD_FILTER_HZ, sample_rate);
    let release_input: Vec<f64> = hold_slided.iter().zip(&hold_output).map(|(a, b)| a.max(*b)).collect();
    let release_output = butterworth_first_order(&release_input, RELEASE_FILTER_NUMERATOR / RELEASE_MS, sample_rate);

    for n in 0..left.len() {
        let release_gain = hold_output[n].max(release_output[n]);
        let gain = 1.0 - hard_clip[n].max(attack_gain[n]).max(release_gain);
        left[n] *= gain;
        right[n] *= gain;
    }
}

/// numpy.isclose with its default tolerances.
fn is_close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-8 + 1e-5 * b.abs()
}

fn make_odd(value: usize) -> usize {
    if value.is_multiple_of(2) { value + 1 } else { value }
}

/// scipy.ndimage.maximum_filter1d with an odd window and its default "reflect" boundary.
fn centred_max_reflect(signal: &[f64], window: usize) -> Vec<f64> {
    let half = window / 2;
    let n = signal.len() as isize;
    let reflect = |index: isize| -> f64 {
        // "reflect" mirrors about the edge, repeating the edge sample: d c b a | a b c d.
        let period = 2 * n;
        let mut i = index.rem_euclid(period);
        if i >= n {
            i = period - 1 - i;
        }
        signal[i as usize]
    };
    let padded: Vec<f64> = (-(half as isize)..n + half as isize).map(reflect).collect();
    sliding_max(&padded, window)
}

/// Max over the current and previous `window - 1` samples (Hyrax's "hold" mode); before the start
/// the window sees zeros, which never win because gains here are non-negative.
fn trailing_max(signal: &[f64], window: usize) -> Vec<f64> {
    let mut padded = vec![0.0; window - 1];
    padded.extend_from_slice(signal);
    sliding_max(&padded, window)
}

/// Max of each full window in `padded`; output length is `padded.len() - window + 1`.
fn sliding_max(padded: &[f64], window: usize) -> Vec<f64> {
    let mut output = Vec::with_capacity(padded.len() + 1 - window);
    let mut candidates = std::collections::VecDeque::new();
    for (index, &value) in padded.iter().enumerate() {
        while candidates.back().is_some_and(|&back| padded[back] <= value) {
            candidates.pop_back();
        }
        candidates.push_back(index);
        if candidates.front().is_some_and(|&front| front + window <= index) {
            candidates.pop_front();
        }
        if index + 1 >= window {
            output.push(padded[*candidates.front().unwrap()]);
        }
    }
    output
}

/// scipy.signal.filtfilt for b = [1 - c], a = [1, -c], default odd padding and steady-state start.
fn filtfilt_one_pole(signal: &[f64], c: f64) -> Vec<f64> {
    let n = signal.len();
    let pad = FILTFILT_PAD.min(n - 1);
    let mut extended = Vec::with_capacity(n + 2 * pad);
    extended.extend((1..=pad).rev().map(|i| 2.0 * signal[0] - signal[i]));
    extended.extend_from_slice(signal);
    extended.extend((1..=pad).map(|i| 2.0 * signal[n - 1] - signal[n - 1 - i]));

    let run = |input: &mut Vec<f64>| {
        // Steady state for this filter: the state equals c times the first sample.
        let mut state = c * input[0];
        for sample in input.iter_mut() {
            let output = (1.0 - c) * *sample + state;
            state = c * output;
            *sample = output;
        }
    };
    run(&mut extended);
    extended.reverse();
    run(&mut extended);
    extended.reverse();
    extended[pad..pad + n].to_vec()
}

/// scipy.signal.butter(1, cutoff, fs=...) applied with lfilter from rest.
fn butterworth_first_order(signal: &[f64], cutoff_hz: f64, sample_rate: f64) -> Vec<f64> {
    let k = (std::f64::consts::PI * cutoff_hz / sample_rate).tan();
    let b = k / (1.0 + k);
    let a1 = (k - 1.0) / (k + 1.0);
    let mut previous_input = 0.0;
    let mut previous_output = 0.0;
    signal
        .iter()
        .map(|&x| {
            let y = b * x + b * previous_input - a1 * previous_output;
            previous_input = x;
            previous_output = y;
            y
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_sample_exceeds_the_threshold() {
        let rate = 44_100.0;
        let mut left: Vec<f64> = (0..44_100).map(|n| 1.8 * (n as f64 * 0.05).sin()).collect();
        let mut right: Vec<f64> = left.iter().map(|v| -0.7 * v).collect();
        limit(&mut left, &mut right, rate);
        let peak = left.iter().chain(&right).map(|v| v.abs()).fold(0.0, f64::max);
        assert!(peak <= THRESHOLD + 1e-12, "peak {peak}");
    }

    #[test]
    fn quiet_audio_is_untouched() {
        let mut left = vec![0.5, -0.25, 0.1];
        let mut right = vec![0.0, 0.3, -0.4];
        let (l, r) = (left.clone(), right.clone());
        limit(&mut left, &mut right, 44_100.0);
        assert_eq!((left, right), (l, r));
    }

    #[test]
    fn sliding_max_matches_brute_force() {
        let signal: Vec<f64> = (0..50).map(|n| ((n * 37) % 11) as f64).collect();
        let centred = centred_max_reflect(&signal, 5);
        for i in 2..48 {
            let expected = signal[i - 2..=i + 2].iter().cloned().fold(f64::MIN, f64::max);
            assert_eq!(centred[i], expected);
        }
        let trailing = trailing_max(&signal, 4);
        for i in 3..50 {
            let expected = signal[i - 3..=i].iter().cloned().fold(f64::MIN, f64::max);
            assert_eq!(trailing[i], expected);
        }
    }
}
