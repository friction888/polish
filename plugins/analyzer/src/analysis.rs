//! Background thread: all measuring happens here. The audio thread only copies frames into a lock-free
//! ring; the GUI reads the latest snapshot.

use crate::measure::{Measurement, Reading};
pub use polish_ui::analysis::{AnalysisThread, Taps};
use polish_ui::analysis::{self, SideMeter};
use polish_dsp::spectrum::{DISPLAY_POINTS, FLOOR_DB};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The tone is recomputed every this many polls (≈ 0.2 s); a new FFT frame only arrives every 0.17 s.
const TONE_EVERY_POLLS: usize = 10;

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub reading: Reading,
    /// Long-term tone since the reset (`tone::ToneMeter`).
    pub tone_db: Option<Vec<f64>>,
    /// Live display spectrum, for the shade behind the tone graph.
    pub spectrum_db: [f32; DISPLAY_POINTS],
}

impl Default for Snapshot {
    fn default() -> Self {
        Self { reading: Reading::default(), tone_db: None, spectrum_db: [FLOOR_DB; DISPLAY_POINTS] }
    }
}

/// Shared by the audio thread, the analysis thread and the GUI.
#[derive(Default)]
pub struct Shared {
    pub snapshot: Mutex<Snapshot>,
    /// Start measuring again (playback started, or RESET).
    pub reset: AtomicBool,
    /// Set by the editor while its window is open; display-only analysis is skipped otherwise.
    pub editor_open: AtomicBool,
}

impl Shared {
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

pub fn start(rate: f32, shared: Arc<Shared>) -> (Taps, AnalysisThread) {
    let mut measurement = Measurement::new(rate as f64);
    let mut spectrum = SideMeter::new(rate);
    let mut polls = 0usize;
    let mut tone_db = None;
    analysis::spawn("polish-analyzer-analysis", rate, move |rings| {
        let editor_open = shared.editor_open.load(Ordering::Relaxed);
        if shared.reset.swap(false, Ordering::Relaxed) {
            measurement = Measurement::new(rate as f64);
            tone_db = None;
        }
        rings.drain_input(|samples| {
            measurement.add_interleaved(samples);
            spectrum.add(samples, editor_open);
        });
        polls += 1;
        if polls.is_multiple_of(TONE_EVERY_POLLS) {
            tone_db = measurement.tone_db();
        }
        *shared.snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Snapshot { reading: measurement.reading(), tone_db: tone_db.clone(), spectrum_db: spectrum.finish_poll().spectrum_db };
    })
}
