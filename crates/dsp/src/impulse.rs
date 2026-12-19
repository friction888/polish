//! The user's impulse response (a cabinet IR): read from a WAV, resampled, normalised and ready to
//! convolve. Moved from Polish Distortion so Polish Rig loads IRs the same way.

use fft_convolver::FFTConvolver;
use std::path::Path;

/// An IR is truncated to this length; cabinet IRs are 20–200 ms.
const MAX_IMPULSE_SECONDS: f64 = 2.0;
/// The IR's peak gain between these is set to 0 dB, like the built-in cabinets.
const IMPULSE_NORMALISE_HZ: (f64, f64) = (80.0, 8_000.0);
const CONVOLVER_BLOCK: usize = 128;
/// WAV sample rates accepted for an IR; anything else is a broken or hostile header.
const IMPULSE_RATES_HZ: std::ops::RangeInclusive<u32> = 8_000..=768_000;
const MAX_INT_BITS: u16 = 32;

/// The user's IR, ready to convolve both channels.
pub struct ImpulseResponse {
    pub name: String,
    pub samples: Vec<f32>,
    pub convolvers: [FFTConvolver<f32>; 2],
}

impl std::fmt::Debug for ImpulseResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "ImpulseResponse({}, {} samples)", self.name, self.samples.len())
    }
}

impl ImpulseResponse {
    /// Reads a WAV file (first channel), resamples it to `rate`, truncates and normalises it.
    pub fn load(path: &Path, rate: f64) -> Result<Self, String> {
        let mut reader = hound::WavReader::open(path).map_err(|error| format!("Can't read {}: {error}", path.display()))?;
        let spec = reader.spec();
        if !IMPULSE_RATES_HZ.contains(&spec.sample_rate) {
            return Err(format!("Unsupported sample rate: {} Hz", spec.sample_rate));
        }
        let channels = spec.channels.max(1) as usize;
        // Read only what survives truncation, so a long file can't stall the host.
        let max_samples = (MAX_IMPULSE_SECONDS * spec.sample_rate as f64) as usize * channels;
        let interleaved: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().take(max_samples).collect::<Result<_, _>>(),
            hound::SampleFormat::Int => {
                if !(1..=MAX_INT_BITS).contains(&spec.bits_per_sample) {
                    return Err(format!("Unsupported bit depth: {}", spec.bits_per_sample));
                }
                let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
                reader.samples::<i32>().take(max_samples).map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()
            }
        }
        .map_err(|error| format!("Bad WAV data: {error}"))?;
        let first_channel: Vec<f32> = interleaved.iter().step_by(channels).copied().collect();
        if first_channel.is_empty() {
            return Err("The file has no audio".to_owned());
        }
        let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        Self::from_samples(name, resample(&first_channel, spec.sample_rate as f64, rate), rate)
    }

    /// An IR whose samples were made at `sample_rate`, for an engine at `rate` (resampled when they differ).
    pub fn from_samples_at(name: String, samples: &[f32], sample_rate: f64, rate: f64) -> Result<Self, String> {
        Self::from_samples(name, resample(samples, sample_rate, rate), rate)
    }

    pub fn from_samples(name: String, mut samples: Vec<f32>, rate: f64) -> Result<Self, String> {
        samples.truncate((MAX_IMPULSE_SECONDS * rate) as usize);
        let peak = peak_gain(&samples, rate);
        if peak <= 0.0 {
            return Err("The impulse response is silent".to_owned());
        }
        samples.iter_mut().for_each(|s| *s /= peak as f32);
        let convolver = || {
            let mut convolver = FFTConvolver::default();
            convolver.init(CONVOLVER_BLOCK, &samples).map_err(|error| format!("{error:?}"))?;
            Ok::<_, String>(convolver)
        };
        Ok(Self { convolvers: [convolver()?, convolver()?], name, samples })
    }
}

fn resample(samples: &[f32], from_rate: f64, to_rate: f64) -> Vec<f32> {
    if (from_rate - to_rate).abs() < 0.5 {
        return samples.to_vec();
    }
    let channel: Vec<f64> = samples.iter().map(|&s| s as f64).collect();
    let stereo = crate::matchering::Stereo { left: channel.clone(), right: channel };
    crate::match_eq::resample(&stereo, from_rate, to_rate).left.iter().map(|&s| s as f32).collect()
}

/// Largest magnitude of the IR's spectrum between 80 Hz and 8 kHz.
fn peak_gain(samples: &[f32], rate: f64) -> f64 {
    let size = samples.len().next_power_of_two().max(4096) * 2;
    let fft = realfft::RealFftPlanner::<f64>::new().plan_fft_forward(size);
    let mut input = fft.make_input_vec();
    input.iter_mut().zip(samples).for_each(|(slot, &s)| *slot = s as f64);
    let mut spectrum = fft.make_output_vec();
    fft.process(&mut input, &mut spectrum).expect("planner-sized buffers");
    let bin_hz = rate / size as f64;
    let (low, high) = IMPULSE_NORMALISE_HZ;
    spectrum
        .iter()
        .enumerate()
        .filter(|(bin, _)| (low..=high).contains(&(*bin as f64 * bin_hz)))
        .map(|(_, value)| value.norm())
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_made_at_another_rate_are_resampled() {
        // 50 ms of a 1 kHz tone at 96 kHz becomes 50 ms at 48 kHz, not 100 ms.
        let tone: Vec<f32> = (0..4_800).map(|n| (std::f64::consts::TAU * 1_000.0 * n as f64 / 96_000.0).sin() as f32).collect();
        let impulse = ImpulseResponse::from_samples_at("tone".into(), &tone, 96_000.0, 48_000.0).unwrap();
        assert!((impulse.samples.len() as i64 - 2_400).abs() < 64, "{}", impulse.samples.len());
    }
}
