"""For each render: non-finite samples, level, loudness, and where the 1.000 s click lands
(delay compensation: it should land on 1.000 s whatever latency the plugin reports)."""
import subprocess, sys, struct
import numpy as np

CLICK_AT = 1.0
MEASURE = '/home/pierre/dev/polish/target/release/polish-measure'

def read(path):
    with open(path, 'rb') as f:
        data = f.read()
    # Walk the RIFF chunks ourselves: REAPER may write float (format 3) or extensible headers.
    pos, fmt, frames = 12, None, None
    while pos < len(data):
        cid, size = data[pos:pos+4], struct.unpack('<I', data[pos+4:pos+8])[0]
        body = data[pos+8:pos+8+size]
        if cid == b'fmt ':
            tag, channels, rate, _, _, bits = struct.unpack('<HHIIHH', body[:16])
            if tag == 0xFFFE:
                tag = struct.unpack('<H', body[24:26])[0]
            fmt = (tag, channels, rate, bits)
        elif cid == b'data':
            frames = body
        pos += 8 + size + (size & 1)
    tag, channels, rate, bits = fmt
    if tag == 3:
        samples = np.frombuffer(frames, '<f4' if bits == 32 else '<f8').astype(np.float64)
    elif bits == 24:
        b = np.frombuffer(frames, np.uint8).reshape(-1, 3)
        v = (b[:, 0].astype(np.int32) | (b[:, 1].astype(np.int32) << 8) | (b[:, 2].astype(np.int32) << 16))
        v = np.where(v >= 2**23, v - 2**24, v)
        samples = v / 2**23
    else:
        samples = np.frombuffer(frames, '<i2' if bits == 16 else '<i4') / float(2 ** (bits - 1))
    return samples.reshape(-1, channels), rate, f'{"float" if tag == 3 else "int"}{bits}'

for path in sys.argv[1:]:
    x, rate, kind = read(path)
    finite = np.isfinite(x).all()
    mono = np.abs(np.nan_to_num(x)).max(axis=1)
    window = mono[int(0.5 * rate):int(2.5 * rate)]
    threshold = max(window.max() * 0.25, 1e-4)
    onset = (np.argmax(window > threshold) + int(0.5 * rate)) / rate if window.max() > 1e-4 else float('nan')
    body = x[int(3 * rate):int(18 * rate)]
    body_rms = 20 * np.log10(np.sqrt(np.mean(np.nan_to_num(body) ** 2)) + 1e-12)
    peak = 20 * np.log10(mono.max() + 1e-12)
    measured = subprocess.run([MEASURE, path], capture_output=True, text=True).stdout
    lufs = next((line.split()[1] for line in measured.splitlines() if line.startswith('integrated_lufs')), '?')
    tp = next((line.split()[1] for line in measured.splitlines() if line.startswith('true_peak_dbtp')), '?')
    offset_ms = (onset - CLICK_AT) * 1e3
    print(f'{path.split("/")[-1]:24} {kind} {rate} Hz  finite={finite}  peak {peak:+.1f} dBFS  body rms {body_rms:+.1f} dB  '
          f'LUFS {lufs}  TP {tp}  click {offset_ms:+.2f} ms')
