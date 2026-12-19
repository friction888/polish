# Polish Rig — plan

Plugin 10: guitar amps, cabinets and pedals on one pedalboard, played live through REAPER. Status
2026-11-26: built overnight on branch claude/polish-rig-991722 (see "Built" below); research rounds 1–3 done. Raw notes: `research_notes/Polish Rig/` (round 1:
`amps.md`, `cabinets.md`, `pedals.md`, `latency_and_layout.md`; round 2: `amps_round2.md`,
`pedals_round2.md`, `spring_and_cabinets_round2.md`). Build only after Pierre has seen a mock-up.

## What Pierre asked for (2026-11-26)
- Amps in the spirit of Marshall, Hiwatt, Vox, Orange, Fender and Mesa/Boogie, more than one version where
  the versions really differ. Invented names in the plugin, as in Distortion.
- Pedals: distortion (have), reverb, chorus, delay, echo, phaser, flanger, drive, EQ, compressor and an
  auto-wah (envelope filter: the wah follows how hard you play; also an LFO mode).

## Reuse (already in the family)
| Block | From |
|---|---|
| 15 drive/fuzz/bass circuits, oversampler, Bassman tone stack, 3 cabinets, your-IR loader | Polish Distortion |
| Chorus, flanger, phaser | Polish Modulation |
| Delay (tape wobble, ducking, tempo sync) | Polish Delay |
| Room / plate / hall reverb | `polish_dsp::reverb` |
| Gate (peak key, look-ahead, hysteresis) | Polish Dynamics |
| Biquads, crossover, level-matched bypass, meters, presets, undo, A/B/C/D | `polish_dsp`, `polish_ui` |

## Amps (10 proposed, by research confidence)
| Spirit of | Version | Data now | Notes |
|---|---|---|---|
| Fender | tweed Bassman 5F6-A | solid | Yeh & Smith DAFx-06 stack read in full; already in Distortion |
| Fender | blackface Deluxe Reverb AB763 | solid | mid cap 0.02 µF (round 2, from Robinette's corners); 6V6, GZ34 sag |
| Marshall | 1959 Plexi | solid | Robinette values; EL34; treble cap still open (470 pF is the JCM800's) |
| Marshall | 2203 JCM800 | solid | 10k cold clipper, 470 pF treble peaker, master volume |
| Vox | AC30 Top Boost | good | stack 1M treble/bass, 0.022 µF, 100k, 220k; 4×EL84 cathode bias, no NFB (read by eye from one scan) |
| Vox | AC15 (EF86) | good | EF86 220k plate, 2.2k cathode, 25 µF (round 2 settles the conflict) |
| Mesa/Boogie | Mark IIC+ lead | gap | no schematic values found in two rounds |
| Mesa/Boogie | Dual Rectifier | gap | no schematic values found in two rounds |
| Orange | OR120 / Rockerverb | partial | AD15 preamp values found; tone stack still unknown |
| Hiwatt | DR103 | partial | power amp and a CP103 stack (100k, 47 nF, 1M, 240 pF); DR103 preamp missing |

Model per amp (Pakarinen & Yeh 2009: static waveshaper + filters + oversampling is the real-time route; WDF
and state-space cost more): input high-pass and bright cap → 2–3 tube stages (Tube curve, per-stage gain and
cathode-bypass shelf) → tone stack (3rd-order, bilinear, per-topology values) → power amp (EL34/6L6/EL84/6V6
curve, negative feedback amount, presence/resonance shelves) → sag (rectifier: supply droop follower).

## Pedals
| Pedal | New or reuse | Data now |
|---|---|---|
| Overdrive ×3 (Screamer-, Klon-, Bluesbreaker-style) | new | Screamer solid (Yeh DAFx-07: 720 Hz clip-stage HP, R2 = 51k + D·500k, 51 pF, JRC4580; gain ≈ 34–55 dB derived); Klon and Bluesbreaker forum-level |
| Compressor (OTA, Dyna Comp-style) | new, on Dynamics' detector | still no attack/release ms |
| Wah (manual) | new | Holters & Zölzer DAFx-11: 500 mH, full parts list; peaks ≈ 440 Hz +25 dB to 2.2 kHz +19 dB |
| Auto-wah / envelope filter (envelope + LFO, up/down, LP/BP) | new, on the wah's or a state-variable filter | still no Hz or ms for Mu-Tron/AW-3/Q-Tron |
| Echo (tape: loop saturation, high-cut, multi-head) | extends Delay | Downing 2016 RE-201: wow 0.1–10 Hz, flutter 10–100 Hz, tone crossover 750 Hz, erf saturation |
| Spring reverb | new | Parker 2011: two chirp loops (low below fC ≈ 4 kHz, high optional), allpass chains, ~355 multiplies/sample; no tuned values |
| Graphic EQ, 7 bands | new on `biquad` | Boss GE-7: 100 Hz–6.4 kHz, ±15 dB, top band a shelf (official) |
| Noise gate | reuse Dynamics' gate | no NS-2 ranges |
| Drive/fuzz, chorus, flanger, phaser, delay, reverb | reuse | done |

Default order (general practice, no citation found): wah → compressor → drive → amp → cabinet →
modulation → delay/echo → reverb; gate before the amp.

## Latency (plays live)
- Thresholds: total latency under ~5 ms goes unnoticed (Sound On Sound); a just-noticeable difference of
  20–30 ms against zero latency (Mäki-Patola, ICMC 2004, theremin). No guitar-specific study read in full.
- Target: plugin latency ≤ 1.5 ms (72 samples at 48 kHz) in Play mode, so the host buffer dominates.
  Distortion's oversampler already sits at 71 samples. Options to go lower: first-order ADAA (half a
  sample; Vicanek 2023) with 2× instead of 4×, or an IIR allpass halfband (figures not found yet).
- Measure, don't trust vendors: none of the commercial rigs publishes its latency.

## Layout (to mock up first)
A pedalboard row like Helix's signal flow and Mastering's chain strip: blocks in order, drag to reorder,
click to edit below, a switch on each block. Amp block shows the amp's own knobs (gain, bass, middle,
treble, presence, master). Presets by sound (clean jangle, crunch, fuzz wall, dream pop) rather than by
artist.

