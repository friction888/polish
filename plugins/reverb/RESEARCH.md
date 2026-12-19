# Polish Reverb — research summary (build spec)

Raw notes and sources: `research_notes/Polish Reverb/reverb_design_and_sources.md`.

## Engine (Jot & Chaigne 1991; Välimäki et al. 2012; Dattorro 1997)
- Mono sum → **pre-delay** (0–250 ms, cubic-interpolated, smoothed) → **input diffusion**: 4 allpasses,
  Dattorro's lengths 142/107/379/277 samples @ 29 761 Hz (4.77/3.60/12.73/9.31 ms), gains 0.75, 0.75,
  0.625, 0.625 → **16-line FDN**, Hadamard matrix ×¼ (unitary), input signs alternating.
- **Early reflections** (Room, Hall; Moorer 1979): 12 taps per channel from the pre-delayed signal,
  times spread over the ER window and scaled by Size, gains following the RT60 decay; Plate has none
  (Dattorro: plates have no discrete reflections).
- **Delay lengths at Size 50 % (scale 1.0; Size 0–100 % → ×0.5–×1.5)**, geometric spread over 16 lines:
  | Space | Lines | Σ lengths | Smooth (Σ ≥ 0.15·T60) up to | ER window |
  |---|---|---|---|---|
  | Room | 8–30 ms | ≈ 0.26 s | 1.7 s | 3–35 ms |
  | Plate | 10–40 ms | ≈ 0.33 s | 2.2 s (+ diffusion) | none |
  | Hall | 25–90 ms | ≈ 0.80 s | 5.3 s | 8–90 ms |
  Room lines ≈ the mean free path of 50–300 m³ rooms (4V/S, 3–6 m ≈ 9–18 ms); Hall lines that of
  10–20 k m³ halls (≈ 35 ms). ER windows end near the mixing time (Hidaka: 0.08·RT; Lindau 2012).
- **Decay**: per line gain g = 10^(−3·m/(T60·fs)) (Jot) — the T60 setting is exact by design.
- **Damping**: per-line first-order shelf, DC gain from T60, high gain from T60_high = T60 × (1 − 0.9·Damping),
  transition 3 kHz. Halls measure HF RT ≈ 0.7–0.85 × mid (Beranek) → Hall default Damping 0.3 (ratio 0.73).
- **Modulation** (not a control): each line's length moves ±0.27 ms (Dattorro's 8 samples @ 29.7 kHz) at
  0.3–1.1 Hz, spread per line → ≤ 3 cents of detune, below pitch JND; breaks up metallic modes.
- **Level**: FDN input × √(1 − ḡ²) (ḡ = mean loop gain) so the wet white-noise power gain ≈ 1 at any decay;
  then Mix (equal-power, dry = cos(mix·π/2), wet = sin(mix·π/2)) is the reverb level: 20 % ≈ −10 dB wet.
- **Tone on the wet signal**: low cut 2nd-order HP 20–1000 Hz (default 150), high cut 2nd-order LP
  1–20 kHz (default 8 kHz); practice ranges 100–300 Hz / 6–10 kHz keep the tail off the low end and
  sibilance.
- **Width** on the wet signal: M/S, side × Width (0–100 %, default 100 %).
- **Latency**: 0 samples.

## Ranges and defaults
| Parameter | Range | Default | Source |
|---|---|---|---|
| Space | Room / Plate / Hall | Hall | FAMILY_PLAN |
| Pre-delay | 0–250 ms | 20 ms | Beranek ITDG ≲ 20 ms |
| Decay (T60) | 0.2–12 s | 1.8 s | Beranek 1.8–2.1 s best halls; EMT 140 ≤ 5.5 s; churches ≤ 8 s |
| Damping | 0–100 % | 30 % | hall HF RT ≈ 0.7–0.85 × mid |
| Size | 0–100 % | 50 % | — (scales lengths, not decay) |
| Low cut | 20–1000 Hz | 150 Hz | practice 100–300 Hz |
| High cut | 1–20 kHz | 8 kHz | practice 6–10 kHz |
| Width | 0–100 % | 100 % | — |
| Mix | 0–100 % | 20 % | De Man 2017: excess reverb hurts more → low side; checked by C50 |

