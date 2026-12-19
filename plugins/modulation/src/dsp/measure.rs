//! What the assistant reads off the settings: pitch wobble in cents, and how the output survives a mono
//! fold-down. RESEARCH.md "The one formula" and "Mono compatibility".

use super::comb::{CombShape, MAX_FEEDBACK as COMB_MAX_FEEDBACK};
use super::lfo::{Lfo, mix_gains};
use super::phaser::{MAX_FEEDBACK as PHASER_MAX_FEEDBACK, PhaserSettings, allpass_coefficient};
use super::{Engine, Frame, Settings};
use std::f64::consts::TAU;

/// Wobble is read at concert A, the middle of most melodies' fundamentals.
pub const LISTENING_HZ: f64 = 440.0;
/// Points per LFO cycle when the phaser's wobble is found numerically.
const WOBBLE_STEPS: usize = 2_000;
/// The mono check renders this much pink noise and skips the start while the delays fill.
const MONO_SECONDS: f64 = 2.0;
const MONO_SETTLE_SECONDS: f64 = 0.25;
pub const MEASURE_RATE: f64 = 48_000.0;

pub fn cents(ratio: f64) -> f64 {
    1200.0 * ratio.log2()
}

/// Peak pitch deviation of a modulated delay: 1 + 2π·f·A (Dattorro 1997 §4.4.2).
pub fn comb_wobble_cents(shape: &CombShape) -> f64 {
    cents(1.0 + TAU * shape.rate_hz * shape.peak_ms * 1e-3)
}

/// Peak pitch deviation of the phaser's wet path at `LISTENING_HZ`: the fastest change of the chain's
/// phase over one LFO cycle, as a frequency ratio. Feedback is left out (ponytail: it bends the phase a
/// little more near the notches; measure it if presets need high feedback and an exact readout).
pub fn phaser_wobble_cents(settings: &PhaserSettings) -> f64 {
    let stages = settings.stages.count() as f64;
    let phase_at = |cycle: f64| {
        let lfo = Lfo { phase: cycle };
        let corner = settings.corners_hz(&lfo)[0];
        -2.0 * stages * (LISTENING_HZ / corner).atan()
    };
    let step = 1.0 / WOBBLE_STEPS as f64;
    let fastest = (0..WOBBLE_STEPS).map(|n| (phase_at((n as f64 + 1.0) * step) - phase_at(n as f64 * step)).abs()).fold(0.0, f64::max);
    let radians_per_second = fastest / step * settings.rate_hz;
    cents(1.0 + radians_per_second / (TAU * LISTENING_HZ))
}

/// Which module wobbles most, and by how much (± cents). Off modules don't count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wobble {
    pub cents: f64,
    pub module: Module,
    pub rate_hz: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    Phaser,
    Flanger,
    Chorus,
}

pub fn module_wobbles(settings: &Settings) -> [(Module, bool, f64, f64); 3] {
    [
        (Module::Phaser, settings.phaser.enabled, phaser_wobble_cents(&settings.phaser), settings.phaser.rate_hz),
        (Module::Flanger, settings.flanger.enabled, comb_wobble_cents(&(&settings.flanger).into()), settings.flanger.rate_hz),
        (Module::Chorus, settings.chorus.enabled, comb_wobble_cents(&(&settings.chorus).into()), settings.chorus.rate_hz),
    ]
}

pub fn wobble(settings: &Settings) -> Option<Wobble> {
    module_wobbles(settings)
        .into_iter()
        .filter(|(_, enabled, ..)| *enabled)
        .map(|(module, _, cents, rate_hz)| Wobble { cents, module, rate_hz })
        .max_by(|a, b| a.cents.total_cmp(&b.cents))
}

/// How a stereo output folds to mono.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mono {
    /// +1 same on both sides, 0 unrelated, −1 opposite.
    pub correlation: f64,
    /// Level of (L + R)/2 against the average channel level, dB (≤ 0).
    pub loss_db: f64,
}

pub fn mono_of(frames: &[Frame]) -> Mono {
    let (mut left, mut right, mut product, mut sum) = (0.0, 0.0, 0.0, 0.0);
    for [l, r] in frames {
        left += l * l;
        right += r * r;
        product += l * r;
        sum += (0.5 * (l + r)).powi(2);
    }
    let power = (left * right).sqrt().max(1e-30);
    Mono { correlation: product / power, loss_db: 10.0 * (sum / (0.5 * (left + right)).max(1e-30)).log10() }
}

