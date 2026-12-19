//! The assistant: listens to the raw input (on the analysis thread), measures noise floor, level
//! spread, pitch, sibilance and tone, and turns those into settings. Rules: RESEARCH.md "Assistant".

use crate::dsp::pitch::{self, Yin};
use crate::dsp::{Register, Scale, Settings};
use polish_dsp::filters::{Cascade, Filter};
use realfft::{RealFftPlanner, RealToComplex};
use std::f64::consts::{FRAC_1_SQRT_2, TAU};
use std::sync::Arc;

/// Measurement frames.
const FRAME_SECONDS: f64 = 0.05;
/// Enough singing to judge a take: this much sound above −60 dBFS…
const ACTIVE_SECONDS_NEEDED: f64 = 8.0;
const ACTIVE_FLOOR_DB: f64 = -60.0;
/// …within this long, or the assistant says the input is too quiet.
const MAX_LISTEN_SECONDS: f64 = 60.0;
/// The voice is what sits this far above the noise floor.
const VOICE_ABOVE_FLOOR_DB: f64 = 20.0;
/// Same split as breath control: above this many zero crossings per second a frame is unvoiced.
const UNVOICED_CROSSINGS_PER_SECOND: f64 = 2_500.0;
const SPECTRUM_SIZE: usize = 2048;
/// Pitch is found at about this rate (decimated), between these limits.
const PITCH_RATE: f64 = 12_000.0;
const PITCH_MIN_HZ: f64 = 60.0;
const PITCH_MAX_HZ: f64 = 1_000.0;
/// Normalised autocorrelation a frame needs to count as pitched.
const PITCH_CLARITY: f64 = 0.6;
/// The first lag reaching this share of the best peak wins (avoids octave-down errors).
const PITCH_FIRST_PEAK: f64 = 0.9;
/// Octave bands compared with the speech spectrum (IEC 60268-16 male, dB relative).
const OCTAVES_HZ: [f64; 6] = [250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0];
const SPEECH_SHAPE_DB: [f64; 6] = [2.9, -0.8, -6.8, -12.8, -18.8, -24.8];
/// Sibilance peak search, 1/12-octave steps.
const SIBILANCE_LOW_HZ: f64 = 4_000.0;
const SIBILANCE_HIGH_HZ: f64 = 10_000.0;
const SIBILANCE_STEPS: usize = 16;

// Rules (RESEARCH.md "Assistant").
const NOISE_ON_ABOVE_DB: f64 = -70.0;
/// Noise Amount brings the floor to about −75 dBFS, between these limits.
const NOISE_TARGET_DB: f64 = -75.0;
const NOISE_AMOUNT_RANGE_DB: (f64, f64) = (6.0, 18.0);
const GATE_MIN_GAP_DB: f64 = 25.0;
const HIGH_PASS_PER_F0: f64 = 0.7;
const HIGH_PASS_RANGE_HZ: (f64, f64) = (60.0, 160.0);
/// Level spread (10th–90th percentile of frame peaks) the compressor aims for: a design choice.
pub const TARGET_SPREAD_DB: f64 = 6.0;
const RATIO_RANGE: (f64, f64) = (1.5, 6.0);
const TONE_TOLERANCE_DB: f64 = 3.0;
const TONE_MAX_DB: f64 = 3.0;
const BODY_HZ: f64 = 250.0;
const PRESENCE_HZ: f64 = 3_000.0;
/// Key finding (Krumhansl–Schmuckler): below this correlation the key is unclear and the scale stays
/// Chromatic. Measured (`key_finder_trusts_a_melody_and_not_a_glide`, note centres of a sung take): an
/// E minor tune with vibrato 0.72, the gliding test voice 0.40; the line sits halfway.
const KEY_MIN_CORRELATION: f64 = 0.55;
/// Notes whose centres sit this far from a semitone on average sound out of tune to lay listeners
/// (Larrouy-Maestri: ≈ 20 cents), so the assistant turns pitch correction on.
const OUT_OF_TUNE_CENTS: f64 = 20.0;

#[derive(Clone, Copy, Debug)]
struct FrameMeasure {
    rms_db: f64,
    peak_db: f64,
    crossings_per_second: f64,
    f0_hz: Option<f64>,
    /// Precise pitch for key finding and tuning (YIN), MIDI note.
    midi: Option<f64>,
    octave_power: [f64; 6],
    sibilance_power: [f64; SIBILANCE_STEPS],
}

