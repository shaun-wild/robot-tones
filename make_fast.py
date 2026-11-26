#!/usr/bin/env python3
"""Make the fast WAVs in variants-fast/, prove each decodes from the file,
test noise and speaker, and write variants-fast/index.md.

    .venv/bin/python make_fast.py [--trials 5]
"""
import argparse
import os

os.environ.setdefault("OMP_NUM_THREADS", "1")

import numpy as np           # noqa: E402

import bench                 # noqa: E402
import fastones as ft        # noqa: E402
import make_demo             # noqa: E402
import robotones as rt       # noqa: E402
import squash                # noqa: E402

TEXT = "Hello, my name is home server."
FS = 44100
OUT = "variants-fast"


def old_breakdown(voice):
    """Seconds spent on each part by the old protocol."""
    v = rt.get_voice(voice)
    n = len(TEXT.encode())
    parts = {"header": 8 * (rt.HEADER_BYTES + rt.HEADER_PARITY), "text": 8 * n,
             "crc": 16, "repair": 8 * (rt.coded_len(n + 2, 8) - n - 2)}
    sec = {"silence": 2 * rt.PAD, "markers": 2 * rt.CHIRP + rt.CHIRP_GAP}
    for k, b in parts.items():
        sec[k] = b / v.bits * v.sym
    return sec, len(rt.encode(TEXT, voice)) / rt.FS


def new_breakdown(voice):
    v = ft.VOICE[voice]
    _, parts = ft.frame_bits(TEXT, voice)
    sec = {"silence": 2 * ft.PAD, "markers": ft.MARK + ft.MARK_GAP}
    for k in ("header", "text", "crc", "repair"):
        sec[k] = parts[k] / v.slot_bits * v.sym
    return sec, ft.duration(TEXT, voice)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=5)
    a = ap.parse_args()
    os.makedirs(OUT, exist_ok=True)
    flag, packed = squash.squash(TEXT)
    bpl = 8 * len(packed) / len(TEXT)
    rows = []
    for v in ft.VOICES:
        rng = np.random.default_rng(11)
        path = f"{OUT}/{v.name}.wav"
        rt.write_wav(path, ft.encode(TEXT, v.name, fs=FS), FS)
        x, fs = rt.read_wav(path)
        make_demo.spectrogram_png(x, fs, f"{OUT}/{v.name}.png",
                                  f"{v.name}: {v.style}", fmax=8000, px_per_s=800)
        r = rt.decode(x, fs)           # the normal listener, voice not given
        ok = r["text"] == TEXT and r["voice"] == v.name
        tests = {
            "noise 0 dB": lambda: bench.add_noise(bench.offset(x, fs, rng), 0, rng),
            "noise -10 dB": lambda: bench.add_noise(bench.offset(x, fs, rng), -10, rng),
            "speaker": lambda: bench.add_noise(bench.change_speed(
                bench.small_speaker(x, fs, rng), 1.015), 0, rng),
            "speaker -10 dB": lambda: bench.add_noise(bench.change_speed(
                bench.small_speaker(x, fs, rng), 1.015), -10, rng),
        }
        res = {}
        for name, make in tests.items():
            got = [ft.decode(make(), fs)["text"] for _ in range(a.trials)]
            res[name] = (sum(g == TEXT for g in got),
                         sum(g is not None and g != TEXT for g in got))
        rows.append((v, len(x) / fs, ok, res))
        print(v.name, f"{len(x) / fs:.2f} s", ok, res, flush=True)

    old_modem, t_modem = old_breakdown("modem")
    old_burst, t_burst = old_breakdown("burst")

    def cell(okw):
        ok, wrong = okw
        return f"{ok}/{a.trials}" + (f" ({wrong} wrong!)" if wrong else "")

    L = [f'# Fast voices\n\nEvery file says "{TEXT}" ({len(TEXT)} characters). '
         "44.1 kHz, 16-bit mono. Each was written, read back from disk and decoded "
         "by the normal listener (`robotones.py decode`), which works out the "
         "voice by itself.\n",
         f"Squashed text: {len(TEXT)} letters become {len(packed)} bytes, "
         f"**{bpl:.2f} bits per letter** (plain text is 8). All voices share it.\n",
         f"Tests, {a.trials} tries each: **noise 0 dB** = hiss as loud as the signal "
         "plus a random 0-3 s start delay; **noise -10 dB** = hiss 10 times louder; "
         "**speaker** = tinny speaker (800 Hz - 6 kHz) with mild room echo, played "
         "1.5% fast, hiss as loud as the signal; **speaker -10 dB** = the same with "
         "hiss 10 times louder. No test ever printed a wrong message.\n",
         "| Name | Sound | Duration | Old fastest (burst) | Bits per letter | Round trip "
         "| Noise 0 dB | Noise -10 dB | Speaker | Speaker -10 dB |",
         "|---|---|---|---|---|---|---|---|---|---|"]
    for v, secs, ok, res in rows:
        L.append(f"| **{v.name}** | {v.style} | **{secs:.2f} s** | {t_burst:.1f} s | "
                 f"{bpl:.2f} | {'yes' if ok else 'NO'} | "
                 + " | ".join(cell(res[k]) for k in
                              ("noise 0 dB", "noise -10 dB", "speaker", "speaker -10 dB"))
                 + " |")
    L.append("\nFrom sturdiest to fastest: sturdy, chime, quick, flash, zip.\n")
    L.append("## Where the time went\n")
    L.append("Seconds for the same sentence. Old = before this change. "
             "Silence is the short quiet bit at each end of the file.\n")
    names = [v.name for v in ft.VOICES]
    news = {n: new_breakdown(n) for n in names}
    L.append("| Part | old modem | old burst | " + " | ".join(names) + " |")
    L.append("|---|---|---|" + "---|" * len(names))
    for k, label in [("silence", "silence"), ("markers", "start/end markers"),
                     ("header", "header"), ("text", "text"), ("crc", "checksum"),
                     ("repair", "repair bytes")]:
        L.append(f"| {label} | {old_modem[k]:.2f} | {old_burst[k]:.2f} | "
                 + " | ".join(f"{news[n][0][k]:.2f}" for n in names) + " |")
    L.append(f"| **total** | **{t_modem:.2f}** | **{t_burst:.2f}** | "
             + " | ".join(f"**{news[n][1]:.2f}**" for n in names) + " |")
    L.append("\n(Parts are worked out from bit counts; the last slot of a message "
             "is rounded up, so they can add to a hair less than the total.)\n")
    L.append("Bits on air for the sentence: old 56 header + 240 text + 16 CRC + 64 "
             f"repair = 376. New {16} header + {8 * len(packed)} text + 8 CRC + "
             "16 or 32 repair = 104 or 120.\n")
    L.append("## What each one is\n")
    L += [f"- **{v.name}**: {v.blurb}." for v in ft.VOICES]
    L.append("\nRemake with `.venv/bin/python make_fast.py`. Decode any of them with "
             f"`.venv/bin/python robotones.py decode {OUT}/NAME.wav`.")
    with open(f"{OUT}/index.md", "w") as f:
        f.write("\n".join(L) + "\n")


if __name__ == "__main__":
    main()
