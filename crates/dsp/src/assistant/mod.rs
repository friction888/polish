//! The mastering assistant: measure an excerpt, compare it with a genre target or a reference,
//! and propose settings for every module, with loudness reached by simulating the chain.
//!
//! Rules adapt the publicly documented Ozone 8 pattern with Polish's own targets and thresholds;
//! every threshold is a first guess meant to be tuned by listening.

pub mod features;
pub mod suggestions;
pub mod targets;

use crate::chain::{self, ChainSettings, Frame};
use crate::compressor::{CompressorSettings, MultibandCompressor};
use crate::crossover::{BAND_COUNT, Crossover};
use crate::equalizer::{BandSettings, BandShape};
use crate::exciter::{Curve, ExciterSettings};
use crate::loudness::LoudnessMeter;
use crate::match_eq::{MatchAmounts, MatchCurves};
use crate::maximizer::Character;
use features::{Features, grid_frequencies, normalize_tone};
use suggestions::{Suggestion, SuggestionMask};
use targets::{Genre, GenreTarget, LoudnessTarget};

const EQ_MAX_CORRECTION_DB: f64 = 6.0;
const LOW_SHELF_HZ: f64 = 120.0;
const HIGH_SHELF_HZ: f64 = 8_000.0;
const SHELF_Q: f32 = 0.7;
/// Corrections smaller than this are not worth a filter.
const MIN_CORRECTION_DB: f64 = 0.5;
const BELL_RANGE_HZ: (f64, f64) = (40.0, 16_000.0);
/// Broad bells only: narrow ones chase single notes and fight each other.
const BELL_Q_RANGE: (f64, f64) = (0.3, 2.0);
/// A new bell must be at least this far from every bell already placed.
const BELL_SPACING_OCTAVES: f64 = 0.5;
const AIR_RANGE_HZ: (f64, f64) = (6_000.0, 16_000.0);
const EXCITER_DRIVE_DB: f32 = 6.0;
const EXCITER_MAX_MIX: f32 = 0.3;
const CREST_MARGIN_DB: f64 = 3.0;
/// Multiband dynamics aim for this much average reduction.
const DYNAMICS_TARGET_REDUCTION_DB: f64 = 1.5;
const DYNAMICS_SEARCH_STEPS: usize = 10;
/// Attack/release run geometrically from the low band to the high band (master_me pattern).
const DYNAMICS_LOW_TIMES_MS: (f32, f32) = (15.0, 150.0);
const DYNAMICS_HIGH_TIMES_MS: (f32, f32) = (3.0, 30.0);
const WIDTH_RANGE: (f32, f32) = (0.5, 1.5);
/// Below this side level the material is effectively mono; widening it would only add noise.
const NEAR_MONO_SIDE_DB: f64 = -40.0;
/// The maximizer's gain range; quiet mixes may need a lot of clean gain.
pub const MAX_DRIVE_DB: f32 = 24.0;
/// More limiting than this (gain beyond what the unlimited mix needed) gets a warning.
const HEAVY_LIMITING_DB: f32 = 6.0;
const LOUDNESS_TOLERANCE_LU: f64 = 0.1;
/// Targets louder than this switch a Transparent maximizer to Punchy.
const LOUD_THRESHOLD_LUFS: f64 = -11.0;
const LOUDNESS_ITERATIONS: usize = 6;

/// Which modules the assistant may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModuleMask {
    pub eq: bool,
    pub dynamics: bool,
    pub exciter: bool,
    pub imager: bool,
    pub maximizer: bool,
}

impl Default for ModuleMask {
    fn default() -> Self {
        Self {
            eq: true,
            dynamics: true,
            exciter: true,
            imager: true,
            maximizer: true,
        }
    }
}

