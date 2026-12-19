//! EBU R128 / ITU-R BS.1770 loudness metering for a stereo signal.

use ebur128::{EbuR128, Mode};

/// Shown when there is not enough audio yet to measure (gated silence reports -inf).
pub const SILENCE_LUFS: f64 = -70.0;

const STEREO: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessReading {
    pub momentary_lufs: f64,
    pub short_term_lufs: f64,
    pub integrated_lufs: f64,
    pub range_lu: f64,
    /// Highest true peak since the last reset, over both channels.
    pub true_peak_dbtp: f64,
}

impl Default for LoudnessReading {
    fn default() -> Self {
        Self {
            momentary_lufs: SILENCE_LUFS,
            short_term_lufs: SILENCE_LUFS,
            integrated_lufs: SILENCE_LUFS,
            range_lu: 0.0,
            true_peak_dbtp: SILENCE_LUFS,
        }
    }
}

pub struct LoudnessMeter {
    meter: EbuR128,
}

impl LoudnessMeter {
    pub fn new(sample_rate: u32) -> Self {
        let meter = EbuR128::new(STEREO, sample_rate, Mode::I | Mode::LRA | Mode::TRUE_PEAK)
            .expect("stereo at a host sample rate is always a valid ebur128 configuration");
        Self { meter }
    }

    /// Feeds interleaved stereo frames (L, R, L, R, ...).
    pub fn add_interleaved(&mut self, frames: &[f32]) {
        debug_assert!(frames.len().is_multiple_of(STEREO as usize));
        // Only fails on a channel-count mismatch, which the assert above rules out.
        let _ = self.meter.add_frames_f32(frames);
    }

    pub fn reset(&mut self) {
        self.meter.reset();
    }

    pub fn reading(&self) -> LoudnessReading {
        let floor = |lufs: Result<f64, _>| lufs.unwrap_or(SILENCE_LUFS).max(SILENCE_LUFS);
        let true_peak = (0..STEREO)
            .filter_map(|channel| self.meter.true_peak(channel).ok())
            .fold(0.0, f64::max);
        LoudnessReading {
            momentary_lufs: floor(self.meter.loudness_momentary()),
            short_term_lufs: floor(self.meter.loudness_shortterm()),
            integrated_lufs: floor(self.meter.loudness_global()),
            range_lu: self.meter.loudness_range().unwrap_or(0.0),
            true_peak_dbtp: (20.0 * true_peak.log10()).max(SILENCE_LUFS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const TONE_HZ: f64 = 1_000.0;
    /// EBU Tech 3341 tolerance for M/S/I.
    const LOUDNESS_TOLERANCE_LU: f64 = 0.1;
    /// EBU Tech 3342 tolerance for LRA.
    const RANGE_TOLERANCE_LU: f64 = 1.0;

    fn stereo_sine(peak_dbfs: f64, seconds: f64) -> Vec<f32> {
        let amplitude = 10f64.powf(peak_dbfs / 20.0);
        let frames = (seconds * RATE as f64) as usize;
        (0..frames)
            .flat_map(|n| {
                let phase = 2.0 * std::f64::consts::PI * TONE_HZ * n as f64 / RATE as f64;
                let sample = (amplitude * phase.sin()) as f32;
                [sample, sample]
            })
            .collect()
    }

    // EBU Tech 3341 test 1: stereo 1 kHz sine at -23 dBFS reads -23 LUFS.
    #[test]
    fn tech3341_sine_at_minus_23_reads_minus_23() {
        let mut meter = LoudnessMeter::new(RATE);
        meter.add_interleaved(&stereo_sine(-23.0, 20.0));
        let reading = meter.reading();
        for lufs in [reading.momentary_lufs, reading.short_term_lufs, reading.integrated_lufs] {
            assert!((lufs + 23.0).abs() <= LOUDNESS_TOLERANCE_LU, "read {lufs}");
        }
    }

    // EBU Tech 3341 test 2: stereo 1 kHz sine at -33 dBFS reads -33 LUFS.
    #[test]
    fn tech3341_sine_at_minus_33_reads_minus_33() {
        let mut meter = LoudnessMeter::new(RATE);
        meter.add_interleaved(&stereo_sine(-33.0, 20.0));
        let integrated = meter.reading().integrated_lufs;
        assert!((integrated + 33.0).abs() <= LOUDNESS_TOLERANCE_LU, "read {integrated}");
    }

    // EBU Tech 3342 test 1: 20 s at -20 dBFS then 20 s at -30 dBFS gives LRA 10 LU.
    #[test]
    fn tech3342_ten_db_step_reads_ten_lu_range() {
        let mut meter = LoudnessMeter::new(RATE);
        meter.add_interleaved(&stereo_sine(-20.0, 20.0));
        meter.add_interleaved(&stereo_sine(-30.0, 20.0));
        let range = meter.reading().range_lu;
        assert!((range - 10.0).abs() <= RANGE_TOLERANCE_LU, "read {range}");
    }

    #[test]
    fn true_peak_of_full_scale_sine_is_near_zero_dbtp() {
        let mut meter = LoudnessMeter::new(RATE);
        meter.add_interleaved(&stereo_sine(0.0, 1.0));
        let true_peak = meter.reading().true_peak_dbtp;
        assert!(true_peak.abs() < 0.2, "read {true_peak}");
    }

    #[test]
    fn silence_reads_floor_not_infinity() {
        let mut meter = LoudnessMeter::new(RATE);
        meter.add_interleaved(&vec![0.0; RATE as usize * 2]);
        assert_eq!(meter.reading(), LoudnessReading::default());
    }
}
