# Tuning research — build input

Full report: `reports/Mastering module tuning evidence.md` (per-module table at the end; values marked
L = literature, I = inference, P = project measurement). Notes: `research_notes/Mastering module tuning evidence/`.
Researched 2026-11-04. The user is not a sound engineer: tune from these thresholds and measurements, not by ear.

## Hard numbers (safe to hard-code)
- EQ audibility: narrow peak 1–2 dB, notch 7–10 dB, broad ripple 2.6–4.6 dB peak-to-valley.
- Commercial per-bin spectral slope (Pestana 2013, 100 Hz–10 kHz): ≈ −5.7 dB/oct pop/rock, −4.5 electronic,
  −7.8 jazz. Polish measures per bin too, so no ±3.01 dB/oct conversion.
- Loudness: Spotify −14 LUFS, true peak < −1 dBTP, < −2 dBTP when louder than −14. Louder masters are turned
  down, so loudness is free and lost crest is permanent.
- Over-compression is judged by the output's absolute crest/PLR, not by how much gain reduction was applied
  (Ronan 2017). Year predicts loudness/crest more than genre does (Deruty & Pachet 2015).
- Tape: ~0.4% 3rd harmonic at reference level; 3% at MOL (+7.5 dB). THD itself does not predict what
  listeners hear; gate harmonic modules with a perceptual distortion score at matched loudness.
- Stereo: mixes sit near −10 dB side/mid (bass ≈ −20 dB); mono bass 100–120 Hz; width JND ≈ 0.075 correlation.
- Published auto-masterers are gentle: master_me ≈ 1.1–1.25:1; Ozone compresses only when crest is out of range.

## Code changes the evidence asks for
1. Spectral shaper default targets pink (−3 dB/oct per bin): ≈ 3 dB/oct too bright. Target the genre slope.
2. Caps 2–4× above evidence: resonance tamer max 12 dB (→ ≤ 6), impact max 12 dB (→ ≤ 3),
   combined spectral cut 18 dB (→ ~6).
3. Genre targets vs Pestana: Electronic and Hip-hop 1–1.8 dB/oct too dark, Jazz 1.5–1.8 too bright;
   Indie pop Air −24.5 and Country Sub −25 look like sample artefacts.
4. Don't copy Ozone's "crest 3–10": Polish's crest metric reads 11–14 dB on the 140-song corpus.
5. Loudness checks: PLR warn < 8 dB, fail < 6 dB (heuristic); zero true-peak overs after an AAC/Opus round trip.

## Gaps to close by measuring (extend tools/calibrate_targets.py)
Per-band P10/P90 deviation from genre means, PLR and crest by genre, codec overshoot by bitrate, and an
acceptable perceptual-distortion score. Targets were recalibrated on 700 commercial streaming previews on 2026-11-04 (see targets.rs).

## Applied (2026-11-04)
- 1 and 2: caps lowered (tamer 6, impact 3, low-end focus 3, combined spectral ±6 dB); shaper tilt default
  −2.7 dB/oct (range −5…+1). Transient gain now grows smoothly toward its cap (`transient_gain_db`).
- 3: Electronic/Hip-hop presence and air raised (slope +1.4 dB/oct); Indie pop air −14, Country sub −15.
  Jazz unchanged.
- 5: PLR (true peak − integrated) in the meter column, amber < 8 dB, red < 6 dB.
- Codec overshoot, measured 2026-11-04 (metal song at −9 LUFS, −0.92 dBTP, ffmpeg encoders, Polish's
  meter): AAC 256k +0.56 dB, MP3 320k +0.26, Opus 160k +1.0 (clips), AAC 128k +1.46, Opus 96k +1.48.
  So −2 dBTP for loud masters is needed, not cautious; Club presets moved from −1 to −2. Render File
  now runs this round trip after every render (when ffmpeg is installed) and warns about overs.
- Distortion check (multitone DS metric, Tan/Moore/Zacharov 2003): Tape, Vintage Limiter and Bass control
  panels show measured % and Clean < 1 % / Warm / Heavy ≥ 3 %. It exposed that Tape at 0 dB drive measured
  2.7 % and the limiter's default tube 6 %; both re-calibrated (tape 0.5 % at 0 dB, ~3 % at +7.5 dB like
  real tape; tube default 0.8 %). Tape default drive 6 → 3 dB; bass harmonics 0.2 → 0.12. A test keeps
  every preset below Heavy.
- Still open: calibration on commercial references.
