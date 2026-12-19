//! Listening comparisons: level-matched bypass and loudness-matched reference playback.
//!
//! The audio thread mixes three sources: the processed master, the delayed dry input (bypass) and
//! the looped reference track. Switching ramps over 20 ms. The analysis thread computes the
//! loudness-matching gains from short-term LUFS and loads reference audio on request.

use polish_dsp::units::db_to_gain_f32;
use crate::MasteringParams;
use crate::analysis::MeterSnapshot;
use crate::reference_library;
use atomic_float::AtomicF32;
use polish_dsp::loudness::SILENCE_LUFS;
use polish_dsp::match_eq::resample;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const STEREO: usize = 2;
const SWITCH_RAMP_SECONDS: f32 = 0.02;
/// Loudness matching follows short-term LUFS this slowly, so it never pumps.
const MATCH_SMOOTHING_SECONDS: f32 = 3.0;
/// Below this short-term loudness the signal is treated as silence and the gain is held.
const MATCH_GATE_LUFS: f64 = -60.0;
const MAX_MATCH_GAIN_DB: f32 = 24.0;
const RING_CAPACITY: usize = 4;

/// A loaded reference: its name, its audio, and its loudness once measured.
type LoadedReference = (String, Box<ReferenceAudio>, Option<f64>);

/// Shared by the GUI (buttons), the analysis thread (gains, loading) and the audio thread.
#[derive(Default)]

pub struct CompareControl {
    pub bypass: AtomicBool,
    pub listen_to_reference: AtomicBool,
    bypass_gain_db: AtomicF32,
    reference_gain_db: AtomicF32,
    /// Integrated loudness of the loaded reference audio.
    reference_lufs: AtomicF32,
    reference_ready: AtomicBool,
    status: Mutex<String>,
}

impl CompareControl {
    pub fn status(&self) -> String {
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn reference_ready(&self) -> bool {
        self.reference_ready.load(Ordering::Relaxed)
    }

    pub fn bypass_gain_db(&self) -> f32 {
        self.bypass_gain_db.load(Ordering::Relaxed)
    }

    fn set_status(&self, status: impl Into<String>) {
        *self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = status.into();
    }
}

/// Reference audio at the host rate, played in a loop.
pub struct ReferenceAudio {
    frames: Vec<[f32; STEREO]>,
}

/// Follows a loudness difference with one-pole smoothing, holding still during silence.
pub struct LoudnessMatch {
    coefficient: f32,
    gain_db: f32,
}

impl LoudnessMatch {
    pub fn new(update_interval: Duration) -> Self {
        Self {
            coefficient: (-update_interval.as_secs_f32() / MATCH_SMOOTHING_SECONDS).exp(),
            gain_db: 0.0,
        }
    }

    /// `target_lufs` is what the listener should hear; `source_lufs` is what the source measures.
    pub fn update(&mut self, target_lufs: f64, source_lufs: f64) -> f32 {
        if target_lufs > MATCH_GATE_LUFS && source_lufs > MATCH_GATE_LUFS {
            let wanted = ((target_lufs - source_lufs) as f32).clamp(-MAX_MATCH_GAIN_DB, MAX_MATCH_GAIN_DB);
            self.gain_db = wanted + (self.gain_db - wanted) * self.coefficient;
        }
        self.gain_db
    }
}

/// Audio-thread side: real-time safe.
pub struct CompareMixer {
    control: Arc<CompareControl>,
    level_matched: bool,
    dry_delay: Vec<[f32; STEREO]>,
    dry_position: usize,
    ramp_step: f32,
    bypass_mix: f32,
    reference_mix: f32,
    reference: Option<Box<ReferenceAudio>>,
    reference_position: usize,
    incoming: Consumer<Box<ReferenceAudio>>,
    retired: Producer<Box<ReferenceAudio>>,
    /// An old buffer the full `retired` ring couldn't take yet; kept here so it is never freed on this thread.
    retired_overflow: Option<Box<ReferenceAudio>>,
}

impl CompareMixer {
    /// Bypass delays the dry input by `latency` so switching never shifts the timing.
    /// Offline renders get a plain unity bypass: level matching is a listening aid only.
    pub fn mix(&mut self, input: [f32; STEREO], processed: [f32; STEREO]) -> [f32; STEREO] {
        let dry = if self.dry_delay.is_empty() {
            input
        } else {
            let delayed = std::mem::replace(&mut self.dry_delay[self.dry_position], input);
            self.dry_position = (self.dry_position + 1) % self.dry_delay.len();
            delayed
        };

        let bypass = self.control.bypass.load(Ordering::Relaxed);
        let listening = self.control.listen_to_reference.load(Ordering::Relaxed) && self.reference.is_some();
        self.bypass_mix = ramp(self.bypass_mix, bypass, self.ramp_step);
        self.reference_mix = ramp(self.reference_mix, listening, self.ramp_step);
        if self.bypass_mix == 0.0 && self.reference_mix == 0.0 {
            return processed;
        }

        let bypass_gain = if self.level_matched { db_to_gain_f32(self.control.bypass_gain_db.load(Ordering::Relaxed)) } else { 1.0 };
        let reference = self.next_reference_frame();
        let reference_gain = db_to_gain_f32(self.control.reference_gain_db.load(Ordering::Relaxed));
        std::array::from_fn(|channel| {
            let master = processed[channel] + self.bypass_mix * (dry[channel] * bypass_gain - processed[channel]);
            master + self.reference_mix * (reference[channel] * reference_gain - master)
        })
    }

