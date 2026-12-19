//! Turns a reading into plain-words lines, worst first. Thresholds and sources: RESEARCH.md.

use crate::measure::Reading;
use crate::tone::{BAND_COUNT, NORMALIZATION_BAND, band_label};
use nice_plug::prelude::Enum;

/// Verdicts wait for this much non-silent audio: the genre targets were measured on 30 s clips.
pub const MIN_SECONDS: f64 = 30.0;
/// Streaming reference loudness (Spotify, YouTube, Tidal, Amazon).
const STREAMING_LUFS: f64 = -14.0;
/// Spotify raises quiet tracks only until the peak reaches this.
const SPOTIFY_HEADROOM_DBTP: f64 = -1.0;
/// True-peak ceilings: −1 dBTP, −2 dBTP for masters louder than −14 LUFS (Spotify, EBU R128); a mix
/// leaves room for mastering (convention: peaks −6…−3 dBFS).
const MASTER_CEILING_DBTP: f64 = -1.0;
const LOUD_MASTER_CEILING_DBTP: f64 = -2.0;
const MIX_CEILING_DBTP: f64 = -3.0;
const CLIP_DBTP: f64 = 0.0;
/// Ian Shepherd: at least PSR 8 in the loudest parts; SOS: a minimum PSR of 5 sounds "feeble".
const PSR_FLOOR_DB: f64 = 8.0;
const PSR_CRUSHED_DB: f64 = 6.0;
/// Brief negative correlation is normal; sustained means cancellation in mono (SOS, Logic manual).
const OUT_OF_PHASE_SHARE: f64 = 0.01;
/// Correlation 0 ≙ −3 dB in mono for equal channels.
const MONO_LOSS_LIMIT_DB: f64 = -3.0;
const BASS_CORRELATION_FLOOR: f64 = 0.5;
/// Quieter than this, a master sits below what nearly every release and service expects.
const QUIET_MASTER_LUFS: f64 = -18.0;
/// The verdict card shows ~120 characters per line at 1180 pt; lines stay under this (tested).
pub const MAX_LINE_CHARS: usize = 110;
/// Below this the gain is not worth a sentence.
const NEGLIGIBLE_DB: f64 = 0.05;

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A finished master, judged against streaming.
    Master,
    /// A mix on its way to mastering: no loudness verdict, peak headroom asked for.
    Mix,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Ok,
    /// Not a fault: listening, or how streaming will play it.
    Info,
    Check,
    /// Clips or cancels.
    Fail,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Info => "INFO",
            Self::Check => "CHECK",
            Self::Fail => "FIX",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub status: Status,
    pub text: String,
}

fn line(status: Status, text: String) -> Line {
    Line { status, text }
}

/// Tone against a genre target or a reference.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub differences_db: [f64; BAND_COUNT],
    pub tunnel_db: f64,
    /// "most Pop releases" or "the reference".
    pub against: String,
}

impl Comparison {
    pub fn outside(&self, band: usize) -> bool {
        band != NORMALIZATION_BAND && self.differences_db[band].abs() > self.tunnel_db
    }
}

/// What Spotify and YouTube do to the level (+ up, − down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamingGain {
    pub spotify_db: f64,
    pub youtube_db: f64,
}

pub fn streaming_gain(integrated_lufs: f64, true_peak_dbtp: f64) -> StreamingGain {
    let to_reference = STREAMING_LUFS - integrated_lufs;
    let spotify_db = if to_reference < 0.0 { to_reference } else { to_reference.min(SPOTIFY_HEADROOM_DBTP - true_peak_dbtp).max(0.0) };
    StreamingGain { spotify_db, youtube_db: to_reference.min(0.0) }
}

pub fn ceiling_dbtp(mode: Mode, integrated_lufs: f64) -> f64 {
    match mode {
        Mode::Mix => MIX_CEILING_DBTP,
        Mode::Master if integrated_lufs > STREAMING_LUFS => LOUD_MASTER_CEILING_DBTP,
        Mode::Master => MASTER_CEILING_DBTP,
    }
}

