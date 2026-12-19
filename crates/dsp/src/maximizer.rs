//! Lookahead brickwall limiter with true-peak detection (Signalsmith design).
//!
//! Per sample: drive → optional soft clip (Punchy) → true-peak estimate → required gain
//! `min(1, ceiling / peak)` → moving minimum over the lookahead → release → three stacked box
//! filters → multiply the delayed audio. Because every value inside the box window is a minimum
//! that covers the delayed sample, the smoothed gain never exceeds the required gain, so the
//! ceiling holds by construction. A final sample clip catches float rounding.

use crate::units::{db_to_gain_f32, gain_to_db_f32, one_pole_f32};
use crate::oversampling::History;
use std::collections::VecDeque;

/// Inter-sample peak detection: 8x oversampling with 32-tap Blackman-windowed sinc phases.
/// The BS.1770 4x/12-tap filter rolls off near Nyquist and under-read bright material by
/// ~0.2 dB against an independent meter, so detection uses a sharper, denser interpolator.
const TRUE_PEAK_OVERSAMPLING: usize = 8;
const TRUE_PEAK_TAPS: usize = 32;
const STEREO: usize = 2;
const BOX_STAGES: usize = 3;

const LOOKAHEAD_MS: f32 = 5.0;
/// Punchy's soft clipper starts this far above the ceiling and absorbs peaks before the limiter.
const PUNCHY_CLIP_HEADROOM_DB: f32 = 2.0;
/// ponytail: the clipper's harmonics pile up near Nyquist where no short interpolator sees the
/// true peak (measured 0.17 dB under-read), so Punchy limits to a slightly lower detection
/// ceiling. Upgrade path: run the clipper and gain stage oversampled (planned for Render quality).
const PUNCHY_TRUE_PEAK_MARGIN_DB: f32 = 0.3;
/// Warm adds a slow release stage that only builds up under sustained limiting (Hyrax-inspired).
const WARM_SLOW_ATTACK_MS: f32 = 300.0;
const WARM_SLOW_RELEASE_MS: f32 = 2_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Character {
    Transparent,
    Punchy,
    Warm,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MaximizerSettings {
    pub drive_db: f32,
    pub ceiling_db: f32,
    pub release_ms: f32,
    pub character: Character,
    /// Off in Eco quality: sample peaks only (much cheaper; inter-sample overs possible).
    #[serde(default = "true_peak_on")]
    pub true_peak: bool,
}

fn true_peak_on() -> bool {
    true
}

impl Default for MaximizerSettings {
    fn default() -> Self {
        Self {
            drive_db: 0.0,
            ceiling_db: -1.0,
            release_ms: 40.0,
            character: Character::Transparent,
            true_peak: true,
        }
    }
}

/// Gains and coefficients derived from the settings; they only change when the settings do.
#[derive(Clone, Copy)]
struct Derived {
    ceiling: f32,
    detection_ceiling: f32,
    drive: f32,
    clip_level: f32,
    release: f32,
    warm_attack: f32,
    warm_release: f32,
}

impl Derived {
    fn new(settings: &MaximizerSettings, sample_rate: f32) -> Self {
        let ceiling = db_to_gain_f32(settings.ceiling_db);
        let detection_ceiling = if settings.character == Character::Punchy {
            db_to_gain_f32(settings.ceiling_db - PUNCHY_TRUE_PEAK_MARGIN_DB)
        } else {
            ceiling
        };
        Self {
            ceiling,
            detection_ceiling,
            drive: db_to_gain_f32(settings.drive_db),
            clip_level: ceiling * db_to_gain_f32(PUNCHY_CLIP_HEADROOM_DB),
            release: one_pole_f32(settings.release_ms.max(0.01), sample_rate),
            warm_attack: one_pole_f32(WARM_SLOW_ATTACK_MS.max(0.01), sample_rate),
            warm_release: one_pole_f32(WARM_SLOW_RELEASE_MS.max(0.01), sample_rate),
        }
    }
}

pub struct Maximizer {
    sample_rate: f32,
    derived: Option<(MaximizerSettings, Derived)>,
    lookahead: usize,
    true_peak: TruePeakDetector,
    moving_minimum: MovingMinimum,
    release_envelope: f32,
    slow_envelope: f32,
    smoothing: [BoxFilter; BOX_STAGES],
    delay: [DelayLine; STEREO],
    punchy_previous_input: [f32; STEREO],
    gain_reduction_db: f32,
}

impl Maximizer {
    /// Allocates; call outside the audio thread.
    pub fn new(sample_rate: f32) -> Self {
        let lookahead = ((LOOKAHEAD_MS * 0.001 * sample_rate) as usize).max(TRUE_PEAK_TAPS * 2);
        // Boxes may only average values whose minimum window still covers the delayed sample,
        // including the samples the true-peak interpolator looks at.
        let box_total = lookahead - TRUE_PEAK_TAPS + 1;
        let box_lengths = split_into_stages(box_total);
        Self {
            sample_rate,
            derived: None,
            lookahead,
            true_peak: TruePeakDetector::new(),
            moving_minimum: MovingMinimum::new(lookahead + 1),
            release_envelope: 1.0,
            slow_envelope: 1.0,
            smoothing: box_lengths.map(BoxFilter::new),
            delay: [DelayLine::new(lookahead), DelayLine::new(lookahead)],
            punchy_previous_input: [0.0; STEREO],
            gain_reduction_db: 0.0,
        }
    }

    /// Audio delay introduced by the lookahead; report this to the host.
    pub fn latency_samples(&self) -> usize {
        self.lookahead
    }

    /// Largest gain reduction since the last call, in positive dB.
    pub fn take_gain_reduction_db(&mut self) -> f32 {
        std::mem::take(&mut self.gain_reduction_db)
    }

    pub fn process(&mut self, frame: [f32; STEREO], settings: &MaximizerSettings) -> [f32; STEREO] {
        let derived = match self.derived {
            Some((cached, derived)) if cached == *settings => derived,
            _ => {
                let derived = Derived::new(settings, self.sample_rate);
                self.derived = Some((*settings, derived));
                derived
            }
        };
        let Derived { ceiling, detection_ceiling, drive, clip_level, release, warm_attack, warm_release } = derived;

        let mut driven = frame.map(|sample| sample * drive);
        if settings.character == Character::Punchy {
            for (channel, sample) in driven.iter_mut().enumerate() {
                let previous = std::mem::replace(&mut self.punchy_previous_input[channel], *sample);
                *sample = soft_clip_adaa(*sample, previous, clip_level);
            }
        }

        let peak = if settings.true_peak {
            self.true_peak.push(driven)
        } else {
            driven[0].abs().max(driven[1].abs())
        };
        let required_gain = if peak > detection_ceiling { detection_ceiling / peak } else { 1.0 };
        let held_gain = self.moving_minimum.push(required_gain);

        self.release_envelope = if held_gain < self.release_envelope {
            held_gain
        } else {
            held_gain + (self.release_envelope - held_gain) * release
        };
        let mut envelope = self.release_envelope;
        if settings.character == Character::Warm {
            let toward = if held_gain < self.slow_envelope { warm_attack } else { warm_release };
            self.slow_envelope = held_gain + (self.slow_envelope - held_gain) * toward;
            envelope = envelope.min(self.slow_envelope.max(held_gain));
        }

        let gain = self
            .smoothing
            .iter_mut()
            .fold(envelope as f64, |value, stage| stage.push(value)) as f32;
        self.gain_reduction_db = self.gain_reduction_db.max(-gain_to_db_f32(gain.max(1e-9)));

        let mut output = [0.0; STEREO];
        for channel in 0..STEREO {
            let delayed = self.delay[channel].push(driven[channel]);
            output[channel] = (delayed * gain).clamp(-ceiling, ceiling);
        }
        output
    }

}

/// Stereo-linked inter-sample peak estimate over the last `TRUE_PEAK_TAPS` input samples.
struct TruePeakDetector {
    /// One coefficient set per fractional position between two samples (position 0 is the sample).
    phases: Vec<[f64; TRUE_PEAK_TAPS]>,
    history: [History<TRUE_PEAK_TAPS>; STEREO],
}

impl TruePeakDetector {
    fn new() -> Self {
        let center = (TRUE_PEAK_TAPS / 2 - 1) as f64;
        let half_span = (TRUE_PEAK_TAPS / 2) as f64;
        let phases = (1..TRUE_PEAK_OVERSAMPLING)
            .map(|phase| {
                let fraction = phase as f64 / TRUE_PEAK_OVERSAMPLING as f64;
                let mut taps: [f64; TRUE_PEAK_TAPS] = std::array::from_fn(|tap| {
                    let distance = center + fraction - tap as f64;
                    sinc(distance) * blackman(distance / half_span)
                });
                let dc_gain: f64 = taps.iter().sum();
                taps.iter_mut().for_each(|tap| *tap /= dc_gain);
                taps
            })
            .collect();
        Self {
            phases,
            history: [History::new(), History::new()],
        }
    }

    fn push(&mut self, frame: [f32; STEREO]) -> f32 {
        let mut peak = 0.0f64;
        for (history, &sample) in self.history.iter_mut().zip(&frame) {
            history.push(sample as f64);
            peak = peak.max((sample as f64).abs());
            let window = history.window();
            for phase in &self.phases {
                let interpolated: f64 = phase.iter().zip(window).map(|(coefficient, past)| coefficient * past).sum();
                peak = peak.max(interpolated.abs());
            }
        }
        peak as f32
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        let pi_x = std::f64::consts::PI * x;
        pi_x.sin() / pi_x
    }
}

/// Blackman window over normalized position -1..1.
fn blackman(position: f64) -> f64 {
    use std::f64::consts::PI;
    0.42 + 0.5 * (PI * position).cos() + 0.08 * (2.0 * PI * position).cos()
}

fn split_into_stages(total: usize) -> [usize; BOX_STAGES] {
    let base = total / BOX_STAGES;
    let remainder = total % BOX_STAGES;
    std::array::from_fn(|stage| base + usize::from(stage < remainder))
}

/// First-order antiderivative-antialiased tanh soft clip scaled to `level`.
fn soft_clip_adaa(input: f32, previous: f32, level: f32) -> f32 {
    const ADAA_EPSILON: f32 = 1e-5;
    let x1 = input / level;
    let x0 = previous / level;
    let difference = x1 - x0;
    let shaped = if difference.abs() < ADAA_EPSILON {
        ((x0 + x1) * 0.5).tanh()
    } else {
        (log_cosh(x1) - log_cosh(x0)) / difference
    };
    shaped * level
}

/// ln(cosh x), stable for large |x|.
fn log_cosh(x: f32) -> f32 {
    let a = x.abs();
    a + (-2.0 * a).exp().ln_1p() - std::f32::consts::LN_2
}


/// Sliding-window minimum via a monotonic deque; O(1) amortised, preallocated.
struct MovingMinimum {
    window: usize,
    time: usize,
    candidates: VecDeque<(usize, f32)>,
}

impl MovingMinimum {
    fn new(window: usize) -> Self {
        Self {
            window,
            time: 0,
            candidates: VecDeque::with_capacity(window + 1),
        }
    }

    fn push(&mut self, value: f32) -> f32 {
        while self.candidates.back().is_some_and(|&(_, last)| last >= value) {
            self.candidates.pop_back();
        }
        self.candidates.push_back((self.time, value));
        while self.candidates.front().is_some_and(|&(time, _)| time + self.window <= self.time) {
            self.candidates.pop_front();
        }
        self.time += 1;
        self.candidates.front().map_or(value, |&(_, minimum)| minimum)
    }
}

/// Moving average with an f64 running sum; starts filled with unity gain.
struct BoxFilter {
    buffer: Vec<f64>,
    position: usize,
    sum: f64,
}

impl BoxFilter {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![1.0; length],
            position: 0,
            sum: length as f64,
        }
    }

    fn push(&mut self, value: f64) -> f64 {
        self.sum += value - self.buffer[self.position];
        self.buffer[self.position] = value;
        self.position = (self.position + 1) % self.buffer.len();
        self.sum / self.buffer.len() as f64
    }
}

