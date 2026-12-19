"""20 s stereo test song, 44.1 kHz 24-bit: silence, one click at exactly 1.000 s (for delay alignment),
then 15 s of bass, chords, kick and hats at a mix-like level."""
import numpy as np, wave
RATE = 44100
CLICK_AT = 1.0
t = np.arange(20 * RATE) / RATE
song = np.zeros((len(t), 2))
song[int(CLICK_AT * RATE)] = 0.5
rng = np.random.default_rng(1)
body = (t >= 3.0) & (t < 18.0)
beat = (t - 3.0) % 0.5
kick = np.sin(2 * np.pi * (50 + 80 * np.exp(-beat * 30)) * beat) * np.exp(-beat * 9) * 0.5
bass = 0.18 * np.sin(2 * np.pi * 55 * t)
chord = sum(0.05 * np.sin(2 * np.pi * f * t) for f in (220, 277.2, 329.6, 440))
hat_env = np.exp(-((t - 3.0) % 0.25) * 60)
for channel, pan in ((0, 0.8), (1, 1.2)):
    hats = rng.standard_normal(len(t)) * 0.06 * hat_env
    hats = np.diff(hats, prepend=0.0)
    song[:, channel] += body * (kick + bass + chord * pan + hats)
pcm = (np.clip(song, -1, 1) * (2**23 - 1)).astype('<i4')
raw = b''.join(int(v).to_bytes(4, 'little', signed=True)[:3] for v in pcm.reshape(-1))
with wave.open('test_song.wav', 'wb') as f:
    f.setnchannels(2); f.setsampwidth(3); f.setframerate(RATE); f.writeframes(raw)
print('peak', np.abs(song).max())
