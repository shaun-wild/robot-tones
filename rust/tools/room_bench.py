#!/usr/bin/env python3
"""Room bench, three ways: the same pretend-room recordings read by Python,
JavaScript and Rust.

Each trial is exactly `room_bench.trial(voice, room, seed)` from the Python
reference (same seed, same message, same room), so Python's column
reproduces ../../room-results.md. The listener is never told the voice.

    cargo build --release -p robot-tones-cli
    ../../.venv/bin/python room_bench.py [--trials 300] [--jobs 12] [-o room-results-rust.md]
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

import fastones as ft  # noqa: E402
import room  # noqa: E402
import room_bench as rb  # noqa: E402

BIN = os.environ.get("ROBOT_TONES_BIN", str(HERE.parent / "target" / "release" / "robot-tones"))


def _make(a):
    voice, room_name, seed, path, known = a
    rng = np.random.default_rng(seed)
    text = rb.MESSAGES[seed % len(rb.MESSAGES)]
    y = room.channel(ft.encode(text, voice, rb.FS), rb.FS, rng, **rb.ROOMS[room_name])
    wavfile.write(path, rb.FS, y.astype(np.float32))
    if known is not None:
        return text, known
    return text, ft.decode(y, rb.FS)["text"]


def rust_reads(paths):
    out = subprocess.run([BIN, "decode", "--json", *paths], capture_output=True, text=True).stdout
    by = {}
    for line in out.splitlines():
        d = json.loads(line)
        by[d["file"]] = d.get("text")
    return [by.get(p) for p in paths]


def js_reads(paths):
    script = """
const C = require(process.argv[1]);
const fs = require("fs");
const out = [];
for (const p of JSON.parse(fs.readFileSync(0, "utf8"))) {
  const w = C.readWav(fs.readFileSync(p));
  const r = C.decodeSamples(w.x, w.fs);
  out.push(r.length ? r[0].text : null);
}
process.stdout.write(JSON.stringify(out));
"""
    res = subprocess.run(["node", "-e", script, str(ROOT / "web" / "codec.js")], input=json.dumps(paths).encode(),
                         check=True, capture_output=True, cwd=ROOT / "web")
    return json.loads(res.stdout)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=300)
    ap.add_argument("--jobs", type=int, default=12)
    ap.add_argument("--voices", default="air,flash,quick,sturdy,zip,chime,calm")
    ap.add_argument("-o", "--out", default=str(HERE.parent / "room-results-rust.md"))
    ap.add_argument("--trials-out", default=str(HERE.parent / "room-trials.jsonl"),
                    help="every trial's result, one JSON line each")
    ap.add_argument("--reuse", help="a --trials-out file: take Python's and JS's results from it, rerun only Rust")
    a = ap.parse_args()
    old = {}
    if a.reuse:
        for line in open(a.reuse):
            d = json.loads(line)
            old[(d["voice"], d["room"], d["seed"])] = d
    trial_lines = []
    t0 = time.time()
    rows, times = [], {"rust": 0.0, "js": 0.0}
    with Pool(a.jobs) as pool, tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as tmp:
        for v in a.voices.split(","):
            for name in rb.ROOMS:
                paths = [f"{tmp}/{v}-{name.split()[0]}-{s}.wav" for s in range(a.trials)]
                known = [old[(v, name, s)]["python"] if (v, name, s) in old else None for s in range(a.trials)]
                made = pool.map(_make, [(v, name, s, p, k) for s, p, k in zip(range(a.trials), paths, known)])
                t = time.time()
                rust = rust_reads(paths)
                times["rust"] += time.time() - t
                t = time.time()
                if old:
                    js = [old[(v, name, s)]["js"] for s in range(a.trials)]
                else:
                    js = js_reads(paths) if v != "chime" else [None] * len(paths)
                times["js"] += time.time() - t
                cell = {"voice": v, "room": name, "n": a.trials}
                for who, got in (("python", [m[1] for m in made]), ("rust", rust), ("js", js)):
                    cell[who] = sum(g == m[0] for g, m in zip(got, made))
                    cell[who + "_wrong"] = sum(g is not None and g != m[0] for g, m in zip(got, made))
                cell["rust_vs_python_differ"] = sum((r == m[0]) != (m[1] == m[0]) for r, m in zip(rust, made))
                cell["rust_vs_js_differ"] = sum(r != j for r, j in zip(rust, js)) if v != "chime" else None
                rows.append(cell)
                for seed, m, r, j in zip(range(a.trials), made, rust, js):
                    trial_lines.append(json.dumps({"voice": v, "room": name, "seed": seed, "text": m[0],
                                                   "python": m[1], "rust": r, "js": j}, ensure_ascii=False))
                print(json.dumps(cell), flush=True)
                for p in paths:
                    os.remove(p)

    def pct(k, n):
        return f"{100 * k / n:.1f}% ({k}/{n})"

    md = ["| Voice | Room | Python | Rust | JS | Rust and Python disagree | Rust and JS disagree | wrong text accepted (Py/Rust/JS) |",
          "|---|---|---|---|---|---|---|---|"]
    for c in rows:
        js = "-" if c["voice"] == "chime" else pct(c["js"], c["n"])
        rj = "-" if c["rust_vs_js_differ"] is None else str(c["rust_vs_js_differ"])
        md.append(f"| {c['voice']} | {c['room']} | {pct(c['python'], c['n'])} | {pct(c['rust'], c['n'])} | {js} | "
                  f"{c['rust_vs_python_differ']} | {rj} | {c['python_wrong']}/{c['rust_wrong']}/{c['js_wrong']} |")
    md += ["", f"{a.trials} trials per row: the same seeded rooms and messages as ../room_bench.py.",
           "The JS page has no chime voice, so its chime column is empty.",
           f"Run took {time.time() - t0:.0f} s; Rust decoding took {times['rust']:.0f} s in total, "
           f"JS {times['js']:.0f} s (both single-threaded, whole files)."]
    pathlib.Path(a.out).write_text("\n".join(md) + "\n")
    pathlib.Path(a.trials_out).write_text("\n".join(trial_lines) + "\n", encoding="utf-8")
    print("\n".join(md))


if __name__ == "__main__":
    main()
