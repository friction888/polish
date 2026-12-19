//! General-purpose filters for any Polish plugin: analog prototypes (up to 3rd order) taken through the
//! bilinear transform (Yeh, Abel & Smith, DAFx-07), RBJ cookbook shapes, cascades, LR4 crossovers and a
//! fixed delay. Mono `f64`; run one per channel.
//! The RBJ bell and shelf come from `biquad`.

use crate::biquad::Coefficients;
use std::f64::consts::{PI, TAU};

/// Analog polynomial in s, lowest power first: [c0, c1, c2, c3] means c0 + c1·s + c2·s² + c3·s³.
type Analog = [f64; 4];

/// Bilinear transform s = c·(1 − z⁻¹)/(1 + z⁻¹) of a ratio of analog polynomials of `order` ≤ 3.
/// Returns normalised (b, a) with a[0] = 1.
fn bilinear(numerator: Analog, denominator: Analog, order: usize, c: f64) -> ([f64; 4], [f64; 4]) {
    let map = |polynomial: Analog| {
        let mut out = [0.0; 4];
        for (power, &coefficient) in polynomial.iter().enumerate().take(order + 1) {
            // (1 − z)^power · (1 + z)^(order − power), in powers of z = z⁻¹.
            let mut term = [0.0; 4];
            term[0] = coefficient * c.powi(power as i32);
            for factor in 0..order {
                let sign = if factor < power { -1.0 } else { 1.0 };
                for k in (1..=order).rev() {
                    term[k] += sign * term[k - 1];
                }
            }
            out.iter_mut().zip(term).for_each(|(o, t)| *o += t);
        }
        out
    };
    let (b, a) = (map(numerator), map(denominator));
    (b.map(|x| x / a[0]), a.map(|x| x / a[0]))
}

/// Direct form II transposed, up to third order (first and second order leave the top terms at zero).
#[derive(Clone, Copy, Debug)]
pub struct Filter {
    b: [f64; 4],
    a: [f64; 4],
    state: [f64; 3],
}

impl Default for Filter {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Filter {
    /// Passes the signal unchanged (usable in `const` tables).
    pub const IDENTITY: Self = Self { b: [1.0, 0.0, 0.0, 0.0], a: [1.0, 0.0, 0.0, 0.0], state: [0.0; 3] };

    /// Any analog transfer function up to third order, discretised at `rate` (no prewarping, as in Yeh).
    pub fn analog(numerator: Analog, denominator: Analog, order: usize, rate: f64) -> Self {
        let (b, a) = bilinear(numerator, denominator, order, 2.0 * rate);
        Self { b, a, state: [0.0; 3] }
    }

    /// Prewarped first-order low-pass: exact −3 dB corner at any rate.
    pub fn low_pass_1(hz: f64, rate: f64) -> Self {
        let w = prewarped(hz, rate);
        Self::analog([w, 0.0, 0.0, 0.0], [w, 1.0, 0.0, 0.0], 1, rate)
    }

    pub fn high_pass_1(hz: f64, rate: f64) -> Self {
        let w = prewarped(hz, rate);
        Self::analog([0.0, 1.0, 0.0, 0.0], [w, 1.0, 0.0, 0.0], 1, rate)
    }

    pub fn low_pass(hz: f64, q: f64, rate: f64) -> Self {
        let w = prewarped(hz, rate);
        Self::analog([w * w, 0.0, 0.0, 0.0], [w * w, w / q, 1.0, 0.0], 2, rate)
    }

    pub fn high_pass(hz: f64, q: f64, rate: f64) -> Self {
        let w = prewarped(hz, rate);
        Self::analog([0.0, 0.0, 1.0, 0.0], [w * w, w / q, 1.0, 0.0], 2, rate)
    }

    /// RBJ peaking bell.
    pub fn bell(hz: f64, q: f64, gain_db: f64, rate: f64) -> Self {
        Self::from(Coefficients::bell(hz, q, gain_db, rate))
    }

    /// RBJ high shelf, shelf slope 1.
    pub fn high_shelf(hz: f64, gain_db: f64, rate: f64) -> Self {
        Self::from(Coefficients::high_shelf(hz, std::f64::consts::FRAC_1_SQRT_2, gain_db, rate))
    }

