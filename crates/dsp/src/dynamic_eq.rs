//! Dynamic EQ: bells that cut only while their own frequency range is too loud.
//!
//! Each band band-passes the mid signal at its own centre and Q, runs the compressor's gain
//! computer on that sidechain, and turns the reduction (clamped to the band's range) into the
//! bell's negative gain.

use crate::compressor::{CompressorSettings, GainReductionFollower, level_db};
use crate::equalizer::{BandSettings, BandShape, };
use crate::biquad::{BiquadState, Coefficients};

pub const BAND_COUNT: usize = 4;
const STEREO: usize = 2;
/// The bell is redesigned this often; fast enough to follow a 1 ms attack.
const COEFFICIENT_UPDATE_INTERVAL: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DynamicBandSettings {
    pub enabled: bool,
    pub frequency_hz: f32,
    pub q: f32,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Maximum cut in positive dB.
    pub range_db: f32,
}

impl DynamicBandSettings {
    fn detector(&self) -> CompressorSettings {
        CompressorSettings {
            threshold_db: self.threshold_db,
            ratio: self.ratio,
            attack_ms: self.attack_ms,
            release_ms: self.release_ms,
            makeup_db: 0.0,
        }
    }
}

#[derive(Default)]
struct DynamicBand {
    sidechain_filter: Option<(f32, f32, Coefficients)>,
    sidechain_state: BiquadState,
    follower: GainReductionFollower,
    bell: Option<Coefficients>,
    bell_state: [BiquadState; STEREO],
}

impl DynamicBand {
    fn sidechain(&mut self, settings: &DynamicBandSettings, sample_rate: f32) -> Coefficients {
        match self.sidechain_filter {
            Some((frequency, q, coefficients)) if frequency == settings.frequency_hz && q == settings.q => {
                coefficients
            }
            _ => {
                let coefficients = Coefficients::band_pass(settings.frequency_hz as f64, settings.q as f64, sample_rate as f64);
                self.sidechain_filter = Some((settings.frequency_hz, settings.q, coefficients));
                coefficients
            }
        }
    }
}

pub struct DynamicEq {
    sample_rate: f32,
    bands: [DynamicBand; BAND_COUNT],
    samples_until_update: u32,
    gain_reduction_db: [f32; BAND_COUNT],
}

impl DynamicEq {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            bands: Default::default(),
            samples_until_update: 0,
            gain_reduction_db: [0.0; BAND_COUNT],
        }
    }

    /// Largest cut per band since the last call, in positive dB.
    pub fn take_gain_reduction_db(&mut self) -> [f32; BAND_COUNT] {
        std::mem::take(&mut self.gain_reduction_db)
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &[DynamicBandSettings; BAND_COUNT]) -> [f32; STEREO] {
        let redesign = self.samples_until_update == 0;
        if redesign {
            self.samples_until_update = COEFFICIENT_UPDATE_INTERVAL;
        }
        self.samples_until_update -= 1;

        let mid = 0.5 * (frame[0] as f64 + frame[1] as f64);
        let mut samples = frame.map(f64::from);
        for (index, band) in self.bands.iter_mut().enumerate() {
            let band_settings = &settings[index];
            if !band_settings.enabled {
                band.bell = None;
                continue;
            }
            let sidechain = band.sidechain(band_settings, self.sample_rate);
            let detected = band.sidechain_state.process(mid, &sidechain);
            let reduction = band
                .follower
                .next(level_db(detected), &band_settings.detector(), self.sample_rate)
                .min(band_settings.range_db);
            self.gain_reduction_db[index] = self.gain_reduction_db[index].max(reduction);

            if redesign || band.bell.is_none() {
                let bell = BandSettings {
                    enabled: true,
                    shape: BandShape::Bell,
                    frequency_hz: band_settings.frequency_hz,
                    gain_db: -reduction,
                    q: band_settings.q,
                };
                band.bell = Some(crate::equalizer::design(&bell, self.sample_rate));
            }
            if let Some(bell) = &band.bell {
                for (channel, sample) in samples.iter_mut().enumerate() {
                    *sample = band.bell_state[channel].process(*sample, bell);
                }
            }
        }
        samples.map(|sample| sample as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn band_at(frequency_hz: f32) -> DynamicBandSettings {
        DynamicBandSettings {
            enabled: true,
            frequency_hz,
            q: 1.5,
            threshold_db: -30.0,
            ratio: 4.0,
            attack_ms: 5.0,
            release_ms: 100.0,
            range_db: 6.0,
        }
    }

    /// Steady-state gain (dB) of a sine through a dynamic EQ with one active band.
    fn gain_db(band: DynamicBandSettings, tone_hz: f32, amplitude: f32) -> f32 {
        let disabled = DynamicBandSettings { enabled: false, ..band };
        let settings = [band, disabled, disabled, disabled];
        let mut eq = DynamicEq::new(RATE);
        let mut input_power = 0.0f64;
        let mut output_power = 0.0f64;
        for n in 0..2 * RATE as usize {
            let input = amplitude * (std::f32::consts::TAU * tone_hz * n as f32 / RATE).sin();
            let [left, _] = eq.process([input, input], &settings);
            if n > RATE as usize {
                input_power += (input as f64).powi(2);
                output_power += (left as f64).powi(2);
            }
        }
        (10.0 * (output_power / input_power).log10()) as f32
    }

    #[test]
    fn loud_tone_at_the_band_is_cut_up_to_the_range() {
        // Peak 0 dBFS: 30 dB over threshold at 4:1 asks for 22.5 dB, clamped to the 6 dB range.
        let gain = gain_db(band_at(2_000.0), 2_000.0, 1.0);
        assert!((gain + 6.0).abs() < 0.3, "gain {gain}");
    }

    #[test]
    fn quiet_tone_is_left_alone() {
        let gain = gain_db(band_at(2_000.0), 2_000.0, 0.005); // about -46 dBFS
        assert!(gain.abs() < 0.05, "gain {gain}");
    }

    #[test]
    fn loud_tone_far_from_the_band_is_left_alone() {
        let gain = gain_db(band_at(8_000.0), 100.0, 1.0);
        assert!(gain.abs() < 0.1, "gain {gain}");
    }
}
