//! Safe wrapper around the WORLD vocoder: Harvest (F0), CheapTrick (spectral envelope), D4C (aperiodicity)
//! and Synthesis. Changing `f0` and resynthesising shifts pitch while the envelope, so the formants, stay put.

use std::os::raw::c_int;

/// WORLD's default analysis hop.
pub const FRAME_PERIOD_MS: f64 = 5.0;
/// Harvest's search range. WORLD's defaults (71–800 Hz) cover a bass's low notes and a soprano's high ones.
const F0_FLOOR_HZ: f64 = 71.0;
const F0_CEIL_HZ: f64 = 800.0;

#[repr(C)]
struct HarvestOption {
    f0_floor: f64,
    f0_ceil: f64,
    frame_period: f64,
}

#[repr(C)]
struct CheapTrickOption {
    q1: f64,
    f0_floor: f64,
    fft_size: c_int,
}

#[repr(C)]
struct D4COption {
    threshold: f64,
}

unsafe extern "C" {
    fn InitializeHarvestOption(option: *mut HarvestOption);
    fn GetSamplesForHarvest(fs: c_int, x_length: c_int, frame_period: f64) -> c_int;
    fn Harvest(x: *const f64, x_length: c_int, fs: c_int, option: *const HarvestOption, temporal_positions: *mut f64, f0: *mut f64);
    fn InitializeCheapTrickOption(fs: c_int, option: *mut CheapTrickOption);
    fn CheapTrick(
        x: *const f64,
        x_length: c_int,
        fs: c_int,
        temporal_positions: *const f64,
        f0: *const f64,
        f0_length: c_int,
        option: *const CheapTrickOption,
        spectrogram: *mut *mut f64,
    );
    fn InitializeD4COption(option: *mut D4COption);
    fn D4C(
        x: *const f64,
        x_length: c_int,
        fs: c_int,
        temporal_positions: *const f64,
        f0: *const f64,
        f0_length: c_int,
        fft_size: c_int,
        option: *const D4COption,
        aperiodicity: *mut *mut f64,
    );
    fn Synthesis(
        f0: *const f64,
        f0_length: c_int,
        spectrogram: *const *const f64,
        aperiodicity: *const *const f64,
        fft_size: c_int,
        frame_period: f64,
        fs: c_int,
        y_length: c_int,
        y: *mut f64,
    );
}

/// One take as WORLD sees it: one row per 5 ms frame.
pub struct Analysis {
    pub rate: u32,
    pub fft_size: usize,
    /// Hz per frame, 0 where unvoiced.
    pub f0: Vec<f64>,
    pub spectrogram: Vec<Vec<f64>>,
    pub aperiodicity: Vec<Vec<f64>>,
}

fn harvest_option() -> HarvestOption {
    let mut option = HarvestOption { f0_floor: 0.0, f0_ceil: 0.0, frame_period: 0.0 };
    unsafe { InitializeHarvestOption(&mut option) };
    option.f0_floor = F0_FLOOR_HZ;
    option.f0_ceil = F0_CEIL_HZ;
    option.frame_period = FRAME_PERIOD_MS;
    option
}

fn rows(frames: usize, width: usize) -> Vec<Vec<f64>> {
    vec![vec![0.0; width]; frames]
}

/// How many frames [`pitch`] returns for `length` samples.
pub fn frame_count(length: usize, rate: u32) -> usize {
    unsafe { GetSamplesForHarvest(rate as c_int, length as c_int, FRAME_PERIOD_MS) as usize }
}

/// F0 per frame (Hz, 0 = unvoiced) and the frame times (s).
pub fn pitch(samples: &[f64], rate: u32) -> (Vec<f64>, Vec<f64>) {
    let option = harvest_option();
    let frames = unsafe { GetSamplesForHarvest(rate as c_int, samples.len() as c_int, FRAME_PERIOD_MS) } as usize;
    let (mut times, mut f0) = (vec![0.0; frames], vec![0.0; frames]);
    unsafe { Harvest(samples.as_ptr(), samples.len() as c_int, rate as c_int, &option, times.as_mut_ptr(), f0.as_mut_ptr()) };
    (f0, times)
}

pub fn analyse(samples: &[f64], rate: u32) -> Analysis {
    let (f0, times) = pitch(samples, rate);
    envelopes(samples, rate, &times, f0)
}

