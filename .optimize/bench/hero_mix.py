"""The hero's sound mix seen: python -I .optimize/bench/hero_mix.py MIX.f32 OUT.png  (raw stereo floats at 48 kHz, from the ignored test
`the_mix_for_the_ears`). A spectrogram (20 Hz to 20 kHz, logarithmic), the loudness under it, and the peaks and rms by second."""
import sys
import numpy as np
from PIL import Image, ImageDraw
x = np.fromfile(sys.argv[1], dtype='<f4').reshape(-1, 2)
R = 48000
n, hop = 4096, 1024
m = x.mean(1)
frames = (len(m) - n) // hop
w = np.hanning(n)
S = np.abs(np.fft.rfft(np.lib.stride_tricks.sliding_window_view(m, n)[::hop][:frames] * w, axis=1)) / (n / 4)
f = np.fft.rfftfreq(n, 1 / R)
rows = 360
edges = np.geomspace(20, 20000, rows + 1)
img = np.zeros((rows, frames))
for i in range(rows):
    a, b = np.searchsorted(f, edges[i]), max(np.searchsorted(f, edges[i + 1]), np.searchsorted(f, edges[i]) + 1)
    img[rows - 1 - i] = 20 * np.log10(S[:, a:b].max(1) + 1e-7)
v = np.clip((img + 90) / 85, 0, 1)
rgb = np.stack([np.clip(3 * v - 0.6, 0, 1), np.clip(2.6 * v - 1.1, 0, 1), np.clip(np.where(v < .45, 2 * v, 1.6 - 1.6 * v), 0, 1)], -1)
W = 1800
top = Image.fromarray((rgb * 255).astype('u1')).resize((W, 520))
out = Image.new('RGB', (W, 700))
out.paste(top, (0, 0))
d = ImageDraw.Draw(out)
secs = len(m) / R
for s in range(0, int(secs) + 1, 2):
    d.line([(s / secs * W, 0), (s / secs * W, 700)], fill=(70, 70, 70)); d.text((s / secs * W + 2, 2), str(s), fill=(255, 255, 255))
for hz in (50, 100, 200, 500, 1000, 2000, 5000, 10000):
    y = 520 * (1 - np.log(hz / 20) / np.log(1000)); d.text((2, y - 6), f'{hz}', fill=(160, 255, 160))
k = np.linspace(0, len(m), W + 1).astype(int)
for i in range(W):
    s = x[k[i]:max(k[i + 1], k[i] + 1)]
    p, r = np.abs(s).max(), np.sqrt((s ** 2).mean())
    d.line([(i, 610 - 85 * p), (i, 610 + 85 * p)], fill=(60, 120, 200)); d.line([(i, 610 - 85 * r), (i, 610 + 85 * r)], fill=(230, 230, 120))
out.save(sys.argv[2])
print('rms by second:', ' '.join(f'{np.sqrt((x[s * R:(s + 1) * R] ** 2).mean()):.2f}' for s in range(int(secs))))
print('peak by second:', ' '.join(f'{np.abs(x[s * R:(s + 1) * R]).max():.2f}' for s in range(int(secs))))