/// What the assistant heard.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurements {
    pub noise_floor_db: f64,
    /// 10th, 50th and 90th percentile of the voice's frame peaks, dBFS.
    pub peak_percentiles_db: [f64; 3],
    pub low_f0_hz: Option<f64>,
    pub sibilance_hz: Option<f64>,
    /// Octave levels minus the speech shape, centred on 250 Hz–4 kHz (dB).
    pub tone_offsets_db: [f64; 6],
    /// Note centres per pitch class (C = 0), for key finding.
    pub pitch_classes: [f64; 12],
    /// Median distance of the note centres (3 frames, about one vibrato cycle) from a semitone, cents.
    pub off_pitch_cents: Option<f64>,
}

// Returned once per listen; boxing `Measurements` would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub enum Progress {
    Listening(f64),
    Done(Measurements),
    TooQuiet,
}

pub struct Listener {
    rate: f64,
    frame_length: usize,
    buffer: Vec<f64>,
    frames: Vec<FrameMeasure>,
    active_frames: usize,
    high_pass: Filter,
    pitch_low_pass: Cascade<2>,
    decimation: usize,
    yin: Yin,
    fft: Arc<dyn RealToComplex<f64>>,
    fft_input: Vec<f64>,
    fft_output: Vec<realfft::num_complex::Complex<f64>>,
    window: Vec<f64>,
}

impl Listener {
    pub fn new(rate: f64) -> Self {
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(SPECTRUM_SIZE);
        let decimation = (rate / PITCH_RATE).round().max(1.0) as usize;
        let pitch_corner = 0.4 * rate / decimation as f64;
        Self {
            rate,
            frame_length: (FRAME_SECONDS * rate) as usize,
            buffer: Vec::new(),
            frames: Vec::new(),
            active_frames: 0,
            high_pass: Filter::high_pass(PITCH_MIN_HZ, FRAC_1_SQRT_2, rate),
            pitch_low_pass: Cascade { stages: [Filter::low_pass(pitch_corner, FRAC_1_SQRT_2, rate); 2] },
            decimation,
            yin: Yin::new(rate / decimation as f64),
            fft_input: fft.make_input_vec(),
            fft_output: fft.make_output_vec(),
            fft,
            window: (0..SPECTRUM_SIZE).map(|n| 0.5 - 0.5 * (TAU * n as f64 / SPECTRUM_SIZE as f64).cos()).collect(),
        }
    }

    /// Interleaved stereo input frames.
    pub fn add(&mut self, interleaved: &[f32]) {
        for frame in interleaved.as_chunks::<2>().0 {
            self.buffer.push(self.high_pass.process(0.5 * (frame[0] as f64 + frame[1] as f64)));
            if self.buffer.len() == self.frame_length {
                let measure = self.measure_frame();
                if measure.rms_db > ACTIVE_FLOOR_DB {
                    self.active_frames += 1;
                }
                self.frames.push(measure);
                self.buffer.clear();
            }
        }
    }

    pub fn progress(&self) -> Progress {
        let active_seconds = self.active_frames as f64 * FRAME_SECONDS;
        let listened = self.frames.len() as f64 * FRAME_SECONDS;
        if active_seconds >= ACTIVE_SECONDS_NEEDED {
            return self.measurements().map_or(Progress::TooQuiet, Progress::Done);
        }
        if listened >= MAX_LISTEN_SECONDS {
            return Progress::TooQuiet;
        }
        Progress::Listening(active_seconds / ACTIVE_SECONDS_NEEDED)
    }