/// Matching a reference instead of a genre: the learned Match EQ plus the reference's loudness.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceTarget {
    pub curves: MatchCurves,
    pub integrated_lufs: f64,
    pub true_peak_dbtp: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoudnessChoice {
    Fixed(LoudnessTarget),
    /// The reference's loudness (falls back to the genre's default without a reference).
    MatchReference,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// `None` uses the suggested genre.
    pub genre: Option<Genre>,
    pub reference: Option<ReferenceTarget>,
    pub loudness: LoudnessChoice,
    pub mask: ModuleMask,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Proposal {
    pub settings: ChainSettings,
    pub genre: Genre,
    pub target_lufs: f64,
    pub ceiling_dbtp: f64,
    pub achieved_lufs: f64,
    /// Plain-language summary of each decision, for the panel.
    pub notes: Vec<String>,
    /// Phase 2 modules ranked by how much this song needs them.
    #[serde(default)]
    pub suggestions: Vec<Suggestion>,
}

pub fn propose(audio: &[Frame], sample_rate: f32, request: &Request) -> (Features, Proposal) {
    let features = features::analyze(audio, sample_rate);
    let genre = request.genre.unwrap_or(features.suggested_genre);
    let target = genre.target();
    let mut settings = ChainSettings::neutral();
    let mut notes = Vec::new();

    if let Some(reference) = &request.reference {
        settings.match_eq = Some((reference.curves.clone(), MatchAmounts { tone: 1.0, width: 1.0, level: 0.0 }));
        notes.push("Match EQ: tone and width matched to the reference".to_owned());
    }
    let matched = chain::render_match_eq(audio, sample_rate, &settings);

    if request.mask.eq && request.reference.is_none() {
        let (bands, eq_notes, air_deficit_db) = fit_eq(&features.tone_db, &target, sample_rate);
        settings.eq = bands;
        notes.extend(eq_notes);
        if request.mask.exciter && air_deficit_db < -target.tunnel_db {
            let mix = (EXCITER_MAX_MIX).min((-air_deficit_db as f32) / 10.0);
            settings.exciter = Some(ExciterSettings {
                curve: Curve::Tape,
                drives_db: [0.0, 0.0, 0.0, EXCITER_DRIVE_DB],
                mixes: [0.0, 0.0, 0.0, mix],
            });
            notes.push(format!("Exciter: adds air ({:.0}% on the top band)", mix * 100.0));
        }
    }

    let mask = SuggestionMask { tone: request.mask.eq, dynamics: request.mask.dynamics };
    let suggestions = suggestions::suggest(&features, &target, mask, &mut settings.spectral, &mut settings.character);
    let matched = chain::render_spectral(&matched, sample_rate, &settings);

    if request.mask.dynamics && features.crest_db > target.low_crest_db.1 + CREST_MARGIN_DB {
        let equalized = chain::render_middle(&matched, sample_rate, &settings);
        settings.dynamics = Some(fit_dynamics(&equalized, sample_rate, &settings, &target));
        notes.push(format!(
            "Dynamics: crest factor {:.1} dB is above {}'s range, gentle {:.1}:1 compression",
            features.crest_db, target.name, target.dynamics_ratio
        ));
    }

    if request.mask.imager {
        settings.imager.mono_bass_hz = target.mono_below_hz;
        if features.side_to_mid_db > NEAR_MONO_SIDE_DB {
            let width = 10f64.powf((target.side_to_mid_db - features.side_to_mid_db) / 20.0) as f32;
            let width = width.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1);
            for band_width in settings.imager.widths.iter_mut().skip(1) {
                *band_width = width;
            }
            notes.push(format!("Imager: width {:.0}% above the low band, mono below {:.0} Hz", width * 100.0, target.mono_below_hz));
        } else {
            notes.push(format!("Imager: mono below {:.0} Hz (material is almost mono, width left alone)", target.mono_below_hz));
        }
    }

    let (target_lufs, ceiling_dbtp) = loudness_goal(request, &target);
    let middle = chain::render_middle(&matched, sample_rate, &settings);
    let mut achieved_lufs = integrated_lufs(&middle, sample_rate);
    if request.mask.maximizer {
        // Clean limiting alone cannot reach club levels; loud targets need the soft clipper.
        settings.maximizer.character = match target.character {
            Character::Transparent if target_lufs > LOUD_THRESHOLD_LUFS => Character::Punchy,
            character => character,
        };
        settings.maximizer.ceiling_db = ceiling_dbtp as f32;
        achieved_lufs = reach_loudness(&middle, sample_rate, &mut settings, target_lufs, &mut notes);
    }

    let proposal = Proposal {
        settings,
        genre,
        target_lufs,
        ceiling_dbtp,
        achieved_lufs,
        notes,
        suggestions,
    };
    (features, proposal)
}

