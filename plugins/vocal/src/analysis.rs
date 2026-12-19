//! Background thread (`polish_ui::analysis`): spectra and level meters for the GUI, the assistant's
//! listening, and the multitone distortion of the current saturation settings, measured whenever they
//! change. The audio thread only pushes frames into lock-free rings and touches atomics.

use crate::assistant::{LevelListener, LevelProgress, Listener, Measurements, Progress};
use crate::dsp::pitch::TracePoint;
use crate::dsp::{MODULES, SaturationSettings, tone};
use crate::params::VocalParams;
use atomic_float::AtomicF32;
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB};
pub use polish_ui::analysis::{AnalysisThread, METER_FLOOR_DB, Taps};
use polish_ui::analysis::{self, Settled, SideMeter};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug)]
pub struct MeterSnapshot {
    pub input_spectrum_db: [f32; DISPLAY_POINTS],
    pub output_spectrum_db: [f32; DISPLAY_POINTS],
    pub input_rms_db: f32,
    pub output_rms_db: f32,
    pub input_peak_db: f32,
    pub output_peak_db: f32,
}

impl Default for MeterSnapshot {
    fn default() -> Self {
        Self {
            input_spectrum_db: [FLOOR_DB; DISPLAY_POINTS],
            output_spectrum_db: [FLOOR_DB; DISPLAY_POINTS],
            input_rms_db: METER_FLOOR_DB,
            output_rms_db: METER_FLOOR_DB,
            input_peak_db: METER_FLOOR_DB,
            output_peak_db: METER_FLOOR_DB,
        }
    }
}

// Held once behind a lock; boxing `Measurements` would allocate on the analysis thread for nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Default)]
pub enum AssistantState {
    #[default]
    Idle,
    Listening(f64),
    Done(Measurements),
    TooQuiet,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LevelState {
    #[default]
    Idle,
    Listening(f64),
    /// Input gain to set, dB (the GUI sets it once and returns the state to Idle).
    Done(f64),
    TooQuiet,
}

/// Shared by the audio thread, the analysis thread and the GUI.
#[derive(Default)]
pub struct Shared {
    pub meters: Mutex<MeterSnapshot>,
    /// Largest reduction per module since the GUI last looked, dB (audio writes, GUI swaps to 0).
    pub activity: [AtomicF32; MODULES.len()],
    pub bypass: AtomicBool,
    /// Gain the level-matched bypass applies to the dry signal, dB (for the tooltip).
    pub bypass_gain_db: AtomicF32,
    /// LEARN is held: the noise reducer averages what it hears into a profile.
    pub learning: AtomicBool,
    /// The profile the audio thread finished learning; `learned_version` counts new ones.
    pub learned_profile: Mutex<Vec<f64>>,
    pub learned_version: AtomicU32,
    /// GUI → analysis thread: start listening.
    pub listen_request: AtomicBool,
    pub assistant: Mutex<AssistantState>,
    /// GUI → analysis thread: start Auto Level.
    pub level_request: AtomicBool,
    pub auto_level: Mutex<LevelState>,
    /// The voice's level after the input gain, measured like Auto Level over the last 10 s, dBFS
    /// (NaN until 2 s of voice were heard).
    pub voice_level_db: AtomicF32,
    /// Latency reported to the host, ms (for the GUI).
    pub latency_ms: AtomicF32,
    /// Multitone distortion of the current saturation settings, %.
    pub saturation_percent: AtomicF32,
    /// Sung and corrected pitch per detector hop, oldest first (audio appends, the GUI drains).
    pub pitch_trace: Mutex<Vec<TracePoint>>,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

impl Shared {
    pub fn meters(&self) -> MeterSnapshot {
        *self.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn assistant(&self) -> AssistantState {
        self.assistant.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

/// Measured even while the module is off, so the amount shows before it is switched on.
pub fn measure_saturation(settings: &SaturationSettings, shared: &Shared) {
    let percent = tone::multitone_percent(&SaturationSettings { on: true, ..*settings });
    shared.saturation_percent.store(percent as f32, Ordering::Relaxed);
}

pub fn start(rate: f32, params: Arc<VocalParams>, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut input = SideMeter::new(rate);
    let mut output = SideMeter::new(rate);
    let mut settled = Settled::new(None);
    let mut listener: Option<Listener> = None;
    let mut level_listener: Option<LevelListener> = None;
    let mut voice_level = LevelListener::rolling(rate as f64);
    shared.voice_level_db.store(f32::NAN, Ordering::Relaxed);
    analysis::spawn("polish-vocal-analysis", rate, move |rings| {
        let editor_open = shared.editor_open.load(Ordering::Relaxed);
        if shared.listen_request.swap(false, Ordering::Relaxed) {
            listener = Some(Listener::new(rate as f64));
            *shared.assistant.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = AssistantState::Listening(0.0);
        }
        if shared.level_request.swap(false, Ordering::Relaxed) {
            level_listener = Some(LevelListener::new(rate as f64));
            *shared.auto_level.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = LevelState::Listening(0.0);
        }
        rings.drain_input(|frames| {
            input.add(frames, editor_open);
            if let Some(listener) = listener.as_mut() {
                listener.add(frames);
            }
            if let Some(level_listener) = level_listener.as_mut() {
                level_listener.add(frames);
            }
            voice_level.add(frames);
        });
        let level = voice_level.level_now().map_or(f32::NAN, |db| (db + params.input_db.value() as f64) as f32);
        shared.voice_level_db.store(level, Ordering::Relaxed);
        if let Some(active) = level_listener.as_ref() {
            let state = match active.progress() {
                LevelProgress::Listening(share) => LevelState::Listening(share),
                LevelProgress::Done(gain_db) => LevelState::Done(gain_db),
                LevelProgress::TooQuiet => LevelState::TooQuiet,
            };
            if !matches!(state, LevelState::Listening(_)) {
                level_listener = None;
            }
            *shared.auto_level.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = state;
        }
        rings.drain_output(|frames| output.add(frames, editor_open));
        if let Some(active) = listener.as_ref() {
            let state = match active.progress() {
                Progress::Listening(share) => AssistantState::Listening(share),
                Progress::Done(measurements) => AssistantState::Done(measurements),
                Progress::TooQuiet => AssistantState::TooQuiet,
            };
            if !matches!(state, AssistantState::Listening(_)) {
                listener = None;
            }
            *shared.assistant.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = state;
        }
        let (input, output) = (input.finish_poll(), output.finish_poll());
        *shared.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = MeterSnapshot {
            input_spectrum_db: input.spectrum_db,
            output_spectrum_db: output.spectrum_db,
            input_rms_db: input.rms_db,
            output_rms_db: output.rms_db,
            input_peak_db: input.peak_db,
            output_peak_db: output.peak_db,
        };
        if let Some(saturation) = settled.poll(params.settings().saturation) {
            measure_saturation(&saturation, &shared);
        }
    })
}
