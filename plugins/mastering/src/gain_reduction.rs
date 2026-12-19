//! Gain-reduction readings passed from the audio thread to the GUI through atomics.
//!
//! The audio thread keeps the largest reduction per block; the GUI takes (and clears) it each frame.

use atomic_float::AtomicF32;
use polish_dsp::{crossover, dynamic_eq};
use std::sync::atomic::Ordering;

#[derive(Default)]
pub struct GainReductionMeters {
    pub maximizer: AtomicF32,
    pub dynamics: [AtomicF32; crossover::BAND_COUNT],
    pub dynamic_eq: [AtomicF32; dynamic_eq::BAND_COUNT],
    pub vintage_comp: AtomicF32,
    pub vintage_limiter: AtomicF32,
}

pub fn publish(meter: &AtomicF32, reduction_db: f32) {
    meter.fetch_max(reduction_db, Ordering::Relaxed);
}

pub fn take(meter: &AtomicF32) -> f32 {
    meter.swap(0.0, Ordering::Relaxed)
}
