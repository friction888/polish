//! Eight-band parametric EQ built from RBJ Audio EQ Cookbook biquads (stereo-linked).
//!
//! ponytail: plain RBJ biquads "cramp" (bells narrow and lose gain) close to Nyquist, audible
//! above ~10 kHz at 44.1/48 kHz. Upgrade path: Vicanek magnitude-matched bells (spec, slice 4b).

pub use crate::biquad::Coefficients;
use crate::biquad::BiquadState;

pub const BAND_COUNT: usize = 8;
const STEREO: usize = 2;
/// Q for the cut filters: second-order Butterworth.
const BUTTERWORTH_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BandShape {
    LowCut,
    LowShelf,
    Bell,
    HighShelf,
    HighCut,
}

impl BandShape {
    pub fn has_gain(self) -> bool {
        matches!(self, Self::LowShelf | Self::Bell | Self::HighShelf)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BandSettings {
    pub enabled: bool,
    pub shape: BandShape,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl BandSettings {
    /// A band that changes nothing can be skipped entirely.
    fn is_neutral(&self) -> bool {
        !self.enabled || (self.shape.has_gain() && self.gain_db == 0.0)
    }
}

/// The biquad for one band; a neutral band is the identity.
pub fn design(settings: &BandSettings, sample_rate: f32) -> Coefficients {
    if settings.is_neutral() {
        return Coefficients::IDENTITY;
    }
    let (frequency, gain, rate) = (settings.frequency_hz as f64, settings.gain_db as f64, sample_rate as f64);
    let q = settings.q as f64;
    match settings.shape {
        BandShape::Bell => Coefficients::bell(frequency, q, gain, rate),
        BandShape::LowShelf => Coefficients::low_shelf(frequency, q, gain, rate),
        BandShape::HighShelf => Coefficients::high_shelf(frequency, q, gain, rate),
        BandShape::LowCut => Coefficients::high_pass(frequency, BUTTERWORTH_Q, rate),
        BandShape::HighCut => Coefficients::low_pass(frequency, BUTTERWORTH_Q, rate),
    }
}

/// Second-order allpass with Butterworth poles: the phase of one LR4 crossover's summed output.
pub(crate) fn butterworth_allpass(frequency_hz: f32, sample_rate: f32) -> Coefficients {
    Coefficients::allpass(frequency_hz as f64, BUTTERWORTH_Q, sample_rate as f64)
}

pub struct Equalizer {
    coefficients: [Coefficients; BAND_COUNT],
    active: [bool; BAND_COUNT],
    state: [[BiquadState; STEREO]; BAND_COUNT],
}

impl Default for Equalizer {
    fn default() -> Self {
        Self {
            coefficients: [Coefficients::IDENTITY; BAND_COUNT],
            active: [false; BAND_COUNT],
            state: [[BiquadState::default(); STEREO]; BAND_COUNT],
        }
    }
}

impl Equalizer {
    pub fn set_band(&mut self, index: usize, settings: &BandSettings, sample_rate: f32) {
        let was_active = self.active[index];
        self.active[index] = !settings.is_neutral();
        self.coefficients[index] = design(settings, sample_rate);
        if self.active[index] && !was_active {
            // Avoid a click from stale state left over from before the band was bypassed.
            self.state[index] = [BiquadState::default(); STEREO];
        }
    }

    pub fn process(&mut self, frame: [f32; STEREO]) -> [f32; STEREO] {
        let mut samples = frame.map(f64::from);
        for band in 0..BAND_COUNT {
            if !self.active[band] {
                continue;
            }
            for (channel, sample) in samples.iter_mut().enumerate() {
                *sample = self.state[band][channel].process(*sample, &self.coefficients[band]);
            }
        }
        samples.map(|sample| sample as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE_DB: f32 = 0.1;
    const SAMPLE_RATES: [f32; 2] = [48_000.0, 96_000.0];

    fn band(shape: BandShape, frequency_hz: f32, gain_db: f32, q: f32) -> BandSettings {
        BandSettings {
            enabled: true,
            shape,
            frequency_hz,
            gain_db,
            q,
        }
    }

    /// Steady-state gain of a sine through the EQ, measured from output RMS.
    fn measured_gain_db(settings: &BandSettings, frequency_hz: f32, sample_rate: f32) -> f32 {
        let mut equalizer = Equalizer::default();
        equalizer.set_band(0, settings, sample_rate);
        let settle = sample_rate as usize; // 1 s lets even 20 Hz shelves settle
        let measure = sample_rate as usize;
        let mut output_power = 0.0f64;
        for n in 0..settle + measure {
            let phase = 2.0 * std::f64::consts::PI * frequency_hz as f64 * n as f64 / sample_rate as f64;
            let input = phase.sin() as f32;
            let [left, _] = equalizer.process([input, input]);
            if n >= settle {
                output_power += (left as f64).powi(2);
            }
        }
        let input_power = 0.5 * measure as f64;
        (10.0 * (output_power / input_power).log10()) as f32
    }

    #[test]
    fn bell_hits_its_gain_at_the_centre_frequency() {
        for sample_rate in SAMPLE_RATES {
            let settings = band(BandShape::Bell, 1_000.0, 6.0, 1.0);
            let gain = measured_gain_db(&settings, 1_000.0, sample_rate);
            assert!((gain - 6.0).abs() <= TOLERANCE_DB, "{sample_rate} Hz: {gain}");
        }
    }

    #[test]
    fn drawn_curve_matches_what_the_audio_hears() {
        let designs = [
            band(BandShape::Bell, 2_500.0, -4.5, 2.0),
            band(BandShape::LowShelf, 120.0, 3.0, 0.7),
            band(BandShape::HighShelf, 8_000.0, -6.0, 0.7),
            band(BandShape::LowCut, 60.0, 0.0, 0.7),
            band(BandShape::HighCut, 12_000.0, 0.0, 0.7),
        ];
        for sample_rate in SAMPLE_RATES {
            for settings in &designs {
                let coefficients = design(settings, sample_rate);
                for probe_hz in [50.0, 200.0, 1_000.0, 3_000.0, 9_000.0] {
                    let drawn = coefficients.magnitude_db(probe_hz as f64, sample_rate as f64) as f32;
                    let heard = measured_gain_db(settings, probe_hz, sample_rate);
                    assert!(
                        (drawn - heard).abs() <= TOLERANCE_DB,
                        "{settings:?} at {probe_hz} Hz, {sample_rate}: drawn {drawn}, heard {heard}"
                    );
                }
            }
        }
    }

    #[test]
    fn shelves_reach_their_gain_far_from_the_corner() {
        let sample_rate = 48_000.0;
        let low = design(&band(BandShape::LowShelf, 200.0, 4.0, 0.7), sample_rate);
        let high = design(&band(BandShape::HighShelf, 2_000.0, -5.0, 0.7), sample_rate);
        assert!((low.magnitude_db(20.0, sample_rate as f64) as f32 - 4.0).abs() <= TOLERANCE_DB);
        assert!((high.magnitude_db(20_000.0, sample_rate as f64) as f32 + 5.0).abs() <= TOLERANCE_DB);
    }

    #[test]
    fn cuts_are_minus_three_db_at_the_corner() {
        let sample_rate = 48_000.0;
        let low_cut = design(&band(BandShape::LowCut, 100.0, 0.0, 0.7), sample_rate);
        assert!((low_cut.magnitude_db(100.0, sample_rate as f64) as f32 + 3.01).abs() <= TOLERANCE_DB);
    }

    #[test]
    fn neutral_bands_leave_audio_untouched() {
        let mut equalizer = Equalizer::default();
        equalizer.set_band(0, &band(BandShape::Bell, 1_000.0, 0.0, 1.0), 48_000.0);
        let disabled = BandSettings {
            enabled: false,
            ..band(BandShape::Bell, 1_000.0, 12.0, 1.0)
        };
        equalizer.set_band(1, &disabled, 48_000.0);
        assert_eq!(equalizer.process([0.25, -0.5]), [0.25, -0.5]);
    }
}