    /// Takes another filter's coefficients and keeps this one's state (for knob changes).
    pub fn retune(&mut self, other: Self) {
        self.b = other.b;
        self.a = other.a;
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.state[0];
        self.state[0] = self.b[1] * x - self.a[1] * y + self.state[1];
        self.state[1] = self.b[2] * x - self.a[2] * y + self.state[2];
        self.state[2] = self.b[3] * x - self.a[3] * y;
        y
    }

    pub fn magnitude_db(&self, hz: f64, rate: f64) -> f64 {
        let w = TAU * hz / rate;
        let evaluate = |c: &[f64; 4]| {
            c.iter().enumerate().fold((0.0, 0.0), |(re, im), (k, v)| (re + v * (k as f64 * w).cos(), im - v * (k as f64 * w).sin()))
        };
        let ((br, bi), (ar, ai)) = (evaluate(&self.b), evaluate(&self.a));
        10.0 * ((br * br + bi * bi) / (ar * ar + ai * ai)).max(1e-30).log10()
    }
}

/// Analog corner that lands exactly on `hz` after the bilinear transform at `rate`.
fn prewarped(hz: f64, rate: f64) -> f64 {
    let hz = hz.min(0.49 * rate);
    2.0 * rate * (PI * hz / rate).tan()
}


impl From<Coefficients> for Filter {
    fn from(c: Coefficients) -> Self {
        let [b0, b1, b2, a1, a2] = c.values();
        Self { b: [b0, b1, b2, 0.0], a: [1.0, a1, a2, 0.0], state: [0.0; 3] }
    }
}

/// Several filters in series.
#[derive(Clone, Copy, Debug)]
pub struct Cascade<const N: usize> {
    pub stages: [Filter; N],
}

impl<const N: usize> Default for Cascade<N> {
    fn default() -> Self {
        Self { stages: [Filter::default(); N] }
    }
}

impl<const N: usize> Cascade<N> {
    pub fn process(&mut self, x: f64) -> f64 {
        self.stages.iter_mut().fold(x, |sample, stage| stage.process(sample))
    }

    pub fn retune(&mut self, other: Self) {
        self.stages.iter_mut().zip(other.stages).for_each(|(stage, new)| stage.retune(new));
    }

    pub fn magnitude_db(&self, hz: f64, rate: f64) -> f64 {
        self.stages.iter().map(|stage| stage.magnitude_db(hz, rate)).sum()
    }
}

/// Linkwitz–Riley 4th order (two Butterworth stages).
pub fn lr4_low(hz: f64, rate: f64) -> Cascade<2> {
    let stage = Filter::low_pass(hz, std::f64::consts::FRAC_1_SQRT_2, rate);
    Cascade { stages: [stage; 2] }
}

pub fn lr4_high(hz: f64, rate: f64) -> Cascade<2> {
    let stage = Filter::high_pass(hz, std::f64::consts::FRAC_1_SQRT_2, rate);
    Cascade { stages: [stage; 2] }
}

/// Fixed delay at the base rate.
#[derive(Clone, Debug)]
pub struct Delay<const N: usize> {
    buffer: [f64; N],
    position: usize,
}

impl<const N: usize> Default for Delay<N> {
    fn default() -> Self {
        Self { buffer: [0.0; N], position: 0 }
    }
}

impl<const N: usize> Delay<N> {
    /// Returns the sample pushed N calls ago.
    pub fn process(&mut self, x: f64) -> f64 {
        let out = self.buffer[self.position];
        self.buffer[self.position] = x;
        self.position = (self.position + 1) % N;
        out
    }
}

/// Audio-taper potentiometer: about 10 % resistance at mid rotation.
pub fn audio_taper(rotation: f64) -> f64 {
    (10f64.powf(2.0 * rotation.clamp(0.0, 1.0)) - 1.0) / 99.0
}

/// Logarithmic sweep between two frequencies.
pub fn log_sweep(position: f64, low_hz: f64, high_hz: f64) -> f64 {
    low_hz * (high_hz / low_hz).powf(position.clamp(0.0, 1.0))
}

/// Samples the cubic interpolation reads beyond the requested delay.
const INTERPOLATION_MARGIN: usize = 4;

/// Delay line (`f64`, mono) read at any fractional distance with 4-point cubic Hermite interpolation; linear
/// interpolation inside a feedback loop would low-pass the tail (see plugins/reverb/RESEARCH.md).
///
/// The buffer is a power of two long so indices wrap with a mask instead of a division; reads still clamp
/// to the requested capacity, so the output is the same as with a buffer of exactly that length.
pub struct FractionalDelay {
    buffer: Vec<f64>,
    mask: usize,
    oldest_ago: usize,
    write: usize,
}

impl FractionalDelay {
    pub fn new(capacity: usize) -> Self {
        let length = capacity + INTERPOLATION_MARGIN;
        let buffer = vec![0.0; length.next_power_of_two()];
        Self { mask: buffer.len() - 1, buffer, oldest_ago: length - 1, write: 0 }
    }

