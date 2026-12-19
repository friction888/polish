//! The assistant: listens to this track (and the sidechain track, if any) and suggests cuts.
//! Every rule and number is in RESEARCH.md ("Resonances", "Masking").

use realfft::RealFftPlanner;

const FFT_SIZE: usize = 8_192;
const HOP: usize = FFT_SIZE / 2;
/// Persistence is judged on 0.5 s blocks of frames, as Grachten et al.'s windows.
const BLOCK_SECONDS: f64 = 0.5;
/// Frames whose mean bin power is below this are silence and are skipped.
const SILENCE_DB: f64 = -80.0;
const FLOOR_POWER: f64 = 1e-20;
/// Envelope neighbourhood: ±1/6 octave, i.e. one third-octave.
const HALF_THIRD_OCTAVE: f64 = 1.122_462_048_309_373;

const RESONANCE_LOW_HZ: f64 = 40.0;
const RESONANCE_HIGH_HZ: f64 = 16_000.0;
const PROMINENCE_THRESHOLD_DB: f64 = 6.0;
const MIN_PERSISTENCE: f64 = 0.5;
/// Engineers' median preferred resonance attenuation (Grachten et al. 2019).
const ATTENUATION_FACTOR: f64 = 0.188;
const MAX_RESONANCE_CUT_DB: f64 = 6.0;
const RESONANCE_Q_RANGE: (f64, f64) = (2.0, 12.0);
const MAX_RESONANCES: usize = 6;
/// Suggestions closer than this (as a frequency ratio, 1/3 octave) merge into the stronger one.
const MIN_SPACING_RATIO: f64 = 1.259_921_049_894_873;

/// Smaller moves are below the ~1 dB peak JND and not worth a band.
pub const MIN_SUGGESTION_DB: f64 = 1.0;

const ESSENTIAL_BANDS: usize = 3;
const CLASH_MARGIN_DB: f64 = 6.0;
const MAX_CLASH_CUT_DB: f64 = 3.0;
/// About one octave wide.
const CLASH_Q: f32 = 1.4;
const THIRD_OCTAVE_BANDS: std::ops::RangeInclusive<i32> = -16..=12; // 25 Hz … 16 kHz around 1 kHz

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Resonance,
    /// The sidechain track is strong here and this track competes with it.
    Clash,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Suggestion {
    pub reason: Reason,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

/// Long-term spectrum of a mono signal plus, per bin, how often it stood out in single frames.
struct Analysis {
    bin_hz: f64,
    mean_power: Vec<f64>,
    persistence: Vec<f64>,
}

fn analyse(signal: &[f32], sample_rate: f32) -> Option<Analysis> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
    let window: Vec<f64> = (0..FFT_SIZE).map(|n| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / FFT_SIZE as f64).cos()).collect();
    let bins = FFT_SIZE / 2 + 1;
    let bin_hz = sample_rate as f64 / FFT_SIZE as f64;
    let mut input = fft.make_input_vec();
    let mut output = fft.make_output_vec();
    let block_frames = ((BLOCK_SECONDS * sample_rate as f64 / HOP as f64).round() as usize).max(1);
    let mut mean_power = vec![0.0; bins];
    let mut block_power = vec![0.0; bins];
    let mut prominent = vec![0.0; bins];
    let (mut frames, mut blocks, mut frames_in_block) = (0usize, 0usize, 0usize);
    for start in (0..signal.len().saturating_sub(FFT_SIZE)).step_by(HOP) {
        for (n, sample) in input.iter_mut().enumerate() {
            *sample = signal[start + n] as f64 * window[n];
        }
        fft.process(&mut input, &mut output).expect("buffers come from the planner");
        let power: Vec<f64> = output.iter().map(|bin| bin.norm_sqr().max(FLOOR_POWER)).collect();
        if 10.0 * (power.iter().sum::<f64>() / bins as f64).log10() < SILENCE_DB {
            continue;
        }
        for bin in 0..bins {
            mean_power[bin] += power[bin];
            block_power[bin] += power[bin];
        }
        frames += 1;
        frames_in_block += 1;
        if frames_in_block == block_frames {
            for (hits, prominence) in prominent.iter_mut().zip(prominence_db(&block_power, bin_hz)) {
                if prominence >= PROMINENCE_THRESHOLD_DB {
                    *hits += 1.0;
                }
            }
            block_power.fill(0.0);
            frames_in_block = 0;
            blocks += 1;
        }
    }
    if blocks == 0 {
        return None;
    }
    Some(Analysis {
        bin_hz,
        mean_power: mean_power.iter().map(|power| power / frames as f64).collect(),
        persistence: prominent.iter().map(|hits| hits / blocks as f64).collect(),
    })
}

