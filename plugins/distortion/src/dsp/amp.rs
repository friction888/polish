//! Amp stage: preamp gain into a tube curve, then the '59 Bassman tone stack (Yeh & Smith, DAFx-06),
//! exact third-order transfer function through the bilinear transform.

use polish_dsp::filters::{Filter, audio_taper};
use polish_dsp::units::db_to_gain;
use polish_dsp::shaper::{Clipper, Curve};
use super::{AmpSettings, Voicing};
use std::f64::consts::TAU;

const C1: f64 = 250e-12;
const C2: f64 = 20e-9;
const C3: f64 = 20e-9;
const R1: f64 = 250e3;
const R2: f64 = 1e6;
const R3: f64 = 25e3;
const R4: f64 = 56e3;
/// The Gain knob moves ±12 dB around each voicing's preamp gain.
const GAIN_KNOB_RANGE_DB: f64 = 24.0;
const TUBE_VOLTS: f64 = 1.0;
const NOON: f64 = 0.5;

impl Voicing {
    /// Preamp gain (design values; their distortion is measured in the tests and RESEARCH.md).
    fn preamp_db(self) -> f64 {
        match self {
            Self::Clean => 0.0,
            Self::Crunch => 18.0,
            Self::Lead => 32.0,
            Self::Bass => 6.0,
        }
    }
}