## Still open after round 2
Two rounds of web research reached their limit: ElectroSmash, Geofex, Celestion and the paywalled AES/JAES
papers do not load from here.
1. Mesa Mark IIC+ and Dual Rectifier values, Orange tone stack, Hiwatt DR103 preamp, Marshall 1959 treble
   cap. Without them those amps would be guesses, which the family rule forbids.
2. Envelope-filter and OTA-compressor times: no source; a measurement of our own filter against the
   Mu-Tron's published ranges is the fallback.
3. Spring reverb tuning (delay, stretch, dispersion, T60): structure known, values not.
4. Cabinets: speaker curves (V30, Greenback, Alnico Blue, G12H, C12N) read off datasheet plots at ±2 dB;
   no cabinet measurement and no IR pack with a GPL-compatible licence.
5. Input level calibration (DI peaks about −18 to −12 dBFS, forum-level).
Ways forward: Pierre sends or links PDFs he can open (schematics, the AW-3 manual, Celestion sheets), or
the first build covers what is solid and the rest waits.

## Built (2026-11-26, overnight; numbers in plugins/rig/RESEARCH.md)
- Board: 16 blocks, order set by dragging (stored as 16 position parameters, so presets, undo and A/B/C/D
  carry it); mono up to the cabinet, stereo after; 69 samples latency in any order.
- Amps: Honey 59 (5F6-A), Blackline (AB763), Gold Panel (1959), Eighty Lead (2203), Chime 30 (AC30 TB),
  Chime 15 (AC15), and (round 4) Studio 100 (DR103, from Mark Huss's redraw). Values not in our sources are marked [assumed] in RESEARCH.md; the Top Boost stack's
  wiring is reconstructed from the OS/010 parts list.
- Cabinets: Closed 4x12 (Aiken measurement), Thirty, Blue and Heavy 1x12 (datasheet fits within 2 dB).
- Pedals: all from the list; auto-wah, compressor and spring use the best research available, marked.
- Presets: Clean amp, Clean jangle, Crunch, Boosted lead, Fuzz wall, Dream pop.

## Still open after the build
1. Hiwatt: built as Studio 100 from a published redraw (round 4). Mesa and Orange: still no values (left out).
2. Presence knobs: Fender/Marshall wiring incomplete; the Hiwatt network's parts are known but its polarity at the
   feedback junction is not (amps_round4.md). Left out.
3. Your own IR: done (LOAD IR… on the amp and cabinet panels).
4. Spring tank values, envelope-filter and OTA-compressor times: still unmeasured. Best leads: Gamper, Parker &
   Välimäki, "Automated calibration of a parametric spring reverb model", DAFx-11, Table 1 (Leem KA-1210;
   https://www.dafx.de/paper-archive/2011/Papers/39_e.pdf, over the fetch tool's 10 MB limit: needs a manual
   download); the Mu-Tron III instruction sheet (zzounds PDF, HTTP 403).
6. Block order changes while playing are instant (no crossfade), like re-patching a real board: a click is
   possible when the amp moves. A short crossfade is a possible follow-up.
5. A real guitar DI for the renders and the level checks (the strum is synthetic).

## Open decisions for Pierre
- First build: the six amps with good data (two Fenders, two Marshalls, two Voxes), with Orange, Hiwatt
  and Mesa later when their values are found?
- Name: "Polish Rig" for now.
- Release v0.2.0 before building starts (suggested).
