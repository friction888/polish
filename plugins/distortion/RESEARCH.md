# Polish Distortion — research summary (build spec)

Raw notes and full source list: `research_notes/Polish Distortion/circuits_and_sources.md`.
Approach (Yeh, Abel & Smith DAFx-07): each circuit = linear filters fitted to its published analysis +
a static nonlinearity, run oversampled. Full circuit solvers (WDF, nodal-K) are not needed: Yeh found the
static approximation perceptually justified, and every analysis below gives its corner frequencies.

## Level convention
Sample value 1.0 = 1 V at the pedal input (a hard-strummed humbucker peaks around 1 V). Diode and rail
voltages below are therefore in sample units. The guitar/bass/vocal test signal is pink noise band-limited
80 Hz–5 kHz at −18 dBFS RMS (≈ 0.13 V RMS, a single-coil's level).

## Nonlinearities (closed form, 1st-order ADAA, Parker et al. DAFx-16)
| Curve | f(u) | Antiderivative | Used for |
|---|---|---|---|
| Soft | u/(1+\|u\|) | \|u\| − ln(1+\|u\|) | feedback diodes (TS), germanium (Distortion+) |
| Tanh | tanh u | ln cosh u | silicon diodes to ground (DS-1, RAT), transistor stages (Muff) |
| Hard | clamp(u, ±1) | piecewise | op-amp rails ±4.5 V, fuzz/crush |
| Tube | tanh(u+b) − tanh b, b = 0.3 | ln cosh(u+b) − u·tanh b | tube/CMOS (bass models, amp, vocal) |
Each is scaled by its device voltage: f_V(x) = V·f(x/V). Silicon V = 0.6, germanium 0.3, rails 4.5.

## Guitar circuits (Polish name → behaviour modelled)
| Model | Pre / gain | Clip | Post / tone knob |
|---|---|---|---|
| **Chief** (DS-1) | BJT boost 36 dB with HP 600 Hz; op-amp H(s) of Yeh eq. 16 (Rt = D·100k, Rb = (1−D)100k+4.7k, Cz 1 µF, Cc 250 pF) | rails ±4.5 V, then RC LP 7.2 kHz into Si diodes (0.6 V) | fade LP 320 Hz ↔ HP 1.16 kHz |
| **Mice** (RAT) | 1 + Rd·(HP1539/47 + HP60/560), Rd = 100k·A-taper; GBW 1 MHz LP on the gain part; Rd‖100 pF LP | rails ±4.5 V, Si diodes 0.6 V | LP 475 Hz … 32 kHz (log) |
| **Yellow Drive** (Distortion+) | 1 + 1M/Rg · HP(1/(2π Rg 47 nF)), Rg = 4.7k + 1M·(1−A-taper); GBW 1 MHz | rails ±4.5 V, LP 15.9 kHz, Ge diodes 0.3 V (soft) | none in circuit; LP 1.5 … 16 kHz, default open |
| **Tube Louder** (TS808) | out = x + clip(R2/R1 · HP720(x)), R2 = 51k + D·500k (gain 10.9…117), feedback LP 1/(2π R2 51 pF) | Soft, 0.6 V | LP 723 Hz … 6 kHz (log) |
| **Big Quilt** (Big Muff) | boost 16.7 dB, LP 1.2 kHz; stage 1 23.4 dB × sustain, HP 55 / LP 1.78 kHz; stage 2 25.2 dB, HP 94 / LP 1.17 kHz | Tanh 0.6 V per stage | fade LP 408 Hz ↔ HP 1.8 kHz (−13.5 dB notch @1 kHz at mid) |
Pots: Distortion/Gain pots are audio taper: r = (10^(2d) − 1)/99. Sustain and tone are linear.

## Bass circuits (all with clean low blend)
Signal split by an LR4 crossover (default **150 Hz**: open-string fundamentals E1 41 Hz…G2 98 Hz stay
clean); low band delayed by the oversampling latency and added back × Blend; only the high band is
distorted (avoids low-frequency intermodulation mud). Tone knob on SansAmp/B7K/SVT-like models = treble
shelf ±12 dB @ 5 kHz (B7K and BDDI treble range).
| Model | Behaviour |
|---|---|
| **Grit Box** (SansAmp BDDI) | gain 0–40 dB, Tube curve, built-in speaker emulation LP 2nd-order 5 kHz (bass cab upper limit) |
| **Obsidian** (B7K) | gain 0–46 dB, symmetric Tanh at CMOS level 1.5 V, no LP (bright "modern" voicing), flat EQ |
| **Big Pillow** (Bass Big Muff) | Big Quilt circuit, booster HP lowered to 30 Hz |
| **Cramped** (SVT drive) | gain 0–30 dB, Tube curve, Ultra-Lo-style −10 dB bell @ 500 Hz (SVT-CL manual) |
| **Mice Bass** | Mice circuit on the high band |

## Vocal modes (de-esser first)
- **De-esser**: LR4 split at 5 kHz (sibilance 4–10 kHz); detector compares high-band level to broadband
  level (as in US2022262387A1): reduction = (high − broad + 6 dB) × (1 − 1/4), capped at Range =
  amount × 12 dB; attack 1 ms, release 60 ms. Default amount 0.5 (−6 dB range, common tutorial value).
- **Warm tube**: Tube curve, 0–24 dB drive.
- **Tape**: polish-dsp `Tape` (anchored: 0 dB ≈ 0.4 %, +7.5 dB ≈ 3 % multitone), drive 0–18 dB.
- **Telephone**: band-pass 300–3400 Hz (ITU-T G.712), 4th order each side, Tanh drive, 8-bit µ-law
  (G.711, µ = 255) quantisation.
- **Fuzz/crush**: Hard clip 0–36 dB, bit depth 12 → 6 bits and hold to 22 → 6 kHz as drive rises.
Licklider & Pollack (1948): even infinitely clipped speech keeps 50–90 % word intelligibility, so vocal
modes may clip hard; intelligibility is lost to band-limiting and noise, which Telephone/Crush add.

## Amp + cabinet (switchable)
- Amp: preamp gain (voicing) → Tube curve → '59 Bassman tone stack (Yeh & Smith DAFx-06, 3rd order,
  bilinear; C1 250 pF, C2 = C3 20 nF, R1 250k, R2 1M log, R3 25k, R4 56k), normalised so the stack's peak
  at noon is 0 dB. Voicings: Clean +0 dB, Crunch +18 dB, Lead +32 dB, Bass +6 dB (design values;
  checked by multitone measurement).