    fn measure_frame(&mut self) -> FrameMeasure {
        let samples = std::mem::take(&mut self.buffer);
        let power = samples.iter().map(|x| x * x).sum::<f64>() / samples.len() as f64;
        let peak = samples.iter().fold(0.0f64, |peak, x| peak.max(x.abs()));
        let crossings = samples.windows(2).filter(|pair| (pair[0] >= 0.0) != (pair[1] >= 0.0)).count();
        let decimated: Vec<f64> = samples.iter().map(|&x| self.pitch_low_pass.process(x)).step_by(self.decimation).collect();
        let spectrum_start = samples.len().saturating_sub(SPECTRUM_SIZE);
        self.fft_input.iter_mut().for_each(|x| *x = 0.0);
        for (n, &x) in samples[spectrum_start..].iter().enumerate() {
            self.fft_input[n] = x * self.window[n];
        }
        let _ = self.fft.process(&mut self.fft_input, &mut self.fft_output);
        let bin_hz = self.rate / SPECTRUM_SIZE as f64;
        let band_power = |low: f64, high: f64| -> f64 {
            let (first, last) = ((low / bin_hz).ceil() as usize, ((high / bin_hz) as usize).min(self.fft_output.len() - 1));
            self.fft_output[first..=last.max(first)].iter().map(|c| c.norm_sqr()).sum()
        };
        let octave_power = OCTAVES_HZ.map(|hz| band_power(hz / 2f64.sqrt(), hz * 2f64.sqrt()));
        let step = (SIBILANCE_HIGH_HZ / SIBILANCE_LOW_HZ).powf(1.0 / (SIBILANCE_STEPS - 1) as f64);
        let sibilance_power = std::array::from_fn(|i| {
            let hz = SIBILANCE_LOW_HZ * step.powi(i as i32);
            band_power(hz / step.sqrt(), hz * step.sqrt())
        });
        let measure = FrameMeasure {
            rms_db: 10.0 * (power + 1e-20).log10(),
            peak_db: 20.0 * (peak + 1e-10).log10(),
            crossings_per_second: crossings as f64 * self.rate / samples.len() as f64,
            f0_hz: pitch(&decimated, self.rate / self.decimation as f64),
            midi: self.yin.period(&decimated[decimated.len().saturating_sub(self.yin.frame_length())..]).map(|period| pitch::hz_to_midi(self.rate / self.decimation as f64 / period)),
            octave_power,
            sibilance_power,
        };
        self.buffer = samples;
        measure
    }

    fn measurements(&self) -> Option<Measurements> {
        let noise_floor_db = percentile(self.frames.iter().map(|f| f.rms_db), 0.05)?;
        let voice: Vec<&FrameMeasure> = self.frames.iter().filter(|f| f.rms_db > noise_floor_db + VOICE_ABOVE_FLOOR_DB).collect();
        let peaks = |p: f64| percentile(voice.iter().map(|f| f.peak_db), p);
        let peak_percentiles_db = [peaks(0.1)?, peaks(0.5)?, peaks(0.9)?];
        let voiced = || voice.iter().filter(|f| f.crossings_per_second < UNVOICED_CROSSINGS_PER_SECOND);
        let low_f0_hz = percentile(voiced().filter_map(|f| f.f0_hz), 0.1);
        let loud_unvoiced: Vec<_> = voice.iter().filter(|f| f.crossings_per_second >= UNVOICED_CROSSINGS_PER_SECOND && f.peak_db >= peak_percentiles_db[0]).collect();
        let sibilance_hz = (!loud_unvoiced.is_empty()).then(|| {
            let sum: [f64; SIBILANCE_STEPS] = std::array::from_fn(|i| loud_unvoiced.iter().map(|f| f.sibilance_power[i]).sum());
            let best = (0..SIBILANCE_STEPS).max_by(|&a, &b| sum[a].total_cmp(&sum[b])).unwrap_or(0);
            let step = (SIBILANCE_HIGH_HZ / SIBILANCE_LOW_HZ).powf(1.0 / (SIBILANCE_STEPS - 1) as f64);
            SIBILANCE_LOW_HZ * step.powi(best as i32)
        });
        let voiced_count = voiced().count().max(1) as f64;
        let octave_db: [f64; 6] = std::array::from_fn(|i| 10.0 * (voiced().map(|f| f.octave_power[i]).sum::<f64>() / voiced_count + 1e-30).log10());
        let raw: [f64; 6] = std::array::from_fn(|i| octave_db[i] - SPEECH_SHAPE_DB[i]);
        // Centre on 250 Hz–4 kHz, where the voice carries its energy.
        let centre = raw[..5].iter().sum::<f64>() / 5.0;
        let notes: Vec<Option<f64>> = self.frames.iter().map(|f| (f.rms_db > noise_floor_db + VOICE_ABOVE_FLOOR_DB && f.crossings_per_second < UNVOICED_CROSSINGS_PER_SECOND).then_some(f.midi).flatten()).collect();
        // Each note's centre: a frame averaged with both neighbours (150 ms ≈ one 6 Hz vibrato cycle),
        // so a vibrato doesn't spill into the semitones next to the note.
        let centres: Vec<f64> = notes.windows(3).filter_map(|w| Some((w[0]? + w[1]? + w[2]?) / 3.0)).collect();
        let mut pitch_classes = [0.0; 12];
        for centre in &centres {
            pitch_classes[(centre.round() as i64).rem_euclid(12) as usize] += 1.0;
        }
        let off_pitch_cents = percentile(centres.iter().map(|centre| 100.0 * (centre - centre.round()).abs()), 0.5);
        Some(Measurements { noise_floor_db, peak_percentiles_db, low_f0_hz, sibilance_hz, tone_offsets_db: raw.map(|d| d - centre), pitch_classes, off_pitch_cents })
    }
}

