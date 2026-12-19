//! Built-in speaker cabinets as filters fitted to published measurements (RESEARCH.md), normalised to
//! a 0 dB peak, and the user's own impulse response.

use super::Cabinet;
use polish_dsp::filters::{Cascade, Filter};
pub use polish_dsp::impulse::ImpulseResponse;

pub const STAGES: usize = 6;
const PEAK_SEARCH_LOW_HZ: f64 = 30.0;
const PEAK_SEARCH_STEPS: i32 = 200;
const PEAK_SEARCH_RATIO: f64 = 1.032;
/// Butterworth Qs for 4th and 6th order low-passes.
const BUTTERWORTH_4: [f64; 2] = [0.541, 1.307];
const BUTTERWORTH_6: [f64; 3] = [0.518, 0.707, 1.932];

/// A built-in cabinet: filters fitted to a published measurement.
pub struct CabinetModel {
    pub name: &'static str,
    /// Where the curve comes from.
    pub source: &'static str,
    stages: fn(f64) -> [Filter; STAGES],
}

/// Every built-in cabinet. Adding one is one entry here; append only, because saved projects store
/// the position (see `Cabinet::index`).
pub const CABINETS: [CabinetModel; 3] = [
    // Open-back 1x12: dipole bass loss below ~90 Hz, a presence lift, V30-like top end.
    CabinetModel {
        name: "Open 1x12",
        source: "design fit to the Vintage 30 datasheet range (70 Hz–5 kHz); no published cabinet measurement",
        stages: |rate| {
            [
                Filter::high_pass(90.0, std::f64::consts::FRAC_1_SQRT_2, rate),
                Filter::bell(2_500.0, 1.0, 3.0, rate),
                Filter::low_pass(6_000.0, BUTTERWORTH_4[0], rate),
                Filter::low_pass(6_000.0, BUTTERWORTH_4[1], rate),
                Filter::default(),
                Filter::default(),
            ]
        },
    },
    // Steep low end below 80 Hz, a bump at ~160 Hz, flat-ish mids ~6 dB down, ~40 dB/octave above 5 kHz.
    CabinetModel {
        name: "Closed 4x12",
        source: "Aiken Amps, Marshall 4x12 with G12M25, SM57 measurement",
        stages: |rate| {
            [
                Filter::high_pass(80.0, 1.1, rate),
                Filter::high_pass(80.0, 0.6, rate),
                Filter::bell(160.0, 0.7, 7.0, rate),
                Filter::low_pass(4_800.0, BUTTERWORTH_6[0], rate),
                Filter::low_pass(4_800.0, BUTTERWORTH_6[1], rate),
                Filter::low_pass(4_800.0, BUTTERWORTH_6[2], rate),
            ]
        },
    },
    // −3 dB at 58 Hz and 5 kHz, −10 dB at 40 Hz.
    CabinetModel {
        name: "Bass 8x10",
        source: "Ampeg SVT-810E specification",
        stages: |rate| {
            [
                Filter::high_pass_1(58.0, rate),
                Filter::high_pass(58.0, 1.0, rate),
                Filter::low_pass(5_000.0, BUTTERWORTH_4[0], rate),
                Filter::low_pass(5_000.0, BUTTERWORTH_4[1], rate),
                Filter::default(),
                Filter::default(),
            ]
        },
    },
];

