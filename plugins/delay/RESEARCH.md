# Polish Delay — research summary

Tempo-synced echo with ping-pong, tape wobble, filters and saturation in the feedback loop, and ducking.
Raw notes and source status: `research_notes/Delay/2026-11-21-sources.md`. Every number below has a
source or a derivation; "practice" marks studio convention without a primary source.

## Chain
Input → duck follower (reads the input) → delay line(s) → **loop:** low cut → high cut → tape drive →
× feedback (ping-pong: crossed) → back into the line. Echo out → × Echo level × duck dip → + dry
(Insert) or alone (Send) → output → level-matched bypass.
Filters and drive sit inside the loop, so each repeat is darker, thinner and softer than the last, as on
tape (Chowdhury DAFx-19 eq. 13: spacing loss e^(−kd) per pass) and BBD units (Raffel & Smith DAFx-10).

## Modules and numbers
| Module | Design | Default | Range | Source |
|---|---|---|---|---|
| Time | host tempo × note (1/32 … 1/1, straight / dotted ×1.5 / triplet ×⅔), or free ms; 120 BPM if the host gives none | Sync, 1/4 | 1 ms … 4 s | music arithmetic; Vocal's delay (1/4) |
| Time change | glides 50 ms (digital) instead of jumping; no click | | | Vocal's delay |
| Line | `polish_dsp::filters::FractionalDelay` (cubic Hermite) | | | Dattorro 1997: linear interpolation muffles and flutters a modulated line |
| Feedback | loop gain g | 25 % | 0–95 % | each repeat 20·log10 g dB (−12 dB at 25 %); Vocal default 25 % |
| Low cut (loop) | 2nd-order high-pass | 200 Hz | 20–1000 Hz | Vocal's delay (Pestana, Reiss & Barbosa); practice 200–300 Hz |
| High cut (loop) | 2nd-order low-pass | 4.5 kHz | 1.5–20 kHz | Vocal's delay; BBD echoes down to 1.5 kHz (Raffel & Smith) |
| Drive (loop) | level-normalised tanh, `polish_dsp::shaper` (ADAA), small-signal gain 1 | 0 % | 0–100 % (0…+18 dB into the curve) | shaper reuse; tape saturation softens peaks only |
| Wobble | delay modulation: wow (0.46 Hz sine + slow random drift) + flutter (0.79 Hz capstan with 2nd and 3rd harmonics, 230 : 80 : 99) | 0 % | 0–100 % = 0–2 % peak pitch deviation | CHOWTape (TC-260 measurement) shapes; depth from FM threshold below |
| Ping-pong | two lines, mono input into the left, feedback crossed; Width blends L/R echoes toward the middle | off, Width 100 % | 0–100 % | standard ping-pong; mono sum = plain delay (echoes never overlap) |
| Duck | Vocal's measured ducker with a threshold: presence 0 → 1 over (threshold − 20 dB) … threshold, follower 5 / 20 ms, presence up 10 / down 100 ms, 10 dB dip at 100 % | 0 %, −30 dBFS | 0–100 %, −60…0 dBFS | Vocal part 1.5 (user 2026-11-19: back within 0.36 s) |
| Echo level | gain of the echoes against the dry signal | −9.6 dB (solved: C50 +9.5 dB) | −60 (off)…0 dB | Reverb C50 bands |
| Mode | Insert (dry + echoes) / Send (echoes only, for an FX track) | Insert | | |

**Wobble depth** (derived): delay D0 + A·sin(2πft) shifts pitch by 2πfA at the peak. Just-audible FM at
a 4 Hz rate is ≈ 0.7 % of the carrier peak-to-peak above 500 Hz (Zwicker & Fastl), so ≈ 0.35 % peak ≈
6 cents. Wobble 100 % = 2 % peak (34 cents).

**Latency:** 0 samples (no look-ahead, no oversampling; ADAA needs none). Reported as 0 and tested.

## Objective "working / overdone" metrics (readouts and tests)
| Metric | How | Working | Overdone |
|---|---|---|---|
| Clarity C50,mid | impulse through the plugin as set (duck off), 500 Hz + 1 kHz octaves, each channel as one microphone (LESSONS 2026-11-09) | Reverb's bands: subtle ≥ +10, clear +3…+10 | spacious 0…+3, washed out < 0 dB |
| Tail | time for the echoes to fall 60 dB: T · 60 / (−20·log10(g·\|H(1 kHz)\|)) | ≤ 2 bars | > 4 bars: echoes pile into the next phrase |
| Loop stability | max over 20 Hz–20 kHz of g·\|H\| | < 1 (always true at ≤ 95 % with these filters) | runaway only with drive, which bounds it |
| Mud | echo energy below 200 Hz against the dry's, pink-noise input | echo ≥ 6 dB further down than at 1 kHz | low cut < 80 Hz with feedback > 50 % |
| Wobble | peak pitch deviation of a 1 kHz tone through one echo | < 0.35 % subtle, 0.35–1 % tape | > 1 % seasick |
| Drive | `distortion::multitone_percent` of one echo | Distortion's "warm" band | Distortion's "overdone" band |