/// Renders pink noise (the same on both channels) through the plugin's settings and folds the output.
pub fn mono_on_pink_noise(settings: &Settings) -> Mono {
    let mut engine = Engine::new(MEASURE_RATE);
    let skip = (MONO_SETTLE_SECONDS * MEASURE_RATE) as usize;
    let output: Vec<Frame> = pink_noise((MONO_SECONDS * MEASURE_RATE) as usize).into_iter().map(|x| engine.process([x, x], settings)).skip(skip).collect();
    mono_of(&output)
}

/// Pink noise from Paul Kellet's economy filter on a fixed-seed white noise, about −20 dBFS RMS.
pub fn pink_noise(count: usize) -> Vec<f64> {
    let mut seed = 0x2545_f491u32;
    let (mut b0, mut b1, mut b2) = (0.0, 0.0, 0.0);
    (0..count)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let white = seed as f64 / u32::MAX as f64 * 2.0 - 1.0;
            b0 = 0.99765 * b0 + white * 0.0990460;
            b1 = 0.96300 * b1 + white * 0.2965164;
            b2 = 0.57000 * b2 + white * 1.0526913;
            0.05 * (b0 + b1 + b2 + white * 0.1848)
        })
        .collect()
}

/// A complex number as (re, im), enough for drawing responses.
type Complex = (f64, f64);

