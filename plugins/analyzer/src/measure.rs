//! Everything the Analyzer reads off the audio since the last reset: loudness (EBU R128), PSR and PLR,
//! correlation and mono safety, bass width, width and the long-term tone. Runs on the analysis thread
//! in 100 ms blocks. Thresholds and sources: `plugins/analyzer/RESEARCH.md`.

use crate::tone::ToneMeter;
use ebur128::{EbuR128, Mode};
use polish_dsp::filters::{Cascade, Filter, lr4_low};
use polish_dsp::imager::CorrelationMeter;
use polish_dsp::loudness::{LoudnessMeter, SILENCE_LUFS};
use std::collections::VecDeque;

const STEREO: usize = 2;
const BLOCK_SECONDS: f64 = 0.1;
/// PSR compares the true peak and the short-term loudness over the same 3 s (EBU Tech 3341 short-term).
const PSR_WINDOW_BLOCKS: usize = 30;
/// "The loudest parts": moments within this much of the loudest short-term loudness (RESEARCH.md).
const LOUD_PART_LU: f64 = 3.0;
/// Bass width is read below this (mono bass for vinyl and club subs: 100–150 Hz).
const BASS_HZ: f64 = 120.0;
/// Width is compared above this, like the genre calibration (`features::side_to_mid_db`).
const WIDTH_ABOVE_HZ: f64 = 300.0;
/// Bass width is judged only when the bass carries at least this share of the mid energy (−20 dB).
const BASS_ENERGY_SHARE: f64 = 0.01;
const TINY_ENERGY: f64 = 1e-20;
const BUTTERWORTH_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Non-silent audio measured since the reset.
    pub seconds_heard: f64,
    pub momentary_lufs: f64,
    pub short_term_lufs: f64,
    pub integrated_lufs: f64,
    pub range_lu: f64,
    /// Highest true peak since the reset, both channels.
    pub true_peak_dbtp: f64,
    /// Live: true peak of the last 3 s minus the short-term loudness.
    pub psr_db: Option<f64>,
    /// Lowest PSR among the loudest parts (short-term within 3 LU of its maximum).
    pub lowest_loud_psr_db: Option<f64>,
    /// Highest true peak minus integrated loudness.
    pub plr_db: Option<f64>,
    /// Live, 300 ms.
    pub correlation: f64,
    /// Share of the non-silent 100 ms blocks that ended with a negative correlation.
    pub out_of_phase_share: f64,
    /// Integrated loudness of the mono fold-down minus the stereo integrated loudness (≤ 0).
    pub mono_loss_db: Option<f64>,
    /// Correlation below 120 Hz over the whole run, when the bass carries real energy.
    pub bass_correlation: Option<f64>,
    /// Side energy relative to mid above 300 Hz.
    pub side_to_mid_db: Option<f64>,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            seconds_heard: 0.0,
            momentary_lufs: SILENCE_LUFS,
            short_term_lufs: SILENCE_LUFS,
            integrated_lufs: SILENCE_LUFS,
            range_lu: 0.0,
            true_peak_dbtp: SILENCE_LUFS,
            psr_db: None,
            lowest_loud_psr_db: None,
            plr_db: None,
            correlation: 1.0,
            out_of_phase_share: 0.0,
            mono_loss_db: None,
            bass_correlation: None,
            side_to_mid_db: None,
        }
    }
}

#[derive(Default)]
struct Sums {
    bass_left_right: f64,
    bass_left: f64,
    bass_right: f64,
    bass_mid: f64,
    mid: f64,
    high_mid: f64,
    high_side: f64,
}

