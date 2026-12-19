//! Match EQ background work, run from the analysis thread: capturing audio for Learn, learning
//! curves against the selected references, and building convolver pairs for the audio thread.
//!
//! The audio thread only pops ready-made `MatchSource`s and hands retired ones back to be freed here.

use crate::MasteringParams;
use crate::reference_library;
use atomic_float::AtomicF32;
use polish_dsp::match_eq::{ConvolverPair, MatchAmounts, MatchCurves, MatchEq, MatchSource, ReferenceAnalysis, learn, resample_to_internal};
use polish_dsp::matchering::Stereo;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const LEARN_SECONDS: f32 = 30.0;
const MIN_LEARN_SECONDS: f32 = 5.0;
const SOURCE_RING_CAPACITY: usize = 8;
const RETIRED_RING_CAPACITY: usize = 32;
const STEREO: usize = 2;

/// Learn button state, shared by the GUI and the worker.
#[derive(Default)]
pub struct LearnControl {
    capturing: AtomicBool,
    finish_requested: AtomicBool,
    captured_seconds: AtomicF32,
    status: Mutex<String>,
}

impl LearnControl {
    pub fn start(&self) {
        self.captured_seconds.store(0.0, Ordering::Relaxed);
        self.finish_requested.store(false, Ordering::Relaxed);
        self.capturing.store(true, Ordering::Relaxed);
        self.set_status(format!("Listening… play the loudest part of the song ({LEARN_SECONDS:.0} s)"));
    }

    /// Finish early with what has been captured so far.
    pub fn finish(&self) {
        self.finish_requested.store(true, Ordering::Relaxed);
    }

    pub fn is_capturing(&self) -> bool {
        self.capturing.load(Ordering::Relaxed)
    }