/// The cabinet filter chain and its makeup gain (1 / peak).
pub fn design(cabinet: Cabinet, rate: f64) -> (Cascade<STAGES>, f64) {
    let stages = match cabinet {
        Cabinet::BuiltIn(table) => (CABINETS[table].stages)(rate),
        Cabinet::Off | Cabinet::YourIr => [Filter::default(); STAGES],
    };
    let cascade = Cascade { stages };
    let peak_db = (0..PEAK_SEARCH_STEPS)
        .map(|step| cascade.magnitude_db(PEAK_SEARCH_LOW_HZ * PEAK_SEARCH_RATIO.powi(step), rate))
        .fold(f64::MIN, f64::max);
    (cascade, 10f64.powf(-peak_db / 20.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn response_db(cabinet: Cabinet, hz: f64) -> f64 {
        let (cascade, makeup) = design(cabinet, RATE);
        cascade.magnitude_db(hz, RATE) + 20.0 * makeup.log10()
    }

    #[test]
    fn closed_4x12_follows_the_measured_marshall_cabinet() {
        // (Hz, measured dB, tolerance) read off Aiken's graph.
        for (hz, measured, tolerance) in [(55.0, -20.0, 5.0), (70.0, -10.0, 5.0), (150.0, 0.0, 1.0), (500.0, -6.0, 4.0), (5_000.0, -10.0, 5.0), (8_000.0, -35.0, 8.0)] {
            let db = response_db(Cabinet::CLOSED_4X12, hz);
            assert!((db - measured).abs() <= tolerance, "{hz} Hz: {db:.1} dB, measured {measured}");
        }
    }

    #[test]
    fn bass_8x10_meets_its_spec_sheet() {
        for (hz, spec) in [(40.0, -10.0), (58.0, -3.0), (5_000.0, -3.0)] {
            let db = response_db(Cabinet::BASS_8X10, hz);
            assert!((db - spec).abs() <= 1.5, "{hz} Hz: {db:.1} dB, spec {spec}");
        }
    }

    #[test]
    fn every_cabinet_peaks_at_zero_db() {
        for cabinet in (0..CABINETS.len()).map(Cabinet::BuiltIn) {
            let peak = (0..400).map(|s| response_db(cabinet, 30.0 * 1.016f64.powi(s))).fold(f64::MIN, f64::max);
            assert!(peak.abs() < 0.3, "{cabinet:?}: {peak:.2}");
        }
    }

    #[test]
    fn parameter_values_round_trip_and_names_match_the_constants() {
        for index in 0..Cabinet::count() {
            assert_eq!(Cabinet::from_index(index).index(), index);
        }
        assert_eq!(Cabinet::CLOSED_4X12.name(), "Closed 4x12");
        assert_eq!(Cabinet::BASS_8X10.name(), "Bass 8x10");
        assert_eq!(Cabinet::OPEN_1X12.name(), "Open 1x12");
    }

    #[test]
    fn unit_impulse_convolves_to_the_input_with_no_delay() {
        let mut impulse = ImpulseResponse::from_samples("unit".into(), vec![1.0], RATE).unwrap();
        let input: Vec<f32> = (0..300).map(|n| (n as f32 * 0.1).sin()).collect();
        let mut output = vec![0.0; input.len()];
        for (chunk_in, chunk_out) in input.chunks(37).zip(output.chunks_mut(37)) {
            impulse.convolvers[0].process(chunk_in, chunk_out).unwrap();
        }
        assert!(input.iter().zip(&output).all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn a_wav_with_a_broken_sample_rate_is_refused_without_panicking() {
        const SAMPLE_RATE_OFFSET: usize = 24;
        let path = std::env::temp_dir().join(format!("polish-ir-test-{}.wav", std::process::id()));
        let spec = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        (0..480).for_each(|n| writer.write_sample(if n == 0 { i16::MAX } else { 0 }).unwrap());
        writer.finalize().unwrap();
        let valid = std::fs::read(&path).unwrap();
        for rate in [0u32, 1, 7_999, 768_001, 44_101_000, u32::MAX] {
            let mut bytes = valid.clone();
            bytes[SAMPLE_RATE_OFFSET..SAMPLE_RATE_OFFSET + 4].copy_from_slice(&rate.to_le_bytes());
            std::fs::write(&path, bytes).unwrap();
            assert!(ImpulseResponse::load(&path, RATE).is_err(), "rate {rate} was accepted");
        }
        std::fs::write(&path, &valid).unwrap();
        let loaded = ImpulseResponse::load(&path, RATE);
        std::fs::remove_file(&path).unwrap();
        assert!(loaded.is_ok(), "{loaded:?}");
    }
}
