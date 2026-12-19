//! Background thread: spectra and level meters for the GUI. The audio thread only pushes frames into
//! lock-free rings and stores atomics (`polish_ui::analysis`).

use atomic_float::AtomicF32;
use polish_dsp::impulse::ImpulseResponse;
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB};
pub use polish_ui::analysis::{AnalysisThread, METER_FLOOR_DB, Taps};
use polish_ui::analysis::{self, SideMeter};
use std::sync::atomic::{AtomicBool, Ordering};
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

/// A new impulse response on its way to the audio thread, and the old one on its way back to be freed
/// (Polish Distortion's hand-over).
#[derive(Default)]
pub struct ImpulseInbox {
    pub pending: Option<Option<ImpulseResponse>>,
    pub retired: Option<ImpulseResponse>,
}

/// Shared by the audio thread, the analysis thread and the GUI.
#[derive(Default)]
pub struct Shared {
    pub meters: Mutex<MeterSnapshot>,
    pub sample_rate: AtomicF32,
    pub bypass: AtomicBool,
    /// Gain the level-matched bypass applies to the dry signal, dB (for the tooltip).
    pub bypass_gain_db: AtomicF32,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
    pub impulse_inbox: Mutex<ImpulseInbox>,
    /// Name and samples of the loaded IR, to rebuild it when the sample rate changes.
    pub impulse: Mutex<Option<(String, Vec<f32>)>>,
    /// Why the last IR didn't load ("" when it did).
    pub impulse_status: Mutex<String>,
}

impl Shared {
    pub fn meters(&self) -> MeterSnapshot {
        *self.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn impulse_name(&self) -> Option<String> {
        self.impulse.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map(|(name, _)| name.clone())
    }

    /// Hands a new IR (or none) to the audio thread; frees the one it gave back last time.
    pub fn send_impulse(&self, impulse: Option<ImpulseResponse>) {
        *self.impulse.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = impulse.as_ref().map(|ir| (ir.name.clone(), ir.samples.clone()));
        let mut inbox = self.impulse_inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inbox.retired = None;
        inbox.pending = Some(impulse);
    }
}

pub fn start(rate: f32, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut input = SideMeter::new(rate);
    let mut output = SideMeter::new(rate);
    analysis::spawn("polish-rig-analysis", rate, move |rings| {
        let editor_open = shared.editor_open.load(Ordering::Relaxed);
        rings.drain_input(|frames| input.add(frames, editor_open));
        rings.drain_output(|frames| output.add(frames, editor_open));
        let (input, output) = (input.finish_poll(), output.finish_poll());
        *shared.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = MeterSnapshot {
            input_spectrum_db: input.spectrum_db,
            output_spectrum_db: output.spectrum_db,
            input_rms_db: input.rms_db,
            output_rms_db: output.rms_db,
            input_peak_db: input.peak_db,
            output_peak_db: output.peak_db,
        };
    })
}