C50 of dry + echoes when T ≥ 50 ms and the filters are flat at 500 Hz–1 kHz (derived):
`C50 = −10·log10(L² / (1 − g²))`, L = first-echo gain. At 25 % feedback: C50 +10 → first echo −10.3 dB;
+6 → −6.3 dB. The plugin measures it from the impulse response instead (filters, ping-pong and
wobble included).

## Assistant
A delay's "right amount" is the echo level, and it depends only on the settings, not the input. Like
Polish Reverb's clarity readout: the plugin measures C50 for the current settings (≈ 50 ms of CPU on the
analysis thread, after the knobs settle) and shows the verdict; **FIT LEVEL** sets Echo level so C50 hits
the target. Presets are solved the same way.

**Target (user 2026-11-21: +10 dB, top of "clear"):** built as **+9.5 dB**, half a dB under the "subtle"
border (under C50's 1 dB JND), so a fitted level reads "clear", not "subtle".

## Presets (echo level solved to C50 +9.5 dB at 120 BPM, `print_presets`; test ±0.5 dB)
| Preset | Time | Feedback | Low / high cut | Drive / wobble / duck | Echo level |
|---|---|---|---|---|---|
| Vocal slap | 110 ms | 0 | 200 / 4.5 k | – | −9.3 dB |
| Vocal 1/4 ducked | 1/4 | 25 % | 200 / 4.5 k | duck 50 % | −9.6 dB |
| Vocal dotted 1/8 ping-pong | 1/8 dotted | 30 % | 200 / 5 k | duck 50 % | −6.7 dB |
| Guitar slapback (tape) | 120 ms | 10 % | 150 / 3 k | 30 % / 15 % | −9.2 dB |
| Guitar dotted 1/8 | 1/8 dotted | 45 % | 250 / 5 k | wobble 10 % | −10.2 dB |
| Ping-pong 1/8 | 1/8 | 35 % | 200 / 6 k | – | −6.9 dB |
| Tape echo | 1/4 | 40 % | 150 / 3 k | 40 % / 25 % | −9.9 dB |
| Dark analog | 1/4 | 40 % | 100 / 1.5 k | drive 20 % | −8.8 dB |
| Dub throw (send) | 1/4 dotted | 70 % | 300 / 2.5 k | 30 % / 15 % | 0 dB (Send) |
Ping-pong presets sit ~3 dB louder: each side hears every other echo. Ducked presets are measured
unducked (the gaps between phrases, the worst case). No doubler preset: a delay echo of a mono source is
mono; Polish Vocal's doubler does that job.

## Measured (2026-11-21, `cargo test -p polish-delay -- --nocapture`)
One loop pass at defaults: 50 Hz −24.1 dB, 1 kHz −0.02 dB, 12 kHz −20.8 dB. Drive 100 %: −60 dBFS echo
−0.02 dB, 0.5 peak −9.8 dB. Feedback 50 %: second echo −6.14 dB. 95 % + drive 100 %: peak 0.13 over 60 s.
Wobble 25 % / 100 %: measured peak swing 0.499 % / 1.996 % (set 0.5 / 2.0 %). Duck 100 %: −10.0 dB while
playing, back within 0.5 dB 0.36 s after. C50 of 25 % feedback at −10 dB: +9.72 dB, closed form +9.72 dB.

## Tests (one per block; sine in, measure out)
| Block | Test |
|---|---|
| Time | impulse lands at 60000/BPM × note (1/4, dotted 1/8, 1/8T at 120 BPM) within 1 sample; free ms exact |
| Feedback | second echo / first echo = 20·log10 g ± 0.2 dB with filters wide open |
| Stability | 95 % feedback + drive 100 %: finite and < 0 dBFS + headroom after 60 s |
| Low / high cut | 50 Hz and 12 kHz sines lose ≥ the 2nd-order slope per pass; 1 kHz passes ± 0.5 dB |
| Drive | 0 % bit-identical to no drive; 100 % multitone % in the expected band; small signals unchanged ± 0.1 dB |
| Wobble | 1 kHz tone through one echo: measured peak pitch deviation = setting ± 10 %; 0 % = no modulation |
| Ping-pong | first echo only in L, second only in R; Width 0 → L = R |
| Duck | 100 %: echoes −10 dB while the input is above threshold, back within 0.5 dB 0.4 s after it stops |
| Mode | Send: no dry in the output; Insert: Echo level −∞ passes the dry untouched |
| Latency | reported 0; dry path sample-exact |
| Presets | each preset's C50 within ± 0.5 dB of its target |