/// How far each bin stands above the mean power of its third-octave neighbourhood, in dB.
fn prominence_db(power: &[f64], bin_hz: f64) -> Vec<f64> {
    let mut prefix = vec![0.0; power.len() + 1];
    for (bin, value) in power.iter().enumerate() {
        prefix[bin + 1] = prefix[bin] + value;
    }
    let last = power.len() - 1;
    (0..power.len())
        .map(|bin| {
            let centre = bin as f64 * bin_hz;
            let low = ((centre / HALF_THIRD_OCTAVE / bin_hz).floor() as usize).min(bin);
            let high = ((centre * HALF_THIRD_OCTAVE / bin_hz).ceil() as usize).clamp(bin, last);
            let envelope = (prefix[high + 1] - prefix[low]) / (high + 1 - low) as f64;
            10.0 * (power[bin] / envelope).log10()
        })
        .collect()
}

fn resonances(analysis: &Analysis) -> Vec<Suggestion> {
    let prominence = prominence_db(&analysis.mean_power, analysis.bin_hz);
    let first = (RESONANCE_LOW_HZ / analysis.bin_hz).ceil() as usize;
    let last = ((RESONANCE_HIGH_HZ / analysis.bin_hz) as usize).min(prominence.len() - 2);
    let mut peaks: Vec<(usize, f64)> = (first.max(1)..=last)
        .filter(|&bin| prominence[bin] >= prominence[bin - 1] && prominence[bin] > prominence[bin + 1])
        .filter(|&bin| prominence[bin] >= PROMINENCE_THRESHOLD_DB && analysis.persistence[bin] >= MIN_PERSISTENCE)
        .map(|bin| (bin, prominence[bin]))
        .collect();
    peaks.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut chosen: Vec<Suggestion> = Vec::new();
    for (bin, peak_db) in peaks {
        let frequency = bin as f64 * analysis.bin_hz;
        let cut = (ATTENUATION_FACTOR * peak_db).min(MAX_RESONANCE_CUT_DB);
        let spaced = chosen.iter().all(|other| {
            let ratio = frequency / other.frequency_hz as f64;
            ratio.max(1.0 / ratio) >= MIN_SPACING_RATIO
        });
        if cut < MIN_SUGGESTION_DB || !spaced {
            continue;
        }
        chosen.push(Suggestion {
            reason: Reason::Resonance,
            frequency_hz: frequency as f32,
            gain_db: -cut as f32,
            q: half_prominence_q(&prominence, bin, analysis.bin_hz) as f32,
        });
        if chosen.len() == MAX_RESONANCES {
            break;
        }
    }
    chosen
}

/// Centre over the width where prominence stays above half its peak.
fn half_prominence_q(prominence: &[f64], peak: usize, bin_hz: f64) -> f64 {
    let half = prominence[peak] / 2.0;
    let mut low = peak;
    while low > 1 && prominence[low - 1] >= half {
        low -= 1;
    }
    let mut high = peak;
    while high + 1 < prominence.len() && prominence[high + 1] >= half {
        high += 1;
    }
    // Half a bin either side: the width of a single-bin peak is one bin, not zero.
    let width = (high - low + 1) as f64 * bin_hz;
    (peak as f64 * bin_hz / width).clamp(RESONANCE_Q_RANGE.0, RESONANCE_Q_RANGE.1)
}

/// Third-octave centre frequencies and band levels (dB of summed power).
fn third_octave_levels(analysis: &Analysis) -> Vec<(f64, f64)> {
    THIRD_OCTAVE_BANDS
        .map(|step| {
            let centre = 1_000.0 * 2f64.powf(step as f64 / 3.0);
            let low = (centre / HALF_THIRD_OCTAVE / analysis.bin_hz).ceil() as usize;
            let high = ((centre * HALF_THIRD_OCTAVE / analysis.bin_hz) as usize).min(analysis.mean_power.len() - 1);
            let power: f64 = analysis.mean_power[low.min(high)..=high].iter().sum();
            (centre, 10.0 * power.max(FLOOR_POWER).log10())
        })
        .collect()
}

