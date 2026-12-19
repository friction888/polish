"""Calibrate Polish's genre targets from a folder of reference songs.

usage: python3 tools/calibrate_targets.py "<folder with one subfolder per genre>"

Each song is decoded with ffmpeg and measured with `polish-features` (cargo build --release -p polish-cli).
Per genre it prints the median measurements and a fitted `targets.rs` row: band offsets by least squares
against the pink-noise baseline (tilt folded into the offsets), tunnel from the song-to-song spread.
"""
import json, math, os, statistics, subprocess, sys, tempfile

FEATURES = os.path.join(os.path.dirname(__file__), "..", "target", "release", "polish-features")
AUDIO = (".mp3", ".flac", ".wav", ".ogg", ".m4a", ".aif", ".aiff")
# Mirrors crates/dsp/src/assistant/{features,targets}.rs.
GRID = [20.0 * math.exp(math.log(1000.0) * i / 119) for i in range(120)]
BANDS = [(30, 60), (60, 150), (150, 500), (500, 2000), (2000, 6000), (6000, 16000)]
CENTRES = [math.sqrt(a * b) for a, b in BANDS]
FIT_RANGE = (30.0, 16000.0)
TUNNEL_LIMITS = (1.5, 4.0)


def weights(f):
    w = [0.0] * 6
    if f <= CENTRES[0]:
        w[0] = 1.0
    elif f >= CENTRES[5]:
        w[5] = 1.0
    else:
        b = next(b for b in range(5) if f < CENTRES[b + 1])
        p = math.log(f / CENTRES[b]) / math.log(CENTRES[b + 1] / CENTRES[b])
        w[b] = 0.5 + 0.5 * math.cos(math.pi * p)
        w[b + 1] = 1.0 - w[b]
    return w


def measure(path):
    with tempfile.NamedTemporaryFile(suffix=".wav") as wav:
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", path, "-ac", "2", "-ar", "48000", "-c:a", "pcm_f32le",
                        wav.name], check=True)
        return json.loads(subprocess.run([FEATURES, wav.name], check=True, capture_output=True, text=True).stdout)


def solve(a, b):
    """Least squares a·x = b via normal equations (6×6, well conditioned)."""
    n = len(a[0])
    m = [[sum(r[i] * r[j] for r in a) for j in range(n)] + [sum(r[i] * y for r, y in zip(a, b))] for i in range(n)]
    for i in range(n):
        p = max(range(i, n), key=lambda k: abs(m[k][i]))
        m[i], m[p] = m[p], m[i]
        for k in range(n):
            if k != i:
                f = m[k][i] / m[i][i]
                m[k] = [x - f * y for x, y in zip(m[k], m[i])]
    return [m[i][n] / m[i][i] for i in range(n)]


def fit(tone):
    rows, values = [], []
    for f, level in zip(GRID, tone):
        if FIT_RANGE[0] <= f <= FIT_RANGE[1]:
            rows.append(weights(f))
            values.append(level + 3.0 * math.log2(f / 1000.0))
    offsets = solve(rows, values)
    shift = offsets[3]  # the 500 Hz–2 kHz band carries the normalisation; keep Mid at 0
    return [o - shift for o in offsets]


def percentile(values, q):
    s = sorted(values)
    return s[min(len(s) - 1, max(0, round(q * (len(s) - 1))))]


def main():
    root = sys.argv[1]
    for genre in sorted(os.listdir(root)):
        folder = os.path.join(root, genre)
        if not os.path.isdir(folder):
            continue
        songs = []
        for name in sorted(os.listdir(folder)):
            if name.lower().endswith(AUDIO):
                try:
                    songs.append(measure(os.path.join(folder, name)))
                except subprocess.CalledProcessError as error:
                    print(f"  skip {name}: {error}", file=sys.stderr)
        if not songs:
            continue
        tone = [statistics.median(s["tone_db"][i] for s in songs) for i in range(len(GRID))]
        spread = statistics.median(
            (percentile([s["tone_db"][i] for s in songs], 0.9) - percentile([s["tone_db"][i] for s in songs], 0.1)) / 2
            for i, f in enumerate(GRID) if FIT_RANGE[0] <= f <= FIT_RANGE[1])
        low_crest = [s["low_crest_db"] for s in songs]
        result = {
            "genre": genre,
            "songs": len(songs),
            "band_offsets_db": [round(o * 2) / 2 for o in fit(tone)],
            "tunnel_db": round(min(max(spread, TUNNEL_LIMITS[0]), TUNNEL_LIMITS[1]) * 2) / 2,
            "low_crest_db": [round(percentile(low_crest, 0.25)), round(percentile(low_crest, 0.75))],
            "side_to_mid_db": round(statistics.median(s["side_to_mid_db"] for s in songs)),
            "integrated_lufs": round(statistics.median(s["integrated_lufs"] for s in songs), 1),
            "crest_db": round(statistics.median(s["crest_db"] for s in songs), 1),
        }
        print(json.dumps(result), flush=True)


main()