pub fn verdict(reading: &Reading, comparison: Option<&Comparison>, mode: Mode) -> Vec<Line> {
    if reading.seconds_heard < MIN_SECONDS {
        let heard = reading.seconds_heard.floor();
        return vec![line(Status::Info, format!("Listening: {heard:.0} of {MIN_SECONDS:.0} s. Play the whole song, loudest part included."))];
    }
    let mut problems: Vec<Line> = [true_peak(reading, mode), dynamics(reading), mono(reading), comparison.and_then(tone)].into_iter().flatten().collect();
    if mode == Mode::Master && reading.integrated_lufs < QUIET_MASTER_LUFS {
        problems.push(line(Status::Check, format!("{:.1} LUFS is quieter than most releases. {}", reading.integrated_lufs, streaming_sentence(reading))));
    }
    problems.sort_by_key(|line| std::cmp::Reverse(line.status));
    let mut lines = problems;
    if lines.is_empty() {
        let ready = match mode {
            Mode::Master => "Nothing to fix: ready for streaming.",
            Mode::Mix => "Nothing to fix: ready for mastering.",
        };
        lines.push(line(Status::Ok, ready.to_owned()));
    }
    let loudness_mentioned = lines.iter().any(|l| l.text.contains("LUFS"));
    if mode == Mode::Master && !loudness_mentioned {
        lines.push(line(Status::Info, streaming_sentence(reading)));
    }
    lines
}

fn true_peak(reading: &Reading, mode: Mode) -> Option<Line> {
    let peak = reading.true_peak_dbtp;
    let ceiling = ceiling_dbtp(mode, reading.integrated_lufs);
    if peak > CLIP_DBTP {
        return Some(line(Status::Fail, format!("True peak {peak:+.1} dBTP: it clips and will distort. Bring the peaks down to {ceiling:.0} dBTP.")));
    }
    if peak <= ceiling {
        return None;
    }
    let advice = match mode {
        Mode::Master if ceiling == LOUD_MASTER_CEILING_DBTP => format!("set the limiter ceiling to {ceiling:.0} dBTP; loud masters distort when encoded for streaming."),
        Mode::Master => format!("set the limiter ceiling to {ceiling:.0} dBTP for streaming."),
        Mode::Mix => format!("leave about {:.0} dB of room for mastering (turn the mix down, no limiter on the bus).", -ceiling),
    };
    Some(line(Status::Check, format!("True peak {peak:.1} dBTP: {advice}")))
}

fn dynamics(reading: &Reading) -> Option<Line> {
    let psr = reading.lowest_loud_psr_db?;
    if psr >= PSR_FLOOR_DB {
        return None;
    }
    let how = if psr < PSR_CRUSHED_DB { "it will sound crushed" } else { "it may sound crushed" };
    Some(line(Status::Check, format!("Peaks only {psr:.1} dB over the loudness in the loudest part (PSR): {how}. Aim for {PSR_FLOOR_DB:.0}+.")))
}

fn mono(reading: &Reading) -> Option<Line> {
    if reading.out_of_phase_share > OUT_OF_PHASE_SHARE {
        let share = 100.0 * reading.out_of_phase_share;
        return Some(line(Status::Fail, format!("Out of phase {share:.0} % of the time: parts vanish in mono. Look for a flipped polarity or an extreme widener.")));
    }
    if let Some(loss) = reading.mono_loss_db.filter(|loss| *loss < MONO_LOSS_LIMIT_DB) {
        return Some(line(Status::Check, format!("In mono it gets {:.1} dB quieter: the stereo image is very wide.", -loss)));
    }
    let bass = reading.bass_correlation.filter(|c| *c < BASS_CORRELATION_FLOOR)?;
    Some(line(Status::Check, format!("Wide bass (correlation {bass:+.2} below 120 Hz): it may thin out on mono speakers and vinyl. Make the bass mono.")))
}

