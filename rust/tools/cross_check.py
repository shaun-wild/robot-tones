#!/usr/bin/env python3
"""Rust encodes, Python and JS decode.

    cargo build --release -p robot-tones-cli
    ../../.venv/bin/python cross_check.py [path/to/robot-tones]

For every voice and test message, the Rust CLI writes a WAV; Python's
`fastones.decode` (via robotones.decode) and the web page's JS decoder must
read it back exactly, in the right voice. Also checks the control signals,
44.1 kHz, and that Python and Rust make the same 16-bit WAV bytes (within
one step).
"""
import json
import pathlib
import subprocess
import sys
import tempfile

import numpy as np

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT))

import fastones as ft  # noqa: E402
import robotones as rt  # noqa: E402

BIN = sys.argv[1] if len(sys.argv) > 1 else str(HERE.parent / "target" / "release" / "robot-tones")
LONG = ("Status report from the garden robot: lights on, door closed, battery at 64%, "
        "temperature 21 degrees, water tank half full. The camera saw a fox near the shed at 3am "
        "and the kitchen robot says the coffee is ready. All good, over and out!!!")[:200]
MESSAGES = ["Hello, my name is home server.", "Robot 7 to base: battery 82%, all good.",
            "Beep boop 🤖🔊 all systems go ✓", "ok", LONG]
JS_VOICES = {"sturdy", "quick", "flash", "zip", "air", "calm"}


def js_decode(paths):
    script = """
const C = require(process.argv[1]);
const fs = require("fs");
const out = [];
for (const p of JSON.parse(fs.readFileSync(0, "utf8"))) {
  const w = C.readWav(fs.readFileSync(p));
  const r = C.decodeSamples(w.x, w.fs);
  const c = C.findControls(w.x, w.fs);
  out.push({text: r.length ? r[0].text : null, voice: r.length ? r[0].voice : null, controls: c.map(k => k.kind)});
}
process.stdout.write(JSON.stringify(out));
"""
    res = subprocess.run(["node", "-e", script, str(ROOT / "web" / "codec.js")], input=json.dumps(paths).encode(),
                         check=True, capture_output=True, cwd=ROOT / "web")
    return json.loads(res.stdout)


def main():
    fails = 0
    rows = []
    with tempfile.TemporaryDirectory() as tmp:
        jobs = []
        for v in [v.name for v in ft.VOICES]:
            for i, t in enumerate(MESSAGES):
                rate = 44100 if i == 1 else 48000
                path = f"{tmp}/{v}-{i}.wav"
                subprocess.run([BIN, "encode", t, "-o", path, "--voice", v, "--rate", str(rate)], check=True,
                               capture_output=True)
                jobs.append((v, t, rate, path))
        for kind in ("ack", "nack"):
            path = f"{tmp}/{kind}.wav"
            subprocess.run([BIN, "control", kind, "-o", path], check=True, capture_output=True)
            jobs.append((kind, None, 48000, path))
        js = js_decode([j[3] for j in jobs])
        worst = 0
        for (v, t, rate, path), j in zip(jobs, js):
            x, fs = rt.read_wav(path)
            if t is None:
                found = ft.find_controls(x, fs)
                ok_py = [f["kind"] for f in found] == [v]
                ok_js = j["controls"] == [v]
                ref = ft.encode_control(v, rate)
            else:
                r = ft.decode(x, fs)
                ok_py = r["text"] == t and r.get("voice") == v
                ok_js = (j["text"] == t and j["voice"] == v) if v in JS_VOICES else None
                ref = ft.encode(t, v, rate)
            ref16 = (np.clip(ref, -1, 1) * 32767).astype(np.int16)
            mine16 = np.round(x * 32767).astype(np.int64)
            step = int(np.max(np.abs(mine16 - ref16))) if len(mine16) == len(ref16) else 10 ** 9
            worst = max(worst, step)
            ok = ok_py and ok_js is not False and step <= 1
            fails += not ok
            label = t if t is None or len(t) < 30 else t[:27] + "..."
            rows.append(f"{'PASS' if ok else 'FAIL'}  {v:6s} {rate} {label!r:34s} python {'ok' if ok_py else 'NO'}  "
                        f"js {'-' if ok_js is None else 'ok' if ok_js else 'NO'}  16-bit diff {step}")
    print("\n".join(rows))
    print(f"\n{len(rows) - fails}/{len(rows)} passed; largest 16-bit difference from Python's WAV: {worst} step(s)")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