- Cabinets (minimum-phase filters fitted to measurements):
  - Closed 4x12 (Aiken, Marshall/G12M25): −10 dB @ 70 Hz, 0 @ 150 Hz, ≈ −6 @ 500 Hz–1 kHz,
    −10 @ 5 kHz, ≤ −30 @ 8 kHz.
  - Bass 8x10 (SVT-810E spec): −3 dB @ 58 Hz and 5 kHz, −10 dB @ 40 Hz.
  - Open 1x12: HP 2nd order 100 Hz (open-back cancellation), +3 dB @ 2.5 kHz, LP 4th order 5.5 kHz
    (V30 range 70–5000 Hz). Design fit, no published measurement found.
  - Your IR: WAV (any rate, resampled; mono or first channel), ≤ 2 s, normalised so its peak magnitude
    between 80 Hz and 8 kHz is 0 dB. Zero-latency partitioned convolution (fft-convolver).

## Oversampling and aliasing
Parker et al.: hard clipper at gain 10 needs 12× plain, but only **4× with 1st-order ADAA**, for the same
~46 dB alias SNR. Yeh: plain designs use 8–10×. Polish: ADAA1 everywhere; **High = 4×** (default,
offline renders always High), **Standard = 2×**. High cascades the 95-tap halfband (polish-dsp
`Oversampler`) with a 31-tap inner stage: 2× → 4× only has to keep 0–24 kHz and reject 72–96 kHz, so 31
Kaiser taps reach the same ~100 dB (2026-11-24, speed review). One extra 2×-rate sample of delay makes the
total an integer; both modes pad to the original **71 samples**, so switching quality never changes host
latency. At host rates ≥ 88.2 kHz High runs at 2×: the circuit already runs at ≥ 176.4 kHz, as High does
at 4× from 44.1 kHz.

