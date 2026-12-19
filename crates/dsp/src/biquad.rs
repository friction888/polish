//! The family's one second-order section: RBJ Audio EQ Cookbook designs, normalised coefficients and a
//! transposed direct form II state. Mastering's EQ, dynamic EQ, crossover, imager and character, and
//! Polish EQ all build on it; `filters::Filter` uses its bell and shelf.
//! ponytail: RBJ bells cramp near Nyquist; Vicanek-matched designs are the upgrade.

use num_complex::Complex64;
use std::f64::consts::PI;

/// Designs stay below Nyquist: a corner asked above this share of the rate is moved down to it.
const MAX_FREQUENCY_RATIO: f64 = 0.49;

/// Normalised so a0 = 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coefficients {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// (cos w0, alpha, A) of the cookbook for a corner kept below Nyquist.
fn cookbook(frequency_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> (f64, f64, f64) {
    let frequency = frequency_hz.min(MAX_FREQUENCY_RATIO * sample_rate);
    let (sin, cos) = (2.0 * PI * frequency / sample_rate).sin_cos();
    (cos, sin / (2.0 * q), 10f64.powf(gain_db / 40.0))
}

impl Coefficients {
    pub const IDENTITY: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    /// From cookbook order [b0, b1, b2, a0, a1, a2].
    pub fn normalized([b0, b1, b2, a0, a1, a2]: [f64; 6]) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    /// [b0, b1, b2, a1, a2].
    pub fn values(&self) -> [f64; 5] {
        [self.b0, self.b1, self.b2, self.a1, self.a2]
    }

    pub fn bell(frequency_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> Self {
        let (cos, alpha, a) = cookbook(frequency_hz, q, gain_db, sample_rate);
        Self::normalized([1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a])
    }

    pub fn low_shelf(frequency_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> Self {
        Self::normalized(low_shelf_terms(frequency_hz, q, gain_db, sample_rate))
    }

    pub fn high_shelf(frequency_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> Self {
        Self::normalized(high_shelf_terms(frequency_hz, q, gain_db, sample_rate))
    }

    /// A high shelf with half its gain taken off everywhere, so it pivots around 0 dB at its frequency.
    pub fn tilt(frequency_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> Self {
        let [b0, b1, b2, a0, a1, a2] = high_shelf_terms(frequency_hz, q, gain_db, sample_rate);
        let pivot = 1.0 / 10f64.powf(gain_db / 40.0);
        Self::normalized([b0 * pivot, b1 * pivot, b2 * pivot, a0, a1, a2])
    }

    pub fn low_pass(frequency_hz: f64, q: f64, sample_rate: f64) -> Self {
        let (cos, alpha, _) = cookbook(frequency_hz, q, 0.0, sample_rate);
        Self::normalized([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn high_pass(frequency_hz: f64, q: f64, sample_rate: f64) -> Self {
        let (cos, alpha, _) = cookbook(frequency_hz, q, 0.0, sample_rate);
        Self::normalized([(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    /// Constant 0 dB peak gain band-pass (also the dynamic bands' detector).
    pub fn band_pass(frequency_hz: f64, q: f64, sample_rate: f64) -> Self {
        let (cos, alpha, _) = cookbook(frequency_hz, q, 0.0, sample_rate);
        Self::normalized([alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn notch(frequency_hz: f64, q: f64, sample_rate: f64) -> Self {
        let (cos, alpha, _) = cookbook(frequency_hz, q, 0.0, sample_rate);
        Self::normalized([1.0, -2.0 * cos, 1.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn allpass(frequency_hz: f64, q: f64, sample_rate: f64) -> Self {
        let (cos, alpha, _) = cookbook(frequency_hz, q, 0.0, sample_rate);
        Self::normalized([1.0 - alpha, -2.0 * cos, 1.0 + alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    /// Bilinear first-order low- or high-pass, with zero second-order terms.
    pub fn first_order(frequency_hz: f64, sample_rate: f64, low_pass: bool) -> Self {
        let frequency = frequency_hz.min(MAX_FREQUENCY_RATIO * sample_rate);
        let k = (PI * frequency / sample_rate).tan();
        let a1 = (k - 1.0) / (k + 1.0);
        let (b0, b1) = if low_pass { (k / (k + 1.0), k / (k + 1.0)) } else { (1.0 / (k + 1.0), -1.0 / (k + 1.0)) };
        Self { b0, b1, b2: 0.0, a1, a2: 0.0 }
    }

    /// Complex response at z⁻¹ = `z1`.
    pub fn response(&self, z1: Complex64) -> Complex64 {
        let z2 = z1 * z1;
        (self.b0 + self.b1 * z1 + self.b2 * z2) / (1.0 + self.a1 * z1 + self.a2 * z2)
    }

    /// Exact magnitude at `frequency_hz`.
    pub fn magnitude_db(&self, frequency_hz: f64, sample_rate: f64) -> f64 {
        let z1 = Complex64::from_polar(1.0, -2.0 * PI * frequency_hz / sample_rate);
        20.0 * self.response(z1).norm().max(1e-12).log10()
    }
}

fn low_shelf_terms(frequency_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> [f64; 6] {
    let (cos, alpha, a) = cookbook(frequency_hz, q, gain_db, sample_rate);
    let shelf = 2.0 * a.sqrt() * alpha;
    [
        a * ((a + 1.0) - (a - 1.0) * cos + shelf),
        2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
        a * ((a + 1.0) - (a - 1.0) * cos - shelf),
        (a + 1.0) + (a - 1.0) * cos + shelf,
        -2.0 * ((a - 1.0) + (a + 1.0) * cos),
        (a + 1.0) + (a - 1.0) * cos - shelf,
    ]
}

fn high_shelf_terms(frequency_hz: f64, q: f64, gain_db: f64, sample_rate: f64) -> [f64; 6] {
    let (cos, alpha, a) = cookbook(frequency_hz, q, gain_db, sample_rate);
    let shelf = 2.0 * a.sqrt() * alpha;
    [
        a * ((a + 1.0) + (a - 1.0) * cos + shelf),
        -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
        a * ((a + 1.0) + (a - 1.0) * cos - shelf),
        (a + 1.0) - (a - 1.0) * cos + shelf,
        2.0 * ((a - 1.0) - (a + 1.0) * cos),
        (a + 1.0) - (a - 1.0) * cos - shelf,
    ]
}

/// Transposed direct form II; f64 state keeps low-frequency bands quiet.
#[derive(Clone, Copy, Debug, Default)]
pub struct BiquadState {
    s1: f64,
    s2: f64,
}

impl BiquadState {
    pub fn process(&mut self, input: f64, c: &Coefficients) -> f64 {
        let output = c.b0 * input + self.s1;
        self.s1 = c.b1 * input - c.a1 * output + self.s2;
        self.s2 = c.b2 * input - c.a2 * output;
        output
    }
}
