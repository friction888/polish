# Polish Modulation — research summary (build spec)

Raw notes: `research_notes/Modulation/` (`chorus_and_pitch.md`, `flanger.md`, `phaser.md`, two probe scripts).
Tags: **paper** (peer-reviewed or a published design paper), **spec** (manufacturer / circuit data),
**figure** (read off a published plot), **secondary** (manual, review, lecture), **derived** (math from a
paper), **measured** (a probe script or a test in this crate), **choice** (no source; an open question).

## Chain
Input → Phaser → Flanger → Chorus → Output gain → level-matched bypass. Each module has an On switch;
Chorus on, the others off by default. All three are dry/wet blends of the input with a modulated copy, so
their order only matters when two are on (choice; no study found).

## The one formula: pitch wobble
A delay that moves changes pitch: ratio = 1 − dD/dt (Dattorro 1997 §4.4.2, paper). For D(t) = D₀ + A·sin(2πft)
the peak is 1 ± 2πfA, so **wobble (cents) = 1200·log₂(1 + 2πfA)**: it depends on rate × depth only, not on
the centre delay (derived). A phaser moves the phase too: wobble = max |dφ/dt| / (2πf) over one LFO cycle at
the listening frequency (derived; computed numerically in `probe_wobble_and_mono.py`).

| f \ A | 0.5 ms | 1 ms | 2 ms | 5 ms |
|---|---|---|---|---|
| 0.15 Hz | 0.8 ¢ | 1.6 ¢ | 3.3 ¢ | 8.1 ¢ |
| 0.5 Hz | 2.7 ¢ | 5.4 ¢ | 10.8 ¢ | 27 ¢ |
| 1 Hz | 5.4 ¢ | 10.8 ¢ | 21.6 ¢ | 54 ¢ |
| 5 Hz | 27 ¢ | 54 ¢ | 106 ¢ | 253 ¢ |

Reference points:
- Dattorro's white chorus (7.94 ms at 0.15 Hz) wobbles ±13 ¢ (paper, derived).
- Doubling detune in practice 5–10 ¢; Eventide's vocal spread ±9 ¢ (secondary).
- Listeners' mistuning thresholds 10–40 ¢; singers judged in tune at 20–25 ¢ off (secondary, unverified).
- Singer vibrato ±100–138 ¢ at 5–7 Hz (Sundberg, Prame; secondary): a deliberate pitch effect.
- FM can't be told from AM above ≈ 5 Hz (Demany 1998, secondary): fast wobble reads as shimmer, not pitch.

**Wobble bands (choice, built from the points above; Pierre decides):** subtle < 5 ¢ · clear 5–15 ¢ ·
wide 15–25 ¢ · seasick > 25 ¢ (at rates under 5 Hz; above 5 Hz it reads as vibrato/shimmer and the
verdict says "vibrato").

**Default rule (choice):** every module's default wobbles **±8 ¢** at 440 Hz, the middle of the 5–10 ¢
doubling range and under the 10 ¢ mistuning floor. Rates come from the units; depth is solved from the rate.

## Chorus
One modulated voice per channel (sine LFO, Dattorro: a triangle gives piecewise-constant pitch). Right
channel's LFO runs `Spread` degrees after the left (Dattorro uses 90°, quadrature).
| Parameter | Range | Default | Why |
|---|---|---|---|
| Rate | 0.05–10 Hz | 0.5 Hz | Juno-60 mode I ≈ 0.5 Hz (secondary); BBD chorus LFOs 0.1–10 Hz (Electric Druid, secondary) |
| Delay (centre) | 3–30 ms | 7 ms | Dattorro chorus 1–30 ms, nominal 5; stays ≥ 5 ms to avoid flanging (paper); DOD FX-60 5–8 ms, Maxon CS-9 3.2–8.5 ms (secondary) |
| Depth (peak) | 0–8 ms | 1.47 ms | solved for ±8 ¢ at 0.5 Hz; sweep 5.5–8.5 ms |
| Spread | 0–180° | 90° | Dattorro quadrature (paper) |
| Mix | 0–100 % | 39 % | Dattorro "industry chorus": wet 0.7071 × dry (paper) → atan(0.7071) on the equal-power law |