    pub fn push(&mut self, x: f64) {
        self.buffer[self.write] = x;
        self.write = (self.write + 1) & self.mask;
    }

    /// The sample pushed `ago` pushes back (0 = the newest).
    pub fn at(&self, ago: usize) -> f64 {
        self.buffer[self.write.wrapping_sub(1 + ago.min(self.oldest_ago)) & self.mask]
    }

    pub fn read(&self, delay: f64) -> f64 {
        let whole = delay.floor();
        let t = delay - whole;
        let n = whole as usize;
        let newer = self.at(n.saturating_sub(1));
        let (a, b, older) = (self.at(n), self.at(n + 1), self.at(n + 2));
        let c1 = 0.5 * (b - newer);
        let c2 = newer - 2.5 * a + 2.0 * b - 0.5 * older;
        let c3 = 0.5 * (older - newer) + 1.5 * (a - b);
        ((c3 * t + c2) * t + c1) * t + a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    #[test]
    fn corners_land_where_asked() {
        assert!((Filter::low_pass_1(1_000.0, RATE).magnitude_db(1_000.0, RATE) + 3.01).abs() < 0.02);
        assert!((Filter::high_pass_1(720.0, RATE).magnitude_db(720.0, RATE) + 3.01).abs() < 0.02);
        assert!((lr4_low(150.0, RATE).magnitude_db(150.0, RATE) + 6.02).abs() < 0.05);
        assert!(Filter::low_pass(1_000.0, 0.707, RATE).magnitude_db(100.0, RATE).abs() < 0.01);
    }

    #[test]
    fn third_order_bilinear_matches_cascade_of_lower_orders() {
        // (s+1)(s+2)(s+3)/((s+4)(s+5)(s+6)) as one third-order filter, and as two sections in series.
        let third = Filter::analog([6.0, 11.0, 6.0, 1.0], [120.0, 74.0, 15.0, 1.0], 3, 10.0);
        let first = Filter::analog([1.0, 1.0, 0.0, 0.0], [4.0, 1.0, 0.0, 0.0], 1, 10.0);
        let second = Filter::analog([6.0, 5.0, 1.0, 0.0], [30.0, 11.0, 1.0, 0.0], 2, 10.0);
        for hz in [0.1, 0.5, 1.0, 3.0] {
            let cascade = first.magnitude_db(hz, 10.0) + second.magnitude_db(hz, 10.0);
            assert!((third.magnitude_db(hz, 10.0) - cascade).abs() < 1e-9, "{hz} Hz");
        }
    }

    #[test]
    fn delay_is_exact() {
        let mut delay = Delay::<3>::default();
        let out: Vec<f64> = (1..=5).map(|n| delay.process(n as f64)).collect();
        assert_eq!(out, [0.0, 0.0, 0.0, 1.0, 2.0]);
    }

    #[test]
    fn hermite_reads_whole_and_half_samples() {
        let mut line = FractionalDelay::new(16);
        for n in 0..10 {
            line.push(n as f64);
        }
        assert_eq!(line.read(0.0), 9.0);
        assert_eq!(line.read(3.0), 6.0);
        assert!((line.read(3.5) - 5.5).abs() < 1e-12, "a ramp interpolates exactly");
    }

    #[test]
    fn masked_delay_reads_like_an_exact_length_ring() {
        // The old ring: exactly capacity + margin long, wrapped with `%`, reads clamped to its length.
        let capacity = 37;
        let length = capacity + INTERPOLATION_MARGIN;
        let mut reference = vec![0.0; length];
        let mut write = 0;
        let mut line = FractionalDelay::new(capacity);
        for n in 0..500 {
            let x = (n as f64 * 0.37).sin();
            reference[write] = x;
            write = (write + 1) % length;
            line.push(x);
            for ago in [0, 1, 5, capacity, length - 1, length + 10] {
                let expected = reference[(write + length - 1 - ago.min(length - 1)) % length];
                assert_eq!(line.at(ago), expected, "sample {n}, ago {ago}");
            }
        }
    }
}