fn percentile(values: impl Iterator<Item = f64>, p: f64) -> Option<f64> {
    let mut sorted: Vec<f64> = values.filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    Some(sorted[((sorted.len() - 1) as f64 * p).round() as usize])
}

/// Normalised autocorrelation pitch; `None` when the frame is not clearly pitched.
fn pitch(samples: &[f64], rate: f64) -> Option<f64> {
    let (shortest, longest) = ((rate / PITCH_MAX_HZ) as usize, (rate / PITCH_MIN_HZ) as usize);
    if samples.len() < 2 * longest {
        return None;
    }
    let length = samples.len() - longest;
    let correlation = |lag: usize| {
        let (mut product, mut a, mut b) = (0.0, 0.0, 0.0);
        for n in 0..length {
            product += samples[n] * samples[n + lag];
            a += samples[n] * samples[n];
            b += samples[n + lag] * samples[n + lag];
        }
        product / (a * b).sqrt().max(1e-20)
    };
    let values: Vec<f64> = (shortest..=longest).map(correlation).collect();
    let best = values.iter().copied().fold(f64::MIN, f64::max);
    if best < PITCH_CLARITY {
        return None;
    }
    // The first local peak close to the best one is the period; later ones are its multiples.
    let index = (1..values.len() - 1).find(|&i| values[i] >= PITCH_FIRST_PEAK * best && values[i] >= values[i - 1] && values[i] >= values[i + 1])?;
    Some(rate / (shortest + index) as f64)
}

/// Lowest notes under 110 Hz read as a male range, over 160 Hz as a female one: the F0s whose
/// 0.7 × high-pass lands nearest each register's high-pass (65 / 90 / 120 Hz).
const MALE_BELOW_HZ: f64 = 110.0;
const FEMALE_ABOVE_HZ: f64 = 160.0;

fn register_for(low_f0_hz: f64) -> Register {
    if low_f0_hz < MALE_BELOW_HZ {
        Register::Male
    } else if low_f0_hz > FEMALE_ABOVE_HZ {
        Register::Female
    } else {
        Register::Neutral
    }
}

