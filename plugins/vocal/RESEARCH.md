# Polish Vocal — research summary (build spec)

Raw notes and sources: `research_notes/Polish Vocal/vocal_chain_research.md`. "practice" = engineering
practice, no controlled study found; those numbers are open questions for the user.

## Chain (signal order)
Noise reduction → gate → breath control → high-pass + EQ → compressor → de-esser → saturation (2×
oversampled) → doubler → [delay send ∥ reverb send] → output. Restoration first (needs raw dynamics);
de-esser after the compressor (fast compression lifts sibilance); time effects last as parallel sends.

## Modules
| Module | Method | Fixed numbers | Source |
|---|---|---|---|
| Noise reduction | STFT, Hann² WOLA, 75 % overlap; Wiener gain ξ/(1+ξ) with decision-directed ξ (α = 0.98), ξ_min = −25 dB; gain floor = −Amount | frame 1024 @ 44.1/48 kHz (≈ 21 ms; 2048 @ 88.2/96 kHz) | Ephraim & Malah 1984, Cappé 1994, Loizou 2013 |
| Noise estimate | **Adaptive**: minimum statistics — power smoothed (0.85), minimum over 8 sub-windows ≈ 1.5 s, × bias 3.0 (measured: steady noise reads 0.0 dB off). **Learn**: average power while LEARN is on, kept with the project | 1.5 s window | Martin 2001/2006 |
| Gate | downward expander on 5 ms RMS, hysteresis 4 dB, attack 1 ms, hold 60 ms, release 150 ms, range (floor) instead of mute | | practice |
| Breath control | "unvoiced" = smoothed zero-crossing rate > 2500 /s (breath noise centred 1.6–1.7 kHz ≈ 3–4 k crossings/s; vowels 0.4–1.6 k/s); "quiet" = 20 ms RMS ≥ 15 dB under the voice reference (voiced peak, falling 3 dB/s); both → turned down by Amount, attack 10 ms, release 60 ms | | Nakano 2008, Ruinskiy & Lavner 2007 |
| High-pass | 4th-order Butterworth, 20–300 Hz | | practice 80–120 Hz |
| EQ | bell "body" 100–1000 Hz, bell "presence" 1–8 kHz (Q 1), high shelf "air" 5–16 kHz, ±12 dB | | Sundberg 1974 (singer's formant 2.5–3.5 kHz) |
| Compressor | `polish_dsp::compressor` (feed-forward, soft knee 6 dB), stereo-linked peak detector | | Giannoulis et al. 2012 |
| De-esser | LR4 split at Frequency; both band powers over the same 5 ms window; reduce the high band when it comes within −6 dB of the whole signal, ratio 4; the reduction has attack 1 ms, release 60 ms, at most Range dB; nothing below −70 dBFS | | Polish Distortion de-esser, US2022262387A1 |
| Saturation | 2× oversampled; Tube: tanh(g(x+b)) − tanh(gb), b = 0.25 (even harmonics) + 10 Hz DC block; Tape: tanh(gx) (odd); output ÷ small-signal gain so quiet signals keep their level; g = −18…+6 dB for Drive 0…1; Mix | latency 47 samples | Tan, Moore & Zacharov 2003 |
| Doubler | 2 voices, 18 ms and 26 ms, each ±1.5 ms at 0.23 / 0.31 Hz (≤ 5 cents), voice 1 left, voice 2 right, Width | | ADT practice, Haas |
| Delay | tempo-synced (host tempo, 120 BPM if none), feedback through HP 200 Hz + LP 4.5 kHz, ping-pong off | ≤ 4 s | Pestana, Reiss & Barbosa |
| Reverb | Polish Reverb's 16-line FDN (copied, see report), damping 0.25, size 0.5, low cut 200 Hz, high cut 8 kHz | | plugins/reverb/RESEARCH.md |

**Latency**: noise-reduction frame (1024 samples at 44.1/48 kHz, 2048 at 88.2/96 kHz) + 47 (oversampler)
= 1071 samples at 48 kHz (22.3 ms). Constant, reported to the host; the level-matched bypass delays the
dry signal by the same amount. **RECORDING** (user, 2026-11-09) gives 0 samples for tracking: noise
reduction is left out and saturation runs at the base rate without oversampling; the plugin reports the
new latency when the switch flips (nice-plug: CLAP latency `changed`, VST3 `restartComponent(kLatencyChanged)`).
Tests: an impulse peaks at exactly the reported latency in both states (1071 and 0).

## Parameters (defaults)
| Module (On default) | Parameter | Range | Default | Why |
|---|---|---|---|---|
| Noise (off) | Amount | 0–24 dB | 12 dB | 10–15 dB natural, > 18 dB processed (Cappé floor, practice) |
| | Mode | Adaptive / Learned | Adaptive | Martin 2001 needs no setup |
| Gate (off) | Threshold | −90…−20 dBFS | −55 dBFS | between a −70 dBFS room and a −18 dBFS RMS vocal |
| | Range | 0–40 dB | 12 dB | floor keeps room tone (practice) |
| Breath (off) | Amount | 0–24 dB | 8 dB | turned down 6–12 dB, not off (practice) |
| EQ (on) | High-pass | 20–300 Hz | 80 Hz | below a bass voice's E2 (82 Hz) |
| | Body / Presence / Air gain | ±12 dB | 0 dB at 300 Hz / 3 kHz / 10 kHz | neutral |
| Compressor (on) | Threshold | −60…0 dBFS | −24 dBFS | vocal recorded at −18 dBFS RMS (EBU R68) → ≈ 3–6 dB GR |
| | Ratio | 1–10 | 3:1 | practice 2–4:1 |
| | Attack / Release | 0.1–50 ms / 20–500 ms | 5 ms / 80 ms | practice 5 ms / 40–100 ms |
| | Makeup | 0–24 dB | 6 dB | = the average GR on the −18 dBFS RMS test voice (measured 6.3 dB; was 3 dB, which left the voice 3.3 dB quieter, REAPER regression 2026-11-25) |
| De-esser (on) | Frequency | 3–10 kHz | 6 kHz | /s/ peaks 6.4 kHz (men) – 9 kHz (women) |
| | Range | 0–12 dB | 6 dB | practice −3…−8 dB |
| Saturation (off) | Style | Tube / Tape | Tube | |
| | Drive | 0–100 % | 30 % | lands in the "clean/warm" band (measured below) |
| | Mix | 0–100 % | 100 % | |
| Doubler (off) | Amount / Width | 0–100 % | 50 % / 100 % | voices −6 dB under the lead |
| Delay (off) | Time / Feedback / Level | note values / 0–90 % / −40…0 dB | 1/4 / 25 % / −18 dB | |
| Reverb (on) | Space / Decay / Pre-delay / Level | Room·Plate·Hall / 0.2–8 s / 0–150 ms / −40…0 dB | Plate / 1.6 s / 30 ms / −6 dB | Polish Reverb "Vocal plate"; level measured to C50 +6 dB ("clear") |
| Output | Gain | ±12 dB | 0 dB | |

## Assistant (listens ≥ 8 s of input, then Suggest or Apply)
| Measure | Rule |
|---|---|
| Noise floor = 5th percentile of 50 ms RMS | > −70 dBFS → Noise on, Amount = clamp(floor + 75, 6, 18) dB (noise to ≈ −75 dBFS, never past 18 dB) |
| Voice level = 10th / 50th / 90th percentile of 50 ms frame peaks over frames ≥ 20 dB (RMS) above the floor | (peaks, because the compressor detects peaks) |
| Gate | floor more than 25 dB under the voice's 10th percentile → Gate on, threshold halfway (dB) between them |
| F0 (autocorrelation, 12 kHz, voiced frames) | High-pass = clamp(0.7 × F0 10th percentile, 60, 160) Hz |
| Sibilance = LTAS peak 4–10 kHz over unvoiced loud frames | De-esser frequency = that peak (rounded to 100 Hz) |
| Spread = p90 − p10 | Compressor threshold = p10, ratio = clamp(spread / 6 dB, 1.5, 6), makeup = (p50 − p10)(1 − 1/ratio) |
| Octave LTAS vs IEC 60268-16 speech shape | body (250 Hz) or presence (2–4 kHz) more than 3 dB off → correct by half, at most ±3 dB |

## Presets (vocal recorded near −18 dBFS RMS; the assistant fits thresholds to the actual take)
Genre leads and roles; delay/reverb norms per genre (practice, Pestana/De Man on amounts), every
saturation preset checked against the multitone bands, every reverb mix kept "clear" (C50 ≥ +3 dB).

## "Overdone" readouts in the GUI
Compressor GR > 10 dB → WARN; Noise Amount > 18 dB → WARN; saturation multitone > 3 % → "heavy".

## Measured (2026-11-09, 48 kHz)
`cargo test -p polish-vocal --release -- --nocapture --test-threads 1`; presets with
`cargo test -p polish-vocal --release -- --ignored --nocapture print_presets`.
| Module | Test signal | Result |
|---|---|---|
| Noise reduction, adaptive | 1 kHz phrases (1 s on, 0.6 s off) over white noise at −50 dBFS, Amount 12 dB | pauses −11.7 dB, tone 0.00 dB |
| Noise reduction, learned | 1 s of the noise learned first | pauses −11.7 dB, tone 0.00 dB |
| Minimum statistics | steady white noise | estimate 0.0 dB off the true bin power (bias 3.0; 1.6 read −2.7 dB) |
| Gate | voice −20 dBFS, then room −70 dBFS; threshold −50, range 12 | voice ±0.00 dB, room −11.8 dB |
| Breath control | 200 Hz vowel −14 dBFS, then 0.4 s of 0.8–3 kHz noise 27.5 dB quieter; Amount 8 | breath −7.6 dB, vowel 0.00 dB |
| High-pass 100 Hz | — | −3.01 dB at 100 Hz, −24.1 dB at 50 Hz, −0.24 dB at 143 Hz (= corner/0.7) |
| Compressor | 0 dBFS square, −20 dB threshold, 4:1 | 15.0 dB reduction |
| De-esser | 80 ms "s" (noise > 5 kHz, −16 dBFS) every 400 ms, 300 Hz vowel; Range 6 | "s" −3.2 dB, vowel 0.00 dB |
| Saturation, Tube | multitone, Drive 0 / 0.3 / 0.6 / 1 | 0.11 / 0.57 / 2.85 / 18.7 % |
| Saturation, Tape | same | 0.04 / 0.20 / 1.04 / 7.6 % |
| Doubler | 0.5 sine, Amount 100 % | peak 1.00 (lead + one voice), drift ≤ 5.1 cents |
| Delay | impulse, 1/8 at 120 BPM, feedback 90 % | first echo at 250.0 ms; < −60 dB after 30 s |
| Whole chain | everything on, noise + tone 8 s then 12 s silence | finite, peak < 8 |
| Latency | impulse with everything off | 1071 samples at 48 kHz, unity gain |

**Presets** (reverb level solved to the C50 target; C50,mid of dry + delay + reverb at 120 BPM):
| Preset | Target C50 | Reverb level | Saturation |
|---|---|---|---|
| Pop lead | +6 | −6.0 dB (plate 1.6 s) | 0.57 % |
| Rock lead | +6 | −5.5 dB (plate 1.2 s) | 1.28 % |
| Hip-hop hook | +12 | −12.0 dB (room 0.8 s) | 0.27 % |
| R&B lead | +6 | −7.0 dB (hall 2.2 s) | 0.43 % |
| Country lead | +6 | −6.0 dB (plate 1.4 s, 1/16 slap) | 0.20 % |
| Indie / folk lead | +6 | −5.0 dB (room 0.7 s) | 0.16 % |
| Metal lead | +6 | −6.0 dB (plate 1.8 s) | 2.19 % |
| Jazz lead | +6 | −6.5 dB (hall 1.9 s) | off |
| Backing / choir | +6 | −6.0 dB (hall 2.0 s) | off |
| Doubles | — (dry; the lead's reverb carries them) | off | off |
| Rap verse | +12 | −11.0 dB (room 0.5 s) | 0.35 % |
| Spoken word | +12 | −10.0 dB (room 0.4 s) | off |
| Podcast | — (dry) | off | off |
Default (plate 1.6 s, −6 dB): C50 ≈ +6 dB, "clear".

**Assistant** on a synthetic take (150 Hz voice, phrases −12…−24 dBFS, "s" near 7 kHz, room −55 dBFS):
floor −55.0 dBFS → noise reduction 18 dB, gate −36 dBFS; F0 150 Hz → high-pass 105 Hz; "s" 6.9 kHz;
spread 12 dB → 2.0:1 from −16 dBFS, makeup 4 dB; presence −7 dB vs the speech shape → +3 dB.

## Part 1.5 (2026-11-19): ideas from This Is The Voice
Rebuilt in Rust from the ideas and numbers of **This Is The Voice** (Pierre-Alain David,
github.com/pehadavid/ThisIsTheVoice, MIT; register table from its `src/dsp/VoiceRegister.hpp`); no code
ported. Each number checked against our own research below. **No new module adds latency**:
`new_modules_add_no_latency` feeds a 1 kHz tone with each module on and finds the first sound at sample 0
in RECORDING and at the same place as with everything off while mixing (within the oversampler's rise;
Telephone's 300–3400 Hz band adds 17 samples of rise at 48 kHz). Fuzz/crush's sample-and-hold captures its
first sample right after a reset (shared fix 2026-11-19), so it needs no allowance.

**Chain now:** input gain → NR → gate → breath → EQ (dynamic air) → compressor → COMPRESS macro → de-esser
→ saturation (Tube / Tape / Telephone / Fuzz-crush) → [duck follower] → doubler → delay ∥ reverb (ducked).

| Feature | This Is The Voice | Ours | Why / check |
|---|---|---|---|
| Ducking follower | 5 ms / 50 ms on the processed voice | 5 ms / **20 ms**, on the voice after saturation, before the effects | **our deviation** (user, 2026-11-19): theirs left 3.8 dB of a 10 dB dip 0.45 s into a gap and needed ≈ 1 s to let go; ours is back within 0.5 dB **0.36 s** after the phrase (0.2 dB left at 0.45 s), still −10.0 dB while singing |
| Presence | 0 → 1 over −50…−30 dBFS, up 10 ms, down 300 ms | up 10 ms, down **100 ms** (same deviation) | assumes the voice near −18 dBFS RMS (Auto Level); a −40 dBFS rumble reads as voice, so the EQ high-pass matters |
| Duck depth | echo 10 dB, reverb 6 dB | same at Duck 100 %; default **50 %** | De Man 2017: too much reverb hurts more than too little → dip it under the words |
| Register high-pass | 65 / 90 / 120 Hz | same | = 0.7 × low F0 of 93 / 129 / 171 Hz, our part-1 rule (fundamental −0.24 dB) |
| Register body | 150 / 180 / 220 Hz | 250 / 300 / 370 Hz (our 300 Hz × their ratios) | our Body is the 200–500 Hz mud bell, theirs a warmth band |
| Register presence | 4 / 4.5 / 5 kHz | 2.7 / 3.0 / 3.3 kHz (our 3 kHz × their ratios) | Sundberg: singer's formant 2.5–3.5 kHz, rising with voice type |
| Register de-esser | 5.5 / 7 / 8.5 kHz | 5.0 / 6.0 / 7.5 kHz | /s/ peaks 6.4 kHz (men) – 9 kHz (women): split 1–1.5 kHz under the peak so most of the "s" is above it |
| Dynamic air | air backs off on "s" | air shelf share = 1 − de-ess reduction / 6 dB, from the de-esser one sample earlier | — |
| COMPRESS | parallel + serial + limiter; gap 25 → 16 → 8 dB; peaks ≤ −2 dBFS | parallel −40 dBFS 10:1 +12 dB under the voice; serial −20 dBFS, ratio 1 → 5:1 (× macro²); makeup 0 / 3.1 / 4.7 dB, measured on the **Auto-Levelled** test voice (+2.2 dB: its loud phrases at −15.8 dBFS RMS); limiter −2 dBFS, no look-ahead, 50 ms release | tuned to their ratios of the gap (0.64 / 0.32) |
| Auto Level hint | — | WARN under COMPRESS's gain reduction when COMPRESS > 0 and the voice (same measure as Auto Level, last 10 s, after Input) is more than **3 dB** from −18 dBFS RMS | measured below: the "level within 2 dB" promise holds ±3 dB at 100 %, ±4 dB at 50 % |
| Auto Level | 10 s of 50 ms windows > −50 dBFS, crest ≤ 24 dB, finite; **median** RMS → −18 dBFS | same windows; **energy mean** of the windows within 20 dB of the 95th percentile | the median jumps between loud and quiet phrases (second run asked +9.6 dB more); −18 dBFS RMS = EBU R68 alignment |
| Test voice | moving pitch/vowels, loud/quiet phrases, "s", rumble | 2 s phrases + 0.5 s gaps, loud at −18 dBFS RMS / quiet 18 dB lower, 140 → 200 Hz glide + 5 Hz vibrato, /a i u/ formants (Peterson & Barney), 60 ms "s" (noise > 5 kHz, replacing the vowel) every 0.75 s, 45 Hz rumble at −40 dBFS | `dsp::test_signal::test_voice` |

**Assistant + register:** the assistant picks the register from the lowest notes (< 110 Hz male, > 160 Hz
female), takes its body and presence frequencies, and keeps its own measured high-pass and de-esser
frequency. Clicking a register in the GUI sets all four frequencies; a preset or the assistant setting
the register does not move them.

### Measured (2026-11-19, 48 kHz, standard test voice)
| Control | Result |
|---|---|
| COMPRESS (Auto-Levelled voice) | loud/quiet gap 16.9 dB (the rumble fills the quiet phrases) → 9.8 dB at 50 % → 5.4 dB at 100 % (0.58 / 0.32 of the gap); average level −0.0 / −0.0 dB; peaks −4.5 / −2.8 dBFS; 12 dB too hot: peak −2.00 dBFS |
| COMPRESS off level (`print_compress_off_level`) | level change at 50 % / 100 % with the voice off −18 dBFS: −12 dB → +5.5 / +8.4; −6 → +2.8 / +4.2; −4 → +1.9 / +2.8; −3 → +1.4 / +2.1; +3 → −1.4 / −2.1; +4 → −1.9 / −2.9; +6 → −2.8 / −4.3; +12 → −5.8 / −8.8 dB |
| Ducking (100 %) | echoes −10.0 dB while singing; back within 0.5 dB 0.36 s after the phrase; 0.2 dB left 0.45 s into a gap (TITV's timing: 3.8 dB) |
| Dynamic air (+6 dB shelf) | "s" −2.4 dB against the static shelf, vowels −0.00 dB |
| High-pass 65 Hz (male) | 45 Hz rumble −13.0 dB |
| De-esser 6 kHz, 6 dB | "s" −2.9 dB (part of it lies 5–6 kHz, under the split), vowels 0.00 dB |
| Auto Level | voice 12 dB low → +14.2 dB; listening again asks +0.04 dB |
| Presets | output level-matched: each preset within 1.5 LU (BS.1770) of the test voice's input; output gains +2.6 … +7.2 dB |
Graphs: `plugins/vocal/measurements/*.png` (`cargo test -p polish-vocal --release -- --ignored
render_measurements`, then `python3 tools/vocal_measurements.py`).


## Part 2 (2026-11-22): pitch correction
Raw notes and sources: `research_notes/Polish Vocal/pitch_correction_research.md`. Scope below is the
proposal sent to Pierre on 2026-11-22; decisions are recorded in FAMILY_PLAN.md once answered.

| Block | Method | Numbers | Source |
|---|---|---|---|
| Detector | YIN (cumulative-mean-normalised difference, parabolic interpolation), hysteresis for voicing | threshold 0.15; range 65–1100 Hz (C2–C#6); window 2 × 1/65 Hz = 1477 samples at 48 kHz; hop 256; voiced only above −50 dBFS RMS | de Cheveigné & Kawahara 2002 (≈ 1 % gross error); pYIN (Mauch & Dixon 2014) is the upgrade path |
| Shifter | TD-PSOLA: 2-period Hann grains on pitch marks, re-spaced at the target period; each grain takes the analysis mark nearest its centre | formants kept by construction; fixed delay D = 2.5 × the longest period = 1847 samples (38.5 ms) at 48 kHz (2 for the grain, ½ because the nearest mark may lie after the centre) | Moulines & Charpentier 1990 |
| Natural | corrects the **note centre** (pitch low-passed at ≈ 3 Hz, one vibrato cycle), so vibrato and scoops stay | Speed 0–200 ms, default 20 ms (Antares default) | Prame: vibrato ≈ 6 Hz, ± 71 cents |
| Hard | corrects the instantaneous pitch at Speed 0: flat notes, no vibrato (the effect) | — | Antares manual: 0 ms "suppresses any vibrato" |
| Key / scale | Key C…B, Scale Chromatic / Major / Minor; the assistant's LISTEN finds the key (Krumhansl–Schmuckler, KK profiles) on note centres (3 × 50 ms frames, one vibrato cycle) | relative major/minor give the same notes, so that confusion costs nothing; correlation < 0.55 → Chromatic (measured: an E minor tune with vibrato 0.72, the gliding test voice 0.40); pitch on when the centres sit > 20 cents off on average | Krumhansl & Kessler 1982; Larrouy-Maestri (≈ 20 cents) |

**Working / overdone (objective):**
| Metric | Working | Overdone | Why |
|---|---|---|---|
| Held-note centre after correction | within ±5 cents of the scale note | — | experts hear ≈ 10 cents, lay listeners ≈ 20 (Larrouy-Maestri 2015/2016) |
| Formant shift (LPC F1/F2) | < 1 % | > 3 % | JND F2 1.1–1.3 % (Kewley-Port & Watson), 3–6 % (Flanagan 1955) |
| Vibrato extent kept (Natural) | 80–120 % of the input | < 10 % (robot; fine in Hard) | vibrato is expression, not error |
| Average correction | < 50 cents | > 50 cents → WARN "check the key" | a singer near the scale needs < ½ semitone |
| Detector on a sine | < 1 cent | — | YIN with interpolation |

**Latency:** mixing 1071 + 1847 = 2918 samples (60.8 ms) at 48 kHz, constant, reported; the bypass's dry
delay follows. RECORDING stays 0 samples: pitch correction is left out (Pierre, 2026-11-22).

**Timing:** each detector result is placed at the middle of the span YIN compared (window + period),
and marks take the correction interpolated between results. Measured at the frame centre and held per
hop, Hard left 41 % of a 6 Hz vibrato (the correction arrived ≈ 11 ms late); placed and interpolated it
leaves ±3.5 cents.

### Measured (2026-11-22, 48 kHz; `cargo test -p polish-vocal --release -- --nocapture pitch`)
| Test | Result |
|---|---|
| YIN on sines 82 / 110 / 220 / 440 / 1000 Hz | +0.00 / +0.00 / +0.01 / +0.06 / +0.36 cents; white noise: unpitched |
| Held note 30 / −40 cents off (Natural), 35 off (Hard) | +0.01 / +0.00 / +0.01 cents after correction |
| A major, a G sung 20 cents sharp | lands on G# (56.00) |
| Vibrato 6 Hz ± 50 cents on a note 25 cents sharp, Natural | 114 % of the swing kept, centre +0.6 cents |
| Vibrato 6 Hz ± 35 cents, 10 cents sharp, Hard | ± 3.5 cents left (10 %), centre −0.0 cents |
| Formants: 110 Hz voice 40 cents flat, formant 1 kHz | centroid −0.67 % (resampling would move it 2.3 %) |
| Unvoiced noise, pitch on and off | output = input 1847 samples earlier (≤ 6e-17) |
| In-tune A3 through the chain, pitch on | level +0.00 dB; lines up with the delayed dry within ½ period (+22 samples; PSOLA keeps a constant offset of < ½ period per note) |
| Assistant on a sung E minor tune 25 cents flat (vibrato ± 40) | "Key E minor · notes 24 ct off → pitch on"; in tune: key found, pitch stays off |
| Hard tune preset | loudness −0.1 LU (output +3.9 dB), C50 +12.0 dB |