fn loudness_goal(request: &Request, target: &GenreTarget) -> (f64, f64) {
    match (request.loudness, &request.reference) {
        (LoudnessChoice::MatchReference, Some(reference)) => {
            let ceiling = reference.true_peak_dbtp.clamp(-1.0, -0.3);
            (reference.integrated_lufs, ceiling)
        }
        (LoudnessChoice::Fixed(choice), _) => (choice.lufs(), choice.ceiling_dbtp()),
        (LoudnessChoice::MatchReference, None) => (target.loudness.lufs(), target.loudness.ceiling_dbtp()),
    }
}

/// Greedy fit: two shelves for the extremes, then up to six bells on the largest residuals.
/// Returns the bands, notes, and the average remaining deficit in the air band (dB).
fn fit_eq(tone_db: &[f64], target: &GenreTarget, sample_rate: f32) -> ([BandSettings; 8], Vec<String>, f64) {
    let frequencies = grid_frequencies();
    let mut residual = correction_curve(tone_db, target, &frequencies);

    let mut bands = ChainSettings::neutral().eq;
    let mut notes = Vec::new();
    let mean_where = |residual: &[f64], keep: &dyn Fn(f64) -> bool| {
        let values: Vec<f64> = frequencies.iter().zip(residual).filter(|(f, _)| keep(**f)).map(|(_, r)| *r).collect();
        values.iter().sum::<f64>() / values.len().max(1) as f64
    };
    let mut add_band = |index: usize, band: BandSettings, residual: &mut Vec<f64>| {
        let coefficients = crate::equalizer::design(&band, sample_rate);
        for (value, &f) in residual.iter_mut().zip(&frequencies) {
            *value -= coefficients.magnitude_db(f, sample_rate as f64);
        }
        bands[index] = band;
    };

    let low = mean_where(&residual, &|f| f < LOW_SHELF_HZ);
    let high = mean_where(&residual, &|f| f > HIGH_SHELF_HZ);
    for (index, gain, frequency, shape, name) in [
        (0, low, LOW_SHELF_HZ, BandShape::LowShelf, "low shelf"),
        (7, high, HIGH_SHELF_HZ, BandShape::HighShelf, "high shelf"),
    ] {
        let gain = if gain.abs() < MIN_CORRECTION_DB / 2.0 { 0.0 } else { gain };
        let band = BandSettings {
            enabled: true,
            shape,
            frequency_hz: frequency as f32,
            gain_db: gain as f32,
            q: SHELF_Q,
        };
        add_band(index, band, &mut residual);
        if gain != 0.0 {
            notes.push(format!("EQ: {name} {gain:+.1} dB at {frequency:.0} Hz"));
        }
    }

    let mut placed_hz: Vec<f64> = Vec::new();
    for index in 1..7 {
        let Some(band) = next_bell(&residual, &frequencies, &placed_hz) else {
            break;
        };
        notes.push(format!("EQ: bell {:+.1} dB at {:.0} Hz (Q {:.1})", band.gain_db, band.frequency_hz, band.q));
        placed_hz.push(band.frequency_hz as f64);
        add_band(index, band, &mut residual);
    }

    let air_deficit = mean_where(&residual, &|f| (AIR_RANGE_HZ.0..=AIR_RANGE_HZ.1).contains(&f));
    if notes.is_empty() {
        notes.push(format!("EQ: tone already within the {} target", target.name));
    }
    (bands, notes, air_deficit)
}

/// What the EQ should correct at each grid frequency: only what lies outside the genre's tunnel,
/// never more than the clamp, smoothed on the grid.
fn correction_curve(tone_db: &[f64], target: &GenreTarget, frequencies: &[f64]) -> Vec<f64> {
    let mut wanted: Vec<f64> = frequencies.iter().map(|&f| target.level_db(f)).collect();
    normalize_tone(&mut wanted);
    let raw: Vec<f64> = wanted
        .iter()
        .zip(tone_db)
        .map(|(w, m)| {
            let difference = w - m;
            (difference - difference.clamp(-target.tunnel_db, target.tunnel_db))
                .clamp(-EQ_MAX_CORRECTION_DB, EQ_MAX_CORRECTION_DB)
        })
        .collect();
    smooth_on_grid(&raw, frequencies)
}

