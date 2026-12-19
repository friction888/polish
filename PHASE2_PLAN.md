# Phase 2 plan — Tier 2 modules

Started 2026-11-03 (user away: "keep on working on Polish until it's done"). Commits are local; push
only when the user asks.

## Where the modules sit
Two new stages, each one struct in `polish-dsp` used by both the plugin and `chain::render`, so the
live chain and offline renders can't drift apart:

```
Match EQ → Spectral (block STFT) → EQ → Dynamic EQ → Dynamics → Character (per sample) → Exciter → Imager → Maximizer
```

- **Spectral** (`spectral.rs`): one 2048-point STFT, 75 % overlap, Hann² (WOLA). Per-bin gain is the sum of
  Resonance tamer + Spectral shaper + Adaptive tonal balance. One shared latency (2048 samples), always
  reported, so toggling modules never changes plugin latency.
- **Character** (`character.rs`): Vintage EQ → Vintage Comp → Impact → Low-end focus → Bass control →
  Tape → Vintage Limiter. Every module is `Option<Settings>` (off = untouched) and adds no latency.
- `ChainSettings` gains `#[serde(default)] spectral` and `character`, so old presets/snapshots still load.
- GUI: the chain strip wraps into a second row, "CHARACTER" modules; each module gets its own panel.

## Slices
| # | Slice | Check |
|---|---|---|
| P2-0 | Calibrate the 14 genre targets on CC songs (`tools/calibrate_targets.py`) | targets.rs rows replaced, tests pass |
| P2-1 | Character rack skeleton + Vintage EQ (Pultec-style low boost/cut, high boost, high cut) | low boost+cut gives bump near 80 Hz and dip near 200 Hz at 30 Hz |
| P2-2 | Vintage Comp (opto: program-dependent two-stage release, gamma curve) | release slower after long compression than after short |
| P2-3 | Vintage Limiter (soft-knee feedback limiter with tube-style saturation, auto release) | sine 6 dB over threshold reduced; no NaN; THD rises with drive |
| P2-4 | Tape (pre/de-emphasis, hysteresis-style saturation, head bump, HF loss by speed) | flat-ish at low drive; HF loss larger at 7.5 ips than 30 ips |
| P2-5 | Impact (per crossover band, differential envelope attack/sustain, ±12 dB) | attack boost raises transient crest; 0 = bit-transparent |
| P2-6 | Low-end focus (contrast on < cutoff: punchy = expand transients, smooth = compress) | crest of low band rises with Punchy, falls with Smooth |
| P2-7 | Bass control (dynamic low shelf + psychoacoustic harmonics, 3 harmonics max) | harmonics only above the source band; amount 0 = transparent |
| P2-8 | Spectral engine + Resonance tamer (prominence over 1/3-oct envelope, frequency-dependent times) | a sine bump on noise is reduced, broadband noise untouched |
| P2-9 | Spectral shaper (pull above 300 Hz toward pink + tilt) | tilted noise moves toward target slope |
| P2-10 | Adaptive tonal balance (slow per-band EQ toward genre target, ±6 dB, hysteresis) | converges on noise shaped off-target; static on target |
| P2-11 | GUI: second chain row, panels for every module, plugin params, presets untouched | screenshot of each panel |
| P2-12 | Wrap-up: README, PROJECT, WORKPLAN, REAPER smoke test of the new params | regression still passes |

## Status (2026-11-03)
All slices done except where noted:
- P2-0 ✅ calibrated (commit df69e79). P2-1…7 ✅ character rack (299e1fc). P2-8…10 ✅ spectral (8642c1c).
- P2-11 ✅ panels + 6×2 module grid (69abf30); presets don't use Phase 2 modules yet.
- P2-12 ✅ REAPER smoke test: 186 params, render with Tape + Vintage Limiter + Spectral Shaper on,
  finite output (in −13.8 LUFS → out −17.4 LUFS: the limiter's −6 dB threshold without makeup).
- Not done: spectral gain curves in the GUI (needs a lock-free snapshot from the audio thread);
  assistant doesn't propose Phase 2 modules; listening tests of every module by ear.

## Ponytail notes (known ceilings)
- Tape saturation is a memoryless tanh, not Jiles–Atherton hysteresis (ChowTape). Upgrade path:
  port ChowTape's RK4 J-A solver for Render quality.
- Vintage models are behavioural (curves from public descriptions), not circuit simulations.