struct DelayLine {
    buffer: Vec<f32>,
    position: usize,
}

impl DelayLine {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length],
            position: 0,
        }
    }

    fn push(&mut self, value: f32) -> f32 {
        let delayed = std::mem::replace(&mut self.buffer[self.position], value);
        self.position = (self.position + 1) % self.buffer.len();
        delayed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loudness::LoudnessMeter;

    #[test]
    fn true_peak_detector_matches_a_direct_interpolation() {
        let mut detector = TruePeakDetector::new();
        let phases = TruePeakDetector::new().phases;
        let mut past: [Vec<f64>; STEREO] = [vec![0.0; TRUE_PEAK_TAPS], vec![0.0; TRUE_PEAK_TAPS]];
        for n in 0..2_000 {
            let frame = [((n as f32) * 0.731).sin(), ((n as f32) * 1.37).cos() * 0.5];
            let mut expected = 0.0f64;
            for (history, &sample) in past.iter_mut().zip(&frame) {
                history.insert(0, sample as f64);
                history.truncate(TRUE_PEAK_TAPS);
                expected = expected.max((sample as f64).abs());
                for phase in &phases {
                    let interpolated: f64 = phase.iter().zip(history.iter()).map(|(c, x)| c * x).sum();
                    expected = expected.max(interpolated.abs());
                }
            }
            assert_eq!(detector.push(frame), expected as f32, "frame {n}");
        }
    }

    const RATE: f32 = 48_000.0;
    /// True-peak meters may read up to +0.2 dB high (EBU Tech 3341), so allow the same margin.
    const TRUE_PEAK_TOLERANCE_DB: f64 = 0.2;

    /// Paul Kellet's pink-noise filter over a deterministic LCG.
    fn pink_noise_stereo(seconds: f32) -> Vec<[f32; STEREO]> {
        let mut seed: u32 = 0x1234_5678;
        let mut white = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        let mut state = [[0.0f32; 7]; STEREO];
        (0..(seconds * RATE) as usize)
            .map(|_| {
                std::array::from_fn(|channel| {
                    let w = white();
                    let b = &mut state[channel];
                    b[0] = 0.99886 * b[0] + w * 0.0555179;
                    b[1] = 0.99332 * b[1] + w * 0.0750759;
                    b[2] = 0.96900 * b[2] + w * 0.153_852;
                    b[3] = 0.86650 * b[3] + w * 0.3104856;
                    b[4] = 0.55000 * b[4] + w * 0.5329522;
                    b[5] = -0.7616 * b[5] - w * 0.0168980;
                    let pink = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362;
                    b[6] = w * 0.115926;
                    pink * 0.11
                })
            })
            .collect()
    }

    fn render(input: &[[f32; STEREO]], settings: &MaximizerSettings) -> Vec<f32> {
        let mut maximizer = Maximizer::new(RATE);
        input
            .iter()
            .flat_map(|&frame| maximizer.process(frame, settings))
            .collect()
    }

    fn true_peak_dbtp(interleaved: &[f32]) -> f64 {
        let mut meter = LoudnessMeter::new(RATE as u32);
        meter.add_interleaved(interleaved);
        meter.reading().true_peak_dbtp
    }

    #[test]
    fn pink_noise_driven_20_db_never_exceeds_ceiling_for_any_character() {
        let input = pink_noise_stereo(10.0);
        for character in [Character::Transparent, Character::Punchy, Character::Warm] {
            let settings = MaximizerSettings {
                drive_db: 20.0,
                ceiling_db: -1.0,
                character,
                ..MaximizerSettings::default()
            };
            let true_peak = true_peak_dbtp(&render(&input, &settings));
            assert!(
                true_peak <= -1.0 + TRUE_PEAK_TOLERANCE_DB,
                "{character:?} reached {true_peak:.3} dBTP"
            );
        }
    }

    #[test]
    fn quiet_signal_passes_unchanged_apart_from_latency() {
        let input: Vec<[f32; STEREO]> = pink_noise_stereo(1.0)
            .into_iter()
            .map(|frame| frame.map(|sample| sample * 0.05))
            .collect();
        let latency = Maximizer::new(RATE).latency_samples();
        let output = render(&input, &MaximizerSettings::default());
        for (index, frame) in input.iter().enumerate().take(input.len() - latency) {
            let delayed = &output[(index + latency) * STEREO..][..STEREO];
            assert_eq!(delayed, frame.as_slice(), "frame {index}");
        }
    }

    #[test]
    fn heavy_limiting_reports_gain_reduction() {
        let mut maximizer = Maximizer::new(RATE);
        let settings = MaximizerSettings {
            drive_db: 20.0,
            ..MaximizerSettings::default()
        };
        for frame in pink_noise_stereo(1.0) {
            maximizer.process(frame, &settings);
        }
        assert!(maximizer.take_gain_reduction_db() > 6.0);
        assert_eq!(maximizer.take_gain_reduction_db(), 0.0);
    }

    #[test]
    fn moving_minimum_tracks_window() {
        let mut minimum = MovingMinimum::new(3);
        let outputs: Vec<f32> = [5.0, 3.0, 4.0, 6.0, 7.0, 1.0]
            .into_iter()
            .map(|value| minimum.push(value))
            .collect();
        assert_eq!(outputs, [5.0, 3.0, 3.0, 3.0, 4.0, 1.0]);
    }

    #[test]
    fn sample_peak_mode_still_holds_the_sample_ceiling() {
        let settings = MaximizerSettings {
            drive_db: 20.0,
            true_peak: false,
            ..MaximizerSettings::default()
        };
        let ceiling = db_to_gain_f32(settings.ceiling_db);
        let output = render(&pink_noise_stereo(2.0), &settings);
        let peak = output.iter().fold(0.0f32, |p, v| p.max(v.abs()));
        assert!(peak <= ceiling + 1e-6, "peak {peak}");
    }
}
