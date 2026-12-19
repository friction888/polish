//! Decibels and smoothing coefficients, in `f64` for the DSP and `f32` for parameter-rate code.
//! No floors or clamps here: callers choose their own silence floor and shortest time.

pub fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

pub fn db_to_gain_f32(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn gain_to_db(gain: f64) -> f64 {
    20.0 * gain.log10()
}

pub fn gain_to_db_f32(gain: f32) -> f32 {
    20.0 * gain.log10()
}

/// Coefficient of a one-pole smoother that gets ~63 % of the way to a step in `time_ms`.
pub fn one_pole(time_ms: f64, sample_rate: f64) -> f64 {
    (-1.0 / (time_ms * 1e-3 * sample_rate)).exp()
}

pub fn one_pole_f32(time_ms: f32, sample_rate: f32) -> f32 {
    (-1.0 / (time_ms * 1e-3 * sample_rate)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decibels_round_trip() {
        assert!((db_to_gain(-6.0206) - 0.5).abs() < 1e-5);
        assert!((gain_to_db(db_to_gain(-17.5)) + 17.5).abs() < 1e-12);
        assert!((gain_to_db_f32(db_to_gain_f32(3.0)) - 3.0).abs() < 1e-5);
    }

    #[test]
    fn one_pole_reaches_63_percent_in_its_time() {
        let rate = 48_000.0;
        let coefficient = one_pole(10.0, rate);
        let samples = (0.010 * rate) as i32;
        let reached = 1.0 - coefficient.powi(samples);
        assert!((reached - (1.0 - (-1.0f64).exp())).abs() < 1e-3, "{reached}");
    }
}