    /// Takes newly loaded reference audio, handing the old buffer back to be freed off this thread.
    /// While an old buffer is still waiting for room, new ones stay queued.
    pub fn apply_pending(&mut self) {
        loop {
            if let Some(old) = self.retired_overflow.take()
                && let Err(rtrb::PushError::Full(old)) = self.retired.push(old)
            {
                self.retired_overflow = Some(old);
                return;
            }
            let Ok(audio) = self.incoming.pop() else { return };
            if let Some(old) = self.reference.replace(audio) {
                self.retired_overflow = Some(old);
            }
            self.reference_position = 0;
        }
    }

    fn next_reference_frame(&mut self) -> [f32; STEREO] {
        let Some(reference) = self.reference.as_ref().filter(|r| !r.frames.is_empty()) else {
            return [0.0; STEREO];
        };
        let frame = reference.frames[self.reference_position];
        self.reference_position = (self.reference_position + 1) % reference.frames.len();
        frame
    }
}

fn ramp(current: f32, on: bool, step: f32) -> f32 {
    if on { (current + step).min(1.0) } else { (current - step).max(0.0) }
}


/// Analysis-thread side: loudness matching and reference loading.
pub struct CompareWorker {
    params: Arc<MasteringParams>,
    control: Arc<CompareControl>,
    sample_rate: f32,
    bypass_match: LoudnessMatch,
    reference_match: LoudnessMatch,
    outgoing: Producer<Box<ReferenceAudio>>,
    retired: Consumer<Box<ReferenceAudio>>,
    /// Name of the reference loaded (or being loaded) for playback.
    wanted: Option<String>,
    loaded: Arc<Mutex<Option<LoadedReference>>>,
}

/// Creates both ends. `latency` is the processed path's delay, used to align the bypass.
pub fn new(
    params: Arc<MasteringParams>,
    control: Arc<CompareControl>,
    sample_rate: f32,
    latency: usize,
    offline: bool,
    tick: Duration,
) -> (CompareWorker, CompareMixer) {
    let (outgoing, incoming) = RingBuffer::new(RING_CAPACITY);
    let (retired_producer, retired_consumer) = RingBuffer::new(RING_CAPACITY);
    control.reference_ready.store(false, Ordering::Relaxed);
    let worker = CompareWorker {
        params,
        control: control.clone(),
        sample_rate,
        bypass_match: LoudnessMatch::new(tick),
        reference_match: LoudnessMatch::new(tick),
        outgoing,
        retired: retired_consumer,
        wanted: None,
        loaded: Arc::default(),
    };
    let mixer = CompareMixer {
        control,
        level_matched: !offline,
        dry_delay: vec![[0.0; STEREO]; latency],
        dry_position: 0,
        ramp_step: 1.0 / (SWITCH_RAMP_SECONDS * sample_rate).max(1.0),
        bypass_mix: 0.0,
        reference_mix: 0.0,
        reference: None,
        reference_position: 0,
        incoming,
        retired: retired_producer,
        retired_overflow: None,
    };
    (worker, mixer)
}

impl CompareWorker {
    pub fn tick(&mut self, meters: &MeterSnapshot) {
        while self.retired.pop().is_ok() {}
        let master = meters.output.short_term_lufs;
        let bypass_gain = self.bypass_match.update(master, meters.input.short_term_lufs);
        self.control.bypass_gain_db.store(bypass_gain, Ordering::Relaxed);
        let reference_lufs = self.control.reference_lufs.load(Ordering::Relaxed) as f64;
        let reference_gain = self.reference_match.update(master, reference_lufs);
        self.control.reference_gain_db.store(reference_gain, Ordering::Relaxed);
        self.load_reference_if_needed();
    }

