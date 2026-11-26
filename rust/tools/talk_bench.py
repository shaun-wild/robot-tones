#!/usr/bin/env python3
"""Whole conversations through pretend rooms, heard by the Rust listener.

This runs Python's `talk.converse` (same messages, seeds, rooms, ladder and
retry rules as ../talk.py --bench), but both robots listen with the Rust
command line instead of Python:

- the listening robot answers "got it" when Rust reads the message, and
  "say again, slower" when Rust heard a start whoop but could not read it;
- the sending robot hears the answer through Rust's control-signal search.

    cargo build --release -p robot-tones-cli
    ../../.venv/bin/python talk_bench.py [--trials 300] [--jobs 12]
"""
import argparse
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time
from multiprocessing import Pool

os.environ.setdefault("OMP_NUM_THREADS", "1")
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")

import numpy as np  # noqa: E402
from scipy.io import wavfile  # noqa: E402

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT))

import talk  # noqa: E402

BIN = os.environ.get("ROBOT_TONES_BIN", str(HERE.parent / "target" / "release" / "robot-tones"))


def rust_hears(y, fs):
    with tempfile.NamedTemporaryFile(suffix=".wav", dir=os.environ.get("TMPDIR")) as f:
        wavfile.write(f.name, fs, np.asarray(y, dtype=np.float32))
        out = subprocess.run([BIN, "decode", "--json", f.name], capture_output=True, text=True).stdout
    return json.loads(out.splitlines()[0])


def rust_answer(y, fs):
    d = rust_hears(y, fs)
    if d.get("text") is not None:
        return "ack", {"text": d["text"], "error": None}
    if d.get("failed"):
        return "nack", {"text": None, "error": d["failed"]}
    return None, {"text": None, "error": "no start marker found"}


def rust_control(y, fs):
    d = rust_hears(y, fs)
    return {"kind": d["control"]} if d.get("control") else None


def _job(a):
    talk.answer = rust_answer
    talk.ft.decode_control = rust_control
    return talk._job(a)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=300)
    ap.add_argument("--jobs", type=int, default=12)
    ap.add_argument("--start", default="flash")
    a = ap.parse_args()
    t0 = time.time()
    lines = ["| Room | delivered | sends | sound time | delivered in | wrong |", "|---|---|---|---|---|---|"]
    with Pool(a.jobs) as pool:
        for name in talk.ROOMS:
            res = pool.map(_job, [(name, s, a.start) for s in range(a.trials)])
            ok = sum(bool(r[1]) for r in res)
            wrong = sum(r[2] for r in res)
            final = {}
            for r in res:
                if r[1]:
                    final[r[4]] = final.get(r[4], 0) + 1
            line = (f"| {name} | {100 * ok / a.trials:.1f}% ({ok}/{a.trials}) | {np.mean([r[3] for r in res]):.2f} | "
                    f"{np.mean([r[5] for r in res]):.1f} s | " + ", ".join(f"{k} {v}" for k, v in final.items())
                    + f" | {wrong} |")
            print(line, flush=True)
            lines.append(line)
    lines += ["", f"{a.trials} conversations per room, starting at {a.start}, Rust listening on both sides; "
              f"run took {time.time() - t0:.0f} s."]
    print("\n".join(lines))


if __name__ == "__main__":
    main()
