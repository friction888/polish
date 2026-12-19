//! Polish's 14 genre targets: original parametric curves, no third-party data.
//!
//! Tone, tunnel, low-band crest and width are medians measured on 50 commercial releases per genre: streaming
//! 30 s previews of current genre playlists (2026-11-04, `tools/calibration_2026-11-04_previews.jsonl`),
//! measured with `tools/calibrate_targets.py`; the tilt is folded into the band offsets. Loudness, character,
//! mono-bass and ratio are design choices.
//!
//! ponytail: previews are MP3 128k clips, usually the chorus. Re-encoding a test set at 128k moved the
//! offsets by at most 0.5 dB, but the clip's loudness and crest lean towards the loud part of a song.
//! Upgrade path: rerun the script on full-length lossless references (CD/FLAC).

use crate::maximizer::Character;

/// Polish's tonal bands: Sub 30–60, Low 60–150, Low-mid 150–500, Mid 500–2k, Presence 2–6k, Air 6–16k Hz.
pub const BAND_EDGES_HZ: [(f64, f64); 6] = [
    (30.0, 60.0),
    (60.0, 150.0),
    (150.0, 500.0),
    (500.0, 2_000.0),
    (2_000.0, 6_000.0),
    (6_000.0, 16_000.0),
];
const PINK_SLOPE_DB_PER_OCTAVE: f64 = -3.0;
const REFERENCE_HZ: f64 = 1_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoudnessTarget {
    /// -14 LUFS, -1 dBTP.
    Streaming,
    /// -8 LUFS, -2 dBTP.
    Loud,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Genre {
    Pop,
    Electronic,
    HipHop,
    Rock,
    Metal,
    Grunge,
    AlternativeRock,
    IndieRock,
    IndiePop,
    FolkRock,
    Country,
    Acoustic,
    Jazz,
    SingerSongwriter,
}

pub const ALL_GENRES: [Genre; 14] = [
    Genre::Pop,
    Genre::Electronic,
    Genre::HipHop,
    Genre::Rock,
    Genre::Metal,
    Genre::Grunge,
    Genre::AlternativeRock,
    Genre::IndieRock,
    Genre::IndiePop,
    Genre::FolkRock,
    Genre::Country,
    Genre::Acoustic,
    Genre::Jazz,
    Genre::SingerSongwriter,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GenreTarget {
    pub name: &'static str,
    /// Extra slope on top of pink noise, dB per octave around 1 kHz.
    pub tilt_db_per_octave: f64,
    /// Offsets for Sub, Low, Low-mid, Mid, Presence, Air.
    pub band_offsets_db: [f64; 6],
    /// Half-width of the acceptable range around the curve.
    pub tunnel_db: f64,
    /// Low-band crest factor range considered healthy (dB).
    pub low_crest_db: (f64, f64),
    /// Side-to-mid energy above 300 Hz.
    pub side_to_mid_db: f64,
    pub mono_below_hz: f32,
    pub loudness: LoudnessTarget,
    pub character: Character,
    /// Multiband ratio when dynamics control is needed.
    pub dynamics_ratio: f32,
}

impl Genre {
    pub fn target(self) -> GenreTarget {
        use Character::{Punchy, Transparent, Warm};
        use LoudnessTarget::{Loud, Streaming};
        let t = |name, tilt, offsets, tunnel, crest, side, mono, loudness, character, ratio| GenreTarget {
            name,
            tilt_db_per_octave: tilt,
            band_offsets_db: offsets,
            tunnel_db: tunnel,
            low_crest_db: crest,
            side_to_mid_db: side,
            mono_below_hz: mono,
            loudness,
            character,
            dynamics_ratio: ratio,
        };
        match self {
            Self::Pop => t("Pop", 0.0, [-0.5, 4.0, 0.0, 0.0, -6.0, -11.5], 3.5, (11.0, 13.0), -6.0, 120.0, Streaming, Transparent, 2.0),
            Self::Electronic => t("Electronic / EDM", 0.0, [2.5, 4.5, 0.5, 0.0, -4.0, -7.0], 3.5, (10.0, 12.0), -5.0, 150.0, Loud, Punchy, 2.5),
            Self::HipHop => t("Hip-hop / Trap", 0.0, [5.0, 3.5, 1.0, 0.0, -5.0, -8.5], 4.0, (11.0, 13.0), -11.0, 150.0, Loud, Punchy, 2.5),
            Self::Rock => t("Rock", 0.0, [-0.5, 4.0, 0.0, 0.0, -5.0, -10.5], 3.5, (11.0, 13.0), -5.0, 120.0, Streaming, Transparent, 2.0),
            Self::Metal => t("Metal", 0.0, [-0.5, 5.5, -1.0, 0.0, -1.5, -10.0], 3.5, (11.0, 12.0), -4.0, 120.0, Loud, Punchy, 2.5),
            Self::Grunge => t("Grunge", 0.0, [-5.0, 5.5, 0.0, 0.0, -2.0, -10.0], 3.5, (12.0, 14.0), -5.0, 120.0, Streaming, Warm, 2.0),
            Self::AlternativeRock => t("Alternative rock / pop", 0.0, [-5.0, 5.0, 1.0, 0.0, -3.5, -10.5], 4.0, (12.0, 14.0), -8.0, 120.0, Streaming, Transparent, 2.0),
            Self::IndieRock => t("Indie rock", 0.0, [-7.0, 4.5, 0.0, 0.0, -3.5, -12.5], 4.0, (12.0, 14.0), -7.0, 100.0, Streaming, Warm, 1.5),
            Self::IndiePop => t("Indie pop", 0.0, [-1.0, 7.5, 4.0, 0.0, -5.5, -13.0], 4.0, (11.0, 13.0), -6.0, 100.0, Streaming, Transparent, 2.0),
            Self::FolkRock => t("Folk rock", 0.0, [-4.5, 4.5, 3.0, 0.0, -7.0, -14.5], 4.0, (12.0, 14.0), -6.0, 100.0, Streaming, Warm, 1.5),
            Self::Country => t("Country", 0.0, [-5.0, 2.0, 1.0, 0.0, -5.0, -12.5], 4.0, (13.0, 14.0), -8.0, 120.0, Streaming, Transparent, 2.0),
            Self::Acoustic => t("Acoustic", 0.0, [-5.5, 4.0, 5.0, 0.0, -8.5, -14.5], 4.0, (11.0, 13.0), -7.0, 80.0, Streaming, Transparent, 1.5),
            Self::Jazz => t("Jazz", 0.0, [-9.0, 7.0, 3.5, 0.0, -10.5, -17.5], 4.0, (12.0, 15.0), -7.0, 80.0, Streaming, Transparent, 1.5),
            Self::SingerSongwriter => t("Singer-songwriter", 0.0, [-6.5, 5.5, 6.5, 0.0, -7.5, -15.5], 4.0, (12.0, 14.0), -7.0, 100.0, Streaming, Transparent, 1.5),
        }
    }
}

impl LoudnessTarget {
    pub fn lufs(self) -> f64 {
        match self {
            Self::Streaming => -14.0,
            Self::Loud => -8.0,
        }
    }

    /// Spotify asks for -2 dBTP when a master is louder than -14 LUFS.
    pub fn ceiling_dbtp(self) -> f64 {
        match self {
            Self::Streaming => -1.0,
            Self::Loud => -2.0,
        }
    }
}

fn band_centres() -> [f64; 6] {
    BAND_EDGES_HZ.map(|(low, high)| (low * high).sqrt())
}

/// Raised-cosine weights on a log-frequency axis; neighbours sum to 1.
pub fn band_weights(frequency_hz: f64) -> [f64; 6] {
    let centres = band_centres();
    let mut weights = [0.0; 6];
    if frequency_hz <= centres[0] {
        weights[0] = 1.0;
    } else if frequency_hz >= centres[5] {
        weights[5] = 1.0;
    } else {
        let band = (0..5).find(|&b| frequency_hz < centres[b + 1]).expect("between first and last centre");
        let position = (frequency_hz / centres[band]).ln() / (centres[band + 1] / centres[band]).ln();
        let lower = 0.5 + 0.5 * (std::f64::consts::PI * position).cos();
        weights[band] = lower;
        weights[band + 1] = 1.0 - lower;
    }
    weights
}

impl GenreTarget {
    /// Target level in dB (relative; compare after normalising 500 Hz–2 kHz to 0 dB).
    pub fn level_db(&self, frequency_hz: f64) -> f64 {
        let octaves = (frequency_hz / REFERENCE_HZ).log2();
        let offset: f64 = band_weights(frequency_hz).iter().zip(&self.band_offsets_db).map(|(w, o)| w * o).sum();
        (PINK_SLOPE_DB_PER_OCTAVE + self.tilt_db_per_octave) * octaves + offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_sum_to_one_everywhere() {
        for frequency in [20.0, 42.0, 100.0, 700.0, 3_000.0, 12_000.0, 20_000.0] {
            let sum: f64 = band_weights(frequency).iter().sum();
            assert!((sum - 1.0).abs() < 1e-12, "{frequency} Hz");
        }
    }

    #[test]
    fn a_target_without_offsets_slopes_like_pink_noise_plus_tilt() {
        let flat = GenreTarget { band_offsets_db: [0.0; 6], tilt_db_per_octave: 0.0, ..Genre::Pop.target() };
        let drop = flat.level_db(1_000.0) - flat.level_db(2_000.0);
        assert!((drop - 3.0).abs() < 1e-9, "drop {drop}");
        let tilted = GenreTarget { tilt_db_per_octave: -1.0, ..flat };
        let drop = tilted.level_db(1_000.0) - tilted.level_db(2_000.0);
        assert!((drop - 4.0).abs() < 1e-9, "drop {drop}");
    }

    #[test]
    fn measured_genres_are_darker_than_pink_up_top() {
        for genre in ALL_GENRES {
            let air = genre.target().band_offsets_db[5];
            assert!(air < 0.0, "{genre:?} air {air}");
        }
    }
}