## Flanger
Feed-forward + feedback comb on a modulated delay (JOS PASP; Dattorro). Notches at (2k+1)/(2τ); peak/notch
ratio (1+g)/(1−g): 0.5 → 9.5 dB, 0.71 → 15.3 dB, 0.9 → 25.6 dB; feedback peak gain 1/(1−|g|) (derived).
Stable for |g| < 1 (JOS). Delay sweeps from `Delay` up by `Depth` (sine).
| Parameter | Range | Default | Why |
|---|---|---|---|
| Rate | 0.05–5 Hz | 0.2 Hz | slowest Phase 90 sweep ≈ 0.2 Hz (figure, Eichas 2014 Fig. 8); flangers sweep slowly (secondary) |
| Delay (minimum) | 0.1–5 ms | 1 ms | Dattorro flange nominal 1 ms (paper); Boss BF-2 minimum 1 ms (secondary) |
| Depth (sweep width) | 0–9 ms | 7.4 ms | peak 3.7 ms solved for ±8 ¢ at 0.2 Hz; sweep 1–8.4 ms, inside Dattorro's 0–10 ms |
| Feedback | −95…+95 % | −71 % | Dattorro Table 6 flanger −0.7071 ("inverse sense, deepens the troughs"; paper) |
| Spread | 0–180° | 0° | a flanger sweeps both sides together (secondary); 90° costs 1.0–1.3 dB in mono (measured) |
| Mix | 0–100 % | 50 % | equal dry and wet = full-depth notches; Dattorro blend = feed-forward = 0.7071 (paper) |

## Phaser
Cascade of first-order allpasses, coefficient a = (tan(πf_c/f_s) − 1)/(tan(πf_c/f_s) + 1) (JOS PASP), f_c swept
exponentially (in octaves) by a sine LFO; N stages give N/2 notches (Eichas 2014; paper). Feedback from the
last stage to the input, like the Phase 90's R15 (paper).
| Parameter | Range | Default | Why |
|---|---|---|---|
| Stages | 4 / 6 / 8 | 4 | Phase 90, Uni-Vibe, Small Stone are 4 (paper, secondary); Phase 100 / Bi-Phase 6 |
| Rate | 0.05–10 Hz | 0.78 Hz | inside the Phase 90's ≈ 0.2–5 Hz (figure, Eichas Figs. 7–8; Uni-Vibe 0–7.6 Hz, paper); solved for ±8 ¢ at 440 Hz |
| Centre | 100 Hz–4 kHz | 670 Hz | Phase 90's upper notch sweeps ≈ 0.8–3.3 kHz (figure) → stage f_c ≈ 330–1370 Hz for 4 equal stages (notches at f_c·tan 22.5° and f_c·tan 67.5°; derived); geometric centre 670 Hz |
| Depth | 0–5 octaves | 2 octaves | the same figure: 330→1370 Hz is 2.05 octaves |
| Feedback | 0–90 % | 0 % | 1974 Phase 90 has none; feedback adds resonance and distortion (paper) |
| Spread | 0–180° | 90° | quadrature is usual for stereo phasers (secondary); costs 0.14 dB in mono (measured) |
| Mix | 0–100 % | 50 % | Phase 90 adds dry and allpass signals equally (paper) |

