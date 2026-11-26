#!/usr/bin/env python3
"""Room bench: send every fast voice through pretend rooms (room.py) and
count how often the listener reads the message back exactly. The listener
is not told the voice; it has to work it out.

    .venv/bin/python room_bench.py [--trials 200] [--jobs 8] [-o room-results.md]

Each trial picks a message and a room at random from its seed, so any
failure can be replayed with room_bench.trial(voice, room, seed).
"""
import argparse
import os
import time
from multiprocessing import Pool

os.environ.setdefault("OMP_NUM_THREADS", "1")
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")

import numpy as np          # noqa: E402

import fastones as ft       # noqa: E402
import room                 # noqa: E402

FS = 48000
MESSAGES = [
    "Hello, my name is home server.",
    "Robot 7 to base: battery 82%, all good.",
    "I think I'm ready. Are you?",
    "ok",
    "The quick brown fox jumps over the lazy dog.",
    "Kitchen lights off, door locked, 21 degrees.",
]
ROOMS = {
    "ordinary room": room.ORDINARY,
    "hard room": room.HARD,
}


def trial(voice, room_name, seed):
    rng = np.random.default_rng(seed)
    text = MESSAGES[seed % len(MESSAGES)]
    y = room.channel(ft.encode(text, voice, FS), FS, rng, **ROOMS[room_name])
    r = ft.decode(y, FS)
    return r["text"] == text, r["text"] is not None and r["text"] != text, r.get("error")


def _job(a):
    return trial(*a)


def run(voices, trials, jobs):
    rows = []
    with Pool(jobs) as pool:
        for v in voices:
            for name in ROOMS:
                res = pool.map(_job, [(v, name, s) for s in range(trials)])
                ok = sum(r[0] for r in res)
                wrong = sum(r[1] for r in res)
                rows.append((v, name, ok, trials, wrong))
                print(f"{v:7s} {name:14s} {ok}/{trials}" + (f"  {wrong} WRONG" if wrong else ""), flush=True)
    return rows


def to_markdown(rows, trials, secs):
    out = ["| Voice | Hello message | " + " | ".join(ROOMS) + " |",
           "|---|---|" + "---|" * len(ROOMS)]
    by = {(v, n): (ok, t, w) for v, n, ok, t, w in rows}
    for v in dict.fromkeys(r[0] for r in rows):
        cells = []
        for n in ROOMS:
            ok, t, w = by[(v, n)]
            cells.append(f"{100 * ok / t:.1f}% ({ok}/{t})" + (f", {w} wrong!" if w else ""))
        out.append(f"| {v} | {ft.duration(MESSAGES[0], v):.2f} s | " + " | ".join(cells) + " |")
    out += ["", f"{trials} random messages and rooms per cell, run took {secs:.0f} s.",
            "Ordinary room: echo fading over 0.3-0.6 s, echo up to 6 dB louder than the direct",
            "sound, small bumpy speaker, clipping, hiss 10-20 dB below, speed up to 2% off.",
            "Hard room: the worst corner of that (0.6 s echo, echo 6 dB louder, hiss 10 dB",
            "below, loud clipping)."]
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=200)
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--voices", default="air,flash,quick,sturdy,zip,chime")
    ap.add_argument("-o", "--out", default="room-results.md")
    a = ap.parse_args()
    t0 = time.time()
    rows = run(a.voices.split(","), a.trials, a.jobs)
    md = to_markdown(rows, a.trials, time.time() - t0)
    open(a.out, "w").write(md)
    print(md)