    /// Playback uses the first reference ticked in Match EQ; it is decoded on its own thread.
    fn load_reference_if_needed(&mut self) {
        let finished = self.loaded.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some((name, audio, lufs)) = finished
            && self.wanted.as_deref() == Some(name.as_str())
        {
            match self.outgoing.push(audio) {
                Ok(()) => {
                    self.control.reference_lufs.store(lufs.unwrap_or(SILENCE_LUFS) as f32, Ordering::Relaxed);
                    self.control.reference_ready.store(true, Ordering::Relaxed);
                    self.control.set_status(format!("Reference: {name}"));
                }
                // Audio thread hasn't caught up; try again next tick.
                Err(rtrb::PushError::Full(audio)) => *self.loaded.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((name, audio, lufs)),
            }
        }

        let first = self.params.match_eq.references.read().unwrap_or_else(std::sync::PoisonError::into_inner).first().cloned();
        if first == self.wanted {
            return;
        }
        self.wanted = first.clone();
        self.control.reference_ready.store(false, Ordering::Relaxed);
        let Some(name) = first else {
            self.control.set_status("Tick a reference in Match EQ to listen to it");
            return;
        };
        self.control.set_status(format!("Loading {name}…"));
        let (loaded, control, sample_rate) = (self.loaded.clone(), self.control.clone(), self.sample_rate as f64);
        std::thread::spawn(move || match reference_library::load_audio(&name) {
            Ok((audio, rate, lufs)) => {
                let audio = resample(&audio, rate, sample_rate);
                let frames = audio.left.iter().zip(&audio.right).map(|(l, r)| [*l as f32, *r as f32]).collect();
                *loaded.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((name, Box::new(ReferenceAudio { frames }), lufs));
            }
            Err(error) => control.set_status(format!("Can't play reference: {error}")),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_millis(20);

    #[test]
    fn level_match_settles_within_half_a_lu_and_holds_during_silence() {
        let mut level_match = LoudnessMatch::new(TICK);
        let mut gain = 0.0;
        for _ in 0..(15.0 / TICK.as_secs_f32()) as usize {
            gain = level_match.update(-9.0, -15.0);
        }
        assert!((gain - 6.0).abs() < 0.5, "gain {gain}");
        let held = level_match.update(-9.0, -80.0);
        assert_eq!(held, gain);
    }

    #[test]
    fn bypass_plays_the_aligned_dry_signal_at_the_matched_level() {
        let control = Arc::new(CompareControl::default());
        let params = Arc::new(MasteringParams::default());
        let latency = 10;
        let (_worker, mut mixer) = new(params, control.clone(), 48_000.0, latency, false, TICK);
        control.bypass_gain_db.store(-6.0, Ordering::Relaxed);
        control.bypass.store(true, Ordering::Relaxed);
        let mut last = [0.0; STEREO];
        for n in 0..4_800 {
            last = mixer.mix([n as f32, -(n as f32)], [100.0, 100.0]);
        }
        let expected = (4_799 - latency) as f32 * db_to_gain_f32(-6.0);
        assert!((last[0] - expected).abs() < 1e-2 && (last[1] + expected).abs() < 1e-2, "{last:?}");

        control.bypass.store(false, Ordering::Relaxed);
        for n in 0..4_800 {
            last = mixer.mix([n as f32, 0.0], [100.0, 100.0]);
        }
        assert_eq!(last, [100.0, 100.0]);
    }

    #[test]
    fn retired_references_are_never_dropped_on_the_audio_thread() {
        let control = Arc::new(CompareControl::default());
        let (mut worker, mut mixer) = new(Arc::new(MasteringParams::default()), control, 48_000.0, 0, false, TICK);
        // Swap references far faster than the worker drains: every old one must reach the worker.
        let sent = 3 * RING_CAPACITY;
        let mut retired = 0;
        for index in 0..sent {
            while worker.outgoing.push(Box::new(ReferenceAudio { frames: vec![[index as f32; STEREO]] })).is_err() {
                mixer.apply_pending();
                if mixer.retired.is_full() {
                    while worker.retired.pop().is_ok() {
                        retired += 1;
                    }
                }
            }
        }
        for _ in 0..sent {
            mixer.apply_pending();
            while worker.retired.pop().is_ok() {
                retired += 1;
            }
        }
        assert_eq!(retired, sent - 1, "the current reference stays, every other one is handed back");
    }

    #[test]
    fn offline_bypass_is_plain_unity() {
        let control = Arc::new(CompareControl::default());
        let (_worker, mut mixer) = new(Arc::new(MasteringParams::default()), control.clone(), 48_000.0, 0, true, TICK);
        control.bypass_gain_db.store(-6.0, Ordering::Relaxed);
        control.bypass.store(true, Ordering::Relaxed);
        let mut last = [0.0; STEREO];
        for _ in 0..4_800 {
            last = mixer.mix([0.5, 0.25], [1.0, 1.0]);
        }
        assert_eq!(last, [0.5, 0.25]);
    }
}
