pub mod assistant;
pub mod biquad;
pub mod bypass;
pub mod chain;
pub mod circuits;
pub mod character;
pub mod compressor;
pub mod crossover;
pub mod deesser;
pub mod distortion;
pub mod dynamic_eq;
pub mod equalizer;
pub mod exciter;
pub mod filters;
pub mod gate;
pub mod impulse;
pub mod imager;
pub mod lofi;
pub mod loop_tone;
pub mod loudness;
pub mod match_eq;
pub mod matchering;
pub mod maximizer;
pub mod modulation;
pub mod oversampling;
pub mod presets;
#[cfg(feature = "reference-library")]
pub mod reference_library;
pub mod reverb;
pub mod shaper;
pub mod spectral;
pub mod spectrum;
#[cfg(any(test, feature = "test-support"))]
pub mod test_signals;
pub mod units;
pub mod wobble;

/// Replaces NaN and ±inf input samples with silence. Call at the top of every `process()`: one bad
/// sample from upstream would otherwise stick in feedback and filter state until re-activation.
pub fn sanitize(channels: &mut [&mut [f32]]) {
    for sample in channels.iter_mut().flat_map(|channel| channel.iter_mut()) {
        if !sample.is_finite() {
            *sample = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sanitize_silences_only_non_finite_samples() {
        let (mut left, mut right) = ([0.5, f32::NAN, -0.25], [f32::INFINITY, f32::NEG_INFINITY, 1.0]);
        super::sanitize(&mut [&mut left, &mut right]);
        assert_eq!((left, right), ([0.5, 0.0, -0.25], [0.0, 0.0, 1.0]));
    }
}