## "Working / overdone" metrics
- Multitone distortion (Tan, Moore & Zacharov 2003; polish-dsp `multitone_percent`): reported per model
  and live in the GUI. Below 1 % clean, 1–3 % warm, above 3 % heavy (tape MOL). Guitar pedals sit far
  above 3 % by design; for vocals, Warm tube/Tape presets stay ≤ 10 %.
- Level match: presets are measured with the test signal above (ITU-R BS.1770 loudness); output within
  ±1.5 LU of the input. The header's bypass is level-matched (400 ms RMS ratio), so louder never wins.
- Alias check: 3.5 kHz sine at full drive, energy away from harmonics of 3.5 kHz stays ≥ 40 dB below
  the output at High quality.

## Measured (2026-11-04, `cargo test -p polish-distortion -- --ignored --nocapture`)
Multitone distortion (Tan/Moore/Zacharov, −14 dBFS programme), drive and tone at noon, no amp, no cab:
| Chief 57.4 % | Mice 40.2 % | Yellow Drive 34.4 % | Tube Louder 16.5 % | Big Quilt 52.5 % |
|---|---|---|---|---|
| **Grit Box 25.9 %** | **Obsidian 33.8 %** | **Big Pillow 48.6 %** | **Cramped 30.1 %** | **Mice Bass 39.5 %** |
| **Warm tube 13.0 %** | **Tape 3.5 %** | **Telephone 23.8 %** | **Fuzz/crush 62.1 %** | |
Order matches the circuits' character: the overdrive (TS) is lowest of the guitar pedals, the
fuzzes (Muff, DS-1 with its 36 dB booster) highest.

Aliasing (energy between harmonics below 18 kHz, Mice at full drive = near square wave):
E6 1319 Hz: 2× −37.3 dB, 4× −41.8 dB · 3.5 kHz: 2× −33.6 dB, 4× −38.0 dB. Unchanged with the 31-tap inner
stage (2026-11-24). At 96 kHz, High (now 2×): 1319 Hz −41.8 dB, 3.5 kHz −38.0 dB, the same as High at
48 kHz (it was −42.6 / −40.9 dB at 4×). The halfband stages fold a
little energy to 20–24 kHz (inaudible, excluded).

Level match: every model at mix 100 % and 50 % lands within 0.5 LU of its input after the measured trim;
every preset within 1.5 LU.

## Presets (circuit per genre, drive set to a measured distortion band)
Bands used: edge of breakup ≈ 15–25 %, crunch/distortion 30–45 %, fuzz > 45 %; vocal colour < 10 %.
| Preset | Circuit → amp → cab | Measured |
|---|---|---|
| Blues edge | Tube Louder 25 % → Clean → Open 1x12 | 20.8 % |
| Classic rock crunch | Chief 40 % → Crunch → 4x12 | 41.4 % |
| Grunge | Big Quilt 60 % → Clean → 4x12 | 35.5 % |
| Indie / alt | Mice 35 % → Clean → Open 1x12 | 35.7 % |
| Punk | Yellow Drive 80 %, tone open → Crunch → 4x12 | 36.9 % |
| Metal (boosted lead) | Tube Louder 10 % (boost) → Lead → 4x12 | 42.1 % |
| Stoner / doom | Big Quilt 100 %, dark → Crunch → 4x12 | 37.3 % |
| Rock bass | Grit Box 40 % → 8x10 | 18.5 % |
| Metal bass | Obsidian 60 % → 8x10 | 30.5 % |
| Fuzz bass | Big Pillow 60 % → 8x10 | 44.2 % |
| Vintage growl | Cramped 50 % → Bass amp → 8x10 | 27.2 % |
| Punk bass | Mice Bass 50 % → 8x10 | 33.9 % |
| Warm vocal | Warm tube 15 % | 5.5 % |
| Tape vocal | Tape 40 % (+7 dB, tape's 3 % MOL) | 2.4 % |
| Telephone | Telephone 30 % | 12.6 % |
| Industrial crush | Fuzz/crush 60 %, mix 70 % | 66.7 % |
| Parallel grit | Warm tube 70 %, mix 35 % | 20.1 % |
Cabinets lower the reading (they filter the harmonics), so preset numbers aren't comparable to the
circuit-only table. Genre → circuit pairings are the pedals' well-known uses; the bands themselves are
a design rule anchored on these measurements, not a published listening test (open question).
