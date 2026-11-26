#!/usr/bin/env python3
"""Make the demo WAVs and their spectrogram pictures.

    .venv/bin/python make_demo.py
"""
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy import signal

import robotones as rt

TEXT = "Hello from the home server robot"

# a few colour stops (dark blue to yellow) for loudness
STOPS = np.array([[0, 0, 4], [40, 11, 84], [101, 21, 110], [159, 42, 99],
                  [212, 72, 66], [245, 125, 21], [250, 193, 39], [252, 255, 164]])


def colour(v):
    v = np.clip(v, 0, 1) * (len(STOPS) - 1)
    i = np.minimum(v.astype(int), len(STOPS) - 2)
    f = (v - i)[..., None]
    return (STOPS[i] * (1 - f) + STOPS[i + 1] * f).astype(np.uint8)


def spectrogram_png(x, fs, path, title, fmax=6000, height=360, px_per_s=220):
    f, t, s = signal.spectrogram(x, fs, nperseg=1024, noverlap=1024 - 240,
                                 window="hann")
    s = s[f <= fmax]
    db = 10 * np.log10(s + 1e-12)
    db = (db - (db.max() - 60)) / 60                      # 60 dB range
    img = Image.fromarray(colour(db[::-1]))
    w = int(len(x) / fs * px_per_s)
    img = img.resize((w, height), Image.BILINEAR)
    left, top, bottom = 60, 30, 30
    canvas = Image.new("RGB", (w + left + 10, height + top + bottom), "white")
    canvas.paste(img, (left, top))
    d = ImageDraw.Draw(canvas)
    font = ImageFont.load_default()
    d.text((left, 8), title, fill="black", font=font)
    for khz in range(0, int(fmax / 1000) + 1):
        y = top + height - int(khz * 1000 / fmax * height)
        d.line([(left - 5, y), (left, y)], fill="black")
        d.text((8, y - 6), f"{khz} kHz", fill="black", font=font)
    for sec in np.arange(0, len(x) / fs, 0.5):
        xx = left + int(sec * px_per_s)
        d.line([(xx, top + height), (xx, top + height + 5)], fill="black")
        d.text((xx - 8, top + height + 8), f"{sec:g}s", fill="black", font=font)
    canvas.save(path)


if __name__ == "__main__":
    for mode, name in [("b64", "hello"), ("b16", "hello-b16")]:
        x = rt.encode(TEXT, mode)
        rt.write_wav(f"{name}.wav", x)
        secs = len(x) / rt.FS
        spectrogram_png(x, rt.FS, f"{name}.png",
                        f'{mode}: "{TEXT}"  ({secs:.2f} s)')
        print(f"{name}.wav  {secs:.2f} s  -> {name}.png")