pub struct Measurement {
    stereo: EbuR128,
    mono: LoudnessMeter,
    correlation: CorrelationMeter,
    tone: ToneMeter,
    block_frames: usize,
    block: Vec<f32>,
    mono_block: Vec<f32>,
    blocks: usize,
    heard_blocks: usize,
    negative_blocks: usize,
    /// Linear true peaks of the last `PSR_WINDOW_BLOCKS` blocks.
    recent_peaks: VecDeque<f64>,
    /// (short-term loudness, PSR) once per block.
    moments: Vec<(f64, f64)>,
    /// Linkwitz-Riley 4th order, like the two Butterworth sections `features` uses for its low band.
    bass: [Cascade<2>; STEREO],
    high_mid: Filter,
    high_side: Filter,
    sums: Sums,
}

impl Measurement {
    pub fn new(sample_rate: f64) -> Self {
        let stereo = EbuR128::new(STEREO as u32, sample_rate as u32, Mode::M | Mode::S | Mode::I | Mode::LRA | Mode::TRUE_PEAK)
            .expect("stereo at a host sample rate is a valid ebur128 configuration");
        let block_frames = (BLOCK_SECONDS * sample_rate).round() as usize;
        Self {
            stereo,
            mono: LoudnessMeter::new(sample_rate as u32),
            correlation: CorrelationMeter::new(sample_rate as f32),
            tone: ToneMeter::new(sample_rate),
            block_frames,
            block: Vec::with_capacity(block_frames * STEREO),
            mono_block: Vec::with_capacity(block_frames * STEREO),
            blocks: 0,
            heard_blocks: 0,
            negative_blocks: 0,
            recent_peaks: VecDeque::with_capacity(PSR_WINDOW_BLOCKS + 1),
            moments: Vec::new(),
            bass: [lr4_low(BASS_HZ, sample_rate), lr4_low(BASS_HZ, sample_rate)],
            high_mid: Filter::high_pass(WIDTH_ABOVE_HZ, BUTTERWORTH_Q, sample_rate),
            high_side: Filter::high_pass(WIDTH_ABOVE_HZ, BUTTERWORTH_Q, sample_rate),
            sums: Sums::default(),
        }
    }

    /// Interleaved stereo frames (L, R, L, R, …).
    pub fn add_interleaved(&mut self, frames: &[f32]) {
        for frame in frames.as_chunks::<STEREO>().0 {
            let (left, right) = (frame[0] as f64, frame[1] as f64);
            let (mid, side) = (0.5 * (left + right), 0.5 * (left - right));
            self.tone.add(mid);
            let (bass_left, bass_right) = (self.bass[0].process(left), self.bass[1].process(right));
            let (high_mid, high_side) = (self.high_mid.process(mid), self.high_side.process(side));
            let sums = &mut self.sums;
            sums.bass_left_right += bass_left * bass_right;
            sums.bass_left += bass_left * bass_left;
            sums.bass_right += bass_right * bass_right;
            sums.bass_mid += (0.5 * (bass_left + bass_right)).powi(2);
            sums.mid += mid * mid;
            sums.high_mid += high_mid * high_mid;
            sums.high_side += high_side * high_side;

            self.block.extend_from_slice(frame);
            self.mono_block.extend_from_slice(&[mid as f32, mid as f32]);
            if self.block.len() == self.block_frames * STEREO {
                self.finish_block();
            }
        }
    }

    fn finish_block(&mut self) {
        // Fails only on a channel-count mismatch, which `chunks_exact(STEREO)` rules out.
        let _ = self.stereo.add_frames_f32(&self.block);
        self.mono.add_interleaved(&self.mono_block);
        self.correlation.add_interleaved(&self.block);
        self.block.clear();
        self.mono_block.clear();
        self.blocks += 1;

        let block_peak = (0..STEREO as u32).filter_map(|channel| self.stereo.prev_true_peak(channel).ok()).fold(0.0, f64::max);
        self.recent_peaks.push_back(block_peak);
        if self.recent_peaks.len() > PSR_WINDOW_BLOCKS {
            self.recent_peaks.pop_front();
        }
        let momentary = self.stereo.loudness_momentary().unwrap_or(f64::NEG_INFINITY);
        if momentary > SILENCE_LUFS {
            self.heard_blocks += 1;
            if self.correlation.correlation() < 0.0 {
                self.negative_blocks += 1;
            }
        }
        if let Some(psr) = self.current_psr() {
            self.moments.push((self.short_term(), psr));
        }
    }