## "Too much reverb" readout
C50 = 10·log10(E(0–50 ms)/E(50 ms–∞)) of the plugin's own impulse response (dry + wet) at the current
settings, per channel, in the 500 Hz and 1 kHz octaves averaged (ISO 3382-1 "C50,mid"), measured off the
audio thread. Broadband C50 of a click is useless here: the dry click's 8–24 kHz energy, which the
reverb's high cut removes, would read +8 dB "clearer" than any music sounds. Bands:
| C50 | Verdict | Why |
|---|---|---|
| ≥ +10 dB | subtle | reverb < 10 % of the energy |
| +3…+10 dB | clear | ≥ 1 C80 JND (≈ 3 dB, Vigeant 2015) above the boundary |
| 0…+3 dB | spacious | at the D50 = 50 % speech boundary (Thiele, ISO 3382-1) |
| < 0 dB | washed out | less than half the energy arrives in the first 50 ms |
On a send (Mix 100 %) there is no dry signal, so the readout reads low; the send level sets the amount.

## Measured (2026-11-09, 48 kHz)
`cargo test -p polish-reverb --release -- --ignored --nocapture print_presets`. T30,mid = average of the
500 Hz and 1 kHz octave T30s of the wet signal; the damping shelf (3 kHz) starts to bite at 1 kHz, which is
why damped presets read a few % under their setting.
| Preset | Space | Decay set | T30,mid | Pre-delay | Mix | C50 target | 
|---|---|---|---|---|---|---|
| Vocal plate | Plate | 1.60 s | 1.55 s | 30 ms | 30 % | +6 |
| Ballad hall | Hall | 2.20 s | 2.14 s | 40 ms | 28 % | +6 |
| Vocal room | Room | 0.60 s | 0.57 s | 10 ms | 34 % | +6 |
| Snare plate | Plate | 1.20 s | 1.18 s | 5 ms | 32 % | +6 |
| Drum room | Room | 0.50 s | 0.49 s | 0 ms | 37 % | +6 |
| Big drum hall | Hall | 1.80 s | 1.76 s | 10 ms | 30 % | +6 |
| Guitar room | Room | 0.80 s | 0.80 s | 15 ms | 32 % | +6 |
| Ambient guitar | Hall | 3.50 s | 3.39 s | 25 ms | 42 % | +2 |
| Concert hall | Hall | 2.00 s | 1.97 s | 20 ms | 42 % | +2 |
| Chamber hall | Hall | 1.50 s | 1.43 s | 15 ms | 29 % | +6 |
| Long plate | Plate | 3.00 s | 2.96 s | 20 ms | 43 % | +2 |
| Mix glue room | Room | 0.40 s | 0.37 s | 0 ms | 21 % | +12 |
| Mix ambience | Hall | 1.20 s | 1.13 s | 10 ms | 16 % | +12 |
| Cathedral | Hall | 6.00 s | 5.58 s | 40 ms | 41 % | +2 |
Every preset lands within 1 dB (one JND) of its C50 target (test). Defaults read C50 +9.5 dB ("clear").
Undamped broadband T30 is within ±10 % of the setting for every space at 0.5, 1.8 and 4 s (test); at
Damping 50 % the 8 kHz T30 is within 15 % of Decay × (1 − 0.9·Damping). Wet white-noise power stays within
±3 dB from 0.3 to 10 s. Decay 12 s, Size 100 %, 5 s of full-scale noise: finite, peak < 8 over 30 s.
Mix needed for "clear" (+6 dB) is ~30 % in every space; "spacious" (+2 dB) ~42 %.
