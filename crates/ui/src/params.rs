//! Parameter constructors the plugins share, so the same kind of setting reads and steps the same
//! everywhere. Frequency and time helpers stay per plugin: their skews differ, and changing a skew would
//! move existing automation.

use nice_plug::prelude::*;

/// A gain in dB, in 0.1 dB steps.
pub fn decibels(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Linear { min, max }).with_step_size(0.1).with_unit(" dB")
}

/// An amount stored as 0..1 (or `min..max`) and shown as a whole percentage; typing "40" or "40 %" works.
pub fn percent(name: &str, default: f64, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default as f32, FloatRange::Linear { min, max })
        .with_unit(" %")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}
