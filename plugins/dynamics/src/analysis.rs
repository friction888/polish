//! Background thread: level meters for the GUI and the assistant's listening. The audio thread only
//! pushes frames into lock-free rings and updates atomics.

use crate::assistant::{self, Listener, Suggestion};
use crate::params::DynamicsParams;
use atomic_float::AtomicF32;
pub use polish_ui::analysis::{AnalysisThread, METER_FLOOR_DB, Taps};
use polish_ui::analysis::{self, SideMeter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug)]
pub struct MeterSnapshot {
    pub input_rms_db: f32,
    pub output_rms_db: f32,
    pub input_peak_db: f32,
    pub output_peak_db: f32,
}

impl Default for MeterSnapshot {
    fn default() -> Self {
        Self { input_rms_db: METER_FLOOR_DB, output_rms_db: METER_FLOOR_DB, input_peak_db: METER_FLOOR_DB, output_peak_db: METER_FLOOR_DB }
    }
}

/// The loudest moment since the GUI last looked, for the scrolling history. The audio thread raises
/// them with `fetch_max`; the GUI takes them (resets to 0) once per frame.
#[derive(Default)]
pub struct Peaks {
    pub input: AtomicF32,
    pub output: AtomicF32,
    pub compressor_db: AtomicF32,
    pub gate_db: AtomicF32,
    /// Largest boost (+) or cut (−) of the transient shaper, by size.
    pub shaper_db: AtomicF32,
    pub gate_open: AtomicBool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PeakReading {
    pub input: f32,
    pub output: f32,
    pub compressor_db: f32,
    pub gate_db: f32,
    pub shaper_db: f32,
    pub gate_open: bool,
}

impl Peaks {
    pub fn take(&self) -> PeakReading {
        PeakReading {
            input: self.input.swap(0.0, Ordering::Relaxed),
            output: self.output.swap(0.0, Ordering::Relaxed),
            compressor_db: self.compressor_db.swap(0.0, Ordering::Relaxed),
            gate_db: self.gate_db.swap(0.0, Ordering::Relaxed),
            shaper_db: self.shaper_db.swap(0.0, Ordering::Relaxed),
            gate_open: self.gate_open.swap(false, Ordering::Relaxed),
        }
    }
}

/// Shared by the audio thread, the analysis thread and the GUI.
#[derive(Default)]
pub struct Shared {
    pub meters: Mutex<MeterSnapshot>,
    pub peaks: Peaks,
    pub bypass: AtomicBool,
    /// Gain the level-matched bypass applies to the dry signal, dB (for the tooltip).
    pub bypass_gain_db: AtomicF32,
    /// The host is sending something to the sidechain input.
    pub sidechain_active: AtomicBool,
    pub listening: AtomicBool,
    pub listen_progress: AtomicF32,
    pub suggestion: Mutex<Option<Result<Suggestion, String>>>,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

impl Shared {
    pub fn meters(&self) -> MeterSnapshot {
        *self.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn start_listening(&self) {
        *self.suggestion.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.listen_progress.store(0.0, Ordering::Relaxed);
        self.listening.store(true, Ordering::Relaxed);
    }
}

pub fn start(rate: f32, params: Arc<DynamicsParams>, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut input = SideMeter::new(rate);
    let mut output = SideMeter::new(rate);
    let mut listener: Option<Listener> = None;
    analysis::spawn("polish-dynamics-analysis", rate, move |rings| {
        let editor_open = shared.editor_open.load(Ordering::Relaxed);
        let listening = shared.listening.load(Ordering::Relaxed);
        if !listening {
            listener = None;
        } else if listener.is_none() {
            listener = Some(Listener::new(rate as f64));
        }
        rings.drain_input(|samples| {
            input.add(samples, editor_open);
            if let Some(listener) = listener.as_mut() {
                for frame in samples.as_chunks::<2>().0 {
                    listener.add([frame[0] as f64, frame[1] as f64]);
                }
            }
        });
        rings.drain_output(|samples| output.add(samples, editor_open));
        let (input, output) = (input.finish_poll(), output.finish_poll());
        *shared.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = MeterSnapshot {
            input_rms_db: input.rms_db,
            output_rms_db: output.rms_db,
            input_peak_db: input.peak_db,
            output_peak_db: output.peak_db,
        };
        if let Some(heard) = listener.as_ref() {
            shared.listen_progress.store(heard.progress() as f32, Ordering::Relaxed);
            if heard.done() {
                let compressor = params.settings().compressor;
                let result = assistant::suggest(heard.frames(), rate as f64, &compressor, params.source.value());
                *shared.suggestion.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(result);
                shared.listening.store(false, Ordering::Relaxed);
                listener = None;
            }
        }
    })
}
