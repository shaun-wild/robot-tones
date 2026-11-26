#!/usr/bin/env python3
"""talk: two robots that check they heard each other.

The sender beeps a message, then listens. The listener answers with one of
two control signals (see fastones.CONTROLS):

    "got it" (ACK)               the message passed every check
    "say again, slower" (NACK)   it heard a start whoop, but the message
                                 failed repair or its checksum

On "say again, slower" the sender repeats the message one step down the
LADDER (flash -> air -> calm). On "got it" it stops: delivered. On silence
it tries once more in the same voice, then gives up. MAX_SENDS caps it.

    .venv/bin/python talk.py "Hello robot"            # one pretend conversation, hard room
    .venv/bin/python talk.py --bench 200              # many, ordinary and hard rooms

Each conversation sends every sound through its own random pretend room
(room.py), both ways. Seeded, so a failure can be replayed.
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
LADDER = ("flash", "air", "calm")
MAX_SENDS = 5
START_HEARD = 0.22          # start-whoop match that counts as "I heard something" (noise < 0.16, real > 0.27)
ROOMS = {"ordinary room": room.ORDINARY, "hard room": room.HARD}


def ladder_from(voice):
    """The voices to try, slowest last, starting from `voice`."""
    if voice in LADDER:
        return list(LADDER[LADDER.index(voice):])
    return [voice] + list(LADDER[1:])


def start_heard(y, fs):
    """Best match to the rising start whoop (like the web listener's score, 0..1)."""
    from scipy import signal
    import robotones as rt
    q = max(1, int(fs // 12000))
    yd = signal.decimate(y, q, ftype="fir") if q > 1 else y
    fsd = fs / q
    best = 0.0
    for s in np.arange(0.97, 1.0301, 0.01):
        t = rt.chirp_template(fsd, s, dur=ft.MARK)
        c = np.abs(signal.fftconvolve(yd, np.conj(t[::-1]), "valid"))
        e = np.convolve(yd ** 2, np.ones(len(t)), "valid") * np.sum(np.abs(t) ** 2)
        best = max(best, float(np.max(c / np.sqrt(e + 1e-20))))
    return best


def answer(y, fs):
    """What the listening robot says back: ('ack' | 'nack' | None, decode result)."""
    r = ft.decode(y, fs)
    if r["text"] is not None:
        return "ack", r
    if start_heard(y, fs) >= START_HEARD:
        return "nack", r
    return None, r


def converse(text, rng, room_kw=None, start="flash", max_sends=MAX_SENDS, fs=FS):
    """One pretend conversation. Returns a dict: delivered, heard (what the
    listener read), sends, voices tried, and a step-by-step log."""
    room_kw = room_kw or {}
    ladder, step, sends, silent = ladder_from(start), 0, 0, 0
    log, heard, airtime = [], [], 0.0
    while True:
        v = ladder[step]
        sends += 1
        x = ft.encode(text, v, fs)
        airtime += len(x) / fs
        reply, r = answer(room.channel(x, fs, rng, **room_kw), fs)
        if r["text"] is not None:
            heard.append(r["text"])
        got = None
        if reply:
            c = ft.encode_control(reply, fs)
            airtime += len(c) / fs
            found = ft.decode_control(room.channel(c, fs, rng, **room_kw), fs)
            got = found["kind"] if found else None
        log.append({"voice": v, "listener": reply or "silent", "sender_heard": got or "silence",
                    "error": r.get("error")})
        result = dict(delivered=False, heard=heard, sends=sends, airtime=round(airtime, 2),
                      voices=[s["voice"] for s in log], log=log)
        if got == "ack":
            return {**result, "delivered": True}
        if sends >= max_sends:
            return result
        if got == "nack":
            step = min(step + 1, len(ladder) - 1)
        elif silent:
            return result                  # silent twice: give up
        else:
            silent += 1                    # silent: once more in the same voice


MESSAGES = [
    "Hello, my name is home server.",
    "Robot 7 to base: battery 82%, all good.",
    "I think I'm ready. Are you?",
    "ok",
    "Kitchen lights off, door locked, 21 degrees.",
]


def _job(a):
    room_name, seed, start = a
    rng = np.random.default_rng(seed)
    text = MESSAGES[seed % len(MESSAGES)]
    r = converse(text, rng, ROOMS[room_name], start)
    wrong = any(h != text for h in r["heard"])
    return room_name, r["delivered"] and r["heard"] and r["heard"][-1] == text, wrong, r["sends"], \
        r["voices"][-1], r["airtime"]


def bench(trials, jobs, start="flash"):
    out = []
    with Pool(jobs) as pool:
        for name in ROOMS:
            res = pool.map(_job, [(name, s, start) for s in range(trials)])
            ok = sum(r[1] for r in res)
            wrong = sum(r[2] for r in res)
            final = {}
            for r in res:
                if r[1]:
                    final[r[4]] = final.get(r[4], 0) + 1
            line = (f"| {name} | {100 * ok / trials:.1f}% ({ok}/{trials}) | "
                    f"{np.mean([r[3] for r in res]):.2f} | {np.mean([r[5] for r in res]):.1f} s | "
                    + ", ".join(f"{k} {v}" for k, v in final.items()) + f" | {wrong} |")
            print(line, flush=True)
            out.append(line)
    return out


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description="Pretend two-robot conversation through room.py")
    ap.add_argument("text", nargs="?", default="Hello, my name is home server.")
    ap.add_argument("--start", default="flash", help="first voice to try")
    ap.add_argument("--room", choices=["ordinary", "hard"], default="hard")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--bench", type=int, metavar="N", help="run N conversations per room")
    ap.add_argument("--jobs", type=int, default=8)
    a = ap.parse_args()
    if a.bench:
        t0 = time.time()
        print("| Room | delivered | sends | sound time | delivered in | wrong |")
        print("|---|---|---|---|---|---|")
        bench(a.bench, a.jobs, a.start)
        print(f"\n{a.bench} conversations per room, starting at {a.start}, run took {time.time() - t0:.0f} s.")
    else:
        r = converse(a.text, np.random.default_rng(a.seed), ROOMS[a.room + " room"], a.start)
        for i, s in enumerate(r["log"], 1):
            print(f"{i}. sent in {s['voice']:5s}  listener: {s['listener']:6s}  sender heard: {s['sender_heard']}"
                  + (f"  ({s['error']})" if s["listener"] != "ack" and s["error"] else ""))
        print("delivered" if r["delivered"] else "FAILED", f"after {r['sends']} sends, {r['airtime']} s of sound;",
              "listener read:", repr(r["heard"][-1]) if r["heard"] else "nothing")