/// The changes the assistant makes to `current`, and one line per change saying why.
pub fn suggest(m: &Measurements, current: &Settings) -> (Settings, Vec<String>) {
    let mut s = *current;
    let mut notes = Vec::new();
    if m.noise_floor_db > NOISE_ON_ABOVE_DB {
        s.noise.on = true;
        s.noise.amount_db = (m.noise_floor_db - NOISE_TARGET_DB).clamp(NOISE_AMOUNT_RANGE_DB.0, NOISE_AMOUNT_RANGE_DB.1).round();
        notes.push(format!("Noise {:.0} dBFS → noise reduction {:.0} dB", m.noise_floor_db, s.noise.amount_db));
    }
    let quiet_voice = m.peak_percentiles_db[0];
    if quiet_voice - m.noise_floor_db > GATE_MIN_GAP_DB {
        s.gate.on = true;
        s.gate.threshold_db = (0.5 * (quiet_voice + m.noise_floor_db)).round();
        notes.push(format!("Gate {:.0} dBFS, between room and quietest singing", s.gate.threshold_db));
    }
    if let Some(f0) = m.low_f0_hz {
        s.eq.high_pass_hz = (HIGH_PASS_PER_F0 * f0).clamp(HIGH_PASS_RANGE_HZ.0, HIGH_PASS_RANGE_HZ.1).round();
        notes.push(format!("Lowest notes {f0:.0} Hz → high-pass {:.0} Hz", s.eq.high_pass_hz));
        // The register's body and presence follow the singer's range; its high-pass and de-esser
        // frequencies are replaced by the measured ones.
        s.register = register_for(f0);
        let frequencies = s.register.frequencies();
        (s.eq.body_hz, s.eq.presence_hz) = (frequencies.body_hz, frequencies.presence_hz);
        notes.push(format!("Voice {:?}: body {:.0} Hz, presence {:.1} kHz", s.register, s.eq.body_hz, s.eq.presence_hz / 1000.0));
    }
    if let Some(hz) = m.sibilance_hz {
        s.deesser.on = true;
        s.deesser.frequency_hz = ((hz / 100.0).round() * 100.0).clamp(3_000.0, 10_000.0);
        notes.push(format!("\"S\" at {:.1} kHz → de-esser there", s.deesser.frequency_hz / 1000.0));
    }
    let [quiet, middle, loud] = m.peak_percentiles_db;
    let spread = loud - quiet;
    let ratio = (spread / TARGET_SPREAD_DB).clamp(RATIO_RANGE.0, RATIO_RANGE.1);
    s.compressor.on = true;
    s.compressor.threshold_db = quiet.round();
    s.compressor.ratio = (ratio * 10.0).round() / 10.0;
    s.compressor.makeup_db = ((middle - quiet) * (1.0 - 1.0 / s.compressor.ratio)).max(0.0).round();
    notes.push(format!(
        "Spread {spread:.0} dB → {:.1}:1 at {:.0} dBFS, +{:.0} dB",
        s.compressor.ratio, s.compressor.threshold_db, s.compressor.makeup_db
    ));
    let tone_fix = |offset: f64| -> Option<f64> { (offset.abs() > TONE_TOLERANCE_DB).then(|| (-offset / 2.0).clamp(-TONE_MAX_DB, TONE_MAX_DB)) };
    if let Some(gain) = tone_fix(m.tone_offsets_db[0]) {
        s.eq.on = true;
        s.eq.body_hz = BODY_HZ;
        s.eq.body_db = gain.round();
        notes.push(format!("Low mids {:+.0} dB → body {:+.0} dB", m.tone_offsets_db[0], s.eq.body_db));
    }
    if let Some(gain) = tone_fix(0.5 * (m.tone_offsets_db[3] + m.tone_offsets_db[4])) {
        s.eq.on = true;
        s.eq.presence_hz = PRESENCE_HZ;
        s.eq.presence_db = gain.round();
        notes.push(format!("Presence {:+.0} dB → presence {:+.0} dB", 0.5 * (m.tone_offsets_db[3] + m.tone_offsets_db[4]), s.eq.presence_db));
    }
    suggest_pitch(m, &mut s, &mut notes);
    (s, notes)
}

/// Key and scale from what was sung; pitch correction on when the notes sit out of tune.
fn suggest_pitch(m: &Measurements, s: &mut Settings, notes: &mut Vec<String>) {
    if m.pitch_classes.iter().sum::<f64>() == 0.0 {
        return;
    }
    let (key, scale, correlation) = pitch::find_key(&m.pitch_classes);
    let key_note = if correlation >= KEY_MIN_CORRELATION {
        (s.pitch.key, s.pitch.scale) = (key, scale);
        format!("Key {} {}", key.name(), format!("{scale:?}").to_lowercase())
    } else {
        s.pitch.scale = Scale::Chromatic;
        "Key unclear: chromatic".to_owned()
    };
    // One line for both, so the list stays as long as before part 2.
    match m.off_pitch_cents {
        Some(cents) if cents > OUT_OF_TUNE_CENTS => {
            s.pitch.on = true;
            notes.push(format!("{key_note} · notes {cents:.0} cents off → pitch on"));
        }
        _ => notes.push(key_note),
    }
}