fn tone(comparison: &Comparison) -> Option<Line> {
    let excess = |band: usize| comparison.differences_db[band].abs() - comparison.tunnel_db;
    let outside: Vec<usize> = (0..BAND_COUNT).filter(|&band| comparison.outside(band)).collect();
    let worst = *outside.iter().max_by(|a, b| excess(**a).total_cmp(&excess(**b)))?;
    let difference = comparison.differences_db[worst];
    let more_or_less = if difference > 0.0 { "more" } else { "less" };
    let others = match outside.len() - 1 {
        0 => String::new(),
        1 => " (and 1 more band)".to_owned(),
        n => format!(" (and {n} more bands)"),
    };
    Some(line(Status::Check, format!("{}: {:.1} dB {more_or_less} than {}{others}.", band_label(worst), difference.abs(), comparison.against)))
}

fn streaming_sentence(reading: &Reading) -> String {
    let gain = streaming_gain(reading.integrated_lufs, reading.true_peak_dbtp);
    if gain.spotify_db < -NEGLIGIBLE_DB {
        format!("Streaming: Spotify and YouTube turn it down {:.1} dB, so extra loudness buys nothing.", -gain.spotify_db)
    } else if gain.spotify_db > NEGLIGIBLE_DB {
        format!("Streaming: Spotify raises it {:.1} dB; YouTube plays it as it is.", gain.spotify_db)
    } else {
        "Streaming: Spotify and YouTube play it at its own level.".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> Reading {
        Reading {
            seconds_heard: 120.0,
            integrated_lufs: -10.0,
            true_peak_dbtp: -2.5,
            lowest_loud_psr_db: Some(9.0),
            plr_db: Some(7.5),
            mono_loss_db: Some(-1.0),
            bass_correlation: Some(0.9),
            ..Reading::default()
        }
    }

    fn flat() -> Comparison {
        Comparison { differences_db: [0.5, -1.0, 0.0, 0.0, 1.0, -2.0], tunnel_db: 3.5, against: "most Pop releases".to_owned() }
    }

    #[test]
    fn waits_for_thirty_seconds() {
        let lines = verdict(&Reading { seconds_heard: 12.4, ..healthy() }, None, Mode::Master);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.starts_with("Listening: 12 of 30 s"), "{}", lines[0].text);
    }

    #[test]
    fn a_healthy_master_has_nothing_to_fix_and_says_how_streaming_plays_it() {
        let lines = verdict(&healthy(), Some(&flat()), Mode::Master);
        assert_eq!(lines[0], line(Status::Ok, "Nothing to fix: ready for streaming.".to_owned()));
        assert_eq!(lines[1].text, "Streaming: Spotify and YouTube turn it down 4.0 dB, so extra loudness buys nothing.");
    }

    #[test]
    fn problems_come_worst_first() {
        let reading = Reading { true_peak_dbtp: 0.4, lowest_loud_psr_db: Some(6.8), out_of_phase_share: 0.04, ..healthy() };
        let comparison = Comparison { differences_db: [0.0, 5.2, -4.4, 0.0, 0.0, 0.0], ..flat() };
        let lines = verdict(&reading, Some(&comparison), Mode::Master);
        let statuses: Vec<Status> = lines.iter().map(|l| l.status).collect();
        assert_eq!(statuses, [Status::Fail, Status::Fail, Status::Check, Status::Check, Status::Info]);
        assert!(lines[0].text.starts_with("True peak +0.4 dBTP: it clips"), "{}", lines[0].text);
        assert!(lines[1].text.starts_with("Out of phase 4 %"), "{}", lines[1].text);
        assert!(lines[2].text.contains("6.8 dB") && lines[2].text.contains("may sound crushed"), "{}", lines[2].text);
        assert!(lines.iter().all(|l| l.text.chars().count() <= MAX_LINE_CHARS), "{lines:#?}");
        assert_eq!(lines[3].text, "Bass (60–150 Hz): 5.2 dB more than most Pop releases (and 1 more band).");
    }

    #[test]
    fn a_loud_master_needs_minus_two_dbtp_and_a_quiet_one_minus_one() {
        let loud = verdict(&Reading { true_peak_dbtp: -1.5, ..healthy() }, None, Mode::Master);
        assert!(loud[0].text.contains("-2 dBTP"), "{}", loud[0].text);
        let quiet = Reading { integrated_lufs: -15.0, true_peak_dbtp: -1.5, ..healthy() };
        assert_eq!(verdict(&quiet, None, Mode::Master)[0].status, Status::Ok);
    }

    #[test]
    fn a_mix_is_asked_for_headroom_and_never_for_loudness() {
        let lines = verdict(&Reading { true_peak_dbtp: -1.2, integrated_lufs: -22.0, ..healthy() }, None, Mode::Mix);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.contains("leave about 3 dB of room for mastering"), "{}", lines[0].text);
    }

    #[test]
    fn crushed_wide_and_wide_bass_each_get_their_words() {
        let crushed = verdict(&Reading { lowest_loud_psr_db: Some(5.1), ..healthy() }, None, Mode::Master);
        assert!(crushed[0].text.contains("will sound crushed"));
        let wide = verdict(&Reading { mono_loss_db: Some(-4.2), ..healthy() }, None, Mode::Master);
        assert!(wide[0].text.starts_with("In mono it gets 4.2 dB quieter"));
        let bass = verdict(&Reading { bass_correlation: Some(0.21), ..healthy() }, None, Mode::Master);
        assert!(bass[0].text.starts_with("Wide bass (correlation +0.21"));
    }

    #[test]
    fn a_quiet_master_is_flagged_once_with_the_streaming_gain() {
        let lines = verdict(&Reading { integrated_lufs: -19.5, true_peak_dbtp: -3.0, ..healthy() }, None, Mode::Master);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "-19.5 LUFS is quieter than most releases. Streaming: Spotify raises it 2.0 dB; YouTube plays it as it is.");
    }

    /// Every kind of line with the longest numbers and names fits the verdict card (BODY at 1180 pt
    /// leaves ~120 characters).
    #[test]
    fn worst_case_lines_fit_the_card() {
        let worst = Reading { integrated_lufs: -69.9, true_peak_dbtp: -1.9, lowest_loud_psr_db: Some(-10.9), out_of_phase_share: 1.0, ..healthy() };
        let long_name = Comparison { differences_db: [-10.0, -10.0, -10.0, 0.0, -10.0, -10.0], tunnel_db: 3.5, against: "most Alternative rock / pop releases".to_owned() };
        let mut lines = verdict(&worst, Some(&long_name), Mode::Master);
        lines.extend(verdict(&Reading { true_peak_dbtp: -1.9, integrated_lufs: -12.0, ..worst }, None, Mode::Mix));
        lines.extend(verdict(&Reading { true_peak_dbtp: -1.9, mono_loss_db: Some(-69.9), ..healthy() }, None, Mode::Master));
        lines.extend(verdict(&Reading { bass_correlation: Some(-1.0), ..healthy() }, None, Mode::Master));
        lines.extend(verdict(&Reading { integrated_lufs: -19.5, true_peak_dbtp: -3.0, ..healthy() }, None, Mode::Master));
        for line in &lines {
            assert!(line.text.chars().count() <= MAX_LINE_CHARS, "{} chars: {}", line.text.chars().count(), line.text);
        }
    }

    #[test]
    fn streaming_gain_follows_spotify_and_youtube_rules() {
        assert_eq!(streaming_gain(-9.0, -1.0), StreamingGain { spotify_db: -5.0, youtube_db: -5.0 });
        // Quiet with room: raised all the way. Quiet with hot peaks: only to −1 dBTP.
        assert_eq!(streaming_gain(-16.0, -6.0), StreamingGain { spotify_db: 2.0, youtube_db: 0.0 });
        assert_eq!(streaming_gain(-16.0, -1.5), StreamingGain { spotify_db: 0.5, youtube_db: 0.0 });
        assert_eq!(streaming_gain(-16.0, -0.5), StreamingGain { spotify_db: 0.0, youtube_db: 0.0 });
    }
}
