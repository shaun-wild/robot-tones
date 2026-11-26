#!/usr/bin/env python3
"""Make the golden test vectors the Rust crate is checked against.

Everything comes from the Python reference (../../squash.py, fastones.py,
robotones.py, room.py) and, for the JS-made WAVs, from ../../web/codec.js.

    ../../.venv/bin/python make_golden.py            # writes ../crates/robot-tones/tests/data

Outputs (all small enough to keep in git):
  squash.json    text -> squash flag + bytes
  checks.json    CRC-8 / CRC-16 / scramble
  rs.json        Reed-Solomon encode, and decode with errors and lost bytes
  frames.json    text + voice -> frame bits
  samples/       float32 samples from fastones.encode / encode_control
  wav/           16-bit WAVs made by Python and by JS, to decode
  rooms/         pretend-room recordings (room.py) with what Python and JS read
"""
import json
import os
import pathlib
import subprocess
import sys

import numpy as np

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
OUT = HERE.parent / "crates" / "robot-tones" / "tests" / "data"
sys.path.insert(0, str(ROOT))

import reedsolo  # noqa: E402

import fastones as ft  # noqa: E402
import robotones as rt  # noqa: E402
import room  # noqa: E402
import squash  # noqa: E402

LONG = ("Status report from the garden robot: lights on, door closed, battery at 64%, "
        "temperature 21 degrees, water tank half full. The camera saw a fox near the shed at 3am "
        "and the kitchen robot says the coffee is ready. All good, over and out!!!")[:200]

TEXTS = [
    "", "ok", "OK", "Ok", "i", "I", "I'm", "i'M", "x'", "'quoted'", "don't stop",
    "Hello, my name is home server.",
    "Robot 7 to base: battery 82%, all good.",
    "I think I'm ready. Are you?",
    "The quick brown fox jumps over the lazy dog.",
    "Kitchen lights off, door locked, 21 degrees.",
    "Beep boop 🤖🔊 all systems go ✓",
    "  leading and trailing spaces  ",
    "tabs\tand\nnew lines\n",
    "MiXeD CaSe WoRdS and ALLCAPS and Capital",
    "zxqv qwrtp unlisted",
    "0 00 0123456789 3.14159 -42",
    "(brackets) [square] {curly} <angle> \"quotes\" @#$%^&*_~`|\\/",
    "é café naïve ünïcödé 中文 日本語 한국어 🙂",
    "!!! ??? ... ,,,",
    "a" * 130,
    LONG,
    "word " * 120,
]

VOICES = [v.name for v in ft.VOICES]


def write_json(name, obj):
    (OUT / name).write_text(json.dumps(obj, ensure_ascii=False, indent=0) + "\n", encoding="utf-8")


def squash_vectors():
    out = []
    for t in TEXTS:
        flag, data = squash.squash(t)
        out.append({"text": t, "flag": flag, "hex": data.hex(), "pack": squash.pack(t).hex()})
    write_json("squash.json", out)


def check_vectors():
    rng = np.random.default_rng(1)
    out = {"crc": [], "scramble": []}
    for n in [0, 1, 2, 5, 9, 31, 32, 33, 100, 255]:
        d = bytes(rng.integers(0, 256, n, dtype=np.uint8))
        out["crc"].append({"hex": d.hex(), "crc8": ft.crc8(d), "crc16": rt.crc16(d)})
    for n in [0, 1, 9, 100, 600]:
        bits = [int(b) for b in rng.integers(0, 2, n)]
        out["scramble"].append({"bits": "".join(map(str, bits)), "out": "".join(map(str, ft.scramble(bits)))})
    write_json("checks.json", out)