// Auto Level (This Is The Voice's procedure; target from EBU R68: −18 dBFS RMS = alignment level).
const LEVEL_WINDOW_S: f64 = 0.05;
const LEVEL_SECONDS_NEEDED: f64 = 10.0;
const LEVEL_MAX_LISTEN_S: f64 = 60.0;
/// A window counts as voice above this RMS…
const LEVEL_FLOOR_DB: f64 = -50.0;
/// …with peaks at most this far above its RMS (clicks and pops are spikier).
const LEVEL_MAX_CREST_DB: f64 = 24.0;
pub const LEVEL_TARGET_DB: f64 = -18.0;
/// Windows more than 20 dB under the loud ones (95th percentile) don't count: a design choice, so the
/// quiet phrases of a dynamic take (18 dB down on the test voice) still count but breaths don't.
const LEVEL_LOUD_PERCENTILE: f64 = 0.95;
const LEVEL_RELATIVE_GATE_DB: f64 = 20.0;
const ROLLING_MIN_SECONDS: f64 = 2.0;
/// The input knob's range.
pub const LEVEL_MAX_GAIN_DB: f64 = 24.0;

pub enum LevelProgress {
    Listening(f64),
    /// The input gain that brings the median voice window to −18 dBFS RMS.
    Done(f64),
    TooQuiet,
}

/// Auto Level: listens to 10 s of voice in 50 ms windows and finds the gain that puts its level at
/// −18 dBFS RMS.
pub struct LevelListener {
    window_length: usize,
    power: f64,
    peak: f64,
    filled: usize,
    finite: bool,
    windows: usize,
    kept_rms_db: Vec<f64>,
    /// Oldest windows are dropped beyond this many (the rolling voice level for the GUI hint).
    keep_at_most: usize,
}

impl LevelListener {
    pub fn new(rate: f64) -> Self {
        Self {
            window_length: (LEVEL_WINDOW_S * rate) as usize,
            power: 0.0,
            peak: 0.0,
            filled: 0,
            finite: true,
            windows: 0,
            kept_rms_db: Vec::new(),
            keep_at_most: usize::MAX,
        }
    }

    /// Keeps measuring: the voice level over the last 10 s of voice windows, the same way Auto Level
    /// measures it.
    pub fn rolling(rate: f64) -> Self {
        Self { keep_at_most: (LEVEL_SECONDS_NEEDED / LEVEL_WINDOW_S) as usize, ..Self::new(rate) }
    }

    /// The voice level now, once 2 s of voice have been heard.
    pub fn level_now(&self) -> Option<f64> {
        (self.kept_rms_db.len() as f64 * LEVEL_WINDOW_S >= ROLLING_MIN_SECONDS).then(|| self.level_db())
    }

    pub fn add(&mut self, interleaved: &[f32]) {
        for frame in interleaved.as_chunks::<2>().0 {
            let (left, right) = (frame[0] as f64, frame[1] as f64);
            self.finite &= left.is_finite() && right.is_finite();
            self.power += 0.5 * (left * left + right * right);
            self.peak = self.peak.max(left.abs()).max(right.abs());
            self.filled += 1;
            if self.filled == self.window_length {
                self.finish_window();
            }
        }
    }

    fn finish_window(&mut self) {
        let rms_db = 10.0 * (self.power / self.filled as f64 + 1e-30).log10();
        let crest_db = 20.0 * (self.peak + 1e-15).log10() - rms_db;
        if self.finite && rms_db > LEVEL_FLOOR_DB && crest_db <= LEVEL_MAX_CREST_DB {
            self.kept_rms_db.push(rms_db);
            if self.kept_rms_db.len() > self.keep_at_most {
                self.kept_rms_db.remove(0);
            }
        }
        self.windows += 1;
        (self.power, self.peak, self.filled, self.finite) = (0.0, 0.0, 0, true);
    }

    /// Energy mean of the kept windows within 20 dB of the loud ones (BS.1770-style gating). This Is
    /// The Voice takes the median, but with loud and quiet phrases the median jumps between the two
    /// groups as the gain moves windows across −50 dBFS (measured: a second run asked +9.6 dB more).
    pub(crate) fn level_db(&self) -> f64 {
        let loud = percentile(self.kept_rms_db.iter().copied(), LEVEL_LOUD_PERCENTILE).unwrap_or(LEVEL_TARGET_DB);
        let gated: Vec<f64> = self.kept_rms_db.iter().copied().filter(|db| *db > loud - LEVEL_RELATIVE_GATE_DB).collect();
        let mean_power = gated.iter().map(|db| 10f64.powf(db / 10.0)).sum::<f64>() / gated.len().max(1) as f64;
        10.0 * mean_power.max(1e-30).log10()
    }

