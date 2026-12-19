//! Speaker cabinets: filter chains fitted to published responses. One measured cabinet (Polish Distortion's
//! closed 4×12, from Aiken's SM57 measurement) and three speakers fitted to their makers' datasheet curves
//! by `tools/fit_rig_cabinets.py` (worst point within 2 dB, the plots' read-off accuracy). The datasheet
//! curves are the bare speaker on a baffle: no box resonance or microphone.

use nice_plug::prelude::Enum;
use polish_dsp::filters::{Cascade, Filter};

pub const STAGES: usize = 6;
const BUTTERWORTH_4: [f64; 2] = [0.5412, 1.3066];
const BUTTERWORTH_6: [f64; 3] = [0.518, 0.707, 1.932];
const PEAK_SEARCH_LOW_HZ: f64 = 30.0;
const PEAK_SEARCH_STEPS: i32 = 200;
const PEAK_SEARCH_RATIO: f64 = 1.032;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cabinet {
    /// Closed-back 4×12 with 25 W British speakers (Aiken Amps' SM57 measurement).
    #[name = "Closed 4x12"]
    Closed4x12,
    /// 1×12 with the 60 W "thirty" speaker (datasheet).
    #[name = "Thirty 1x12"]
    Thirty,
    /// 1×12 with the alnico blue speaker (datasheet).
    #[name = "Blue 1x12"]
    Blue,
    /// 1×12 with the 30 W 1960s-style speaker (datasheet).
    #[name = "Heavy 1x12"]
    Heavy,
    /// The player's own impulse response (a WAV). Appended last: saved projects store the position.
    #[name = "Your IR"]
    YourIr,
}

impl Cabinet {
    pub fn source(self) -> &'static str {
        match self {
            Self::Closed4x12 => "Aiken Amps: 4×12 closed back, G12M-25 speakers, SM57 (as in Polish Distortion)",
            Self::Thirty => "Celestion Vintage 30 datasheet curve, fitted within 1.8 dB",
            Self::Blue => "Celestion Alnico Blue datasheet curve, fitted within 2.0 dB",
            Self::Heavy => "Celestion G12H Anniversary datasheet curve, fitted within 1.9 dB",
            Self::YourIr => "Your impulse response: first channel of a WAV, up to 2 s, peak set to 0 dB",
        }
    }

    fn stages(self, rate: f64) -> [Filter; STAGES] {
        let low_pass_4 = |hz| [Filter::low_pass(hz, BUTTERWORTH_4[0], rate), Filter::low_pass(hz, BUTTERWORTH_4[1], rate)];
        // Bells as (Hz, Q, dB), from tools/fit_rig_cabinets.py.
        let speaker = |high_pass: (f64, f64), low_pass: f64, bells: [(f64, f64, f64); 3]| {
            let [first, second] = low_pass_4(low_pass);
            let [a, b, c] = bells.map(|(hz, q, db)| Filter::bell(hz, q, db, rate));
            [Filter::high_pass(high_pass.0, high_pass.1, rate), a, b, c, first, second]
        };
        match self {
            Self::Closed4x12 => [
                Filter::high_pass(80.0, 1.1, rate),
                Filter::high_pass(80.0, 0.6, rate),
                Filter::bell(160.0, 0.7, 7.0, rate),
                Filter::low_pass(4_800.0, BUTTERWORTH_6[0], rate),
                Filter::low_pass(4_800.0, BUTTERWORTH_6[1], rate),
                Filter::low_pass(4_800.0, BUTTERWORTH_6[2], rate),
            ],
            Self::Thirty => speaker((97.0, 0.42), 3_883.0, [(1_283.0, 4.0, -4.6), (2_169.0, 8.0, 3.3), (3_656.0, 1.67, 4.4)]),
            Self::Blue => speaker((81.0, 0.44), 4_818.0, [(1_429.0, 2.36, -7.8), (2_285.0, 4.32, 3.6), (2_927.0, 1.0, 5.4)]),
            Self::Heavy => speaker((99.0, 0.59), 5_197.0, [(1_400.0, 3.05, -8.2), (2_754.0, 2.95, 1.0), (2_748.0, 1.71, 9.4)]),
            // Convolved in `Engine::convolve` instead.
            Self::YourIr => [Filter::IDENTITY; STAGES],
        }
    }
}

/// The cabinet's filters and its makeup gain (1 / peak), so changing cabinets never jumps in level.
pub fn design(cabinet: Cabinet, rate: f64) -> (Cascade<STAGES>, f64) {
    let cascade = Cascade { stages: cabinet.stages(rate) };
    let peak_db = (0..PEAK_SEARCH_STEPS).map(|step| cascade.magnitude_db(PEAK_SEARCH_LOW_HZ * PEAK_SEARCH_RATIO.powi(step), rate)).fold(f64::MIN, f64::max);
    (cascade, 10f64.powf(-peak_db / 20.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speakers_follow_their_datasheet_points() {
        let rate = 48_000.0;
        let points: [(Cabinet, &[(f64, f64)]); 3] = [
            (Cabinet::Thirty, &[(100.0, -6.0), (500.0, -1.0), (2_200.0, 5.0), (3_000.0, 4.0), (6_000.0, -15.0)]),
            (Cabinet::Blue, &[(100.0, -4.0), (1_500.0, -4.0), (2_300.0, 8.0), (6_000.0, -6.0)]),
            (Cabinet::Heavy, &[(100.0, -3.0), (1_500.0, -4.0), (2_500.0, 9.5), (8_000.0, -15.5)]),
        ];
        for (cabinet, expected) in points {
            let (cascade, _) = design(cabinet, rate);
            let reference = cascade.magnitude_db(1_000.0, rate);
            for &(hz, db) in expected {
                let got = cascade.magnitude_db(hz, rate) - reference;
                // Datasheet read at ±2 dB, plus the bilinear transform's warping at 48 kHz.
                assert!((got - db).abs() < 2.5, "{cabinet:?} {hz} Hz: {got:.1} vs {db}");
            }
        }
    }
}
