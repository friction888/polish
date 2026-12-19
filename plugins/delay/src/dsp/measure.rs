//! How much echo the current settings give: clarity C50 of dry + echoes (Polish Reverb's measure and
//! bands), the echo level that hits a C50 target, and the tail length. RESEARCH.md "Objective metrics".

use super::{ECHO_OFF_DB, Engine, Frame, Mode, Settings};
use polish_dsp::filters::Filter;
use polish_dsp::units::db_to_gain;
use polish_dsp::reverb::measure::response_c50_db;
use std::f64::consts::FRAC_1_SQRT_2;

/// FIT LEVEL and the presets aim here: the top of Reverb's "clear" band (user 2026-11-21: +10 dB). Half a
/// dB under the +10 border (under C50's 1 dB JND), so a fitted level never reads "subtle".
pub const TARGET_C50_DB: f64 = 9.5;
/// The tail is counted down to −60 dB.
const TAIL_DB: f64 = 60.0;
const TAIL_PROBE_HZ: f64 = 1_000.0;
/// Measured responses stop here.
const MAX_RESPONSE_S: f64 = 30.0;
const RESPONSE_MARGIN_S: f64 = 0.1;
/// Impulse height: small enough that drive stays in its linear range.
const PROBE_AMPLITUDE: f64 = 0.01;
/// Bisection over 60 dB: 20 steps leave < 0.0001 dB.
const LEVEL_SEARCH_STEPS: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clarity {
    /// C50 at the set echo level, as if the dry signal plays too (also in Send mode).
    pub c50_db: f64,
    /// Echo level that gives `TARGET_C50_DB`; `None` when no level in range reaches it.
    pub fit_level_db: Option<f64>,
    /// Time for the echoes to fall 60 dB.
    pub tail_seconds: f64,
}

/// Time for the echoes to fall `TAIL_DB`, at least one echo: each repeat is 20·log10(g·|H(1 kHz)|) dB down.
pub fn tail_seconds(settings: &Settings, tempo_bpm: f64, rate: f64) -> f64 {
    let period = settings.time.seconds(tempo_bpm);
    let loss_db = -20.0 * loop_gain(settings, rate).max(1e-9).log10();
    period * (TAIL_DB / loss_db).max(1.0)
}

/// One pass through the loop filters at 1 kHz, dB.
pub fn loop_filter_db(settings: &Settings, rate: f64) -> f64 {
    Filter::high_pass(settings.tone.low_cut_hz, FRAC_1_SQRT_2, rate).magnitude_db(TAIL_PROBE_HZ, rate)
        + Filter::low_pass(settings.tone.high_cut_hz.min(0.45 * rate), FRAC_1_SQRT_2, rate).magnitude_db(TAIL_PROBE_HZ, rate)
}

/// Gain of one trip round the loop at 1 kHz: feedback × filters.
pub fn loop_gain(settings: &Settings, rate: f64) -> f64 {
    settings.feedback.clamp(0.0, super::MAX_FEEDBACK) * db_to_gain(loop_filter_db(settings, rate))
}

/// Echoes only (Send, 0 dB, no ducking) after an impulse into both inputs.
fn echo_response(settings: &Settings, tempo_bpm: f64, rate: f64, seconds: f64) -> Vec<Frame> {
    let probe = Settings { mode: Mode::Send, echo_level_db: 0.0, duck: 0.0, ..*settings };
    let mut engine = Engine::new(rate);
    engine.configure(&probe, tempo_bpm);
    (0..(seconds * rate) as usize)
        .map(|n| {
            let (frame, _) = engine.process(if n == 0 { [PROBE_AMPLITUDE; 2] } else { [0.0; 2] });
            frame.map(|x| x / PROBE_AMPLITUDE)
        })
        .collect()
}

/// C50 of dry + echoes, the echo level for the target, and the tail. Ping-pong echoes count on the side
/// they play. Responses stop at 30 s, so very long tails read slightly too clear.
pub fn clarity(settings: &Settings, tempo_bpm: f64, rate: f64) -> Clarity {
    let tail = tail_seconds(settings, tempo_bpm, rate);
    let echoes = echo_response(settings, tempo_bpm, rate, (tail + RESPONSE_MARGIN_S).min(MAX_RESPONSE_S));
    let c50_at = |gain: f64| {
        let response: Vec<Frame> = echoes.iter().enumerate().map(|(n, echo)| echo.map(|e| if n == 0 { 1.0 } else { 0.0 } + gain * e)).collect();
        response_c50_db(&response, rate)
    };
    Clarity { c50_db: c50_at(settings.echo_gain()), fit_level_db: fit_level(c50_at), tail_seconds: tail }
}

/// C50 falls as the echoes get louder; bisect on the level in dB.
fn fit_level(c50_at: impl Fn(f64) -> f64) -> Option<f64> {
    let (mut low, mut high) = (ECHO_OFF_DB, 0.0);
    if c50_at(db_to_gain(high)) > TARGET_C50_DB || c50_at(db_to_gain(low)) < TARGET_C50_DB {
        return None;
    }
    for _ in 0..LEVEL_SEARCH_STEPS {
        let middle = 0.5 * (low + high);
        if c50_at(db_to_gain(middle)) > TARGET_C50_DB {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(0.5 * (low + high))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signals::RATE;

    #[test]
    fn c50_matches_the_closed_form_and_fit_level_hits_the_target() {
        // Filters flat in the mid bands, T ≥ 50 ms: C50 = −10·log10(L² / (1 − g²)) (RESEARCH.md).
        let s = Settings { tone: super::super::loop_tone::ToneSettings { low_cut_hz: 20.0, high_cut_hz: 20_000.0, drive: 0.0 }, echo_level_db: -10.0, ..Settings::default() };
        let measured = clarity(&s, 120.0, RATE);
        let expected = -10.0 * (db_to_gain(-10.0).powi(2) / (1.0 - 0.25f64.powi(2))).log10();
        println!("C50 {:+.2} dB (closed form {expected:+.2}), fit level {:?}", measured.c50_db, measured.fit_level_db);
        assert!((measured.c50_db - expected).abs() < 0.3);
        let fitted = clarity(&Settings { echo_level_db: measured.fit_level_db.unwrap(), ..s }, 120.0, RATE);
        assert!((fitted.c50_db - TARGET_C50_DB).abs() < 0.05);
    }

    #[test]
    fn tail_counts_repeats_to_minus_60() {
        let s = Settings { tone: super::super::loop_tone::ToneSettings { low_cut_hz: 20.0, high_cut_hz: 20_000.0, drive: 0.0 }, feedback: 0.5, ..Settings::default() };
        let tail = tail_seconds(&s, 120.0, RATE);
        // −6.02 dB per repeat → ≈ 9.97 repeats of 0.5 s.
        assert!((tail - 0.5 * 60.0 / 6.0206).abs() < 0.05, "{tail}");
        assert!((tail_seconds(&Settings { feedback: 0.0, ..s }, 120.0, RATE) - 0.5).abs() < 1e-9);
    }

    #[test]
    #[ignore]
    fn print_default_level() {
        let found = clarity(&Settings::default(), 120.0, RATE);
        println!("defaults: C50 {:+.2} dB, fit level {:?}, tail {:.2} s", found.c50_db, found.fit_level_db, found.tail_seconds);
    }
}
