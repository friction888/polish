//! Assistant background work: capture an excerpt of the plugin input, then analyse it and build a
//! proposal on a separate thread (the simulation takes a few seconds and must not stall metering).

use crate::MasteringParams;
use crate::assistant_params::{AssistantResult, AssistantTarget};
use crate::reference_library;
use atomic_float::AtomicF32;
use polish_dsp::assistant::{ReferenceTarget, Request, propose};
use polish_dsp::chain::Frame;
use polish_dsp::match_eq::ReferenceAnalysis;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ANALYSIS_SECONDS: f32 = 30.0;
const MIN_ANALYSIS_SECONDS: f32 = 5.0;
const STEREO: usize = 2;
/// How long listening may go without usable audio before the panel says why.
const NO_AUDIO_WAIT: Duration = Duration::from_secs(2);
/// Peaks below this (−80 dBFS) count as silence.
const SILENCE_PEAK: f32 = 1e-4;
const NO_AUDIO: &str = "No audio is reaching Polish: press play, and check that Polish or its FX chain isn't bypassed";
const ONLY_SILENCE: &str = "Polish only hears silence: press play on the loudest part of the song";

/// Analyse button state and results, shared by the GUI and the worker.
#[derive(Default)]
pub struct AssistantControl {
    capturing: AtomicBool,
    finish_requested: AtomicBool,
    computing: AtomicBool,
    captured_seconds: AtomicF32,
    started_at: Mutex<Option<Instant>>,
    status: Mutex<String>,
    /// The last listen ended without a result; `status` says why.
    failed: AtomicBool,
    /// Bumped whenever a new result is stored, so the GUI knows to apply it.
    results: AtomicU64,
}

impl AssistantControl {
    pub fn start(&self) {
        self.captured_seconds.store(0.0, Ordering::Relaxed);
        self.finish_requested.store(false, Ordering::Relaxed);
        self.failed.store(false, Ordering::Relaxed);
        *self.started_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
        self.capturing.store(true, Ordering::Relaxed);
        self.set_status(listening_status());
    }

    pub fn finish(&self) {
        self.finish_requested.store(true, Ordering::Relaxed);
    }

    pub fn is_capturing(&self) -> bool {
        self.capturing.load(Ordering::Relaxed)
    }

    pub fn is_computing(&self) -> bool {
        self.computing.load(Ordering::Relaxed)
    }

    pub fn captured_seconds(&self) -> f32 {
        self.captured_seconds.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> String {
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn result_count(&self) -> u64 {
        self.results.load(Ordering::Relaxed)
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    fn set_status(&self, status: String) {
        *self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = status;
    }

    fn fail(&self, problem: String) {
        self.set_status(problem);
        self.failed.store(true, Ordering::Relaxed);
    }

    fn listening_for(&self) -> Duration {
        self.started_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner).map_or(Duration::ZERO, |started| started.elapsed())
    }
}

fn listening_status() -> String {
    format!("Listening… play the loudest part of the song ({ANALYSIS_SECONDS:.0} s)")
}

/// Why listening isn't getting anywhere, once it has had `NO_AUDIO_WAIT` to start.
fn missing_audio(listened_for: Duration, captured_seconds: f32, loudest_peak: f32) -> Option<&'static str> {
    if listened_for < NO_AUDIO_WAIT {
        None
    } else if captured_seconds == 0.0 {
        Some(NO_AUDIO)
    } else if loudest_peak < SILENCE_PEAK {
        Some(ONLY_SILENCE)
    } else {
        None
    }
}

pub struct AssistantWorker {
    params: Arc<MasteringParams>,
    control: Arc<AssistantControl>,
    sample_rate: f32,
    capture: Vec<Frame>,
    /// Largest sample in `capture`, to tell silence from music.
    loudest_peak: f32,
}

impl AssistantWorker {
    pub fn new(params: Arc<MasteringParams>, control: Arc<AssistantControl>, sample_rate: f32) -> Self {
        Self {
            params,
            control,
            sample_rate,
            capture: Vec::new(),
            loudest_peak: 0.0,
        }
    }

    /// Plugin input frames (interleaved stereo).
    pub fn on_input(&mut self, frames: &[f32]) {
        if self.control.is_capturing() {
            self.capture.extend(frames.as_chunks::<STEREO>().0.iter().map(|f| [f[0], f[1]]));
            self.loudest_peak = frames.iter().fold(self.loudest_peak, |loudest, sample| loudest.max(sample.abs()));
            let seconds = self.capture.len() as f32 / self.sample_rate;
            self.control.captured_seconds.store(seconds, Ordering::Relaxed);
        }
    }

