//! Background thread: spectra and level meters for the GUI, and the measurements that keep the
//! output level-matched (trim) and report the distortion amount whenever the settings change.
//! The audio thread only pushes frames into lock-free rings and reads atomics.

use crate::dsp::cabinet::ImpulseResponse;
use crate::dsp::{Engine, Settings, Trim, measure};
use crate::params::DistortionParams;
use atomic_float::{AtomicF32, AtomicF64};
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB};
pub use polish_ui::analysis::{AnalysisThread, METER_FLOOR_DB, Taps};
use polish_ui::analysis::{self, Settled, SideMeter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The distortion readout always measures at the multitone's own rate.
const MEASURE_RATE: f64 = polish_dsp::distortion::SAMPLE_RATE as f64;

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

/// A new impulse response on its way to the audio thread, and the old one on its way back to be freed.
#[derive(Default)]
pub struct ImpulseInbox {
    pub pending: Option<Option<ImpulseResponse>>,
    pub retired: Option<ImpulseResponse>,
}

/// Shared by the audio thread, the analysis thread and the GUI.
#[derive(Default)]
pub struct Shared {
    pub meters: Mutex<MeterSnapshot>,
    /// Output trims that level-match the current settings.
    pub trim: SharedTrim,
    /// Multitone distortion of the current settings, percent.
    pub distortion_percent: AtomicF32,
    pub bypass: AtomicBool,
    /// Gain the level-matched bypass applies to the dry signal, dB (for the tooltip).
    pub bypass_gain_db: AtomicF32,
    pub sample_rate: AtomicF32,
    pub impulse_inbox: Mutex<ImpulseInbox>,
    /// The loaded IR's name and samples, for the measurements and the GUI.
    pub impulse: Mutex<Option<(String, Vec<f32>)>>,
    pub impulse_status: Mutex<String>,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

/// [`Trim`] as two atomics, so the audio thread reads it without a lock. A block may see one field
/// new and the other old while the analysis thread writes; the next block has both.
#[derive(Default)]
pub struct SharedTrim {
    wet_db: AtomicF64,
    mix_db: AtomicF64,
}

impl SharedTrim {
    pub fn load(&self) -> Trim {
        Trim { wet_db: self.wet_db.load(Ordering::Relaxed), mix_db: self.mix_db.load(Ordering::Relaxed) }
    }

    pub fn store(&self, trim: Trim) {
        self.wet_db.store(trim.wet_db, Ordering::Relaxed);
        self.mix_db.store(trim.mix_db, Ordering::Relaxed);
    }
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

pub fn measure_now(settings: &Settings, shared: &Shared, rate: f64) {
    let impulse = shared.impulse.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    // The stored IR was resampled to the plugin's rate; the measuring engine may run at another one.
    let plugin_rate = rate;
    let new_engine = |rate: f64| {
        let mut engine = Engine::new(rate);
        if let Some((name, samples)) = &impulse {
            engine.replace_impulse(ImpulseResponse::from_samples_at(name.clone(), samples, plugin_rate, rate).ok());
        }
        engine
    };
    let trim = measure::trim(settings, rate, || new_engine(rate));
    shared.trim.store(trim);
    let mut engine = new_engine(MEASURE_RATE);
    engine.set_trim(trim);
    let percent = measure::distortion_percent(settings, &mut engine);
    shared.distortion_percent.store(percent as f32, Ordering::Relaxed);
}

pub fn start(rate: f32, offline: bool, params: Arc<DistortionParams>, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut input = SideMeter::new(rate);
    let mut output = SideMeter::new(rate);
    let mut settled = Settled::new(Some((params.settings(offline), shared.impulse_name())));
    analysis::spawn("polish-distortion-analysis", rate, move |rings| {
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
        if let Some((settings, _)) = settled.poll((params.settings(offline), shared.impulse_name())) {
            measure_now(&settings, &shared, rate as f64);
        }
    })
}