/// Spectral envelope and aperiodicity at the frame times `times` (s) with the F0 `f0` found there; any
/// subset of a take's frames works, so a note can be analysed alone.
pub fn envelopes(samples: &[f64], rate: u32, times: &[f64], f0: Vec<f64>) -> Analysis {
    let (fs, length, frames) = (rate as c_int, samples.len() as c_int, f0.len() as c_int);

    let mut envelope_option = CheapTrickOption { q1: 0.0, f0_floor: 0.0, fft_size: 0 };
    unsafe { InitializeCheapTrickOption(fs, &mut envelope_option) };
    let fft_size = envelope_option.fft_size as usize;
    let bins = fft_size / 2 + 1;

    let mut spectrogram = rows(f0.len(), bins);
    let mut pointers: Vec<*mut f64> = spectrogram.iter_mut().map(|row| row.as_mut_ptr()).collect();
    unsafe { CheapTrick(samples.as_ptr(), length, fs, times.as_ptr(), f0.as_ptr(), frames, &envelope_option, pointers.as_mut_ptr()) };

    let mut aperiodicity_option = D4COption { threshold: 0.0 };
    unsafe { InitializeD4COption(&mut aperiodicity_option) };
    let mut aperiodicity = rows(f0.len(), bins);
    let mut pointers: Vec<*mut f64> = aperiodicity.iter_mut().map(|row| row.as_mut_ptr()).collect();
    unsafe {
        D4C(samples.as_ptr(), length, fs, times.as_ptr(), f0.as_ptr(), frames, fft_size as c_int, &aperiodicity_option, pointers.as_mut_ptr())
    };

    Analysis { rate, fft_size, f0, spectrogram, aperiodicity }
}

/// Moves every row's formants by `cents` (up when positive): the envelope is read at f / ratio.
pub fn shift_formants(rows: &mut [Vec<f64>], cents: f64) {
    if cents == 0.0 {
        return;
    }
    let ratio = 2f64.powf(cents / 1200.0);
    for row in rows {
        let source = row.clone();
        let last = source.len() - 1;
        for (bin, value) in row.iter_mut().enumerate() {
            let position = (bin as f64 / ratio).min(last as f64);
            let (below, fraction) = (position.floor() as usize, position.fract());
            *value = source[below] * (1.0 - fraction) + source[(below + 1).min(last)] * fraction;
        }
    }
}

/// Resynthesises `length` samples from `analysis` with the F0 curve `f0` (one value per frame).
pub fn synthesise(analysis: &Analysis, f0: &[f64], length: usize) -> Vec<f64> {
    assert_eq!(f0.len(), analysis.f0.len(), "one F0 value per analysis frame");
    let spectrogram: Vec<*const f64> = analysis.spectrogram.iter().map(|row| row.as_ptr()).collect();
    let aperiodicity: Vec<*const f64> = analysis.aperiodicity.iter().map(|row| row.as_ptr()).collect();
    let mut output = vec![0.0; length];
    unsafe {
        Synthesis(
            f0.as_ptr(),
            f0.len() as c_int,
            spectrogram.as_ptr(),
            aperiodicity.as_ptr(),
            analysis.fft_size as c_int,
            FRAME_PERIOD_MS,
            analysis.rate as c_int,
            length as c_int,
            output.as_mut_ptr(),
        )
    };
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: u32 = 48_000;

    /// A 200 Hz pulse-like tone (ten harmonics), 1 s.
    fn tone(hz: f64) -> Vec<f64> {
        (0..RATE as usize).map(|n| (1..=10).map(|h| (TAU * hz * h as f64 * n as f64 / RATE as f64).sin() / h as f64).sum::<f64>() * 0.2).collect()
    }

    fn median_voiced(f0: &[f64]) -> f64 {
        let mut voiced: Vec<f64> = f0.iter().copied().filter(|&hz| hz > 0.0).collect();
        voiced.sort_by(f64::total_cmp);
        voiced[voiced.len() / 2]
    }

    #[test]
    fn tiny_and_silent_takes_do_not_crash() {
        // A capture can be one block long, or silence; WORLD is C++, so a crash here would take REAPER down.
        for length in [1, 64, 256, 2_048] {
            let silent = vec![0.0; length];
            let (f0, _) = pitch(&silent, RATE);
            assert!(f0.iter().all(|&hz| hz == 0.0));
            let analysis = analyse(&silent, RATE);
            let output = synthesise(&analysis, &analysis.f0, length);
            assert!(output.iter().all(|x| x.is_finite()));
        }
        let short_tone: Vec<f64> = tone(200.0)[..300].to_vec();
        let analysis = analyse(&short_tone, RATE);
        assert!(synthesise(&analysis, &analysis.f0, 300).iter().all(|x| x.is_finite()));
    }

    #[test]
    fn shifting_f0_by_seven_semitones_lands_within_five_cents() {
        let input = tone(200.0);
        let analysis = analyse(&input, RATE);
        let ratio = 2f64.powf(7.0 / 12.0);
        let shifted: Vec<f64> = analysis.f0.iter().map(|hz| hz * ratio).collect();
        let output = synthesise(&analysis, &shifted, input.len());
        let (measured, _) = pitch(&output, RATE);
        let cents = 1200.0 * (median_voiced(&measured) / (200.0 * ratio)).log2();
        assert!(cents.abs() < 5.0, "{cents:.1} cents off");
    }
}
