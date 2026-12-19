//! 2x oversampling with linear-phase Kaiser-windowed halfband FIR filters, in polyphase form.
//!
//! A halfband filter's taps are zero at every even offset from the centre, so at the 2x rate only the
//! odd-offset taps (one polyphase branch) and the centre tap do any work. The zero-stuffed up phase is
//! the centre tap times one input sample. Up then down adds exactly `LATENCY_SAMPLES` of delay at the
//! base rate.

/// Kaiser beta for roughly 100 dB stopband attenuation.
const KAISER_BETA: f64 = 10.0;
pub const FACTOR: usize = 2;
/// Branch length of the main filter: 95 taps at the 2x rate.
const MAIN_BRANCH: usize = 48;
/// Up-filter delay plus down-filter delay, both (TAPS - 1) / 2 at the 2x rate, at the base rate.
pub const LATENCY_SAMPLES: usize = HalfbandOversampler::<MAIN_BRANCH>::LATENCY;

/// The family's 2x oversampler: 95 taps, ~100 dB image and alias rejection over a 0.4·fs passband.
pub type Oversampler = HalfbandOversampler<MAIN_BRANCH>;

/// Taps of a `2 * BRANCH - 1`-tap halfband at the 2x rate: the branch (taps at even indices, all at
/// odd offsets from the centre) and the centre tap. Normalised to unity DC gain at the 2x rate.
fn halfband_design<const BRANCH: usize>(beta: f64) -> ([f64; BRANCH], f64) {
    let centre_index = BRANCH - 1;
    let centre = centre_index as f64;
    let windowed_sinc = |n: usize| {
        let offset = n as f64 - centre;
        let sinc = if n == centre_index {
            0.5
        } else {
            (std::f64::consts::FRAC_PI_2 * offset).sin() / (std::f64::consts::PI * offset)
        };
        let position = offset / centre;
        sinc * bessel_i0(beta * (1.0 - position * position).max(0.0).sqrt()) / bessel_i0(beta)
    };
    let mut branch: [f64; BRANCH] = std::array::from_fn(|j| windowed_sinc(2 * j));
    let mut centre_tap = windowed_sinc(centre_index);
    let dc_gain = branch.iter().sum::<f64>() + centre_tap;
    branch.iter_mut().for_each(|tap| *tap /= dc_gain);
    centre_tap /= dc_gain;
    (branch, centre_tap)
}

/// Zeroth-order modified Bessel function of the first kind (power series).
fn bessel_i0(x: f64) -> f64 {
    let quarter_x_squared = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..50 {
        term *= quarter_x_squared / (k * k) as f64;
        sum += term;
        if term < sum * 1e-16 {
            break;
        }
    }
    sum
}

/// The last `N` samples, newest first, written twice so the window is one contiguous slice.
pub(crate) struct History<const N: usize> {
    samples: [[f64; N]; 2],
    position: usize,
}

impl<const N: usize> History<N> {
    pub(crate) fn new() -> Self {
        Self { samples: [[0.0; N]; 2], position: 0 }
    }

    pub(crate) fn push(&mut self, sample: f64) {
        self.position = if self.position == 0 { N - 1 } else { self.position - 1 };
        self.samples[0][self.position] = sample;
        self.samples[1][self.position] = sample;
    }

    /// `window()[age]` is the sample pushed `age` pushes ago.
    pub(crate) fn window(&self) -> &[f64] {
        &self.samples.as_flattened()[self.position..self.position + N]
    }
}

/// The branch FIR over a symmetric impulse response: one multiply per tap pair.
fn branch_output<const N: usize>(branch: &[f64; N], window: &[f64]) -> f64 {
    let (newer, older) = window.split_at(N / 2);
    branch[..N / 2]
        .iter()
        .zip(newer)
        .zip(older.iter().rev())
        .map(|((tap, new), old)| tap * (new + old))
        .sum()
}

/// One channel's up/down pair around a `2 * BRANCH - 1`-tap halfband. `BRANCH` must be even, so the
/// centre lands on an odd tap index and both stages line up on whole base-rate samples.
pub struct HalfbandOversampler<const BRANCH: usize> {
    branch: [f64; BRANCH],
    centre: f64,
    up: History<BRANCH>,
    down_aligned: History<BRANCH>,
    down_between: History<BRANCH>,
}

impl<const BRANCH: usize> Default for HalfbandOversampler<BRANCH> {
    fn default() -> Self {
        Self::with_kaiser_beta(KAISER_BETA)
    }
}

impl<const BRANCH: usize> HalfbandOversampler<BRANCH> {
    /// Base-rate delay of an up + down round trip.
    pub const LATENCY: usize = BRANCH - 1;
    /// Age, in base-rate samples, of the input the centre tap sees.
    const CENTRE_AGE: usize = BRANCH / 2 - 1;

    pub fn with_kaiser_beta(beta: f64) -> Self {
        assert!(BRANCH >= 2 && BRANCH.is_multiple_of(2), "halfband branch length must be even");
        let (branch, centre) = halfband_design::<BRANCH>(beta);
        Self { branch, centre, up: History::new(), down_aligned: History::new(), down_between: History::new() }
    }

    /// Zero-stuffs one base-rate sample into two 2x-rate samples (gain-compensated).
    pub fn upsample(&mut self, sample: f64) -> [f64; FACTOR] {
        self.up.push(sample);
        let window = self.up.window();
        let gain = FACTOR as f64;
        [gain * branch_output(&self.branch, window), gain * self.centre * window[Self::CENTRE_AGE]]
    }

