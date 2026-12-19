# Polish Rig — research summary and measurements

Build input for the code; raw notes in `research_notes/Polish Rig/` (rounds 1–3). Tags: **[src]** read from
the source, **[derived]** our maths from source values, **[datasheet]** tube data sheet or textbook algebra,
**[forum]** forum-level, **[assumed]** a common schematic value not found in our sources, **[ours]** a
choice with no source, marked so it can be replaced when a source turns up.

## Signal level and latency
- 0 dBFS = 1 V at the first pedal [ours; DI peaks −18…−12 dBFS ≈ 0.13–0.25 V, forum]. INPUT trims it.
- Overdrive, drive and amp run at 2× with Polish's halfband (47 taps, Kaiser β 8): 23 samples each,
  **69 samples = 1.44 ms at 48 kHz** in any order, inside the 1.5 ms live-play target. Blocks that are off
  still pass through their filters so the latency never changes. Measured worst alias at the hottest amp,
  full volume, 1.3 kHz, no cabinet: **−40.2 dB** (Distortion's 4× path: −41.8 dB).
- CPU, release build: 2.5 % of one core with the defaults, 8.7 % with every block on.
- Mono blocks (everything through the cabinet) play the sum of both channels; modulation, delays and reverbs
  are stereo.

## Amps
Model (Pakarinen & Yeh 2009, the real-time route): each tube stage = static clip at the grid → linear stage
gain with its cathode-bypass shelf → the passive network after it, solved from its parts (`dsp::network`,
checked against Yeh & Smith's closed-form Bassman stack to 0.05 dB) → power section: inverter gain,
push-pull clip at the power tubes' bias, global negative feedback solved in the same sample, supply sag.

Triode stages [datasheet]: 12AX7 µ = 100, rₐ = 62.5 kΩ, Child law through Ia = 1.2 mA at 250 V / −2 V;
operating point on the load line from a 290 V supply (the Top Boost's node [src], used for all [assumed]).
Grid clip knees: grid conduction at +Vk, cutoff at (B+ − Va)/A. Inverter: long-tail pair, 100 kΩ loads,
µRl/(Rl + rₐ)/2 = 30.8 [derived] (Ampbooks AD15's inverter: 27 dB [src]).

| Amp (UI name) | Stages and networks | Tone stack | Power |
|---|---|---|---|
| Honey 59 (5F6-A) | 12AY7 (µ 44, rₐ 25k [datasheet]), 820 Ω/250 µF shared [src: Ampbooks], 100k plate [derived: Ampbooks' 31 dB and 20 kΩ out] → 0.02 µF [src: Ampbooks], 1 MΩ volume → 100k/820 Ω [assumed] → cathode follower | Yeh & Smith fig. 1: 250 pF, 20 nF, 20 nF, 250k, 1M, 25k, 56k [src]; 1.3 kΩ source [src: Robinette] | 6L6 −52 V [forum]; NFB 56 kΩ [src] into 5 kΩ [src: Marshall's early presence pot], 40 W/2 Ω [assumed]; tube rectifier |
| Blackline (AB763) | 100k/1.5 kΩ unbypassed [src] → stack → 1 MΩ volume; 100k/820 Ω/25 µF [src] → 0.047 µF, 220k mixer [src] | 250 pF [src], 0.1 µF [src], 0.02 µF [derived], 100k slope [src], 250k treble [src], 250k bass [assumed], 6.8k mid [src]; plate-driven | 6V6 −35 V [forum]; NFB 820 Ω [src; Premier Guitar: Fender's usual value] into 47 Ω [assumed: a "47" near the tail on Robinette's annotated schematic, unreadable in text], 22 W/8 Ω [assumed]; GZ34 [src] |
| Gold Panel (1959 bright ch.) | 100k/2.7 kΩ/0.68 µF [src] → 0.0022 µF [src] → 1 MΩ volume → 470k ∥ 470 pF mixer [src] → 100k/820 Ω [src] → CF | 500 pF, 22 nF, 22 nF, 33k [src: JMP50, same topology]; 250k/1M/25k pots [src: Yeh] | EL34 −36 V [src: Hiwatt EL34]; NFB 100 kΩ [src] into 22k ∥ 4.7k [src], 100 W/4 Ω; solid state [src] |
| Eighty Lead (2203) | 100k [forum: stock 100k] / 2.7 kΩ [src: Robinette] / 0.68 µF [assumed: the Plexi's] → 0.022 µF [src] → 1 MΩ volume + 0.001 µF bright [src] → 470k ∥ 470 pF [src] → cold clipper 100k/10 kΩ [src] → 100k/820 Ω [src] → CF | as Gold Panel → 1 MΩ master [ours: master pot value] | as Gold Panel |
| Chime 30 (AC30 TB) | 500 kΩ log input volume + 100 pF [src] → 100k/1.5 kΩ/25 µF [src] → CF → Top Boost stack → 220k/220k [src] → 220k/1.5 kΩ unbypassed (≈ 30 dB [src]) | 50 pF, 1M log treble, 22 nF, 22 nF, 100k shunt, 10k, 1M log bass [src: OS/010 read by eye; **connection order reconstructed**] | 4×EL84 −10 V [src]; no NFB [src]; cut 220k + 4.7 nF [src: Vox cut reference]; GZ34 [assumed] |
| Studio 100 (DR103) | 220k/1.5 kΩ/100 µF → 0.01 µF, 470k volume, 470k mixers → 220k/2.2 kΩ unbypassed → CF → stack → 220k, 470k master → 100k/2.2 kΩ/0.047 µF → 0.022 µF ∥ 1.8M, 1M → CF [redraw: Huss S/N 903] | 100 pF, 0.047 µF, 0.047 µF, 100k slope, 220k/470k/22k pots [redraw]; CF 617 Ω [src: Ampbooks] | ECC81 inverter, 82k/91k [redraw]; 4×EL34 −38 V [src: later factory sheet]; NFB 10 kΩ from 16 Ω into 2.2 kΩ, 100 W (≈ 17 dB, Ampbooks: 15 dB) [redraw/derived]; silicon bridge |
| Chime 15 (AC15) | EF86: 220k plate, 2.2 kΩ/25 µF, ~90 V plate from 291 V [src], gain 180 [datasheet] → 0.01 µF [src] → 1 MΩ volume [assumed] → 220k inverter grid [src] | none (top cut 250k + 0.005 µF [src, weak]) | 2×EL84, 13.9 V cathode [src]; no NFB [src]; tube rectifier [assumed] |

Supply sag [forum → derived]: 15 % of the power headroom at full power with a tube rectifier, 11 % solid
state; attack 3.8 ms (240 Ω × 16 µF), release 160 ms (10 kΩ × 16 µF). Full power reads −6 dBFS [ours].

Not built (data gaps, research round 4): Mesa Mark IIC+ and Dual Rectifier (no values), Orange OR120 (tone
stack wiring and FAC unknown); presence controls (the feedback network's presence
corner is not in our sources).

### Measured (−12 dBFS 110 Hz sine; `print_amp_measurements`)
Multitone distortion by volume (`print_multitone_by_volume`, Polish Distortion's metric):

| Amp | 0.1 | 0.2 | 0.3 | 0.5 | 0.8 | 1.0 |
|---|---|---|---|---|---|---|
| Honey 59 | 1.5 | 7.7 | 16.1 | 24.5 | 29.0 | 30.3 |
| Blackline | 0.9 | 1.5 | 4.5 | 19.2 | 27.1 | 28.5 |
| Gold Panel | 4.2 | 17.3 | 24.9 | 29.2 | 31.7 | 32.1 |
| Eighty Lead | 25.9 | 29.1 | 31.5 | 32.9 | 33.1 | 32.6 |
| Chime 30 | 0.0 | 0.1 | 0.3 | 2.3 | 18.7 | 32.4 |
| Chime 15 | 3.7 | 12.5 | 20.8 | 28.6 | 31.4 | 31.6 |
| Studio 100 (master 0.5) | 1.8 | 1.9 | 2.9 | 34.2 | 26.2 | 25.8 |

Default volume 0.2: the Blackline's 1.5 % sits under polish-dsp's 3 % "heavy" line.

## Cabinets
Speaker datasheet curves (round 2, read at ±2 dB) fitted by `tools/fit_rig_cabinets.py`: high-pass,
three bells, 4th-order low-pass. Worst point: Thirty (V30) 1.8 dB, Blue 2.0 dB, Heavy (G12H) 1.9 dB. The
Greenback sheet was left out (its axis says impedance, not pressure); its place is taken by Polish
Distortion's measured closed 4×12 (Aiken, G12M-25, SM57). Each cabinet is normalised to 0 dB at its peak.
The datasheet curves are bare speakers: no box resonance or microphone. No 2×12 / 1×12 cabinet measurement
or GPL-compatible IR pack was found. **Your IR**: Distortion's loader (now `polish_dsp::impulse`): first
channel of a WAV, up to 2 s, resampled, its 80 Hz–8 kHz peak set to 0 dB, convolved per 32-sample chunk with
no added latency.

## Pedals
| Pedal | Model and numbers |
|---|---|
| Overdrive | Polish Distortion's Tube Louder (Yeh DAFx-07: 720 Hz clip-stage high-pass, 51k + D·500k, 51 pF) [src] |
| Drive | Distortion's Chief, Mice, Yellow Drive, Big Quilt circuits |
| Wah | band-pass 440 Hz–2.2 kHz, peaks +25 → +19 dB (Holters & Zölzer DAFx-11 fig. 4) [src]; Q 4.7 = R7·√(C1/L1) [derived]; −13 dB for large signals (their fig. 5) [src] |
| Auto-wah | the wah's filter driven by an envelope (attack 10 ms, decay 300 ms default) or an LFO. **Best available**: no original-unit numbers; Beigel-type ranges and the generic 5–20 / 100–500 ms description [unverified] |
| Compressor | attack 5 ms, release 224 ms (CSP-202 data sheet: 5 ms; 50 ms–1 s) [unverified]; ratio 4:1 [ours, inside the recalled 3–10:1]; makeup keeps a 0.25 V peak at its level |
| Graphic EQ | GE-7 centres 100 Hz–6.4 kHz, ±15 dB, top band a shelf [src]; Q 1.414 (one octave) [derived] |
| Gate | Polish Dynamics' gate and its defaults (−40 dB, 150 ms release, 4 dB hysteresis) |
| Chorus, flanger, phaser | Polish Modulation's engines and defaults (±8 ¢) |
| Delay | Polish Delay's line, loop filters and defaults (300 ms, 25 %, −9.6 dB echo level from its C50 target) |
| Echo (tape) | Delay's wobble and loop drive; time glides like the RE-201 motor (1.89 s longer / 1.07 s shorter to 86 %) [src: Downing & Terjesen]; tone shelves at 750 Hz [src], ±12 dB [ours] |
| Spring | Parker 2011 structure: low-chirp loop, 60 stretched allpasses (k = 2, a = 0.6), 4 kHz band limit [src: US 8,391,504]; loop 33/39 ms and decay 2 s are **[ours]**: no tank values found |
| Reverb | `polish_dsp::reverb` (Room, Plate, Hall) |

Default order (general practice, pedals.md §9): wah → auto-wah → compressor → overdrive → drive → gate → EQ
→ amp → cabinet → phaser → flanger → chorus → delay → echo → spring → reverb.

## Presets
Bands: Polish Distortion's multitone bands; clean presets under polish-dsp's 3 % "heavy" line; crunch and
lead 30–45 %; fuzz above 35 % (through a cabinet the metric tops out near 40 %: the 4×12's 4.8 kHz
low-pass removes the 8 kHz test tone). Output trims level-match each preset to its input on a strummed guitar
(Karplus-Strong E major, peaks −12 dBFS). Reverbs use the space, decay and mix of Polish Reverb's "Guitar
room" and "Ambient guitar".

| Preset | Chain | Multitone | Level |
|---|---|---|---|
| Clean amp | Blackline 0.2 → Closed 4×12 | 1.5 % | −0.04 dB |
| Clean jangle | Compressor → Chime 30 0.5 → Blue 1×12 → spring | 2.2 % | −0.03 dB |
| Crunch | Gold Panel 0.6 → Closed 4×12 → room | 30.1 % | −0.18 dB |
| Boosted lead | Overdrive (drive 0) → Eighty Lead 0.5 → Thirty 1×12 → room | 31.0 % | −0.62 dB |
| Fuzz wall | Big Quilt 0.8 → gate → Honey 59 0.1 → Closed 4×12 | 40.6 % | +0.03 dB |
| Dream pop | Blackline 0.2 → chorus → tape echo → hall 3.5 s | 1.5 % (dry) | +0.63 dB |

## Tests
Solver vs Yeh & Smith (0.05 dB), triode operating point and bypass shelf, every amp limits a loud input,
treble/bass knobs move their bands, cabinets on their datasheet points, GE-7 centres, wah sweep, compressor
level, echo timing, spring decay, latency 69 samples and a clean delay with everything off, block order is a
permutation and changes the sound, aliasing, presets level-matched, presets in their bands, presets round
trip over a used state, NaN/extreme stress over every parameter at 44.1 and 192 kHz.
Listening files: `cargo test -p polish-rig --release render_wavs -- --ignored` → `renders/rig/`.
