//! Per-band transient shaper (SPL-style differential envelope, computed in dB).
//!
//! In each crossover band, a fast and a slow envelope follow the level; while a hit rises, the fast
//! one leads, and their difference in dB scales that band's gain. Positive amounts sharpen hits,
//! negative amounts soften them. Low bands use longer times so bass notes aren't torn apart.

use crate::units::db_to_gain;
use super::{DifferentialEnvelope, STEREO, one_pole, transient_gain_db};
use crate::crossover::{BAND_COUNT, CROSSOVER_COUNT, Crossover};

/// No listener data on transient shaping; keep onset emphasis to the inferred +1–3 dB (TUNING_RESEARCH.md).
const MAX_GAIN_DB: f64 = 3.0;
/// (fast attack, fast release, slow attack, slow release) in ms for the top band; lower bands scale up.
const TOP_BAND_TIMES_MS: (f64, f64, f64, f64) = (0.5, 20.0, 15.0, 20.0);
const TIME_SCALE_PER_BAND: [f64; BAND_COUNT] = [4.0, 2.0, 1.3, 1.0];

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImpactSettings {
    /// Per band, −1 (soften) to +1 (sharpen).
    pub amounts: [f32; BAND_COUNT],
}

struct BandTimes {
    fast: (f64, f64),
    slow: (f64, f64),
}

pub struct Impact {
    crossover: Crossover,
    crossovers_hz: [f32; CROSSOVER_COUNT],
    sample_rate: f32,
    envelopes: [DifferentialEnvelope; BAND_COUNT],
    times: [BandTimes; BAND_COUNT],
}

impl Impact {
    pub fn new(crossovers_hz: [f32; CROSSOVER_COUNT], sample_rate: f32) -> Self {
        let (fast_attack, fast_release, slow_attack, slow_release) = TOP_BAND_TIMES_MS;
        let times = TIME_SCALE_PER_BAND.map(|scale| BandTimes {
            fast: (one_pole(fast_attack * scale, sample_rate), one_pole(fast_release * scale, sample_rate)),
            slow: (one_pole(slow_attack * scale, sample_rate), one_pole(slow_release * scale, sample_rate)),
        });
        Self {
            crossover: Crossover::new(crossovers_hz, sample_rate),
            crossovers_hz,
            sample_rate,
            envelopes: std::array::from_fn(|_| DifferentialEnvelope::new()),
            times,
        }
    }

    pub fn set_crossovers(&mut self, crossovers_hz: [f32; CROSSOVER_COUNT]) {
        if crossovers_hz != self.crossovers_hz {
            self.crossovers_hz = crossovers_hz;
            self.crossover.set_frequencies(crossovers_hz, self.sample_rate);
        }
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &ImpactSettings) -> [f32; STEREO] {
        let bands = self.crossover.split(frame);
        let mut out = [0.0f64; STEREO];
        for (band, samples) in bands.iter().enumerate() {
            let level = samples[0].abs().max(samples[1].abs());
            let times = &self.times[band];
            let rise_db = self.envelopes[band].next(level, times.fast, times.slow);
            let gain_db = transient_gain_db(settings.amounts[band] as f64, rise_db, MAX_GAIN_DB);
            let gain = db_to_gain(gain_db);
            out[0] += samples[0] * gain;
            out[1] += samples[1] * gain;
        }
        out.map(|sample| sample as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossover::DEFAULT_CROSSOVERS_HZ;

    const RATE: f32 = 48_000.0;

    /// Noise bursts (hits) with silence between, so every burst starts with a transient.
    fn hits() -> Vec<[f32; 2]> {
        let mut seed = 1u32;
        (0..RATE as usize)
            .map(|n| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                let position = n % 12_000;
                let envelope = if position < 11_000 { (-(position as f32) / 4_000.0).exp() } else { 0.0 };
                let value = noise * envelope;
                [value, value]
            })
            .collect()
    }

    /// Energy in each hit's first 15 ms (about the slow attack) against the rest of the hit.
    fn crest_db(frames: &[[f32; 2]]) -> f64 {
        crate::character::test_signals::onset_ratio_db(frames, 12_000, 720)
    }

    fn render(amount: f32) -> Vec<[f32; 2]> {
        let mut impact = Impact::new(DEFAULT_CROSSOVERS_HZ, RATE);
        let settings = ImpactSettings { amounts: [amount; BAND_COUNT] };
        hits().iter().map(|f| impact.process(*f, &settings)).collect()
    }

    #[test]
    fn positive_amount_sharpens_and_negative_softens_hits() {
        let neutral = crest_db(&render(0.0));
        let sharp = crest_db(&render(1.0));
        let soft = crest_db(&render(-1.0));
        assert!(sharp > neutral + 0.5, "neutral {neutral:.2}, sharp {sharp:.2}");
        assert!(soft < neutral - 0.5, "neutral {neutral:.2}, soft {soft:.2}");
    }
}