fn multiply(a: Complex, b: Complex) -> Complex {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

fn divide(a: Complex, b: Complex) -> Complex {
    let denominator = (b.0 * b.0 + b.1 * b.1).max(1e-30);
    ((a.0 * b.0 + a.1 * b.1) / denominator, (a.1 * b.0 - a.0 * b.1) / denominator)
}

/// Dry + wet blend of a wet path `h` that is fed back by `feedback`: dry + wet·h/(1 − g·h).
fn blend(h: Complex, feedback: f64, mix: f64) -> Complex {
    let looped = divide(h, (1.0 - feedback * h.0, -feedback * h.1));
    let (dry, wet) = mix_gains(mix);
    (dry + wet * looped.0, wet * looped.1)
}

/// Magnitude (dB) of the left channel at `hz`, for the modules that are on, at their LFO positions
/// (`lfos`: phaser, flanger, chorus). What the graph draws.
pub fn response_db(settings: &Settings, lfos: [Lfo; 3], hz: f64, sample_rate: f64) -> f64 {
    let omega = TAU * hz / sample_rate;
    let z_inverse: Complex = (omega.cos(), -omega.sin());
    let mut total: Complex = (1.0, 0.0);
    let phaser = &settings.phaser;
    if phaser.enabled {
        let a = allpass_coefficient(phaser.corners_hz(&lfos[0])[0], sample_rate);
        let stage = divide((a + z_inverse.0, z_inverse.1), (1.0 + a * z_inverse.0, a * z_inverse.1));
        let chain = (0..phaser.stages.count()).fold((1.0, 0.0), |product, _| multiply(product, stage));
        total = multiply(total, blend(chain, phaser.feedback.clamp(-PHASER_MAX_FEEDBACK, PHASER_MAX_FEEDBACK), phaser.mix));
    }
    let combs: [(bool, CombShape, Lfo); 2] = [(settings.flanger.enabled, (&settings.flanger).into(), lfos[1]), (settings.chorus.enabled, (&settings.chorus).into(), lfos[2])];
    for (enabled, shape, lfo) in combs {
        if enabled {
            let delay_phase = -TAU * hz * shape.delays_ms(&lfo)[0] * 1e-3;
            let delayed = (delay_phase.cos(), delay_phase.sin());
            total = multiply(total, blend(delayed, shape.feedback.clamp(-COMB_MAX_FEEDBACK, COMB_MAX_FEEDBACK), shape.mix));
        }
    }
    10.0 * (total.0 * total.0 + total.1 * total.1).max(1e-30).log10()
}

/// The phaser's notch is at a stage phase of 45° for 4 stages; used by tests and by nothing else.
#[cfg(test)]
pub fn first_phaser_notch_hz(corner_hz: f64, stages: usize, sample_rate: f64) -> f64 {
    use std::f64::consts::PI;
    let stage_radians = PI / stages as f64;
    ((PI * corner_hz / sample_rate).tan() * (0.5 * stage_radians).tan()).atan() * sample_rate / PI
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::comb::{ChorusSettings, Comb, FlangerSettings};
    use crate::dsp::phaser::Phaser;
    use crate::dsp::test_signals::{RATE, sine};

    /// The largest pitch deviation of a signal, cents from `hz`, from its upward zero crossings.
    fn measured_wobble_cents(signal: &[f64], hz: f64) -> f64 {
        let crossings: Vec<f64> = signal
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
            .map(|(n, pair)| n as f64 + pair[0] / (pair[0] - pair[1]))
            .collect();
        crossings.windows(2).map(|pair| cents(RATE / (pair[1] - pair[0]) / hz).abs()).fold(0.0, f64::max)
    }

    /// The chorus's wet voice wobbles exactly what the formula says (±0.5 ¢): the default's ±8 ¢.
    #[test]
    fn chorus_pitch_matches_the_formula() {
        let shape = CombShape { mix: 1.0, ..CombShape::from(&ChorusSettings::default()) };
        let mut comb = Comb::new(RATE);
        let wet: Vec<f64> = sine(1_000.0, 0.5, 4.0).into_iter().map(|frame| comb.process(frame, &shape)[0]).skip(RATE as usize / 10).collect();
        let measured = measured_wobble_cents(&wet, 1_000.0);
        assert!((measured - comb_wobble_cents(&shape)).abs() < 0.5, "measured {measured}, formula {}", comb_wobble_cents(&shape));
        assert!((comb_wobble_cents(&shape) - 8.0).abs() < 0.1);
    }

    /// The phaser readout matches a 440 Hz tone through the phaser's wet path (±0.5 ¢).
    #[test]
    fn phaser_pitch_matches_the_readout() {
        let settings = PhaserSettings { mix: 1.0, enabled: true, ..PhaserSettings::default() };
        let mut phaser = Phaser::new(RATE);
        let wet: Vec<f64> = sine(LISTENING_HZ, 0.5, 3.0).into_iter().map(|frame| phaser.process(frame, &settings)[0]).skip(RATE as usize / 10).collect();
        let measured = measured_wobble_cents(&wet, LISTENING_HZ);
        assert!((measured - phaser_wobble_cents(&settings)).abs() < 0.5, "measured {measured}, readout {}", phaser_wobble_cents(&settings));
    }

    /// Every default sits at ±8 ¢ (RESEARCH.md "Default rule").
    #[test]
    fn defaults_wobble_eight_cents() {
        let settings = Settings::default();
        for (module, _, cents, _) in module_wobbles(&settings) {
            assert!((cents - 8.0).abs() < 0.2, "{module:?}: {cents}");
        }
        let flanger = FlangerSettings::default();
        assert!((comb_wobble_cents(&(&flanger).into()) - 8.0).abs() < 0.1);
    }

    /// Spread 0 keeps a mono input mono; the default chorus folds as measured in RESEARCH.md.
    #[test]
    fn mono_fold_matches_the_research_table() {
        let mut settings = Settings::default();
        settings.chorus.spread_degrees = 0.0;
        let mono = mono_on_pink_noise(&settings);
        assert!(mono.correlation > 0.9999 && mono.loss_db.abs() < 1e-3, "{mono:?}");
        let chorus = mono_on_pink_noise(&Settings::default());
        assert!((chorus.correlation - 0.75).abs() < 0.08 && (chorus.loss_db + 0.6).abs() < 0.3, "{chorus:?}");
    }

    /// The drawn curve is the heard response: a frozen phaser's notch is deep in both.
    #[test]
    fn drawn_response_has_the_phaser_notch() {
        let mut settings = Settings::default();
        settings.chorus.enabled = false;
        settings.phaser = PhaserSettings { enabled: true, depth_octaves: 0.0, centre_hz: 1_000.0, ..PhaserSettings::default() };
        let notch = first_phaser_notch_hz(1_000.0, 4, RATE);
        assert!(response_db(&settings, [Lfo::default(); 3], notch, RATE) < -40.0);
        assert!(response_db(&settings, [Lfo::default(); 3], 20.0, RATE) > 2.9);
    }
}
