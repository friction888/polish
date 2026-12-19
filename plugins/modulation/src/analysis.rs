//! Background thread: spectra and level meters for the GUI, and the mono fold of the current settings,
//! measured on pink noise whenever the knobs settle. The audio thread only pushes frames into
//! lock-free rings and stores atomics. The thread, rings and meters are `polish_ui::analysis`.

use crate::dsp::measure::{self, Mono};
use crate::dsp::{Lfo, Settings};
use crate::params::ModulationParams;
use atomic_float::AtomicF32;
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB};
pub use polish_ui::analysis::{AnalysisThread, METER_FLOOR_DB, Taps};
use polish_ui::analysis::{self, Settled, SideMeter};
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

/// Shared by the audio thread, the analysis thread and the GUI.
#[derive(Default)]
pub struct Shared {
    pub meters: Mutex<MeterSnapshot>,
    /// The phaser, flanger and chorus LFO positions (0..1) after the last buffer, for the graph.
    pub lfo_phases: [AtomicF32; 3],
    pub sample_rate: AtomicF32,
    pub mono: Mutex<Mono>,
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

    pub fn lfos(&self) -> [Lfo; 3] {
        std::array::from_fn(|index| Lfo { phase: self.lfo_phases[index].load(Ordering::Relaxed) as f64 })
    }

    pub fn publish_lfos(&self, lfos: [Lfo; 3]) {
        for (stored, lfo) in self.lfo_phases.iter().zip(lfos) {
            stored.store(lfo.phase as f32, Ordering::Relaxed);
        }
    }
}

pub fn measure_now(settings: &Settings, shared: &Shared) {
    *shared.mono.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = measure::mono_on_pink_noise(settings);
}

pub fn start(rate: f32, params: Arc<ModulationParams>, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut input = SideMeter::new(rate);
    let mut output = SideMeter::new(rate);
    let mut settled = Settled::new(Some(params.settings()));
    analysis::spawn("polish-modulation-analysis", rate, move |rings| {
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