    fn short_term(&self) -> f64 {
        self.stereo.loudness_shortterm().unwrap_or(f64::NEG_INFINITY)
    }

    fn current_psr(&self) -> Option<f64> {
        let short_term = self.short_term();
        if self.blocks < PSR_WINDOW_BLOCKS || short_term <= SILENCE_LUFS {
            return None;
        }
        let peak = self.recent_peaks.iter().copied().fold(0.0, f64::max);
        Some(20.0 * peak.max(1e-10).log10() - short_term)
    }

    fn lowest_loud_psr(&self) -> Option<f64> {
        let loudest = self.moments.iter().map(|(short_term, _)| *short_term).fold(f64::NEG_INFINITY, f64::max);
        self.moments.iter().filter(|(short_term, _)| *short_term >= loudest - LOUD_PART_LU).map(|(_, psr)| *psr).reduce(f64::min)
    }

    pub fn tone_db(&self) -> Option<Vec<f64>> {
        self.tone.tone_db()
    }

    pub fn reading(&self) -> Reading {
        let floor = |lufs: Result<f64, _>| lufs.unwrap_or(SILENCE_LUFS).max(SILENCE_LUFS);
        let integrated = floor(self.stereo.loudness_global());
        let true_peak = (0..STEREO as u32).filter_map(|channel| self.stereo.true_peak(channel).ok()).fold(0.0, f64::max);
        let true_peak_dbtp = (20.0 * true_peak.max(1e-10).log10()).max(SILENCE_LUFS);
        let measured = integrated > SILENCE_LUFS;
        let sums = &self.sums;
        let bass_power = (sums.bass_left * sums.bass_right).sqrt();
        let bass_audible = sums.bass_mid >= BASS_ENERGY_SHARE * sums.mid && bass_power > TINY_ENERGY;
        Reading {
            seconds_heard: self.heard_blocks as f64 * BLOCK_SECONDS,
            momentary_lufs: floor(self.stereo.loudness_momentary()),
            short_term_lufs: floor(self.stereo.loudness_shortterm()),
            integrated_lufs: integrated,
            range_lu: self.stereo.loudness_range().unwrap_or(0.0),
            true_peak_dbtp,
            psr_db: self.current_psr(),
            lowest_loud_psr_db: self.lowest_loud_psr(),
            plr_db: measured.then_some(true_peak_dbtp - integrated),
            correlation: self.correlation.correlation() as f64,
            out_of_phase_share: self.negative_blocks as f64 / self.heard_blocks.max(1) as f64,
            mono_loss_db: measured.then(|| self.mono.reading().integrated_lufs - integrated),
            bass_correlation: bass_audible.then(|| (sums.bass_left_right / bass_power).clamp(-1.0, 1.0)),
            side_to_mid_db: (sums.high_mid > TINY_ENERGY).then(|| 10.0 * (sums.high_side.max(TINY_ENERGY) / sums.high_mid).log10()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_signals::{RATE, interleave, sine, white_noise};

    fn measure(left: &[f64], right: &[f64]) -> Reading {
        let mut measurement = Measurement::new(RATE);
        measurement.add_interleaved(&interleave(left, right));
        measurement.reading()
    }

    // EBU Tech 3341 test 1 through the Analyzer's own block plumbing.
    #[test]
    fn sine_at_minus_23_dbfs_reads_minus_23_lufs() {
        let tone = sine(1_000.0, -23.0, 20.0, 0.0);
        let reading = measure(&tone, &tone);
        assert!((reading.integrated_lufs + 23.0).abs() <= 0.1, "{}", reading.integrated_lufs);
        assert!((reading.seconds_heard - 20.0).abs() < 0.5, "{}", reading.seconds_heard);
    }

    // A 1 kHz sine on both channels reads its peak level in LUFS (EBU Tech 3341 test 1: −23 dBFS peak
    // reads −23 LUFS), so its PSR and PLR are 0 dB.
    #[test]
    fn psr_and_plr_of_a_stereo_sine_are_zero() {
        let tone = sine(1_000.0, -10.0, 10.0, 0.0);
        let reading = measure(&tone, &tone);
        for (name, value) in [("psr", reading.psr_db), ("lowest", reading.lowest_loud_psr_db), ("plr", reading.plr_db)] {
            let value = value.unwrap();
            assert!(value.abs() < 0.15, "{name} {value}");
        }
    }

    #[test]
    fn lowest_psr_ignores_the_quiet_part() {
        // A crushed loud part (sine, PSR 0) after a quiet dynamic part (sparse clicks, high PSR).
        let mut left: Vec<f64> = (0..(10.0 * RATE) as usize).map(|n| if n % 4_800 == 0 { 0.5 } else { 0.0 }).collect();
        left.extend(sine(1_000.0, -6.0, 10.0, 0.0));
        let reading = measure(&left, &left);
        assert!(reading.lowest_loud_psr_db.unwrap().abs() < 0.15, "{:?}", reading.lowest_loud_psr_db);
    }

    #[test]
    fn correlation_and_mono_loss_for_same_inverted_and_independent_noise() {
        let noise = white_noise((10.0 * RATE) as usize, 7).iter().map(|x| 0.3 * x).collect::<Vec<_>>();
        let inverted: Vec<f64> = noise.iter().map(|x| -x).collect();
        let other: Vec<f64> = white_noise(noise.len(), 8).iter().map(|x| 0.3 * x).collect();

        let same = measure(&noise, &noise);
        assert!((same.correlation - 1.0).abs() < 1e-3 && same.out_of_phase_share == 0.0);
        assert!(same.mono_loss_db.unwrap().abs() < 0.05, "{:?}", same.mono_loss_db);

        let flipped = measure(&noise, &inverted);
        assert!((flipped.correlation + 1.0).abs() < 1e-3);
        assert!(flipped.out_of_phase_share > 0.99, "{}", flipped.out_of_phase_share);
        assert!(flipped.mono_loss_db.unwrap() < -40.0, "{:?}", flipped.mono_loss_db);

        let independent = measure(&noise, &other);
        assert!(independent.correlation.abs() < 0.1, "{}", independent.correlation);
        assert!((independent.mono_loss_db.unwrap() + 3.01).abs() < 0.3, "{:?}", independent.mono_loss_db);
    }

    #[test]
    fn bass_width_flags_a_wide_50_hz_and_passes_a_mono_one() {
        let left = sine(50.0, -12.0, 5.0, 0.0);
        let quarter_turn = sine(50.0, -12.0, 5.0, std::f64::consts::FRAC_PI_2);
        assert!(measure(&left, &quarter_turn).bass_correlation.unwrap().abs() < 0.05);
        assert!((measure(&left, &left).bass_correlation.unwrap() - 1.0).abs() < 1e-6);
        // A 5 kHz tone has no bass to judge.
        let treble = sine(5_000.0, -12.0, 5.0, 0.0);
        assert_eq!(measure(&treble, &treble).bass_correlation, None);
    }

    #[test]
    fn width_of_one_sided_audio_is_zero_db_and_of_mono_audio_far_below() {
        let noise = white_noise((5.0 * RATE) as usize, 9);
        let silence = vec![0.0; noise.len()];
        assert!(measure(&noise, &silence).side_to_mid_db.unwrap().abs() < 0.01);
        assert!(measure(&noise, &noise).side_to_mid_db.unwrap() < -100.0);
    }

    #[test]
    fn silence_reads_nothing() {
        let silence = vec![0.0; (5.0 * RATE) as usize];
        let reading = measure(&silence, &silence);
        assert_eq!(reading.seconds_heard, 0.0);
        assert_eq!((reading.psr_db, reading.plr_db, reading.mono_loss_db, reading.bass_correlation), (None, None, None, None));
    }
}
