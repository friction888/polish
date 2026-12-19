# Polish Dynamics — research summary (build spec)

Raw notes and sources: `research_notes/Dynamics/dynamics_research.md` (plus the Mastering dynamics notes it
cites). Tags: **paper** (peer-reviewed), **spec** (manufacturer data), **practice** (engineering practice,
no study found: an open question for the user), **measured** (a test in this crate proves it).

## Chain (signal order)
Input → [look-ahead delay] → Gate → Transient shaper → Compressor → Output gain → level-matched bypass.
Gate first so compression doesn't lift bleed; shaper before the compressor so the compressor can catch the
hits it sharpened (practice). Detectors: the gate's key sees the signal *before* the look-ahead delay
(it opens early); the shaper and compressor detect their own (delayed) input, as analog units do.
Sidechain input (stereo aux): key for the gate and/or detector for the compressor (ducking).

## Latency
Gate look-ahead 2 ms → `round(0.002 × rate)` samples (96 at 48 kHz), constant whether the gate is on or
off, reported to the host; the level-matched bypass delays the dry signal by the same amount. Practice: a
few ms of look-ahead lets a gate open with a 0.5 ms ramp before the hit, without clicking or cutting it.

## Compressor
Core = Giannoulis, Massberg & Reiss 2012 (paper): soft-knee gain computer, feed-forward, a smooth branching
peak detector on the gain reduction in dB (`polish_dsp::compressor`). Stereo-linked (max of channels).
| Style | Detector | Knee | Ratio | Release behaviour | Colour | Basis |
|---|---|---|---|---|---|---|
| Clean | feed-forward, smooth decoupled peak (the paper's recommendation; a branching detector read a tone 0.8 dB low) | 6 dB | knob | knob | none | paper |
| Opto | feed-forward, 5 ms average | 10 dB | knob | 50 % recovers at Release, the rest over 0.5–5 s, longer the longer it compressed (memory charges 3 s, empties 10 s) | none | spec (60 ms → 50 %, then 0.5–5 s), Mastering's Vintage Comp |
| Vari-mu | feed-forward peak | 12 dB | rises with gain reduction: knob × (1 + GR / 12 dB) | as Opto, tail 0.3–5 s | none | spec (ratio rises with GR; 1.5:1 → 4:1+) |
| FET | feedback (detects the output; slope R − 1 so the settled curve equals the ratio), solved for the current sample so it is stable at any attack | hard | knob | faster after short peaks: Release × (0.5 + 0.5 × memory) | second harmonic ∝ GR (0.02 × GR dB × x²), DC removed: 1.8 % multitone at ≈ 9 dB GR, 500 ms release ("warm", Clean 1.0 % from gain movement alone) | spec (20–800 µs, 50–1100 ms, 4/8/12/20), Moore 2017 (THD rises with GR) |

| Parameter | Range | Default | Why |
|---|---|---|---|
| On | | on | |
| Style | Clean / Opto / Vari-mu / FET | Clean | paper design, no colour |
| Threshold | −60…0 dBFS | −20 dBFS | ≈ 3–6 dB GR on a track near −18 dBFS RMS (EBU R68 level) |
| Ratio | 1–20 | 3:1 | practice 2–4:1; Ma 2015 model gives 1.5–3 |
| Attack | 0.02–200 ms | 10 ms | literature 5–250 ms (Ma 2015); FET range starts at 0.02 |
| Release | 20–3000 ms | 150 ms | literature 5–3000 ms; ≥ 2 periods of 40 Hz keeps bass undistorted |
| Makeup | −12…+24 dB | 0 dB | |
| Auto makeup | on/off | on | output level = input level (Ma 2015), honest A/B; raises drum peaks ≈ 6 dB at 10 ms attack, kept on purpose (Pierre 2026-11-25) |
| Mix | 0–100 % | 100 % | parallel compression |
| Sidechain | Internal / External | Internal | |
| SC high-pass | 20–500 Hz | 20 Hz (off) | bus units 21–500 Hz; presets for buses set 90 Hz (practice 60–150) |

**Auto makeup**: the compressor's input power and output power, each averaged over 3 s while the input is
above −60 dBFS (held in silence); makeup = their ratio in dB (0…24). This is Ma et al.'s "output loudness =
input loudness". A first version used the average gain reduction instead and left drum hits 4–6 dB quiet:
the reduction is largest exactly where the level is (the hits), so its time average under-reads.
Measured: tone in = tone out ± 0.5 dB for every style; every preset within ±0.4 dB on the drum loop.

## Gate
Downward gate with a range floor; peak detector on the key (instant attack, 20 ms release so a 25 Hz
tone never dips under the threshold between peaks); opens above Threshold, closes 4 dB under it
(hysteresis, Polish Vocal) after Hold; the gain moves in linear terms with Attack (open) / Release (close),
so a closing gate decays exponentially like a drum and reaches a 40 dB floor after ≈ 4.6 × Release.
| Parameter | Range | Default | Why |
|---|---|---|---|
| On | | off | |
| Threshold | −90…0 dBFS | −40 dBFS | between room/bleed and drum hits (practice; assistant sets it) |
| Range | 0–80 dB | 40 dB | hardware ranges reach 80 dB; 40 keeps a little room |
| Attack | 0.05–50 ms | 0.5 ms | with 2 ms look-ahead the gate is fully open at the hit |
| Hold | 0–500 ms | 50 ms | practice 50–200 ms |
| Release | 5–2000 ms | 150 ms | Polish Vocal; Terrell (2010) found ≈ 0.2 s on kick |
| Key high-pass / low-pass | 20–2000 Hz / 1–20 kHz | 20 Hz / 20 kHz (off) | hardware key filters; kick/snare presets set them |
| Key | Internal / Sidechain | Internal | |

## Transient shaper (differential envelope, SPL-style, no threshold)
Two paths on the stereo-linked level (peak of both channels):
- **Attack**: fast envelope (attack 0.5 ms, release 50 ms) − slow envelope (attack 20 ms, release 50 ms)
  in dB = rise; gain = Attack × (1 − e^(−rise / 12 dB)).
- **Sustain**: slow-release envelope (attack 0.5 ms, release 300 ms) − fast-release envelope (attack
  0.5 ms, release 30 ms) in dB = fall; gain = Sustain × (1 − e^(−fall / 12 dB)).
- Both gains add (dB). Mastering's Impact uses the same curve with a 3 dB cap for full mixes.
| Parameter | Range | Default | Why |
|---|---|---|---|
| On | | off | |
| Attack | −12…+12 dB | 0 dB | hardware ±15 dB (spec); single drums, not mixes |
| Sustain | −12…+12 dB | 0 dB | hardware ±24 dB (spec); ±12 keeps tails from turning into noise |
| Output | ±12 dB | 0 dB | trims what Attack adds to the peaks |

## Assistant (LISTEN ≥ 8 s, then Suggest / Apply, like Polish Vocal)
| Measure | Rule |
|---|---|
| 10 ms frame peaks, 10th and 90th percentile | Gate threshold = halfway (dB) between them, only if they are > 12 dB apart |
| Compressor simulated on the listened audio | Threshold solved (bisection) so the average GR over frames above −50 dBFS = target for the chosen Source: vocal 4, drums 6, bass 4, instrument 3, bus 2 dB (practice; bus from master_me/Deruty, vocal from Polish Vocal) |

## Presets
Kick, Snare, Toms, Room/overheads, Drum bus, Bass, Vocal (each style), Acoustic guitar, Mix bus glue.
Times from the style's spec; thresholds assume a track near −18 dBFS RMS; auto makeup keeps them level-
matched (test: each preset within ±1.5 LU of its input on the test drum loop).

## Measured (2026-11-19, 48 kHz)
`cargo test -p polish-dynamics --release`; preset levels with
`cargo test -p polish-dynamics --release --lib -- --ignored --nocapture print_preset_levels`.
| Block | Test signal | Result |
|---|---|---|
| Static curve | 1 kHz, 10 dB over −20 dBFS, 4:1 | Clean, FET 7.5 dB ± 0.15; Opto reads 2/π of the peak (−3.9 dB), as modelled |
| Opto / Vari-mu memory | 0.2 s vs 6 s burst, then silence | more reduction left 1 s later after the long burst (> 0.5 dB) |
| Vari-mu | 1.5:1 knob | slope steeper deep in reduction than near the threshold (> 0.5 ratio) |
| FET | multitone at −17 dBFS threshold | 1.8 % (Clean 1.0 %); idle 0 % |
| Clean on bass | 50 Hz, ≈ 6 dB GR, 150 ms | THD < 1 % |
| Sidechain HP 150 Hz | 40 Hz at −6 dBFS | reduction drops > 4 dB (from 10.5 dB) |
| Gate | hits through the engine (2 ms look-ahead) | hit start within 0.5 dB, tails −20 dB; tone wobbling ±2 dB at the threshold toggles once |
| Shaper | noise hits, ±12 dB | onset +/− > 3 dB with tail within 2 dB; sustain moves the tail > 3 dB |
| Assistant | drum hits + bleed 40 dB under | threshold gives 6.0 ± 0.5 dB GR (Clean, Opto, FET); gate between bleed and hits |
| Presets | drum loop −17.7 dBFS RMS | all within ±0.4 dB (shaper Output trims measured: −1.3 / −2.4 / −1.4 / −3.2 dB) |
| Latency | impulse at 44.1/48/96 kHz | lands on round(2 ms × rate): 88 / 96 / 192 samples |

## "Overdone" readouts
GR > 10 dB → WARN (built); output peak above 0 dBFS → OVER red (built, shared meter). Not built: a gate
chatter warning (hysteresis makes it rare; add if the REAPER check shows it).

## Tests (one per block, sine or burst in, measure out)
Static curve per style (settled, ±0.1 dB; FET's feedback included); attack faster than release; opto
tail longer after 6 s than after 0.2 s; vari-mu ratio rises with GR; FET colour ≤ 1 % multitone at
10 dB GR and 0 at no GR; Clean adds no harmonics (50 Hz, 6 dB GR, release 150 ms: THD < 1 %); auto makeup
returns a tone to its input level; external sidechain ducks; SC high-pass ignores 40 Hz; mix 0 = dry;
gate closes on silence by Range, opens on a hit with the hit peak kept within 0.5 dB, no chatter at the
threshold, hold delays the close, key filters; shaper Attack ± raises/lowers the onset ratio, Sustain ±
the tail, 0/0 is transparent; latency = report (impulse lands on the reported sample) at 44.1/48/96 kHz;
presets level-matched.
