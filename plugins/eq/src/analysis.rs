//! Everything off the audio thread: spectra and meters for the GUI, the assistant's listening, and
//! building linear-phase kernels.
//!
//! The audio thread pushes stereo frames into lock-free rings (dropping frames when full); one
//! background thread (`polish_ui::analysis`) drains them and publishes a snapshot.

use crate::assistant::{self, Suggestion};
use crate::graphic::GraphicDesigner;
use crate::linear_phase::Kernels;
use crate::params::{EqParams, ProcessingMode};
use atomic_float::AtomicF32;
use polish_dsp::loudness::{LoudnessMeter, LoudnessReading};
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB, SpectrumAnalyzer};
use rtrb::{Consumer, Producer, RingBuffer};
pub use polish_ui::analysis::AnalysisThread;
use polish_ui::analysis::{self, STEREO, Taps};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The sidechain ring holds this much, like the shared input/output rings.
const RING_SECONDS: usize = 1;
/// The assistant listens this long (a verse or chorus of most songs).
pub const LISTEN_SECONDS: f32 = 10.0;
/// The sidechain counts as connected once it has carried signal this recently.
const EXTERNAL_HOLD: Duration = Duration::from_secs(2);
/// Kernels in flight between the threads: one waiting, a few retired.
const KERNEL_RING: usize = 1;
const RETIRED_RING: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct MeterSnapshot {
    pub input: LoudnessReading,
    pub output: LoudnessReading,
    /// At `polish_dsp::spectrum::display_frequencies()`, in dBFS.
    pub input_spectrum_db: [f32; DISPLAY_POINTS],
    pub output_spectrum_db: [f32; DISPLAY_POINTS],
    pub external_spectrum_db: Option<[f32; DISPLAY_POINTS]>,
}