/// Analog tone stack (numerator, denominator), lowest power of s first. t = treble, m = mid,
/// l = bass, each 0–1 (bass already through its log taper).
fn bassman(t: f64, m: f64, l: f64) -> ([f64; 4], [f64; 4]) {
    let b1 = t * C1 * R1 + m * C3 * R3 + l * (C1 * R2 + C2 * R2) + (C1 * R3 + C2 * R3);
    let b2 = t * (C1 * C2 * R1 * R4 + C1 * C3 * R1 * R4) - m * m * (C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
        + m * (C1 * C3 * R1 * R3 + C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
        + l * (C1 * C2 * R1 * R2 + C1 * C2 * R2 * R4 + C1 * C3 * R2 * R4)
        + l * m * (C1 * C3 * R2 * R3 + C2 * C3 * R2 * R3)
        + (C1 * C2 * R1 * R3 + C1 * C2 * R3 * R4 + C1 * C3 * R3 * R4);
    let c123 = C1 * C2 * C3;
    let b3 = l * m * (c123 * R1 * R2 * R3 + c123 * R2 * R3 * R4) - m * m * (c123 * R1 * R3 * R3 + c123 * R3 * R3 * R4)
        + m * (c123 * R1 * R3 * R3 + c123 * R3 * R3 * R4)
        + t * c123 * R1 * R3 * R4
        - t * m * c123 * R1 * R3 * R4
        + t * l * c123 * R1 * R2 * R4;
    let a1 = (C1 * R1 + C1 * R3 + C2 * R3 + C2 * R4 + C3 * R4) + m * C3 * R3 + l * (C1 * R2 + C2 * R2);
    let a2 = m * (C1 * C3 * R1 * R3 - C2 * C3 * R3 * R4 + C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
        + l * m * (C1 * C3 * R2 * R3 + C2 * C3 * R2 * R3)
        - m * m * (C1 * C3 * R3 * R3 + C2 * C3 * R3 * R3)
        + l * (C1 * C2 * R2 * R4 + C1 * C2 * R1 * R2 + C1 * C3 * R2 * R4 + C2 * C3 * R2 * R4)
        + (C1 * C2 * R1 * R4 + C1 * C3 * R1 * R4 + C1 * C2 * R3 * R4 + C1 * C2 * R1 * R3 + C1 * C3 * R3 * R4 + C2 * C3 * R3 * R4);
    let a3 = l * m * (c123 * R1 * R2 * R3 + c123 * R2 * R3 * R4) - m * m * (c123 * R1 * R3 * R3 + c123 * R3 * R3 * R4)
        + m * (c123 * R3 * R3 * R4 + c123 * R1 * R3 * R3 - c123 * R1 * R3 * R4)
        + l * c123 * R1 * R2 * R4
        + c123 * R1 * R3 * R4;
    ([0.0, b1, b2, b3], [1.0, a1, a2, a3])
}

fn analog_magnitude((numerator, denominator): ([f64; 4], [f64; 4]), hz: f64) -> f64 {
    let w = TAU * hz;
    // s^k = (jw)^k: real parts from k = 0, 2; imaginary from k = 1, 3.
    let evaluate = |c: [f64; 4]| (c[0] - c[2] * w * w, c[1] * w - c[3] * w * w * w);
    let ((nr, ni), (dr, di)) = (evaluate(numerator), evaluate(denominator));
    ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt()
}

/// 1 / the stack's peak gain with every knob at noon, so a neutral amp doesn't lose level.
fn noon_normalisation() -> f64 {
    let stack = bassman(NOON, NOON, audio_taper(NOON));
    let peak = (0..200).map(|step| analog_magnitude(stack, 30.0 * 1.035f64.powi(step))).fold(0.0, f64::max);
    1.0 / peak
}

#[derive(Clone, Copy, Debug)]
pub struct Amp {
    enabled: bool,
    gain: f64,
    tube: Clipper,
    stack: Filter,
    normalisation: f64,
}

impl Default for Amp {
    fn default() -> Self {
        Self { enabled: false, gain: 1.0, tube: Clipper::new(Curve::Tube, TUBE_VOLTS), stack: Filter::default(), normalisation: noon_normalisation() }
    }
}

impl Amp {
    pub fn configure(&mut self, settings: &AmpSettings, rate: f64) {
        self.enabled = settings.enabled;
        self.gain = db_to_gain(settings.voicing.preamp_db() + (settings.gain - NOON) * GAIN_KNOB_RANGE_DB);
        let (numerator, denominator) = bassman(settings.treble, settings.mid, audio_taper(settings.bass));
        self.stack.retune(Filter::analog(numerator, denominator, 3, rate));
    }

    pub fn process(&mut self, x: f64) -> f64 {
        if !self.enabled {
            return x;
        }
        self.normalisation * self.stack.process(self.tube.process(self.gain * x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noon_stack_has_the_bassman_mid_scoop() {
        // Yeh & Smith fig. 3: at t = m = l = 0.5 the stack dips in the mids, between bass and treble.
        let stack = bassman(NOON, NOON, audio_taper(NOON));
        let db = |hz| 20.0 * (analog_magnitude(stack, hz) * noon_normalisation()).log10();
        let (bass, mids, treble) = (db(80.0), db(500.0), db(5_000.0));
        assert!(mids < bass - 3.0 && mids < treble - 3.0, "80 Hz {bass:.1}, 500 Hz {mids:.1}, 5 kHz {treble:.1}");
        assert!(bass.max(treble) <= 0.01);
    }

    #[test]
    fn knobs_move_their_own_bands() {
        let db = |t, m, l, hz| 20.0 * analog_magnitude(bassman(t, m, audio_taper(l)), hz).log10();
        assert!(db(1.0, 0.5, 0.5, 5_000.0) > db(0.0, 0.5, 0.5, 5_000.0) + 6.0, "treble");
        assert!(db(0.5, 0.5, 1.0, 60.0) > db(0.5, 0.5, 0.0, 60.0) + 6.0, "bass");
        assert!(db(0.5, 1.0, 0.5, 600.0) > db(0.5, 0.0, 0.5, 600.0) + 3.0, "mid");
    }

    #[test]
    fn digital_stack_follows_the_analog_one() {
        let rate = 192_000.0;
        let analog = bassman(0.3, 0.7, audio_taper(0.6));
        let digital = Filter::analog(analog.0, analog.1, 3, rate);
        for hz in [50.0, 300.0, 1_000.0, 4_000.0] {
            let expected = 20.0 * analog_magnitude(analog, hz).log10();
            assert!((digital.magnitude_db(hz, rate) - expected).abs() < 0.1, "{hz} Hz");
        }
    }
}
