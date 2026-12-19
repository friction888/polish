//! What each pass through the loop does to the echo: low cut, high cut, then tape drive. Inside the loop,
//! so every repeat is thinner, darker and softer than the one before (tape: Chowdhury DAFx-19 eq. 13;
//! bucket-brigade echoes: Raffel & Smith DAFx-10). RESEARCH.md "Modules".

use crate::filters::Filter;
use crate::units::db_to_gain;
use crate::shaper::{Clipper, Curve};
use std::f64::consts::FRAC_1_SQRT_2;

/// Drive 100 % pushes the echo 18 dB into the curve.
pub const MAX_DRIVE_DB: f64 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToneSettings {
    pub low_cut_hz: f64,
    pub high_cut_hz: f64,
    /// 0–1.
    pub drive: f64,
}

impl Default for ToneSettings {
    fn default() -> Self {
        Self { low_cut_hz: 200.0, high_cut_hz: 4_500.0, drive: 0.0 }
    }
}

pub struct LoopTone {
    rate: f64,
    current: ToneSettings,
    low_cut: Filter,
    high_cut: Filter,
    clipper: Clipper,
}

fn clipper_for(drive: f64) -> Clipper {
    // V·tanh(x / V) with V = 1/gain: gain 1 for quiet echoes, loud ones are rounded off.
    Clipper::new(Curve::Tanh, 1.0 / db_to_gain(drive * MAX_DRIVE_DB))
}

impl LoopTone {
    pub fn new(rate: f64) -> Self {
        let current = ToneSettings::default();
        Self {
            rate,
            current,
            low_cut: Filter::high_pass(current.low_cut_hz, FRAC_1_SQRT_2, rate),
            high_cut: Filter::low_pass(current.high_cut_hz, FRAC_1_SQRT_2, rate),
            clipper: clipper_for(current.drive),
        }
    }

    pub fn configure(&mut self, settings: &ToneSettings) {
        if *settings == self.current {
            return;
        }
        let nyquist_margin = 0.45 * self.rate;
        self.low_cut.retune(Filter::high_pass(settings.low_cut_hz, FRAC_1_SQRT_2, self.rate));
        self.high_cut.retune(Filter::low_pass(settings.high_cut_hz.min(nyquist_margin), FRAC_1_SQRT_2, self.rate));
        if settings.drive != self.current.drive {
            self.clipper = clipper_for(settings.drive);
        }
        self.current = *settings;
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let filtered = self.high_cut.process(self.low_cut.process(x));
        if self.current.drive <= 0.0 { filtered } else { self.clipper.process(filtered) }
    }
}
