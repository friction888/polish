# Polish EQ — research summary (build input)

Notes and sources: `research_notes/Polish EQ/mixing_eq_research.md`. L = literature, I = inference,
P = project measurement/test. Researched 2026-11-04.

## Audibility (sets step sizes and the assistant's floor)
| Fact | Value | Src |
|---|---|---|
| Narrow peak audible | 1–2 dB (pink noise Q 1 at 5 kHz ~0.25 dB, music ~0.75–1 dB) | L Toole & Olive 1988 (secondary), TUNING_RESEARCH |
| Notch/dip audible | 7–10 dB; dips much harder to hear than peaks | L Bücklein 1981 |
| Octave-band gain JND (speech noise) | ≈ 3 dB | L Caswell-Midwinter & Whitmer |
| Two-octave band JND (music) | 3.5–7.3 dB median | L GMS Z. Audiol. |
| JND vs Q | no study found | gap |
→ Gain step 0.1 dB; the assistant never suggests a move < 1 dB (`MIN_SUGGESTION_DB`).

## Resonances (assistant)
| Rule | Value | Src |
|---|---|---|
| Detector | long-term spectrum minus 1/3-octave smoothed envelope ("prominence") | L Grachten 2019, Polish Mastering |
| Threshold | prominence ≥ 6 dB | P Mastering resonance tamer default |
| Persistence | prominent in ≥ 50 % of frames (fixed resonance, not a melody note) | I |
| Cut | 0.19 × prominence → but ≥ 1 dB, ≤ 6 dB | L Grachten: engineers' median attenuation factor 0.188; cap TUNING_RESEARCH |
| Q | centre / width where prominence ≥ half its peak, clamped 2–12 | I |
| Count / spacing | ≤ 6, ≥ 1/3 octave apart | I (Mastering: bells ≥ ½ oct apart for broad moves) |
| Range | 40 Hz–16 kHz | I |

## Masking with the sidechain track (assistant)
| Rule | Value | Src |
|---|---|---|
| Measure | 1/3-octave band levels of this track vs the external track | L Hafezi & Reiss 2015 (simplified masking), Wichern 2016 |
| Essential bands of the other track | its 3 loudest bands | I (Hafezi & Reiss rank bands by level) |
| Clash | this track ≥ other − 6 dB in an essential band | I |
| Cut on this track | (this − (other − 6)), ≥ 1 dB, ≤ 3 dB, Q 1.4 (≈ 1 octave) | I |
EQ is used to reduce masking between tracks (L Pestana & Reiss 2014). Objective masking measures fit
perception poorly (L Hafezi & Reiss), so suggestions are shown, never auto-applied.

## Phase
| Fact | Value | Src |
|---|---|---|
| Backward (pre-) masking | ~15–20 ms; forward ~100 ms → pre-echo more audible | L secondary |
| All-pass ringing audible (impulses) | decay τ > 0.8 ms (group delay 1.6 ms); masked on music | L Møller 2007 |
| Bell ringing time constant | ≈ Q / (π f): Q 4 @ 60 Hz ≈ 21 ms | I |
→ Default **zero latency** (minimum phase). Linear phase: 16384 taps ≤ 50 kHz (32768 ≤ 100 kHz, 65536
above), 2.9 Hz bins at 48 kHz so 20 Hz bands are resolved; latency = taps/2 (171 ms at 48 kHz), reported.

## Per-instrument (presets are starting points only)
| Fact | Src |
|---|---|
| Engineers cut low energy on every track, snare most; brighten all but kick and bass | L De Man et al. ISMIR 2014 |
| No band is consistently boosted/cut per instrument across songs; strong per-song agreement on anomalies | L De Man 2014 |
| HPF on tracks without significant LF content | L Pestana & Reiss 2014 |
| Lowest fundamentals: bass E1 41.2, guitar/male voice E2 82.4, female voice F3 174.6, snare ~150 Hz | physics / I |
→ Preset HPF corner = ⅔ × lowest fundamental at 12 dB/oct (Butterworth: −0.8 dB at the fundamental).
No preset boosts; vocal presets add a dynamic de-ess band at 6.5 kHz (sibilant /s/ energy 4–10 kHz, I),
range −6 dB (≤ Mastering's 6 dB resonance cap).

## Graphic EQ (31 bands)
| Fact | Value | Src |
|---|---|---|
| Bands | 31 third-octave centres 1 kHz · 2^(k/3), ≈ 20 Hz–20 kHz (ISO 266 labels) | L Liski & Välimäki 2017 |
| Band filter | one second-order bell per band | L (paper: Orfanidis section; Polish: RBJ bell) |
| Overlap | each bell at c = 0.4 of its dB gain at the neighbouring centres (0.38–0.40 works) | L |
| Gain solve | least squares over 61 points (centres + geometric means, midpoints = mean of neighbours), prototype 17 dB, one iteration | L |
| Range / accuracy | sliders ±12 dB; error < 1 dB at the centres (paper 0.41 dB zigzag, 0.98 dB hard case) | L; P `graphic::tests` passes < 1 dB at 44.1/48/96 kHz |
Q per band is fitted to the c = 0.4 rule on the digital filter (lower neighbour), which replaces the paper's
hand-tuned top bands.

## Dynamic bands
Detector = band-pass at the band's frequency and Q on the band's channel; Giannoulis/Massberg/Reiss gain
computer from `polish-dsp` (6 dB knee), fixed 4:1, attack 5 ms / release 100 ms (Mastering's dynamic EQ
values), result clamped to the band's range. Range < 0 cuts when loud, > 0 boosts when loud.

## Open questions
JND vs Q; persistence 50 %; Q clamp 2–12. Masking 6 dB / 3 dB and the 0.19 cut factor accepted by the
user on 2026-11-04.
