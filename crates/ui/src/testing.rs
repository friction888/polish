//! Helpers for plugin tests: a host stand-in that sets parameters at once, and a tolerant
//! comparison of settings read back through `f32` parameters.

use nice_plug::prelude::*;
use std::fmt::Debug;

/// Relative error a value may pick up on its way through an `f32` normalized parameter.
const ROUND_TRIP_TOLERANCE: f64 = 1e-4;

/// A GUI context with no host behind it: every set lands on the parameter immediately.
pub struct DirectGui;

impl GuiContextInner for DirectGui {
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Standalone
    }

    unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}

    unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, normalized: f32) {
        // SAFETY: the pointer comes from a parameter the test owns and keeps alive.
        unsafe { param._internal_set_normalized_value(normalized) };
    }

    unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}

    fn get_state(&self) -> PluginState {
        unimplemented!("tests don't save state")
    }

    fn set_state(&self, _state: PluginState) {
        unimplemented!("tests don't load state")
    }

    fn request_restart(&self) {}
}

/// Asserts two settings values are equal, allowing each number the small error of an `f32`
/// parameter round trip. Compares the `Debug` text, so nested structs and enums work too.
pub fn assert_settings_match(name: &str, actual: &impl Debug, expected: &impl Debug) {
    assert_settings_within(name, actual, expected, 0.0);
}

/// [`assert_settings_match`] for parameters with a step size: each number may also be off by
/// `step_error`, the most a value moves when the parameter snaps it to its step.
pub fn assert_settings_within(name: &str, actual: &impl Debug, expected: &impl Debug, step_error: f64) {
    let (actual, expected) = (format!("{actual:?}"), format!("{expected:?}"));
    let tokens = |text: &str| text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))).filter(|t| !t.is_empty()).map(str::to_owned).collect::<Vec<_>>();
    let (left, right) = (tokens(&actual), tokens(&expected));
    let matches = left.len() == right.len()
        && left.iter().zip(&right).all(|(a, b)| match (a.parse::<f64>(), b.parse::<f64>()) {
            (Ok(a), Ok(b)) => (a - b).abs() <= ROUND_TRIP_TOLERANCE * a.abs().max(b.abs()).max(1.0) + step_error,
            _ => a == b,
        });
    assert!(matches, "{name}: parameters read back\n  {actual}\nbut the preset is\n  {expected}");
}

/// How the stress test sets every parameter: all at the bottom, all at the top, all in the
/// middle, then mixes, so values that only blow up together are met too.
pub const STRESS_CASES: usize = 8;
/// Stress input level: +12 dBFS, louder than any real track reaching a plugin.
const STRESS_PEAK: f64 = 4.0;
/// Every stress case runs this long, enough for feedback paths and slow followers to build up.
pub const STRESS_SECONDS: f64 = 4.0;
/// Rates the stress test runs at: filters near Nyquist behave differently at each.
pub const STRESS_RATES: [f64; 2] = [44_100.0, 192_000.0];

/// Fails if two parameters share an ID: the host would save, restore and automate them as one. Nested arrays
/// add `_1`, `_2`… to their fields' IDs, so two arrays with the same field ID clash.
pub fn assert_unique_param_ids(params: &impl Params) {
    let mut seen = std::collections::HashSet::new();
    for (id, _, _) in params.param_map() {
        assert!(seen.insert(id.clone()), "duplicate parameter ID {id}");
    }
}

/// Sets every parameter of `params` for stress case `case` (0..STRESS_CASES).
pub fn set_stress_case(params: &impl Params, case: usize) {
    assert!(!params.param_map().is_empty(), "the stress test needs parameters to set");
    assert_unique_param_ids(params);
    let mut state = (case as u32).wrapping_mul(2_654_435_761).wrapping_add(1);
    for (_, param, _) in params.param_map() {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let normalized = match case {
            0 => 0.0,
            1 => 1.0,
            2 => 0.5,
            _ if state.is_multiple_of(3) => 0.0,
            _ if state % 3 == 1 => 1.0,
            _ => (state % 1000) as f32 / 1000.0,
        };
        // SAFETY: the pointer comes from `params`, which the caller keeps alive.
        unsafe { param._internal_set_normalized_value(normalized) };
    }
}

/// Frame `index` of the stress input: loud noise with bursts of silence and full-scale square
/// waves, the same every run.
pub fn stress_frame(index: usize, rate: f64) -> [f64; 2] {
    let seconds = index as f64 / rate;
    let section = (seconds * 2.0) as usize % 4;
    let noise = |seed: usize| {
        let x = (seed as u64).wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((x >> 40) as f64 / (1u64 << 24) as f64) * 2.0 - 1.0
    };
    match section {
        0 | 2 => [STRESS_PEAK * noise(2 * index), STRESS_PEAK * noise(2 * index + 1)],
        1 => [0.0, 0.0],
        _ => {
            let square = if (seconds * 60.0).fract() < 0.5 { STRESS_PEAK } else { -STRESS_PEAK };
            [square, -square]
        }
    }
}

/// Panics with the case and rate when an output frame is not finite.
pub fn assert_stress_frame(plugin: &str, case: usize, rate: f64, index: usize, frame: [f64; 2]) {
    assert!(frame.iter().all(|x| x.is_finite()), "{plugin}: stress case {case} at {rate} Hz went to {frame:?} after {:.2} s", index as f64 / rate);
}