impl Default for MeterSnapshot {
    fn default() -> Self {
        Self {
            input: LoudnessReading::default(),
            output: LoudnessReading::default(),
            input_spectrum_db: [FLOOR_DB; DISPLAY_POINTS],
            output_spectrum_db: [FLOOR_DB; DISPLAY_POINTS],
            external_spectrum_db: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub enum AssistantState {
    #[default]
    Idle,
    /// Fraction of `LISTEN_SECONDS` heard so far.
    Listening(f32),
    Done(Vec<Suggestion>),
}

/// Shared between the analysis thread, the GUI and (atomics only) the audio thread.
#[derive(Default)]
pub struct Shared {
    snapshot: Mutex<MeterSnapshot>,
    assistant: Mutex<AssistantState>,
    listen_requested: AtomicBool,
    sample_rate: AtomicF32,
    /// Dynamic bands' current gain change, written by the audio thread.
    pub dynamic_gains_db: [AtomicF32; crate::zero_latency::BAND_COUNT],
    pub bypass: AtomicBool,
    /// Gain applied to the bypassed input so it plays at the output's loudness.
    pub bypass_gain_db: AtomicF32,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

impl Shared {
    /// Host sample rate for drawing digital filter responses; 0 before activation.
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> MeterSnapshot {
        *self.snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn assistant(&self) -> AssistantState {
        self.assistant.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn request_listen(&self) {
        self.listen_requested.store(true, Ordering::Relaxed);
    }

    pub fn clear_suggestions(&self) {
        *self.assistant.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = AssistantState::Idle;
    }
}

/// Audio-thread side: real-time safe, never blocks or allocates.
pub struct AudioSide {
    taps: Taps,
    external: Producer<f32>,
    pub kernels: Consumer<Box<Kernels>>,
    retired: Producer<Box<Kernels>>,
    /// Kernels the full `retired` ring couldn't take yet: kept here, never freed on the audio thread.
    /// Two slots: a block retires at most a skipped set and a finished crossfade.
    retired_overflow: [Option<Box<Kernels>>; 2],
}

impl AudioSide {
    pub fn push_input(&mut self, frame: [f32; STEREO]) {
        self.taps.push_input(frame);
    }

    pub fn push_output(&mut self, frame: [f32; STEREO]) {
        self.taps.push_output(frame);
    }

    pub fn push_external(&mut self, frame: [f32; STEREO]) {
        analysis::push_frame(&mut self.external, frame);
    }

    /// Hands `kernels` to the analysis thread to free; holds them while its ring is full.
    pub fn retire(&mut self, kernels: Box<Kernels>) {
        self.flush_overflow();
        if let Err(rtrb::PushError::Full(kernels)) = self.retired.push(kernels) {
            let slot = self.retired_overflow.iter_mut().find(|slot| slot.is_none());
            debug_assert!(slot.is_some(), "more than two kernel sets retired before the ring drained");
            if let Some(slot) = slot {
                *slot = Some(kernels);
            }
        }
    }

    /// True once every held-back kernel set is in the ring, so a new switch can't overflow the slots.
    pub fn overflow_is_empty(&mut self) -> bool {
        self.flush_overflow();
        self.retired_overflow.iter().all(Option::is_none)
    }

    #[cfg(test)]
    fn for_test(retired: Producer<Box<Kernels>>) -> Self {
        let (taps, _) = analysis::spawn("eq-retire-test", 48_000.0, |_| {});
        Self { taps, external: RingBuffer::new(2).0, kernels: RingBuffer::new(1).1, retired, retired_overflow: [None, None] }
    }

    fn flush_overflow(&mut self) {
        for slot in &mut self.retired_overflow {
            if let Some(kernels) = slot.take()
                && let Err(rtrb::PushError::Full(kernels)) = self.retired.push(kernels)
            {
                *slot = Some(kernels);
                return;
            }
        }
    }
}

/// The rings EQ keeps besides the shared input/output taps.
struct Rings {
    external: Consumer<f32>,
    kernels: Producer<Box<Kernels>>,
    retired: Consumer<Box<Kernels>>,
}

pub fn start(sample_rate: f32, params: Arc<EqParams>, shared: Arc<Shared>) -> (AudioSide, AnalysisThread) {
    let capacity = sample_rate as usize * STEREO * RING_SECONDS;
    let (external_producer, external) = RingBuffer::new(capacity);
    let (kernels, kernel_consumer) = RingBuffer::new(KERNEL_RING);
    let (retired_producer, retired) = RingBuffer::new(RETIRED_RING);
    shared.sample_rate.store(sample_rate, Ordering::Relaxed);
    let rings = Rings { external, kernels, retired };
    let (taps, thread) = analysis::spawn("polish-eq-analysis", sample_rate, analysis_tick(sample_rate, rings, params, shared));
    let audio = AudioSide { taps, external: external_producer, kernels: kernel_consumer, retired: retired_producer, retired_overflow: [None, None] };
    (audio, thread)
}

/// Mono (mid) recordings of this track and the sidechain while the assistant listens.
#[derive(Default)]
struct Listening {
    track: Vec<f32>,
    external: Vec<f32>,
}

/// The work done every poll: meters, the assistant's listening, and linear-phase kernels.
fn analysis_tick(sample_rate: f32, mut rings: Rings, params: Arc<EqParams>, shared: Arc<Shared>) -> impl FnMut(&mut analysis::Rings) + Send + 'static {
    let mut input_meter = LoudnessMeter::new(sample_rate as u32);
    let mut output_meter = LoudnessMeter::new(sample_rate as u32);
    let mut input_spectrum = SpectrumAnalyzer::new(sample_rate);
    let mut output_spectrum = SpectrumAnalyzer::new(sample_rate);
    let mut external_spectrum = SpectrumAnalyzer::new(sample_rate);
    let mut external_heard_at: Option<Instant> = None;
    let mut listening: Option<Listening> = None;
    let listen_frames = (LISTEN_SECONDS * sample_rate) as usize;
    let mut built_designs = None;
    let graphic = GraphicDesigner::new(sample_rate);

    move |taps| {
        let editor_open = shared.editor_open.load(Ordering::Relaxed);
        if shared.listen_requested.swap(false, Ordering::Relaxed) {
            listening = Some(Listening::default());
        }
        taps.drain_input(|frames| {
            input_meter.add_interleaved(frames);
            if editor_open {
                input_spectrum.add_interleaved(frames);
            }
            if let Some(listening) = listening.as_mut() {
                listening.track.extend(frames.as_chunks::<STEREO>().0.iter().map(|frame| 0.5 * (frame[0] + frame[1])));
            }
        });
        taps.drain_output(|frames| {
            output_meter.add_interleaved(frames);
            if editor_open {
                output_spectrum.add_interleaved(frames);
            }
        });
        analysis::drain(&mut rings.external, |frames| {
            if frames.iter().any(|sample| *sample != 0.0) {
                external_heard_at = Some(Instant::now());
            }
            if editor_open {
                external_spectrum.add_interleaved(frames);
            }
            if let Some(listening) = listening.as_mut() {
                listening.external.extend(frames.as_chunks::<STEREO>().0.iter().map(|frame| 0.5 * (frame[0] + frame[1])));
            }
        });

        let external_active = external_heard_at.is_some_and(|heard| heard.elapsed() < EXTERNAL_HOLD);
        *shared.snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = MeterSnapshot {
            input: input_meter.reading(),
            output: output_meter.reading(),
            input_spectrum_db: input_spectrum.display_db(),
            output_spectrum_db: output_spectrum.display_db(),
            external_spectrum_db: external_active.then(|| external_spectrum.display_db()),
        };

        if let Some(heard) = listening.as_ref().map(|listening| listening.track.len()) {
            let state = if heard >= listen_frames {
                let done = listening.take().expect("checked above");
                let external = (done.external.len() >= listen_frames / 2).then_some(done.external.as_slice());
                AssistantState::Done(assistant::suggest(&done.track, external, sample_rate))
            } else {
                AssistantState::Listening(heard as f32 / listen_frames as f32)
            };
            *shared.assistant.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = state;
        }

        // Retired kernels are freed here, not on the audio thread.
        while rings.retired.pop().is_ok() {}
        if params.mode.value() == ProcessingMode::LinearPhase && rings.kernels.slots() > 0 {
            let designs = params.active_designs(&graphic);
            if built_designs.as_ref() != Some(&designs) {
                let _ = rings.kernels.push(Box::new(Kernels::new(&designs, sample_rate)));
                built_designs = Some(designs);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_kernels_wait_in_the_overflow_instead_of_being_dropped() {
        let (retired, mut freed) = RingBuffer::new(1);
        let mut audio = AudioSide::for_test(retired);
        for _ in 0..3 {
            audio.retire(Box::new(Kernels::new(&[], 48_000.0)));
        }
        assert!(!audio.overflow_is_empty(), "the ring holds one, the slots the other two");
        for _ in 0..3 {
            assert!(freed.pop().is_ok(), "every retired set reaches the analysis thread");
            audio.overflow_is_empty();
        }
        assert!(audio.overflow_is_empty());
    }
}
