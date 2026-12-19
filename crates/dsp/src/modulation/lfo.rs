//! What every module shares: the sine LFO, knob smoothing and the equal-power mix.

use std::f64::consts::{FRAC_PI_2, TAU};

/// Knob moves glide over about this long, so a delay or a filter never jumps (no clicks).
const SMOOTHING_MS: f64 = 20.0;

/// A sine LFO. The left channel reads the phase, the right reads it `spread` degrees later.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lfo {
    /// Position in the cycle, 0..1.
    pub phase: f64,
}

impl Lfo {
    /// −1…+1 for both channels.
    pub fn values(&self, spread_degrees: f64) -> [f64; 2] {
        [(TAU * self.phase).sin(), (TAU * (self.phase + spread_degrees / 360.0)).sin()]
    }

    pub fn advance(&mut self, rate_hz: f64, sample_rate: f64) {
        self.phase = (self.phase + rate_hz / sample_rate).fract();
    }
}

/// A one-pole glide towards the knob's value. Starts at the first value it is given.
#[derive(Clone, Copy, Debug)]
pub struct Smoothed {
    value: Option<f64>,
    coefficient: f64,
}

impl Smoothed {
    pub fn new(sample_rate: f64) -> Self {
        Self { value: None, coefficient: (-1.0 / (SMOOTHING_MS * 1e-3 * sample_rate)).exp() }
    }

    pub fn next(&mut self, target: f64) -> f64 {
        let value = match self.value {
            Some(value) => target + self.coefficient * (value - target),
            None => target,
        };
        self.value = Some(value);
        value
    }
}

/// Dry and wet gains of the equal-power law: 50 % gives equal dry and wet (full notches).
pub fn mix_gains(mix: f64) -> (f64, f64) {
    let angle = FRAC_PI_2 * mix.clamp(0.0, 1.0);
    (angle.cos(), angle.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_offsets_the_right_channel() {
        let lfo = Lfo { phase: 0.0 };
        let [left, right] = lfo.values(90.0);
        assert!(left.abs() < 1e-12 && (right - 1.0).abs() < 1e-12);
        let (dry, wet) = mix_gains(0.5);
        assert!((dry - wet).abs() < 1e-12);
        assert_eq!(mix_gains(0.0), (1.0, 0.0));
    }
}
