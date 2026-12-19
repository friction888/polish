# Polish Analyzer — research summary

Dense build input. Raw notes and every link: `research_notes/Analyzer/analyzer_research.md`; loudness,
stereo and tone groundwork from Mastering: `research_notes/Mastering module tuning evidence/`.
The Analyzer passes audio through unchanged and says, in plain words, whether a mix or master is where it
should be.

## Readouts, what they mean, thresholds

Verdict words: **OK** (fine, mint), **INFO** (streaming, listening), **CHECK** (WARN amber, worth a look),
**FIX** (OVER red: clips or cancels in mono). A stereo 1 kHz sine reads its peak level in LUFS, so its PSR
is 0 dB, not the 3 dB of its crest factor (tested).
Verdicts appear after 30 s of non-silent audio (the genre targets were measured on 30 s clips).

| Readout | How it is measured | OK | CHECK | Source |
|---|---|---|---|---|
| Integrated loudness | BS.1770 gated, `polish_dsp::loudness` | — (info) | Master: < −18 LUFS ("quieter than most releases") | Platforms −14/−16; genre medians −7.2…−12.6 (Polish calibration) |
| Streaming gain | Spotify/YouTube −14: down by I + 14; up by min(−14 − I, −1 − TP) on Spotify, never up on YouTube | — (info) | — | Spotify for Artists; YouTube turns down only |
| True peak | 4× oversampled, max since reset | Master ≤ −1.0 dBTP (≤ −2.0 when I > −14); Mix ≤ −3.0 | above those | Spotify, EBU R128; mix headroom is convention (LANDR, iZotope) |
| — over 0 dBTP | | | **CLIPS** | — |
| PSR (live) | true peak over the last 3 s − short-term loudness | ≥ 8 dB | < 8 | Shepherd (min PSR ~8 in the loudest parts) |
| Lowest loud PSR | lowest PSR while short-term loudness is within 3 LU of its maximum | ≥ 8 | 6…8 CHECK "may sound crushed", < 6 CHECK "will sound crushed" | Shepherd; SOS: min PSR 5 sounds "feeble" |
| PLR | max true peak − integrated | — (info) | — | MeterPlugs definition |
| LRA | Tech 3342 | — (info only) | — | does not detect over-limiting (Deruty & Tardieu 2014); pop/rock 5–7 LU |
| Correlation (live) | 300 ms, `imager::CorrelationMeter` | ≥ 0 | < 0 shown red | SOS, Vienna Suite, Logic: 0…+1 mono-compatible |
| Out-of-phase time | share of non-silent 100 ms blocks whose 300 ms correlation is < 0 | ≤ 1 % | > 1 % **FIX** | "brief dips OK, sustained = cancellation" (SOS) |
| Mono loss | K-weighted loudness of (L+R)/2 on both speakers − stereo loudness | ≥ −3 LU | < −3 LU (= correlation < 0 for equal channels) | physics: 10·log10((1+r)/2) |
| Bass width | correlation of L/R low-passed at 120 Hz, energy-weighted | ≥ +0.5 | < +0.5 while bass is within 20 dB of the mid band | mono bass < 100–150 Hz (vinyl, club subs); genre mono-below 80–150 Hz |
| Width | side/mid energy above 300 Hz vs genre median | — (info: narrower / like / wider at ±3 dB) | — | Polish calibration medians −4…−11 dB; De Man 2014 mixes ≈ −10 dB |
| Tone per band | mean of (measured − target) over the band's grid points | \|d\| ≤ tunnel (3.5–4 dB) | beyond the tunnel | tunnel = half the P10–P90 spread of 50 releases per genre (`tools/calibrate_targets.py`) |

## Tone measurement (must match the calibration)
Exactly `polish_dsp::assistant::features`: mid (L+R)/2, Hann 16384, hop 8192, average power per bin,
mean over ±1/6 octave on `grid_frequencies()` (120 points, 20 Hz–20 kHz), subtract the 500 Hz–2 kHz mean.
Target curve `GenreTarget::level_db` normalised the same way. Bands = `targets::BAND_EDGES_HZ`
(Sub 30–60, Low 60–150, Low-mid 150–500, Mid 500–2k, Presence 2–6k, Air 6–16k). Mid is the
normalisation band, so it is always ~0; judge the other five.
The Analyzer accumulates the power sum incrementally (a song is too long to buffer), which gives the
same result as `features::analyze` on the same audio: tested.

## Genre
Auto = the target nearest to the measured tone (squared distance 40 Hz–16 kHz, as `features::nearest_genre`),
shown as "sounds closest to Indie rock". Or the user picks one of the 14. Auto is a hint, not a classifier
(iZotope: genre labels matter less than expected).

## Reference track
Optional: one entry from Mastering's reference library (`~/.local/share/polish/references`). Its mid
spectrum is resampled to the grid and normalised the same way; the tunnel is the chosen genre's (one song
has no spread). Loudness and true peak come from the entry.

## Order of the verdict (worst first, at most 5 lines)
1. True peak (CLIPS / CHECK). 2. Lowest loud PSR. 3. Mono (out-of-phase time, mono loss, bass width).
4. Tone: one line for the worst band, plus "and N more". 5. Loudness: streaming gain sentence (info).
When everything is OK: one line "Nothing to fix: ready for streaming" (Master) / "Ready for mastering" (Mix).

## Gaps
PSR 8 and correlation 0 are practitioner conventions, not standards. Genre loudness medians come from
chorus-heavy previews (lean ~1–2 LU loud), so they are context, not targets. Width has no measured spread.
