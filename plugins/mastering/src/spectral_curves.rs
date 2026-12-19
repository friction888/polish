//! The Spectral modules' current gain curves, passed from the audio thread to the GUI through atomics
//! (a few dozen log-spaced points; no locks or allocation on the audio thread).

use atomic_float::AtomicF32;
use polish_dsp::spectral::SpectralEngine;
use std::sync::atomic::Ordering;

pub const POINTS: usize = 64;
pub const LOW_HZ: f32 = 20.0;
pub const HIGH_HZ: f32 = 20_000.0;

pub struct SpectralCurves {
    tamer: [AtomicF32; POINTS],
    shaper: [AtomicF32; POINTS],
    adaptive: [AtomicF32; POINTS],
}

impl Default for SpectralCurves {
    fn default() -> Self {
        let curve = || std::array::from_fn(|_| AtomicF32::new(0.0));
        Self { tamer: curve(), shaper: curve(), adaptive: curve() }
    }
}

pub fn frequency(point: usize) -> f32 {
    LOW_HZ * (HIGH_HZ / LOW_HZ).powf(point as f32 / (POINTS - 1) as f32)
}

impl SpectralCurves {
    pub fn publish(&self, engine: &SpectralEngine) {
        for point in 0..POINTS {
            let (tamer, shaper, adaptive) = engine.gains_at_db(frequency(point));
            self.tamer[point].store(tamer, Ordering::Relaxed);
            self.shaper[point].store(shaper, Ordering::Relaxed);
            self.adaptive[point].store(adaptive, Ordering::Relaxed);
        }
    }

    /// (tamer, shaper, tonal balance) curves in dB.
    pub fn read(&self) -> [[f32; POINTS]; 3] {
        let load = |curve: &[AtomicF32; POINTS]| std::array::from_fn(|point| curve[point].load(Ordering::Relaxed));
        [load(&self.tamer), load(&self.shaper), load(&self.adaptive)]
    }
}