    pub fn progress(&self) -> LevelProgress {
        let kept_seconds = self.kept_rms_db.len() as f64 * LEVEL_WINDOW_S;
        if kept_seconds >= LEVEL_SECONDS_NEEDED {
            return LevelProgress::Done((LEVEL_TARGET_DB - self.level_db()).clamp(-LEVEL_MAX_GAIN_DB, LEVEL_MAX_GAIN_DB));
        }
        if self.windows as f64 * LEVEL_WINDOW_S >= LEVEL_MAX_LISTEN_S {
            return LevelProgress::TooQuiet;
        }
        LevelProgress::Listening(kept_seconds / LEVEL_SECONDS_NEEDED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_signal::{Noise, RATE, sine};

    /// A take: phrases at 150 Hz (10 harmonics) with levels moving over 12 dB, an "s" (noise around
    /// 7 kHz) at the end of each phrase, pauses with room noise at −55 dBFS RMS.
    fn take() -> Vec<f32> {
        let mut noise = Noise::default();
        let mut hiss = Cascade::<2> { stages: [Filter::high_pass(6_000.0, 2.0, RATE), Filter::low_pass(8_000.0, 2.0, RATE)] };
        let room = 10f64.powf(-55.0 / 20.0) * 3f64.sqrt();
        let phrase_levels_db = [-12.0, -18.0, -24.0, -15.0, -21.0];
        let mut out = Vec::new();
        for (index, n) in (0..(20.0 * RATE) as usize).enumerate() {
            let second = n as f64 / RATE;
            let phrase = (second / 2.0) as usize;
            let at = second % 2.0;
            let level = 10f64.powf(phrase_levels_db[phrase % phrase_levels_db.len()] / 20.0);
            let voice = if at < 1.2 { (1..=10).map(|h| sine(150.0 * h as f64, level / h as f64, index)).sum() } else { 0.0 };
            let s = if (1.2..1.35).contains(&at) { hiss.process(noise.next()) * level * 3.0 } else { 0.0 };
            let x = (voice + s + room * noise.next()) as f32;
            out.extend([x, x]);
        }
        out
    }

    #[test]
    fn assistant_reads_a_synthetic_take() {
        let mut listener = Listener::new(RATE);
        let mut measurements = None;
        for chunk in take().chunks(2 * 960) {
            listener.add(chunk);
            if let Progress::Done(m) = listener.progress() {
                measurements = Some(m);
                break;
            }
        }
        let m = measurements.expect("enough singing to finish");
        let (s, notes) = suggest(&m, &Settings::default());
        println!("assistant measured {m:?}");
        for note in &notes {
            println!("assistant: {note}");
        }
        assert!((m.noise_floor_db + 55.0).abs() < 3.0, "floor {:.1}", m.noise_floor_db);
        assert!(s.noise.on && s.gate.on);
        assert!((m.low_f0_hz.unwrap() - 150.0).abs() < 5.0, "f0 {:?}", m.low_f0_hz);
        assert!((s.eq.high_pass_hz - 105.0).abs() < 5.0, "high-pass {}", s.eq.high_pass_hz);
        let sibilance = m.sibilance_hz.unwrap();
        assert!((6_000.0..=8_000.0).contains(&sibilance), "sibilance {sibilance}");
        assert!(s.compressor.ratio > 1.5, "ratio {}", s.compressor.ratio);
    }

    fn level_of(samples: &[f64], gain_db: f64) -> LevelProgress {
        let gain = 10f64.powf(gain_db / 20.0);
        let mut listener = LevelListener::new(RATE);
        let interleaved: Vec<f32> = samples.iter().flat_map(|&x| [(x * gain) as f32; 2]).collect();
        listener.add(&interleaved);
        listener.progress()
    }

    #[test]
    fn auto_level_brings_the_voice_to_minus_18_and_settles() {
        let voice = crate::dsp::test_signal::test_voice(25.0);
        let LevelProgress::Done(gain) = level_of(&voice.samples, -12.0) else { panic!("did not finish") };
        let LevelProgress::Done(after) = level_of(&voice.samples, gain - 12.0) else { panic!("did not finish") };
        println!("auto level: test voice 12 dB low → input gain {gain:+.1} dB; listening again asks {after:+.2} dB");
        assert!(after.abs() < 0.5, "{after:.2}");
        // A click train is all crest: nothing is kept, so it never finishes.
        let clicks: Vec<f64> = (0..(25.0 * RATE) as usize).map(|n| if n % 4_800 == 0 { 0.9 } else { 1e-4 }).collect();
        assert!(matches!(level_of(&clicks, 0.0), LevelProgress::Listening(share) if share == 0.0));
    }

    /// Listens to `samples` (mono) until the assistant has heard enough.
    fn listen(samples: &[f64]) -> Measurements {
        let mut listener = Listener::new(RATE);
        let interleaved: Vec<f32> = samples.iter().flat_map(|&x| [x as f32; 2]).collect();
        for chunk in interleaved.chunks(2 * 960) {
            listener.add(chunk);
            if let Progress::Done(m) = listener.progress() {
                return m;
            }
        }
        panic!("did not finish");
    }

    /// A melody (MIDI notes, 0.4 s each with 50 ms gaps) sung `cents` off, with a 6 Hz, ±40-cent
    /// vibrato, 8 harmonics, near −18 dBFS RMS.
    fn melody(notes: &[f64], cents: f64, seconds: f64) -> Vec<f64> {
        let (note_length, gap) = ((0.4 * RATE) as usize, (0.05 * RATE) as usize);
        let mut phase = 0.0;
        (0..(seconds * RATE) as usize)
            .map(|n| {
                let (index, at) = (n / (note_length + gap), n % (note_length + gap));
                if at >= note_length {
                    return 0.0;
                }
                let t = n as f64 / RATE;
                let midi = notes[index % notes.len()] + (cents + 40.0 * (TAU * 6.0 * t).sin()) / 100.0;
                phase = (phase + TAU * 440.0 * 2f64.powf((midi - 69.0) / 12.0) / RATE) % (TAU * 1_000.0);
                (1..=8).map(|h| 0.12 / h as f64 * (h as f64 * phase).sin()).sum()
            })
            .collect()
    }

    #[test]
    fn key_finder_trusts_a_melody_and_not_a_glide() {
        // E minor: E G A B D B A G F# E, sung 25 cents flat.
        let tune = [64.0, 67.0, 69.0, 71.0, 74.0, 71.0, 69.0, 67.0, 66.0, 64.0];
        let m = listen(&melody(&tune, -25.0, 12.0));
        let (s, notes) = suggest(&m, &Settings::default());
        let (key, scale, r) = pitch::find_key(&m.pitch_classes);
        println!("melody: {} {scale:?} r = {r:.2}, notes {:.0} cents off; {notes:?}", key.name(), m.off_pitch_cents.unwrap());
        // E minor and G major share their notes; either sets the right targets.
        assert!(matches!((s.pitch.key, s.pitch.scale), (pitch::Key::E, Scale::Minor) | (pitch::Key::G, Scale::Major)), "{:?} {:?}", s.pitch.key, s.pitch.scale);
        assert!(s.pitch.on && (m.off_pitch_cents.unwrap() - 25.0).abs() < 5.0);
        // In tune: the key is still found, correction stays off.
        let m = listen(&melody(&tune, 0.0, 12.0));
        assert!(!suggest(&m, &Settings::default()).0.pitch.on, "{:?} cents", m.off_pitch_cents);
        // The test voice glides 140 → 200 Hz through every semitone: no key.
        let voice = crate::dsp::test_signal::test_voice(20.0);
        let m = listen(&voice.samples);
        let (_, _, r) = pitch::find_key(&m.pitch_classes);
        println!("gliding test voice: r = {r:.2}");
        assert_eq!(suggest(&m, &Settings::default()).0.pitch.scale, Scale::Chromatic);
    }

    #[test]
    fn pitch_finds_the_fundamental_not_an_octave() {
        let rate = PITCH_RATE;
        for f0 in [82.0, 150.0, 440.0] {
            let samples: Vec<f64> = (0..600).map(|n| (1..=6).map(|h| (TAU * f0 * h as f64 * n as f64 / rate).sin() / h as f64).sum()).collect();
            let found = pitch(&samples, rate).unwrap();
            assert!((found - f0).abs() / f0 < 0.03, "{f0} Hz → {found:.1} Hz");
        }
    }
}
