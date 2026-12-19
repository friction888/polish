//! Measurements of the engine itself: impulse responses, decay time (Schroeder backward integration,
//! T30 as in ISO 3382-1), clarity C50, sine gain and channel correlation. Used by the tests, the
//! preset printout and the GUI's clarity readout.

use super::{Engine, Settings};
use crate::filters::Filter;
use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2, TAU};

/// T30: fit the decay curve from −5 to −35 dB and extend it to −60 dB.
const FIT_START_DB: f64 = -5.0;
const FIT_END_DB: f64 = -35.0;
const CLARITY_SECONDS: f64 = 0.05;
/// Impulse responses run this much longer than T60 (−72 dB), plus the pre-delay.
const LENGTH_PER_DECAY: f64 = 1.2;
const LENGTH_MARGIN_S: f64 = 0.1;
const SINE_SETTLE_S: f64 = 1.0;
const SINE_MEASURE_S: f64 = 1.0;

/// Output of an impulse into both inputs.
pub fn impulse_response(settings: &Settings, rate: f64, seconds: f64) -> Vec<[f64; 2]> {
    let mut engine = Engine::new(rate);
    engine.settings = *settings;
    (0..(seconds * rate) as usize).map(|n| engine.process_frame(if n == 0 { [1.0, 1.0] } else { [0.0, 0.0] })).collect()
}

/// Long enough for the whole audible tail of these settings.
fn response_seconds(settings: &Settings) -> f64 {
    settings.decay_s * LENGTH_PER_DECAY + settings.pre_delay_ms * 1e-3 + LENGTH_MARGIN_S
}

fn mono(frame: &[f64; 2]) -> f64 {
    0.5 * (frame[0] + frame[1])
}

/// ISO 3382-1's single-number "mid" values average the 500 Hz and 1 kHz octave bands.
const MID_BANDS_HZ: [f64; 2] = [500.0, 1_000.0];

/// The octave band around `hz` (2nd-order high-pass and low-pass at the band edges).
fn octave_band(signal: &[f64], hz: f64, rate: f64) -> Vec<f64> {
    let (mut high_pass, mut low_pass) = (Filter::high_pass(hz / SQRT_2, FRAC_1_SQRT_2, rate), Filter::low_pass(hz * SQRT_2, FRAC_1_SQRT_2, rate));
    signal.iter().map(|&x| low_pass.process(high_pass.process(x))).collect()
}

/// T30 of the mono sum, broadband or in the octave band around `band_hz`.
pub fn t30(settings: &Settings, rate: f64, band_hz: Option<f64>) -> f64 {
    let response = impulse_response(settings, rate, settings.decay_s * 1.5 + settings.pre_delay_ms * 1e-3 + LENGTH_MARGIN_S);
    let signal: Vec<f64> = response.iter().map(mono).collect();
    match band_hz {
        Some(hz) => decay_time(&octave_band(&signal, hz, rate), rate),
        None => decay_time(&signal, rate),
    }
}

/// T30 averaged over the 500 Hz and 1 kHz octaves (ISO 3382-1 "T30,mid").
pub fn t30_mid(settings: &Settings, rate: f64) -> f64 {
    MID_BANDS_HZ.iter().map(|&hz| t30(settings, rate, Some(hz))).sum::<f64>() / MID_BANDS_HZ.len() as f64
}

/// Schroeder backward integration and a least-squares line through the fit range.
fn decay_time(signal: &[f64], rate: f64) -> f64 {
    let mut remaining: Vec<f64> = signal.iter().map(|x| x * x).collect();
    for n in (0..remaining.len() - 1).rev() {
        remaining[n] += remaining[n + 1];
    }
    let total = remaining[0];
    let points: Vec<(f64, f64)> = remaining
        .iter()
        .enumerate()
        .map(|(n, &energy)| (n as f64 / rate, 10.0 * (energy / total).max(1e-30).log10()))
        .skip_while(|&(_, db)| db > FIT_START_DB)
        .take_while(|&(_, db)| db > FIT_END_DB)
        .collect();
    let count = points.len() as f64;
    let (mean_t, mean_db) = points.iter().fold((0.0, 0.0), |(t, d), p| (t + p.0 / count, d + p.1 / count));
    let (covariance, variance) = points.iter().fold((0.0, 0.0), |(c, v), p| (c + (p.0 - mean_t) * (p.1 - mean_db), v + (p.0 - mean_t).powi(2)));
    -60.0 / (covariance / variance)
}

/// C50 of the plugin's output (dry and wet as set), dB: each channel as a single microphone would hear
/// it, in the 500 Hz and 1 kHz octaves, averaged (ISO 3382-1 "C50,mid"). A broadband impulse would
/// let the dry signal's top octaves, which no reverb return keeps, decide the number.
pub fn c50_db(settings: &Settings, rate: f64) -> f64 {
    response_c50_db(&impulse_response(settings, rate, response_seconds(settings)), rate)
}

/// C50 of any stereo impulse response (a delay's, a whole chain's), measured the same way as
/// `c50_db`: 500 Hz and 1 kHz octaves, each channel as its own microphone. The response must include
/// the direct sound at its start and run until the tail has died away.
pub fn response_c50_db(response: &[[f64; 2]], rate: f64) -> f64 {
    let split = ((CLARITY_SECONDS * rate) as usize).min(response.len());
    let mut total = 0.0;
    for hz in MID_BANDS_HZ {
        let (mut early, mut late) = (0.0, 0.0);
        for channel in 0..2 {
            let band = octave_band(&response.iter().map(|f| f[channel]).collect::<Vec<_>>(), hz, rate);
            early += band[..split].iter().map(|x| x * x).sum::<f64>();
            late += band[split..].iter().map(|x| x * x).sum::<f64>();
        }
        total += 10.0 * (early.max(1e-30) / late.max(1e-30)).log10();
    }
    total / MID_BANDS_HZ.len() as f64
}

/// Steady-state gain of the left output for a sine into both inputs, dB.
pub fn sine_gain_db(settings: &Settings, rate: f64, hz: f64) -> f64 {
    let mut engine = Engine::new(rate);
    engine.settings = *settings;
    let settle = (SINE_SETTLE_S * rate) as usize;
    let total = settle + (SINE_MEASURE_S * rate) as usize;
    let (mut input, mut output) = (0.0, 0.0);
    for n in 0..total {
        let x = (TAU * hz * n as f64 / rate).sin();
        let y = engine.process_frame([x, x]);
        if n >= settle {
            input += x * x;
            output += y[0] * y[0];
        }
    }
    10.0 * (output / input).log10()
}

/// Pearson correlation of left and right.
pub fn correlation(frames: &[[f64; 2]]) -> f64 {
    let (mut lr, mut ll, mut rr) = (0.0, 0.0, 0.0);
    for f in frames {
        lr += f[0] * f[1];
        ll += f[0] * f[0];
        rr += f[1] * f[1];
    }
    lr / (ll * rr).sqrt().max(1e-30)
}
