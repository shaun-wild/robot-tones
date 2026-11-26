#!/usr/bin/env python3
"""Control bench: how well "got it" and "say again, slower" survive pretend
rooms (room.py), and whether anything else is ever mistaken for them.

    .venv/bin/python control_bench.py [--trials 300] [--jobs 8]

For each room, every trial sends one control signal and checks what
fastones.find_controls hears: the right one, the wrong one, or nothing.
Then it sends messages in every voice, and plain room hiss, and counts any
control signal "heard" in them (false alarms).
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
import talk                 # noqa: E402

FS = 48000
ROOMS = {"ordinary room": room.ORDINARY, "hard room": room.HARD}
VOICES = ["flash", "air", "calm", "quick", "sturdy"]


def control_trial(kind, room_name, seed):
    rng = np.random.default_rng(seed)
    y = room.channel(ft.encode_control(kind, FS), FS, rng, **ROOMS[room_name])
    found = ft.find_controls(y, FS)
    kinds = [f["kind"] for f in found]
    # a control must never look like the start of a message either
    start = talk.start_heard(y, FS) >= talk.START_HEARD
    return kind, room_name, kind in kinds, any(k != kind for k in kinds), start


def false_trial(what, seed):
    rng = np.random.default_rng(seed)
    if what == "hiss":
        y = room.channel(1e-6 * rng.normal(size=3 * FS), FS, rng, snr_db=-40)
    else:
        y = room.channel(ft.encode(talk.MESSAGES[seed % len(talk.MESSAGES)], what, FS), FS, rng)
    return what, len(ft.find_controls(y, FS))


def _c(a):
    return control_trial(*a)


def _f(a):
    return false_trial(*a)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=300)
    ap.add_argument("--jobs", type=int, default=8)
    a = ap.parse_args()
    t0 = time.time()
    with Pool(a.jobs) as pool:
        print("| Signal | Room | heard right | heard wrong | looked like a message start |")
        print("|---|---|---|---|---|")
        for kind in ft.CONTROLS:
            for name in ROOMS:
                res = pool.map(_c, [(kind, name, s) for s in range(a.trials)])
                ok, wrong, start = (sum(r[i] for r in res) for i in (2, 3, 4))
                print(f"| {kind} | {name} | {100 * ok / a.trials:.1f}% ({ok}/{a.trials}) | {wrong} | {start} |",
                      flush=True)
        print("\n| Sound (ordinary room) | false \"got it\" or \"say again\" |")
        print("|---|---|")
        n = max(1, a.trials // 3)
        for what in VOICES + ["hiss"]:
            res = pool.map(_f, [(what, s) for s in range(n)])
            print(f"| {what} | {sum(r[1] for r in res)} in {n} |", flush=True)
    print(f"\n{a.trials} trials per control row, {n} per false-alarm row, run took {time.time() - t0:.0f} s.")
