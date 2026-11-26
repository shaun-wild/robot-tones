#!/usr/bin/env python3
"""Robustness bench: run each mode through simulated bad channels.

    .venv/bin/python bench.py [--trials 10] [-o results.md]

Light on purpose: one CPU thread, a few hundred short decodes.
"""
import argparse
import os
import time

os.environ.setdefault("OMP_NUM_THREADS", "1")
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")

import numpy as np                      # noqa: E402
from scipy import signal                # noqa: E402

import robotones as rt                  # noqa: E402

MESSAGE = "Robot 7 to base: battery 82%, all good."


# ---- channel effects (each takes x, fs, rng and returns new samples)

def add_noise(x, snr_db, rng):
    p = np.mean(x ** 2)
    return x + rng.normal(0, np.sqrt(p / 10 ** (snr_db / 10)), len(x))


def quantize(x):
    return np.round(np.clip(x, -1, 1) * 32767) / 32767


def change_speed(x, factor):
    """Play back `factor` times too fast (pitch and tempo both shift)."""
    down = int(round(1000 * factor))
    return signal.resample_poly(x, 1000, down)


def offset(x, fs, rng):
    pre = np.zeros(int(rng.uniform(0.05, 3.0) * fs))
    post = np.zeros(int(rng.uniform(0.0, 0.5) * fs))
    y = np.concatenate([pre, x, post])
    return add_noise(y, 20, rng)


def wobble(x, fs, rng):
    t = np.arange(len(x)) / fs
    return x * (0.6 + 0.4 * np.sin(2 * np.pi * 0.7 * t + rng.uniform(0, 6.3)))


def reverb(x, fs, rng, drr_db=6.0, rt60=0.25):
    """Room echo. drr_db = how much louder the direct sound is than the echo."""
    n = int(1.5 * rt60 * fs)
    t = np.arange(n) / fs
    tail = rng.normal(0, 1, n) * np.exp(-6.9 * t / rt60)
    tail[:int(0.005 * fs)] = 0
    tail *= np.sqrt(10 ** (-drr_db / 10) / np.sum(tail ** 2))
    tail[0] = 1.0
    return signal.fftconvolve(x, tail)


def small_speaker(x, fs, rng, drr_db=6.0):
    """Tinny speaker (800 Hz - 6 kHz) in a room with mild echo."""
    sos = signal.butter(2, [800, 6000], btype="bandpass", fs=fs, output="sos")
    y = reverb(signal.sosfilt(sos, x), fs, rng, drr_db)
    return 0.8 * y / np.abs(y).max()


CHANNELS = {
    "clean": lambda x, fs, r: x,
    "noise SNR 0 dB": lambda x, fs, r: add_noise(x, 0, r),
    "noise SNR -10 dB": lambda x, fs, r: add_noise(x, -10, r),
    "noise SNR -15 dB": lambda x, fs, r: add_noise(x, -15, r),
    "noise SNR -18 dB": lambda x, fs, r: add_noise(x, -18, r),
    "noise SNR -20 dB": lambda x, fs, r: add_noise(x, -20, r),
    "noise SNR -25 dB": lambda x, fs, r: add_noise(x, -25, r),
    "random start offset 0-3 s": offset,
    "speed -2%": lambda x, fs, r: change_speed(x, 0.98),
    "speed -1%": lambda x, fs, r: change_speed(x, 0.99),
    "speed +1%": lambda x, fs, r: change_speed(x, 1.01),
    "speed +2%": lambda x, fs, r: change_speed(x, 1.02),
    "volume x0.01 (16-bit)": lambda x, fs, r: quantize(x * 0.01),
    "volume x4, clipped": lambda x, fs, r: quantize(x * 4),
    "volume wobble 0.2-1.0": wobble,
    "small speaker + mild echo (direct 6 dB louder)": small_speaker,
    "strong echo (echo as loud as direct)": lambda x, fs, r: reverb(x, fs, r, 0.0),
    "very strong echo (echo 6 dB louder)": lambda x, fs, r: reverb(x, fs, r, -6.0),
    "all at once: speaker, echo, speed +1.5%, noise -10 dB, offset": lambda x, fs, r: add_noise(
        offset(change_speed(small_speaker(x, fs, r), 1.015), fs, r), -10, r),
}


def raw_bit_errors(y, fs, voice, sent):
    """Bit errors in the raw tones, read at the best start marker,
    as if the header were known. Counts header and payload."""
    v = rt.get_voice(voice)
    total = len(sent) * v.bits
    cands = rt.find_start(y / (np.abs(y).max() + 1e-12), fs, n_cand=1)
    if not cands:
        return total // 2, total
    start, speed, _ = cands[0]
    speed = rt.find_end(y, fs, start, speed, v, len(sent)) or speed
    got, _ = rt.demod(y, fs, start, speed, v, 0, len(sent))
    errs = sum(bin(int(a) ^ b).count("1") for a, b in zip(got, sent))
    return errs, total


MODES = ["modem", "steady"]


def run(trials, fec=8, seed=1):
    rng = np.random.default_rng(seed)
    fs = rt.FS
    rows = []
    for mode in MODES:
        x = rt.encode(MESSAGE, mode, fec)
        hdr, pay = rt.encode_symbols(MESSAGE, mode, fec)
        sent = hdr + pay
        for name, ch in CHANNELS.items():
            ok = wrong = 0
            errs = bits = 0
            n = trials if name != "clean" else 1
            for _ in range(n):
                y = ch(x, fs, rng)
                r = rt.decode(y, fs)
                ok += r["text"] == MESSAGE
                wrong += r["text"] is not None and r["text"] != MESSAGE
                e, b = raw_bit_errors(y, fs, mode, sent)
                errs, bits = errs + e, bits + b
            rows.append((mode, name, ok, n, errs / bits, wrong))
            print(f"{mode} {name:55s} {ok}/{n} ok  BER {errs / bits:.4f}", flush=True)
    return rows


def to_markdown(rows, trials, secs):
    out = ["| Test | modem (b64) success | modem bit errors | steady (b16) success | steady bit errors |",
           "|---|---|---|---|---|"]
    by = {(m, n): (ok, tot, ber, w) for m, n, ok, tot, ber, w in rows}
    for name in CHANNELS:
        cells = []
        for mode in MODES:
            ok, tot, ber, w = by[(mode, name)]
            cells += [f"{ok}/{tot}" + (f" ({w} wrong!)" if w else ""), f"{ber:.2%}"]
        out.append(f"| {name} | " + " | ".join(cells) + " |")
    out.append("")
    out.append(f"Message: \"{MESSAGE}\" ({len(MESSAGE)} bytes), "
               f"{trials} trials per test, fec 8, run took {secs:.0f} s.")
    out.append("Bit errors are counted on the raw tones, before error correction.")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=6)
    ap.add_argument("-o", "--out", default="results.md")
    a = ap.parse_args()
    t0 = time.time()
    rows = run(a.trials)
    md = to_markdown(rows, a.trials, time.time() - t0)
    open(a.out, "w").write(md)
    print(md)