/// A bell on the largest remaining error in the bell range, away from the bells already placed, with
/// its Q from the error's half-height width. `None` once what is left is too small to correct.
fn next_bell(residual: &[f64], frequencies: &[f64], placed_hz: &[f64]) -> Option<BandSettings> {
    let rms = (residual.iter().map(|r| r * r).sum::<f64>() / residual.len() as f64).sqrt();
    let far_from_placed = |i: usize| placed_hz.iter().all(|&hz| (frequencies[i] / hz).log2().abs() >= BELL_SPACING_OCTAVES);
    let (peak, &peak_value) = residual
        .iter()
        .enumerate()
        .filter(|(i, _)| (BELL_RANGE_HZ.0..=BELL_RANGE_HZ.1).contains(&frequencies[*i]) && far_from_placed(*i))
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))?;
    if rms < MIN_CORRECTION_DB || peak_value.abs() < MIN_CORRECTION_DB {
        return None;
    }
    let half = peak_value / 2.0;
    let still_inside = |i: usize| residual[i].signum() == peak_value.signum() && residual[i].abs() >= half.abs();
    let left = (0..peak).rev().find(|&i| !still_inside(i)).map_or(0, |i| i + 1);
    let right = (peak + 1..residual.len()).find(|&i| !still_inside(i)).map_or(residual.len() - 1, |i| i - 1);
    let bandwidth_octaves = (frequencies[right] / frequencies[left]).log2().max(0.1);
    let q = (1.0 / (2.0 * (std::f64::consts::LN_2 / 2.0 * bandwidth_octaves).sinh())).clamp(BELL_Q_RANGE.0, BELL_Q_RANGE.1);
    Some(BandSettings {
        enabled: true,
        shape: BandShape::Bell,
        frequency_hz: frequencies[peak] as f32,
        gain_db: peak_value.clamp(-EQ_MAX_CORRECTION_DB, EQ_MAX_CORRECTION_DB) as f32,
        q: q as f32,
    })
}

/// Averages each grid point with its neighbours within ±1/6 octave (1/3-octave smoothing).
fn smooth_on_grid(values: &[f64], frequencies: &[f64]) -> Vec<f64> {
    const HALF_WIDTH_OCTAVES: f64 = 1.0 / 6.0;
    frequencies
        .iter()
        .map(|&centre| {
            let neighbours: Vec<f64> = frequencies
                .iter()
                .zip(values)
                .filter(|(f, _)| (**f / centre).log2().abs() <= HALF_WIDTH_OCTAVES)
                .map(|(_, v)| *v)
                .collect();
            neighbours.iter().sum::<f64>() / neighbours.len() as f64
        })
        .collect()
}

/// Thresholds track each band's RMS; a shared offset is searched so the average reduction is
/// about `DYNAMICS_TARGET_REDUCTION_DB`.
fn fit_dynamics(audio: &[Frame], sample_rate: f32, settings: &ChainSettings, target: &GenreTarget) -> [CompressorSettings; BAND_COUNT] {
    let mut crossover = Crossover::new(settings.crossovers_hz, sample_rate);
    let mut band_power = [0.0f64; BAND_COUNT];
    for &frame in audio {
        for (power, band) in band_power.iter_mut().zip(crossover.split(frame)) {
            *power += 0.5 * (band[0] * band[0] + band[1] * band[1]);
        }
    }
    let band_rms_db = band_power.map(|power| 10.0 * (power / audio.len().max(1) as f64).max(1e-20).log10());

    let bands_for = |offset_db: f64| -> [CompressorSettings; BAND_COUNT] {
        std::array::from_fn(|band| {
            let position = band as f32 / (BAND_COUNT - 1) as f32;
            let geometric = |low: f32, high: f32| low * (high / low).powf(position);
            CompressorSettings {
                threshold_db: (band_rms_db[band] + offset_db).min(0.0) as f32,
                ratio: target.dynamics_ratio,
                attack_ms: geometric(DYNAMICS_LOW_TIMES_MS.0, DYNAMICS_HIGH_TIMES_MS.0),
                release_ms: geometric(DYNAMICS_LOW_TIMES_MS.1, DYNAMICS_HIGH_TIMES_MS.1),
                makeup_db: 0.0,
            }
        })
    };
    let reduction_db = |bands: &[CompressorSettings; BAND_COUNT]| {
        let mut compressor = MultibandCompressor::new(settings.crossovers_hz, sample_rate);
        let (mut input, mut output) = (0.0f64, 0.0f64);
        for &frame in audio {
            let processed = compressor.process(frame, bands);
            input += frame.iter().map(|s| (*s as f64).powi(2)).sum::<f64>();
            output += processed.iter().map(|s| (*s as f64).powi(2)).sum::<f64>();
        }
        10.0 * (input.max(1e-20) / output.max(1e-20)).log10()
    };

    // Higher offset = higher thresholds = less reduction.
    let (mut low, mut high) = (-12.0, 24.0);
    for _ in 0..DYNAMICS_SEARCH_STEPS {
        let middle = 0.5 * (low + high);
        if reduction_db(&bands_for(middle)) > DYNAMICS_TARGET_REDUCTION_DB {
            low = middle;
        } else {
            high = middle;
        }
    }
    bands_for(0.5 * (low + high))
}