fn clashes(track: &Analysis, other: &Analysis) -> Vec<Suggestion> {
    let track_levels = third_octave_levels(track);
    let mut other_levels: Vec<(usize, f64)> = third_octave_levels(other).iter().map(|(_, level)| *level).enumerate().collect();
    other_levels.sort_by(|a, b| b.1.total_cmp(&a.1));
    other_levels
        .iter()
        .take(ESSENTIAL_BANDS)
        .filter_map(|&(band, other_level)| {
            let (centre, level) = track_levels[band];
            let cut = (level - (other_level - CLASH_MARGIN_DB)).min(MAX_CLASH_CUT_DB);
            (cut >= MIN_SUGGESTION_DB).then_some(Suggestion {
                reason: Reason::Clash,
                frequency_hz: centre as f32,
                gain_db: -cut as f32,
                q: CLASH_Q,
            })
        })
        .collect()
}

/// Suggestions for `track` (mono), with clash cuts when the sidechain track `other` was playing.
pub fn suggest(track: &[f32], other: Option<&[f32]>, sample_rate: f32) -> Vec<Suggestion> {
    let Some(analysis) = analyse(track, sample_rate) else {
        return Vec::new();
    };
    let mut suggestions = resonances(&analysis);
    if let Some(other) = other.and_then(|other| analyse(other, sample_rate)) {
        suggestions.extend(clashes(&analysis, &other));
    }
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::tests::{RATE, band};
    use crate::filters::{BandFilter, BandType, MAX_SECTIONS, BiquadState};

    /// Deterministic white noise (xorshift), so tests never flake.
    fn noise(frames: usize, amplitude: f32) -> Vec<f32> {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        (0..frames)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                amplitude * ((state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) as f32
            })
            .collect()
    }

    fn filtered(signal: &[f32], filter: &BandFilter) -> Vec<f32> {
        let mut state = [BiquadState::default(); MAX_SECTIONS];
        signal
            .iter()
            .map(|&sample| {
                let mut value = sample as f64;
                for (section, state) in filter.sections().iter().zip(&mut state) {
                    value = state.process(value, section);
                }
                value as f32
            })
            .collect()
    }

    const SECONDS: usize = 8;

    #[test]
    fn finds_a_planted_resonance_and_nothing_else() {
        let resonance = BandFilter::design(&band(BandType::Bell, 2_500.0, 24.0, 30.0), RATE);
        let track = filtered(&noise(SECONDS * RATE as usize, 0.3), &resonance);
        let suggestions = suggest(&track, None, RATE);
        assert_eq!(suggestions.len(), 1, "{suggestions:?}");
        let found = suggestions[0];
        assert!((found.frequency_hz / 2_500.0 - 1.0).abs() < 0.02, "{found:?}");
        assert!(found.gain_db < -MIN_SUGGESTION_DB as f32 && found.gain_db >= -MAX_RESONANCE_CUT_DB as f32);
        assert!(found.q >= 4.0, "{found:?}");
    }

    #[test]
    fn a_moving_melody_is_not_a_resonance() {
        let notes = [220.0, 247.0, 277.0, 294.0, 330.0, 370.0, 415.0, 440.0];
        let note_frames = RATE as usize / 4;
        let base = noise(SECONDS * RATE as usize, 0.05);
        let track: Vec<f32> = base
            .iter()
            .enumerate()
            .map(|(n, noise)| {
                let note = notes[(n / note_frames) % notes.len()];
                noise + 0.3 * (std::f64::consts::TAU * note * n as f64 / RATE as f64).sin() as f32
            })
            .collect();
        assert!(suggest(&track, None, RATE).is_empty());
    }

    #[test]
    fn suggests_a_cut_where_the_other_track_lives() {
        let frames = SECONDS * RATE as usize;
        let track = noise(frames, 0.3);
        let other: Vec<f32> = (0..frames).map(|n| 0.01 * (std::f64::consts::TAU * 200.0 * n as f64 / RATE as f64).sin() as f32).collect();
        let clashes: Vec<_> = suggest(&track, Some(&other), RATE).into_iter().filter(|s| s.reason == Reason::Clash).collect();
        assert!(clashes.iter().any(|s| (s.frequency_hz / 200.0 - 1.0).abs() < 0.15), "{clashes:?}");
        assert!(clashes.iter().all(|s| s.gain_db <= -MIN_SUGGESTION_DB as f32 && s.gain_db >= -MAX_CLASH_CUT_DB as f32));
    }
}