    pub fn captured_seconds(&self) -> f32 {
        self.captured_seconds.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> String {
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn set_status(&self, status: String) {
        *self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = status;
    }
}

/// Audio-thread end: real-time safe.
pub struct MatchAudioSide {
    sources: Consumer<MatchSource>,
    retired: Producer<MatchSource>,
    /// A source the full `retired` ring couldn't take yet; kept so it isn't freed on the audio thread.
    retired_overflow: Option<MatchSource>,
}

impl MatchAudioSide {
    /// Starts switching to any source the worker has prepared.
    /// While a retired source is still waiting for room, new sources stay queued.
    pub fn apply_pending(&mut self, match_eq: &mut MatchEq) {
        while self.flush_overflow()
            && let Ok(source) = self.sources.pop()
        {
            if let Some(replaced) = match_eq.switch_to(source) {
                self.retire(replaced);
            }
        }
    }

    /// Retries the held-back source; true when nothing is held back any more.
    fn flush_overflow(&mut self) -> bool {
        if let Some(source) = self.retired_overflow.take()
            && let Err(rtrb::PushError::Full(source)) = self.retired.push(source)
        {
            self.retired_overflow = Some(source);
        }
        self.retired_overflow.is_none()
    }

    /// Hands a source back to the worker to be freed. A full ring parks it in one overflow slot.
    /// ponytail: only if that slot is taken too (impossible while `apply_pending` holds new sources
    /// back) is the source freed here, on the audio thread.
    pub fn retire(&mut self, source: MatchSource) {
        self.flush_overflow();
        if let Err(rtrb::PushError::Full(source)) = self.retired.push(source)
            && self.retired_overflow.is_none()
        {
            self.retired_overflow = Some(source);
        }
    }
}

/// What the audio thread is currently set up to play.
type Built = Option<(MatchCurves, MatchAmounts)>;

pub struct MatchWorker {
    params: Arc<MasteringParams>,
    learn: Arc<LearnControl>,
    sample_rate: f32,
    sources: Producer<MatchSource>,
    retired: Consumer<MatchSource>,
    capture: Vec<f32>,
    /// `None` until the first source has been sent.
    built: Option<Built>,
}

impl MatchWorker {
    pub fn new(params: Arc<MasteringParams>, learn: Arc<LearnControl>, sample_rate: f32) -> (Self, MatchAudioSide) {
        let (sources_producer, sources_consumer) = RingBuffer::new(SOURCE_RING_CAPACITY);
        let (retired_producer, retired_consumer) = RingBuffer::new(RETIRED_RING_CAPACITY);
        let worker = Self {
            params,
            learn,
            sample_rate,
            sources: sources_producer,
            retired: retired_consumer,
            capture: Vec::new(),
            built: None,
        };
        let audio_side = MatchAudioSide {
            sources: sources_consumer,
            retired: retired_producer,
            retired_overflow: None,
        };
        (worker, audio_side)
    }

    /// Plugin input frames (interleaved stereo), for Learn.
    pub fn on_input(&mut self, frames: &[f32]) {
        if self.learn.is_capturing() {
            self.capture.extend_from_slice(frames);
            let seconds = (self.capture.len() / STEREO) as f32 / self.sample_rate;
            self.learn.captured_seconds.store(seconds, Ordering::Relaxed);
        }
    }

    pub fn tick(&mut self) {
        while self.retired.pop().is_ok() {}
        if self.learn.is_capturing()
            && (self.learn.captured_seconds() >= LEARN_SECONDS || self.learn.finish_requested.load(Ordering::Relaxed))
        {
            self.finish_learning();
        }
        self.sync_audio_thread();
    }

    fn finish_learning(&mut self) {
        self.learn.capturing.store(false, Ordering::Relaxed);
        let captured = std::mem::take(&mut self.capture);
        let seconds = (captured.len() / STEREO) as f32 / self.sample_rate;
        let status = if seconds < MIN_LEARN_SECONDS {
            format!("Only {seconds:.1} s captured; Learn needs at least {MIN_LEARN_SECONDS:.0} s of playback")
        } else {
            self.learn_from(&captured, seconds)
        };
        self.learn.set_status(status);
    }

    fn learn_from(&self, captured: &[f32], seconds: f32) -> String {
        let names = self.params.match_eq.references.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let mut analyses: Vec<ReferenceAnalysis> = Vec::new();
        let mut missing = Vec::new();
        for name in &names {
            match reference_library::load(name) {
                Ok(entry) => analyses.push(entry.analysis),
                Err(_) => missing.push(name.as_str()),
            }
        }
        let Some(reference) = ReferenceAnalysis::average(&analyses) else {
            return "Tick at least one reference before pressing Learn".to_owned();
        };
        let target = Stereo {
            left: captured.iter().step_by(STEREO).map(|&v| v as f64).collect(),
            right: captured.iter().skip(1).step_by(STEREO).map(|&v| v as f64).collect(),
        };
        let curves = learn(&resample_to_internal(&target, self.sample_rate as f64), &reference);
        *self.params.match_eq.curves.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(curves);
        let mut status = format!("Learned from {seconds:.0} s against {}", analyses.len());
        status.push_str(if analyses.len() == 1 { " reference" } else { " references" });
        if !missing.is_empty() {
            status.push_str(&format!(" (missing from library: {})", missing.join(", ")));
        }
        status
    }

    /// Sends the audio thread a new source whenever the curves, amounts or on/off state changed.
    fn sync_audio_thread(&mut self) {
        let match_eq = &self.params.match_eq;
        let wanted: Built = if match_eq.enabled.value() {
            match_eq.curves.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone().map(|curves| (curves, match_eq.amounts()))
        } else {
            None
        };
        if self.built.as_ref() == Some(&wanted) {
            return;
        }
        let source = match &wanted {
            None => MatchSource::Bypass,
            Some((curves, amounts)) => {
                MatchSource::Convolvers(Box::new(ConvolverPair::new(curves, *amounts, self.sample_rate)))
            }
        };
        // If the ring is full, try again next tick.
        if self.sources.push(source).is_ok() {
            self.built = Some(wanted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 512;

    /// A curve that boosts everything by 6 dB, so its effect is easy to see.
    fn boost_curves() -> MatchCurves {
        let boost = 10f64.powf(6.0 / 20.0);
        let bins = polish_dsp::matchering::SPECTRUM_BINS;
        MatchCurves {
            mid: vec![boost; bins],
            side: vec![boost; bins],
            level_gain: 1.0,
        }
    }

    fn output_rms(match_eq: &mut MatchEq, audio_side: &mut MatchAudioSide, blocks: usize) -> f64 {
        let mut power = 0.0;
        let mut count = 0;
        for block in 0..blocks {
            let mut left: Vec<f32> = (0..BLOCK)
                .map(|n| 0.25 * ((block * BLOCK + n) as f32 * 0.05).sin())
                .collect();
            let mut right = left.clone();
            audio_side.apply_pending(match_eq);
            match_eq.process(&mut left, &mut right, |source| audio_side.retire(source));
            if block >= blocks / 2 {
                power += left.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
                count += left.len();
            }
        }
        (power / count as f64).sqrt()
    }

    #[test]
    fn learned_curves_reach_the_audio_thread_and_switching_off_returns_to_bypass() {
        let params = Arc::new(MasteringParams::default());
        let (mut worker, mut audio_side) = MatchWorker::new(params.clone(), Arc::default(), RATE);
        let mut match_eq = MatchEq::new(RATE, BLOCK);
        let blocks = (RATE as usize / BLOCK) * 2;

        worker.tick();
        let bypass_rms = output_rms(&mut match_eq, &mut audio_side, blocks);

        *params.match_eq.curves.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(boost_curves());
        worker.tick();
        let matched_rms = output_rms(&mut match_eq, &mut audio_side, blocks);
        let boost_db = 20.0 * (matched_rms / bypass_rms).log10();
        assert!((boost_db - 6.0).abs() < 0.2, "boost {boost_db} dB");

        *params.match_eq.curves.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        worker.tick();
        let back_rms = output_rms(&mut match_eq, &mut audio_side, blocks);
        assert!((20.0 * (back_rms / bypass_rms).log10()).abs() < 0.05);
        worker.tick(); // frees the retired convolvers
    }
}