def rs_vectors():
    rng = np.random.default_rng(2)
    enc, dec = [], []
    for nsym, n in [(2, 5), (4, 9), (8, 3), (8, 30), (12, 40), (16, 100), (8, 260), (32, 300), (64, 500)]:
        d = bytes(rng.integers(0, 256, n, dtype=np.uint8))
        code = bytes(reedsolo.RSCodec(nsym).encode(d))
        enc.append({"nsym": nsym, "c_exp": 8, "data": d.hex(), "code": code.hex()})
        for trial in range(12):
            bad = bytearray(code)
            nerr = int(rng.integers(0, nsym + 3))
            nera = int(rng.integers(0, nsym + 2)) if trial % 2 else 0
            pos = rng.choice(len(code), size=min(len(code), nerr + nera), replace=False)
            for p in pos:
                bad[p] ^= int(rng.integers(1, 256))
            erase = sorted(int(p) for p in pos[nerr:]) if trial % 3 else sorted(int(p) for p in rng.choice(len(code), size=min(len(code), nera), replace=False))
            try:
                good = bytes(reedsolo.RSCodec(nsym).decode(bytes(bad), erase_pos=erase or None)[0])
                result = good.hex()
            except reedsolo.ReedSolomonError:
                result = None
            dec.append({"nsym": nsym, "c_exp": 8, "input": bytes(bad).hex(), "erase": erase, "output": result})
    for hpar in (2, 4):
        codec = reedsolo.RSCodec(hpar, c_exp=4)
        for nb in (1, 2):
            for trial in range(40):
                nib = [int(x) for x in rng.integers(0, 16, 2 * nb)]
                code = list(codec.encode(bytearray(nib)))
                if trial == 0:
                    enc.append({"nsym": hpar, "c_exp": 4, "data": bytes(nib).hex(), "code": bytes(code).hex()})
                bad = list(code)
                for p in rng.choice(len(code), size=int(rng.integers(0, hpar + 2)), replace=False):
                    bad[p] ^= int(rng.integers(1, 16))
                try:
                    good = bytes(codec.decode(bytearray(bad))[0]).hex()
                except reedsolo.ReedSolomonError:
                    good = None
                dec.append({"nsym": hpar, "c_exp": 4, "input": bytes(bad).hex(), "erase": [], "output": good})
    write_json("rs.json", {"encode": enc, "decode": dec})


def frame_vectors():
    out = []
    for v in VOICES:
        for t in TEXTS:
            bits, parts = ft.frame_bits(t, v)
            out.append({"voice": v, "text": t, "bits": "".join(map(str, bits)), "parts": parts,
                        "duration": ft.duration(t, v)})
    write_json("frames.json", out)


SAMPLE_CASES = (
    [(v, "Hello, my name is home server.", 16000) for v in VOICES]
    + [(v, "ok", 16000) for v in VOICES]
    + [("air", "Robot 7 to base: battery 82%, all good.", 48000),
       ("flash", "Robot 7 to base: battery 82%, all good.", 44100),
       ("chime", "I think I'm ready. Are you?", 22050),
       ("air", "Beep boop 🤖🔊 all systems go ✓", 8000)]
)


def sample_vectors():
    d = OUT / "samples"
    d.mkdir(exist_ok=True)
    manifest = []
    for i, (v, t, fs) in enumerate(SAMPLE_CASES):
        x = ft.encode(t, v, fs)
        name = f"{i:02d}-{v}-{fs}.f32"
        x.astype("<f4").tofile(d / name)
        manifest.append({"file": name, "voice": v, "text": t, "fs": fs})
    for kind in ("ack", "nack"):
        for fs in (48000, 44100):
            x = ft.encode_control(kind, fs)
            name = f"{kind}-{fs}.f32"
            x.astype("<f4").tofile(d / name)
            manifest.append({"file": name, "control": kind, "fs": fs})
    write_json("samples.json", manifest)


WAV_MESSAGES = ["Hello, my name is home server.", "Robot 7 to base: battery 82%, all good.",
                "Beep boop 🤖🔊 all systems go ✓", LONG]