    /// Band-limits two 2x-rate samples and keeps the one aligned with the base-rate grid.
    pub fn downsample(&mut self, [aligned, between]: [f64; FACTOR]) -> f64 {
        self.down_aligned.push(aligned);
        let output = branch_output(&self.branch, self.down_aligned.window())
            + self.centre * self.down_between.window()[Self::CENTRE_AGE];
        self.down_between.push(between);
        output
    }

    /// Magnitude response in dB at `frequency` as a fraction of the 2x rate (0..0.5).
    pub fn response_db(&self, frequency: f64) -> f64 {
        let omega = std::f64::consts::TAU * frequency;
        let centre_index = (BRANCH - 1) as f64;
        // Linear phase: the zero-phase response is a cosine sum around the centre tap.
        let zero_phase: f64 = self.centre
            + self.branch.iter().enumerate().map(|(j, tap)| tap * (omega * (2 * j) as f64 - omega * centre_index).cos()).sum::<f64>();
        20.0 * zero_phase.abs().max(1e-300).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pre-polyphase implementation, kept as the reference the polyphase form must match.
    mod reference {
        const TAPS: usize = 95;

        fn halfband_taps() -> [f64; TAPS] {
            let centre = (TAPS / 2) as f64;
            let mut taps: [f64; TAPS] = std::array::from_fn(|n| {
                let offset = n as f64 - centre;
                let sinc = if offset == 0.0 {
                    0.5
                } else {
                    (std::f64::consts::FRAC_PI_2 * offset).sin() / (std::f64::consts::PI * offset)
                };
                let position = offset / centre;
                sinc * super::bessel_i0(super::KAISER_BETA * (1.0 - position * position).max(0.0).sqrt())
                    / super::bessel_i0(super::KAISER_BETA)
            });
            let dc_gain: f64 = taps.iter().sum();
            taps.iter_mut().for_each(|tap| *tap /= dc_gain);
            taps
        }

        struct HalfbandFilter {
            history: [f64; TAPS],
            position: usize,
        }

        impl HalfbandFilter {
            fn push(&mut self, sample: f64) {
                self.position = (self.position + 1) % TAPS;
                self.history[self.position] = sample;
            }

            fn output(&self, taps: &[f64; TAPS]) -> f64 {
                taps.iter()
                    .enumerate()
                    .filter(|(_, tap)| **tap != 0.0)
                    .map(|(age, tap)| tap * self.history[(self.position + TAPS - age) % TAPS])
                    .sum()
            }
        }

        pub struct Oversampler {
            taps: [f64; TAPS],
            up: HalfbandFilter,
            down: HalfbandFilter,
        }

        impl Default for Oversampler {
            fn default() -> Self {
                let filter = || HalfbandFilter { history: [0.0; TAPS], position: 0 };
                Self { taps: halfband_taps(), up: filter(), down: filter() }
            }
        }

        impl Oversampler {
            pub fn upsample(&mut self, sample: f64) -> [f64; 2] {
                std::array::from_fn(|phase| {
                    self.up.push(if phase == 0 { 2.0 * sample } else { 0.0 });
                    self.up.output(&self.taps)
                })
            }

            pub fn downsample(&mut self, [aligned, between]: [f64; 2]) -> f64 {
                self.down.push(aligned);
                let output = self.down.output(&self.taps);
                self.down.push(between);
                output
            }
        }
    }

    fn noise(length: usize, seed: u64) -> Vec<f64> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
            })
            .collect()
    }

    #[test]
    fn polyphase_matches_the_direct_form_on_noise() {
        let mut new = Oversampler::default();
        let mut old = reference::Oversampler::default();
        let mut max_error = 0.0f64;
        for x in noise(20_000, 7) {
            let (up_new, up_old) = (new.upsample(x), old.upsample(x));
            for (a, b) in up_new.iter().zip(&up_old) {
                max_error = max_error.max((a - b).abs());
            }
            // A nonlinearity between the stages, so the down filter sees full-band content.
            let shaped = up_old.map(f64::tanh);
            max_error = max_error.max((new.downsample(shaped) - old.downsample(shaped)).abs());
        }
        assert!(max_error < 1e-6, "max error {max_error:e}");
    }

    #[test]
    fn latency_is_47_samples() {
        assert_eq!(LATENCY_SAMPLES, 47);
        let mut oversampler = Oversampler::default();
        let out: Vec<f64> = (0..200)
            .map(|n| {
                let up = oversampler.upsample(if n == 0 { 1.0 } else { 0.0 });
                oversampler.downsample(up)
            })
            .collect();
        let peak = out.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
        assert_eq!(peak, LATENCY_SAMPLES);
    }

    #[test]
    fn round_trip_is_a_pure_delay_in_the_passband() {
        let rate = 48_000.0f64;
        let mut oversampler = Oversampler::default();
        let input: Vec<f64> = (0..4_800).map(|n| (std::f64::consts::TAU * 1_000.0 * n as f64 / rate).sin()).collect();
        let output: Vec<f64> = input
            .iter()
            .map(|&x| {
                let upsampled = oversampler.upsample(x);
                oversampler.downsample(upsampled)
            })
            .collect();
        for n in 1_000..input.len() {
            assert!((output[n] - input[n - LATENCY_SAMPLES]).abs() < 1e-4, "sample {n}");
        }
    }

    #[test]
    fn main_filter_rejects_images_by_about_100_db() {
        let oversampler = Oversampler::default();
        // Stopband from 0.3 of the 2x rate (28.8 kHz at a 48 kHz base) up.
        let worst = (0..=200).map(|i| oversampler.response_db(0.3 + 0.2 * i as f64 / 200.0)).fold(f64::MIN, f64::max);
        assert!(worst < -95.0, "{worst} dB");
    }
}
