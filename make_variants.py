#!/usr/bin/env python3
"""Make one WAV per voice in variants/, prove each decodes, write index.md.

    .venv/bin/python make_variants.py [--trials 5]
"""
import argparse
import os

os.environ.setdefault("OMP_NUM_THREADS", "1")

import numpy as np           # noqa: E402

import bench                 # noqa: E402
import make_demo             # noqa: E402
import robotones as rt       # noqa: E402

TEXT = "Hello, my name is home server."
FS = 44100


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=5)
    a = ap.parse_args()
    os.makedirs("variants", exist_ok=True)
    rng = np.random.default_rng(5)
    lines = [
        f'# Voice variants\n\nEvery file says "{TEXT}" ({len(TEXT)} characters). '
        "44.1 kHz, 16-bit mono, peak -1 dB. Each was written, read back from "
        "disk and decoded to the same text.\n",
        f"Noise test: {a.trials} tries each with white noise 10 dB louder than "
        "the signal (SNR -10 dB) plus a random 0-3 s start delay. Speaker test: "
        f"{a.trials} tries through a tinny speaker with mild room echo, played "
        "1.5% fast, with SNR -10 dB noise.\n",
        "| Name | Base | Tone style | Duration | Chars/sec | Round trip | "
        "Noise test | Speaker test |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for v in rt.VOICES:
        path = f"variants/{v.name}.wav"
        rt.write_wav(path, rt.encode(TEXT, v.name, fs=FS), FS)
        x, fs = rt.read_wav(path)
        make_demo.spectrogram_png(x, fs, f"variants/{v.name}.png",
                                  f"{v.name}: {v.style}", fmax=8000, px_per_s=120)
        r = rt.decode(x, fs)
        ok = r["text"] == TEXT and r["voice"] == v.name
        secs = len(x) / fs
        noisy = sum(rt.decode(bench.add_noise(bench.offset(x, fs, rng), -10, rng),
                              fs)["text"] == TEXT for _ in range(a.trials))
        spk = 0
        for _ in range(a.trials):
            y = bench.change_speed(bench.small_speaker(x, fs, rng), 1.015)
            spk += rt.decode(bench.add_noise(y, -10, rng), fs)["text"] == TEXT
        row = (f"| {v.name} | {2 ** v.bits} | {v.style} | {secs:.1f} s | "
               f"{len(TEXT) / secs:.1f} | {'yes' if ok else 'NO'} | "
               f"{noisy}/{a.trials} | {spk}/{a.trials} |")
        print(row, flush=True)
        lines.append(row)
    lines.append("\nWhat each one is:\n")
    lines += [f"- **{v.name}**: {v.blurb}." for v in rt.VOICES]
    lines.append("\nRemake with `.venv/bin/python make_variants.py`. "
                 "Decode any of them with `.venv/bin/python robotones.py decode "
                 "variants/NAME.wav` (the listener works out the voice by itself).")
    with open("variants/index.md", "w") as f:
        f.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