fn integrated_lufs(audio: &[Frame], sample_rate: f32) -> f64 {
    let mut meter = LoudnessMeter::new(sample_rate as u32);
    let interleaved: Vec<f32> = audio.iter().flatten().copied().collect();
    meter.add_interleaved(&interleaved);
    meter.reading().integrated_lufs
}

/// Secant search on maximizer drive; turns the output down instead when the mix is already louder.
fn reach_loudness(middle: &[Frame], sample_rate: f32, settings: &mut ChainSettings, target_lufs: f64, notes: &mut Vec<String>) -> f64 {
    let loudness_at = |drive_db: f32, settings: &mut ChainSettings| {
        settings.maximizer.drive_db = drive_db;
        settings.output_gain_db = 0.0;
        integrated_lufs(&chain::render_maximizer(middle, sample_rate, settings), sample_rate)
    };

    let unlimited = loudness_at(0.0, settings);
    if unlimited >= target_lufs {
        settings.output_gain_db = (target_lufs - unlimited) as f32;
        notes.push(format!("Maximizer: mix is already loud, output turned down {:.1} dB", -settings.output_gain_db));
        return target_lufs;
    }

    let mut previous = (0.0f32, unlimited);
    let mut drive = ((target_lufs - unlimited) as f32).clamp(0.0, MAX_DRIVE_DB);
    let mut loudness = loudness_at(drive, settings);
    for _ in 0..LOUDNESS_ITERATIONS {
        if (loudness - target_lufs).abs() <= LOUDNESS_TOLERANCE_LU {
            break;
        }
        let slope = (loudness - previous.1) / (drive - previous.0).max(1e-3) as f64;
        let step = if slope > 1e-3 { (target_lufs - loudness) / slope } else { target_lufs - loudness };
        previous = (drive, loudness);
        drive = (drive + step as f32).clamp(0.0, MAX_DRIVE_DB);
        if drive == previous.0 {
            break;
        }
        loudness = loudness_at(drive, settings);
    }
    settings.maximizer.drive_db = drive;
    let clean_gain = (target_lufs - unlimited) as f32;
    if loudness < target_lufs - 0.5 {
        notes.push(format!("Maximizer: +{drive:.1} dB only reaches {loudness:.1} LUFS; {target_lufs:.0} LUFS is out of reach"));
    } else if drive - clean_gain > HEAVY_LIMITING_DB {
        notes.push(format!(
            "Maximizer: +{drive:.1} dB reaches {loudness:.1} LUFS with heavy limiting; consider a quieter target"
        ));
    } else {
        notes.push(format!("Maximizer: +{drive:.1} dB of gain reaches {loudness:.1} LUFS"));
    }
    loudness
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    const LOUDNESS_PASS_LU: f64 = 0.5;
    const CEILING_TOLERANCE_DB: f64 = 0.2;

    /// Simple "song": tilted noise bed, bass tone, kick pulses, two loudness sections, some width.
    fn song(seed: u32, seconds: f32, brightness: f32, level: f32, width: f32) -> Vec<Frame> {
        let frames = (seconds * RATE) as usize;
        let mut state = seed;
        let mut noise = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        let mut filtered = [0.0f32; 2];
        let beat = (RATE * 0.5) as usize;
        (0..frames)
            .map(|n| {
                let t = n as f32 / RATE;
                let section = if n < frames / 2 { 0.6 } else { 1.0 };
                let kick_phase = n % beat;
                let kick = (std::f32::consts::TAU * 55.0 * kick_phase as f32 / RATE).sin() * (-(kick_phase as f32) / 900.0).exp();
                let bass = 0.3 * (std::f32::consts::TAU * 82.0 * t).sin();
                filtered[0] += brightness * (noise() - filtered[0]);
                filtered[1] += brightness * (noise() - filtered[1]);
                let mid = 0.5 * (filtered[0] + filtered[1]) + bass + 0.8 * kick;
                let side = 0.5 * (filtered[0] - filtered[1]) * width;
                [level * section * (mid + side), level * section * (mid - side)]
            })
            .collect()
    }

    fn check(audio: &[Frame], request: &Request) {
        let (_, proposal) = propose(audio, RATE, request);
        let rendered = chain::render(audio, RATE, &proposal.settings);
        let mut meter = LoudnessMeter::new(RATE as u32);
        meter.add_interleaved(&rendered.iter().flatten().copied().collect::<Vec<f32>>());
        let reading = meter.reading();
        assert!(
            (reading.integrated_lufs - proposal.target_lufs).abs() <= LOUDNESS_PASS_LU,
            "{:?}: {:.2} LUFS, target {:.1}; notes {:?}",
            request.loudness,
            reading.integrated_lufs,
            proposal.target_lufs,
            proposal.notes
        );
        assert!(reading.true_peak_dbtp <= proposal.ceiling_dbtp + CEILING_TOLERANCE_DB, "true peak {:.2}", reading.true_peak_dbtp);
    }

    fn request(loudness: LoudnessTarget) -> Request {
        Request {
            genre: None,
            reference: None,
            loudness: LoudnessChoice::Fixed(loudness),
            mask: ModuleMask::default(),
        }
    }

    #[test]
    fn five_songs_land_on_their_loudness_target_under_the_ceiling() {
        let songs = [
            (song(1, 20.0, 0.05, 0.15, 0.3), LoudnessTarget::Streaming),
            (song(2, 20.0, 0.4, 0.2, 0.8), LoudnessTarget::Streaming),
            (song(3, 20.0, 0.2, 0.3, 0.5), LoudnessTarget::Loud),
            (song(4, 20.0, 0.6, 0.1, 1.0), LoudnessTarget::Streaming),
            (song(5, 20.0, 0.1, 0.5, 0.2), LoudnessTarget::Streaming), // already louder than -14
        ];
        for (audio, loudness) in &songs {
            check(audio, &request(*loudness));
        }
    }

    #[test]
    fn genre_targets_differ_and_suggestion_follows_tone() {
        let dark = features::analyze(&song(6, 10.0, 0.03, 0.2, 0.3), RATE);
        let bright = features::analyze(&song(7, 10.0, 0.7, 0.2, 0.3), RATE);
        let air = |f: &Features| f.tone_db[grid_frequencies().iter().position(|&hz| hz > 10_000.0).unwrap()];
        assert!(air(&bright) > air(&dark) + 6.0);
        let suggested_bass = dark.suggested_genre.target().band_offsets_db[0];
        let bright_bass = bright.suggested_genre.target().band_offsets_db[0];
        assert!(suggested_bass >= bright_bass, "dark {:?}, bright {:?}", dark.suggested_genre, bright.suggested_genre);
    }

    #[test]
    fn eq_pulls_dark_and_bright_mixes_toward_the_target_top_end() {
        let target = Genre::Pop.target();
        let mut wanted: Vec<f64> = grid_frequencies().iter().map(|&f| target.level_db(f)).collect();
        normalize_tone(&mut wanted);
        let air = grid_frequencies().iter().position(|&hz| hz > 10_000.0).unwrap();
        for (seed, brightness) in [(8, 0.0), (9, 1.0)] {
            let features = features::analyze(&song(seed, 10.0, brightness, 0.2, 0.3), RATE);
            let (bands, _, _) = fit_eq(&features.tone_db, &target, RATE);
            let total_db_at = |hz: f32| -> f64 {
                bands.iter().map(|b| crate::equalizer::design(b, RATE).magnitude_db(hz as f64, RATE as f64)).sum()
            };
            let correction = total_db_at(10_000.0) - total_db_at(1_000.0);
            let before = wanted[air] - features.tone_db[air];
            let after = before - correction;
            assert!(after.abs() < before.abs(), "brightness {brightness}: off by {before:.1} dB, after EQ {after:.1} dB");
        }
    }
}