## Shared
- **Mix law:** equal-power, dry·cos(πm/2) + wet·sin(πm/2) (Polish Reverb's law): 50 % gives equal dry
  and wet (full notches) and noise keeps its level when the wet copy is decorrelated (measured: a linear
  crossfade lost 3.4 dB at 41 % chorus mix).
- **Interpolation:** `polish_dsp::filters::FractionalDelay` (4-point cubic Hermite). Dattorro and JOS
  prefer allpass interpolation (no gain error in a loop); cubic has no 1-sample state and a ≤ 0.1 dB
  drop to 10 kHz, and Reverb already proved it in a loop (choice: reuse).
- **Latency:** 0 samples, fixed and reported: no look-ahead; the wet copies are effects, not latency. No
  through-zero flanging (it needs the dry signal delayed, ≈ 10 ms latency).
- **Output:** ±12 dB trim. Phaser at 50 % reads +2.3 dB on white noise (low-frequency notches are fewer
  than the in-phase bass boost; measured), so presets carry their own measured trim.

## Mono compatibility (measured, `probe_phaser_flanger_mono.py`, white noise, 4 s)
"Mono loss" = level of (L+R)/2 minus the mean channel level; correlation over the whole run.
| Setting | Correlation | Mono loss |
|---|---|---|
| Chorus 90° / 180°, mix 39 % | 0.75 | −0.6 dB |
| Chorus 90°, mix 50 % | 0.61 | −1.0 dB |
| Flanger 90°, feedback ±71 % | 0.47 | −1.3 dB |
| Phaser 90° / 180° | 0.92–0.94 | −0.2 dB |
| Any module, Spread 0° | 1.00 | 0 dB |
An inverted LFO does not cancel a chorus in mono (the two wet copies sit at different delays); only a
polarity-inverted wet copy would, which this design never makes. SOS's "effect disappears in mono" is that case.
Correlation < 0 keeps its family meaning (OVER red).

## Assistant (analyse → suggest on the plugin's own settings)
No LISTEN: the right amount here is a property of the settings, like Reverb's C50.
- **WOBBLE** ±x ¢ at 440 Hz, the largest of the active modules, with its band verdict.
- **MONO** correlation and mono loss of the plugin's output on 2 s of pink noise, rendered on the analysis
  thread once the knobs settle (`polish_ui::analysis::Settled`).
- **APPLY** (only when wide or seasick): lowers the loudest module's Depth until it wobbles 15 ¢.

## Tests (one per block, sine in / measure out)
1. Chorus: a 1 kHz sine's instantaneous frequency peaks at the formula's ±¢ (within 0.5 ¢).
2. Flanger: with feedback 0, mix 50 %, a frozen delay τ puts a notch at 1/(2τ) (≥ 30 dB down) and a peak
   at 1/τ; feedback ±0.71 gives the derived peak/notch ratio ±1 dB; stays finite at 95 %.
3. Phaser: frozen f_c, 4 stages, mix 50 %: notches at f_c·tan 22.5° and f_c·tan 67.5° (≥ 30 dB down);
   the allpass chain alone is flat within 0.01 dB.
4. Mix 0 passes the input bit-exact (dry path) for every module; all off = identity.
5. Spread 0 gives L = R for a mono input; Spread 90 measured correlation matches the table ±0.05.
6. Latency: an impulse with mix 0 leaves at sample 0; `latency()` = 0 at 44.1/48/96 kHz.
7. Wobble readout = the chorus sine test's measured cents (±0.5 ¢).
8. Presets: level within ±1 dB of the input on pink noise; wobble within their stated band.

## Sources
- J. Dattorro, "Effect Design Part 2: Delay-Line Modulation and Chorus", JAES 45(10), 1997.
  https://ccrma.stanford.edu/~dattorro/EffectDesignPart2.pdf (Tables 6–7, §4.4.2, p. 774–777).
- F. Eichas, M. Fink, M. Holters, U. Zölzer, "Physical modeling of the MXR Phase 90 guitar effect pedal",
  DAFx-14. https://dafx14.fau.de/papers/dafx14_felix_eichas_physical_modeling_of_the_.pdf (Figs. 7–8, eq. 17).
- C. Darabundit, R. Wedelich, P. Bischoff, "Digital grey box model of the Uni-Vibe effects pedal",
  DAFx-19. https://ccrma.stanford.edu/~champ/files/DAFx2019_paper_31.pdf
- J. O. Smith, Physical Audio Signal Processing (CCRMA): flanging, feedback comb, allpass phasing pages.
- Electric Druid, BBD chorus articles (secondary); Eventide manuals (secondary); Demany 1998 (secondary).
- Open: Zölzer DAFX delay table, Hartmann 1978, Smith 1984 ICMC, measured Juno/CE-2/Dimension D specs,
  FM detection thresholds in cents (Demany & Semal 1986, Moore & Sek 1995).
