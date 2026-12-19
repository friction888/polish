//! Background thread: spectra and level meters for the GUI, and the clarity (C50) of the current
//! settings, measured whenever they change. The audio thread only pushes frames into lock-free rings
//! and reads atomics.
//! The thread, rings and meters are `polish_ui::analysis`.

use crate::dsp::{Settings, measure};
use crate::params::ReverbParams;
use atomic_float::AtomicF32;
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB};
pub use polish_ui::analysis::{AnalysisThread, METER_FLOOR_DB, Taps};
use polish_ui::analysis::{self, Settled, SideMeter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The clarity readout measures at one fixed rate (C50 does not depend on it).
const MEASURE_RATE: f64 = 48_000.0;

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

/// Shared by the audio thread, the analysis thread and the GUI.
#[derive(Default)]
pub struct Shared {
    pub meters: Mutex<MeterSnapshot>,
    /// C50 of the plugin's own impulse response at the current settings, dB.
    pub clarity_db: AtomicF32,
    pub bypass: AtomicBool,
    /// Gain the level-matched bypass applies to the dry signal, dB (for the tooltip).
    pub bypass_gain_db: AtomicF32,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

impl Shared {
    pub fn meters(&self) -> MeterSnapshot {
        *self.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub fn measure_now(settings: &Settings, shared: &Shared) {
    shared.clarity_db.store(measure::c50_db(settings, MEASURE_RATE) as f32, Ordering::Relaxed);
}

pub fn start(rate: f32, params: Arc<ReverbParams>, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut input = SideMeter::new(rate);
    let mut output = SideMeter::new(rate);
    let mut settled = Settled::new(Some(params.settings()));
    analysis::spawn("polish-reverb-analysis", rate, move |rings| {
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
        if let Some(settings) = settled.poll(params.settings()) {
            measure_now(&settings, &shared);
        }
    })
}
