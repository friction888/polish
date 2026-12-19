//! Background thread: level meters for the GUI, and the clarity (C50), fit level and tail of the current
//! settings, measured again once the knobs stop moving. The audio thread only pushes frames into
//! lock-free rings and updates atomics. The thread, rings and meters are `polish_ui::analysis`.

use crate::dsp::measure::{self, Clarity};
use crate::params::DelayParams;
use atomic_float::AtomicF32;
pub use polish_ui::analysis::{AnalysisThread, METER_FLOOR_DB, Taps};
use polish_ui::analysis::{self, Settled, SideMeter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The clarity readout measures at one fixed rate (C50 barely depends on it).
const MEASURE_RATE: f64 = 48_000.0;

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

/// Shared by the audio thread, the analysis thread and the GUI.
pub struct Shared {
    pub meters: Mutex<MeterSnapshot>,
    pub clarity: Mutex<Option<Clarity>>,
    /// The host's tempo as last heard by the audio thread.
    pub tempo_bpm: AtomicF32,
    /// Largest duck dip since the GUI last looked, dB.
    pub duck_db: AtomicF32,
    pub bypass: AtomicBool,
    /// Gain the level-matched bypass applies to the dry signal, dB (for the tooltip).
    pub bypass_gain_db: AtomicF32,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            meters: Mutex::default(),
            clarity: Mutex::default(),
            tempo_bpm: AtomicF32::new(crate::dsp::time::DEFAULT_TEMPO_BPM as f32),
            duck_db: AtomicF32::new(0.0),
            bypass: AtomicBool::new(false),
            bypass_gain_db: AtomicF32::new(0.0),
            editor_open: AtomicBool::new(false),
        }
    }
}

impl Shared {
    pub fn meters(&self) -> MeterSnapshot {
        *self.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn clarity(&self) -> Option<Clarity> {
        *self.clarity.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn tempo(&self) -> f64 {
        self.tempo_bpm.load(Ordering::Relaxed) as f64
    }
}

pub fn start(rate: f32, params: Arc<DelayParams>, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut input = SideMeter::new(rate);
    let mut output = SideMeter::new(rate);
    let mut settled = Settled::new(None);
    analysis::spawn("polish-delay-analysis", rate, move |rings| {
        let editor_open = shared.editor_open.load(Ordering::Relaxed);
        rings.drain_input(|frames| input.add(frames, editor_open));
        rings.drain_output(|frames| output.add(frames, editor_open));
        let (input, output) = (input.finish_poll(), output.finish_poll());
        *shared.meters.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = MeterSnapshot {
            input_rms_db: input.rms_db,
            output_rms_db: output.rms_db,
            input_peak_db: input.peak_db,
            output_peak_db: output.peak_db,
        };
        if let Some((settings, tempo)) = settled.poll((params.settings(), shared.tempo())) {
            *shared.clarity.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(measure::clarity(&settings, tempo, MEASURE_RATE));
        }
    })
}