    pub fn tick(&mut self) {
        let control = &self.control;
        if !control.is_capturing() {
            return;
        }
        let due = control.captured_seconds() >= ANALYSIS_SECONDS || control.finish_requested.load(Ordering::Relaxed);
        if !due {
            self.explain_missing_audio();
            return;
        }
        control.capturing.store(false, Ordering::Relaxed);
        let excerpt = std::mem::take(&mut self.capture);
        let loudest_peak = std::mem::take(&mut self.loudest_peak);
        let seconds = excerpt.len() as f32 / self.sample_rate;
        if let Some(problem) = missing_audio(NO_AUDIO_WAIT, seconds, loudest_peak) {
            control.fail(problem.to_owned());
            return;
        }
        if seconds < MIN_ANALYSIS_SECONDS {
            control.fail(format!(
                "Only {seconds:.1} s captured; the assistant needs at least {MIN_ANALYSIS_SECONDS:.0} s of playback"
            ));
            return;
        }
        let request = match self.request() {
            Ok(request) => request,
            Err(message) => {
                control.fail(message);
                return;
            }
        };
        control.computing.store(true, Ordering::Relaxed);
        control.set_status("Analysing and simulating the chain…".to_owned());
        let (params, control, sample_rate) = (self.params.clone(), self.control.clone(), self.sample_rate);
        let mask = *params.assistant.mask.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::thread::spawn(move || {
            let used_reference = request.reference.is_some();
            let (features, proposal) = propose(&excerpt, sample_rate, &request);
            control.set_status(format!(
                "Done: {} at {:.1} LUFS (target {:.0})",
                proposal.genre.target().name,
                proposal.achieved_lufs,
                proposal.target_lufs
            ));
            *params.assistant.result.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(AssistantResult {
                features,
                proposal,
                mask,
                used_reference,
            });
            control.results.fetch_add(1, Ordering::Relaxed);
            control.computing.store(false, Ordering::Relaxed);
        });
    }

    /// While listening, says why nothing is arriving, and goes back to "Listening…" once it does.
    fn explain_missing_audio(&self) {
        let control = &self.control;
        let status = missing_audio(control.listening_for(), control.captured_seconds(), self.loudest_peak)
            .map_or_else(listening_status, str::to_owned);
        if control.status() != status {
            control.set_status(status);
        }
    }

    fn request(&self) -> Result<Request, String> {
        let assistant = &self.params.assistant;
        let reference = match assistant.target.value() {
            AssistantTarget::Genre => None,
            AssistantTarget::Reference => Some(self.reference_target()?),
        };
        Ok(Request {
            genre: assistant.genre.value().genre(),
            reference,
            loudness: assistant.loudness.value().into(),
            mask: (*assistant.mask.read().unwrap_or_else(std::sync::PoisonError::into_inner)).into(),
        })
    }

    fn reference_target(&self) -> Result<ReferenceTarget, String> {
        let match_eq = &self.params.match_eq;
        let curves = match_eq
            .curves
            .read()
            .unwrap()
            .clone()
            .ok_or("Reference mode: Learn a match in the Match EQ panel first")?;
        let names = match_eq.references.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let analyses: Vec<ReferenceAnalysis> =
            names.iter().filter_map(|name| reference_library::load(name).ok()).map(|entry| entry.analysis).collect();
        let average = ReferenceAnalysis::average(&analyses).ok_or("Reference mode: tick a reference in Match EQ")?;
        Ok(ReferenceTarget {
            curves,
            integrated_lufs: average.integrated_lufs.ok_or("Re-add the reference: its entry has no loudness")?,
            true_peak_dbtp: average.true_peak_dbtp.unwrap_or(-1.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATER: Duration = Duration::from_secs(3);

    #[test]
    fn missing_audio_is_explained_only_after_a_moment() {
        assert_eq!(missing_audio(Duration::from_millis(500), 0.0, 0.0), None);
        assert_eq!(missing_audio(LATER, 0.0, 0.0), Some(NO_AUDIO));
    }

    #[test]
    fn silence_and_music_are_told_apart() {
        assert_eq!(missing_audio(LATER, 3.0, 1e-6), Some(ONLY_SILENCE));
        assert_eq!(missing_audio(LATER, 3.0, 0.3), None);
    }
}