def wav_vectors():
    d = OUT / "wav"
    d.mkdir(exist_ok=True)
    manifest = []
    cases = [(v, WAV_MESSAGES[i % len(WAV_MESSAGES)], 48000 if i % 3 else 44100) for i, v in enumerate(VOICES)]
    cases += [("air", LONG, 48000), ("flash", WAV_MESSAGES[2], 48000)]
    for i, (v, t, fs) in enumerate(cases):
        name = f"py-{i:02d}-{v}.wav"
        rt.write_wav(str(d / name), ft.encode(t, v, fs), fs)
        manifest.append({"file": name, "voice": v, "text": t, "fs": fs, "made_by": "python"})
    for kind in ("ack", "nack"):
        name = f"py-{kind}.wav"
        rt.write_wav(str(d / name), ft.encode_control(kind, 48000), 48000)
        manifest.append({"file": name, "control": kind, "fs": 48000, "made_by": "python"})
    js_cases = [(v, WAV_MESSAGES[i % len(WAV_MESSAGES)]) for i, v in enumerate(["air", "flash", "calm", "quick", "sturdy", "zip"])]
    script = """
const C = require(process.argv[1]);
const fs = require("fs");
const jobs = JSON.parse(fs.readFileSync(0, "utf8"));
for (const j of jobs) fs.writeFileSync(j.path, C.writeWav(j.control ? C.encodeControl(j.control, j.fs) : C.encode(j.text, j.fs, j.voice), j.fs));
"""
    jobs = []
    for i, (v, t) in enumerate(js_cases):
        name = f"js-{i:02d}-{v}.wav"
        jobs.append({"path": str(d / name), "voice": v, "text": t, "fs": 48000})
        manifest.append({"file": name, "voice": v, "text": t, "fs": 48000, "made_by": "js"})
    jobs.append({"path": str(d / "js-ack.wav"), "control": "ack", "fs": 44100})
    manifest.append({"file": "js-ack.wav", "control": "ack", "fs": 44100, "made_by": "js"})
    subprocess.run(["node", "-e", script, str(ROOT / "web" / "codec.js")], input=json.dumps(jobs).encode(),
                   check=True, cwd=ROOT / "web")
    for m, js in zip(manifest, js_controls([str(d / m["file"]) for m in manifest])):
        m["js_controls"] = js
        x, fs = rt.read_wav(str(d / m["file"]))
        m["python_controls"] = [{"kind": c["kind"], "start": c["start_s"]} for c in ft.find_controls(x, fs)]
    write_json("wav.json", manifest)


def js_controls(paths):
    script = """
const C = require(process.argv[1]);
const fs = require("fs");
const out = [];
for (const p of JSON.parse(fs.readFileSync(0, "utf8"))) {
  const w = C.readWav(fs.readFileSync(p));
  out.push(C.findControls(w.x, w.fs).map(c => ({kind: c.kind, start: c.start})));
}
process.stdout.write(JSON.stringify(out));
"""
    res = subprocess.run(["node", "-e", script, str(ROOT / "web" / "codec.js")], input=json.dumps(paths).encode(),
                         check=True, capture_output=True, cwd=ROOT / "web")
    return json.loads(res.stdout)


ROOM_MESSAGES = ["Hello, my name is home server.", "Robot 7 to base: battery 82%, all good.",
                 "I think I'm ready. Are you?", "ok", "The quick brown fox jumps over the lazy dog.",
                 "Kitchen lights off, door locked, 21 degrees."]


def js_reads(paths):
    script = """
const C = require(process.argv[1]);
const fs = require("fs");
const out = [];
for (const p of JSON.parse(fs.readFileSync(0, "utf8"))) {
  const w = C.readWav(fs.readFileSync(p));
  const r = C.decodeSamples(w.x, w.fs);
  out.push(r.length ? {text: r[0].text, voice: r[0].voice} : null);
}
process.stdout.write(JSON.stringify(out));
"""
    res = subprocess.run(["node", "-e", script, str(ROOT / "web" / "codec.js")], input=json.dumps(paths).encode(),
                         check=True, capture_output=True, cwd=ROOT / "web")
    return json.loads(res.stdout)


def room_vectors():
    d = OUT / "rooms"
    d.mkdir(exist_ok=True)
    manifest = []
    fs = 48000
    cases = [(v, rn, seed) for v in ("air", "flash", "calm") for rn in ("ordinary", "hard") for seed in range(4)]
    for v, rn, seed in cases:
        rng = np.random.default_rng(seed)
        text = ROOM_MESSAGES[seed % len(ROOM_MESSAGES)]
        kw = room.HARD if rn == "hard" else room.ORDINARY
        y = room.channel(ft.encode(text, v, fs), fs, rng, **kw)
        name = f"{v}-{rn}-{seed}.wav"
        from scipy.io import wavfile
        wavfile.write(d / name, fs, np.round(y * 32767).astype(np.int16))
        r = ft.decode(y, fs)
        manifest.append({"file": name, "voice": v, "room": rn, "seed": seed, "text": text,
                         "python": r["text"], "python_voice": r.get("voice") if r["text"] is not None else None})
    for m, js in zip(manifest, js_reads([str(d / m["file"]) for m in manifest])):
        m["js"] = js["text"] if js else None
        m["js_voice"] = js["voice"] if js else None
    write_json("rooms.json", manifest)


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    os.chdir(ROOT)
    squash_vectors()
    check_vectors()
    rs_vectors()
    frame_vectors()
    sample_vectors()
    wav_vectors()
    room_vectors()
    print("golden vectors written to", OUT)
