//! Static clipping curves with first-order antiderivative anti-aliasing (ADAA, Parker, Zavalishin &
//! Le Bivic, DAFx-16). No oversampling and no buffering, so zero latency on its own; with ADAA a hard clipper needs 4× oversampling instead of 12× for the same
//! alias level. Each curve is scaled by its device voltage: f_V(x) = V·f(x / V).

/// Where differences between samples are too small to divide by, the curve itself is used.
const ADAA_EPSILON: f64 = 1e-6;
/// Bias that makes the Tube curve asymmetric (even harmonics), as in the exciter.
const TUBE_BIAS: f64 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// u / (1 + |u|): slow knee, keeps growing — feedback diodes, germanium.
    Soft,
    /// tanh: silicon diodes to ground, transistor stages.
    Tanh,
    /// Clamp at ±1: op-amp rails, fuzz.
    Hard,
    /// Biased tanh with unity slope at zero: tubes, CMOS.
    Tube,
}

impl Curve {
    pub fn shape(self, u: f64) -> f64 {
        match self {
            Self::Soft => u / (1.0 + u.abs()),
            Self::Tanh => u.tanh(),
            Self::Hard => u.clamp(-1.0, 1.0),
            Self::Tube => ((u + TUBE_BIAS).tanh() - TUBE_BIAS.tanh()) / tube_slope(),
        }
    }

    pub fn antiderivative(self, u: f64) -> f64 {
        match self {
            Self::Soft => u.abs() - u.abs().ln_1p(),
            Self::Tanh => log_cosh(u),
            Self::Hard => {
                if u.abs() <= 1.0 {
                    0.5 * u * u
                } else {
                    u.abs() - 0.5
                }
            }
            Self::Tube => (log_cosh(u + TUBE_BIAS) - u * TUBE_BIAS.tanh()) / tube_slope(),
        }
    }
}

fn tube_slope() -> f64 {
    1.0 - TUBE_BIAS.tanh().powi(2)
}

/// ln(cosh x), stable for large |x|.
pub(crate) fn log_cosh(x: f64) -> f64 {
    let a = x.abs();
    a + (-2.0 * a).exp().ln_1p() - std::f64::consts::LN_2
}

/// One clipping device with its ADAA memory.
#[derive(Clone, Copy, Debug)]
pub struct Clipper {
    curve: Curve,
    volts: f64,
    previous: f64,
}

impl Clipper {
    pub fn new(curve: Curve, volts: f64) -> Self {
        Self { curve, volts, previous: 0.0 }
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let u = x / self.volts;
        let difference = u - self.previous;
        let y = if difference.abs() < ADAA_EPSILON {
            self.curve.shape(0.5 * (u + self.previous))
        } else {
            (self.curve.antiderivative(u) - self.curve.antiderivative(self.previous)) / difference
        };
        self.previous = u;
        self.volts * y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURVES: [Curve; 4] = [Curve::Soft, Curve::Tanh, Curve::Hard, Curve::Tube];

    #[test]
    fn antiderivatives_match_their_curves() {
        for curve in CURVES {
            for u in [-7.0, -1.3, -0.4, 0.0, 0.2, 0.9, 1.5, 12.0] {
                let h = 1e-5;
                let slope = (curve.antiderivative(u + h) - curve.antiderivative(u - h)) / (2.0 * h);
                assert!((slope - curve.shape(u)).abs() < 1e-6, "{curve:?} at {u}");
            }
        }
    }

    #[test]
    fn small_signals_pass_at_unity_and_large_ones_are_limited() {
        for curve in CURVES {
            assert!((curve.shape(1e-4) / 1e-4 - 1.0).abs() < 1e-3, "{curve:?}");
            assert!(curve.shape(50.0).abs() < 1.5, "{curve:?}");
        }
        assert!(Curve::Tube.shape(3.0) < -Curve::Tube.shape(-3.0), "tube is asymmetric");
    }

    #[test]
    fn clipper_scales_by_device_voltage() {
        let mut clipper = Clipper::new(Curve::Hard, 0.6);
        let out: Vec<f64> = (0..100).map(|n| clipper.process(5.0 * (n as f64 * 0.3).sin())).collect();
        assert!(out.iter().all(|y| y.abs() <= 0.6 + 1e-12));
        assert!(out.iter().any(|y| y.abs() > 0.59));
    }
}
