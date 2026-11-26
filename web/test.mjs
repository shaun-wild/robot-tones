// Cross-check the JavaScript codec against the Python one, both ways.
// Run from robot-tones/web:  node test.mjs
//
// Every step runs for the "air", "flash" and "calm" voices. The JS listener is never
// told the voice: it has to work it out, like the page does.
//
//  0. JS and Python turn each test message into exactly the same bits.
//  a. JS encodes -> WAV -> Python `robotones.py decode` reads it back.
//  b. Python `robotones.py encode --voice ...` -> WAV -> JS decoder reads it back
//     (and the JS samples match Python's to within one 16-bit step).
//  c. JS decoder with noise as loud as the signal, a random start offset and
//     1% speed drift (both ways), plus one run at 44.1 kHz.
//  d. Pretend rooms (../room.py: echo, small speaker, clipping, hiss, speed):
//     Python makes the recordings, and JS must read exactly the ones Python reads.
//  e. JS Reed-Solomon with lost bytes gives the same answers as Python's reedsolo.
//  f. The control signals ("got it", "say again, slower"): same sound as Python,
//     heard right through pretend rooms, never mixed up with each other, never
//     taken for a message start, and never "heard" inside a message.
import { createRequire } from "module";
import { execFileSync } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import { fileURLToPath } from "url";

const require = createRequire(import.meta.url);
const C = require("./codec.js");
const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.dirname(HERE);
const PY = path.join(ROOT, ".venv", "bin", "python");
const TMP = fs.mkdtempSync(path.join(os.tmpdir(), "robot-tones-"));

const LONG = ("Status report from the garden robot: lights on, door closed, battery at 64%, " +
  "temperature 21 degrees, water tank half full. The camera saw a fox near the shed at 3am " +
  "and the kitchen robot says the coffee is ready. All good, over and out!!!").slice(0, 200);
const MESSAGES = [
  "Hello, my name is home server.",
  "Robot 7 to base: battery 82%, all good.",
  "Beep boop 🤖🔊 all systems go ✓",
  LONG,
];
if (Array.from(LONG).length !== 200) throw new Error("long message is not 200 characters");

let failures = 0;
function report(name, ok, detail) {
  if (!ok) failures++;
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? "  " + detail : ""}`);
}
function short(t) { return JSON.stringify(t.length > 32 ? t.slice(0, 29) + "..." : t); }
function py(args, input) {
  return execFileSync(PY, args, { cwd: ROOT, input, env: { ...process.env, OMP_NUM_THREADS: "1" } }).toString("utf8");
}

// seeded random numbers so a failure can be repeated
let seed = Number(process.env.SEED || 20261126);
function rand() { seed = (seed * 1664525 + 1013904223) % 4294967296; return seed / 4294967296; }
function gauss() { return Math.sqrt(-2 * Math.log(rand() + 1e-12)) * Math.cos(2 * Math.PI * rand()); }

const VOICES = ["air", "flash", "calm"];

// ---- 0. same bits
const bitsPy = JSON.parse(py(["-c", `
import json, sys
import fastones
texts = json.load(sys.stdin)
print(json.dumps({v: ["".join(map(str, fastones.frame_bits(t, v)[0])) for t in texts]
                  for v in ${JSON.stringify(VOICES)}}))
`], JSON.stringify(MESSAGES)));
console.log("0. same bits as Python");
for (const v of VOICES) MESSAGES.forEach((t, i) => {
  const js = C.frameBits(t, v).bits.join("");
  report(`${v} bits ${short(t)}`, js === bitsPy[v][i], `${js.length} bits`);
});

// ---- a. JS encodes, Python decodes
console.log("a. JS encodes, Python decodes");
for (const v of VOICES) MESSAGES.forEach((t, i) => {
  const f = path.join(TMP, `js-${v}-${i}.wav`);
  fs.writeFileSync(f, C.writeWav(C.encode(t, 48000, v), 48000));
  let out;
  try { out = py(["robotones.py", "decode", f]).replace(/\n$/, ""); } catch (e) { out = "(python failed) " + e.stderr; }
  report(`${v} python reads ${short(t)}`, out === t, out === t ? "" : `got ${short(out)}`);
});

// ---- b. Python encodes, JS decodes
console.log("b. Python encodes, JS decodes");
for (const v of VOICES) MESSAGES.forEach((t, i) => {
  const f = path.join(TMP, `py-${v}-${i}.wav`);
  py(["robotones.py", "encode", t, "-o", f, "--voice", v]);
  const w = C.readWav(fs.readFileSync(f));
  const t0 = performance.now();
  const r = C.decodeSamples(w.x, w.fs);
  const ms = performance.now() - t0;
  const got = r.length === 1 ? r[0].text : `${r.length} messages`;
  const ok = got === t && r[0].voice === v;
  report(`${v} js reads ${short(t)}`, ok, `${(w.x.length / w.fs).toFixed(2)} s audio, decoded in ${ms.toFixed(0)} ms` +
    (r.length === 1 && r[0].voice !== v ? `, but as voice ${r[0].voice}` : ""));
  // the JS samples should be the same sound, sample for sample
  const mine = C.readWav(C.writeWav(C.encode(t, 48000, v), 48000)).x;
  let diff = mine.length === w.x.length ? 0 : Infinity;
  for (let k = 0; k < mine.length && diff < Infinity; k++) diff = Math.max(diff, Math.abs(mine[k] - w.x[k]) * 32767);
  report(`${v} same samples ${short(t)}`, diff <= 1.01, `largest difference ${diff === Infinity ? "length differs" : diff.toFixed(0)} (16-bit steps)`);
});

// ---- c. noise, offset, drift
console.log("c. noise as loud as the signal, random start, 1% speed drift");
function resample(x, speed) {            // play `speed` times too fast
  const n = Math.floor(x.length / speed), y = new Float32Array(n), A = 16;
  for (let i = 0; i < n; i++) {
    const p = i * speed, c = Math.floor(p);
    let acc = 0;
    for (let k = c - A + 1; k <= c + A; k++) {
      if (k < 0 || k >= x.length) continue;
      const d = p - k, s = d === 0 ? 1 : Math.sin(Math.PI * d) / (Math.PI * d);
      const w = 0.5 + 0.5 * Math.cos(Math.PI * d / A);
      acc += x[k] * s * w;
    }
    y[i] = acc;
  }
  return y;
}
function channel(x, fs, speed) {
  const pad = Math.floor(0.02 * fs);
  let p = 0;
  for (let k = pad; k < x.length - pad; k++) p += x[k] * x[k];
  const sigma = Math.sqrt(p / (x.length - 2 * pad));          // noise power = signal power
  const y = resample(x, speed);
  const off = Math.floor(rand() * 2 * fs);
  const out = new Float32Array(off + y.length + Math.floor(0.5 * fs));
  for (let k = 0; k < out.length; k++) out[k] = sigma * gauss() + (k >= off && k - off < y.length ? y[k - off] : 0);
  return { x: out, off: off / fs };
}
const cases = [];
for (const v of VOICES) {
  MESSAGES.forEach(t => { cases.push([v, t, 48000, 1.01]); cases.push([v, t, 48000, 0.99]); });
  cases.push([v, MESSAGES[1], 44100, 1.01]);
}
for (const [v, t, rate, speed] of cases) {
  const { x, off } = channel(C.encode(t, rate, v), rate, speed);
  const r = C.decodeSamples(x, rate);
  const ok = r.length === 1 && r[0].text === t && r[0].voice === v;
  const startErr = r.length ? Math.abs(r[0].start - off - 0.02 / speed) * 1000 : NaN;
  report(`${v} ${short(t)} ${rate / 1000} kHz speed ${speed}`, ok,
    ok ? `start ${off.toFixed(2)} s (found within ${startErr.toFixed(2)} ms), speed read as ${r[0].speed}, bytes fixed ${r[0].bytes_fixed}`
      : `got ${JSON.stringify(r.map(m => m.text))}`);
}

// ---- d. pretend rooms
console.log("d. pretend rooms: Python makes the recordings, JS must read the same ones");
const ROOM_SEEDS = { air: 16, flash: 8 };
const made = JSON.parse(py(["-c", `
import json, sys
import numpy as np
import fastones, robotones, room, room_bench
out = []
for v, n in ${JSON.stringify(ROOM_SEEDS)}.items():
    for seed in range(n):
        rate = 44100 if seed % 4 == 0 else 48000
        rng = np.random.default_rng(1000 + seed)
        text = room_bench.MESSAGES[seed % len(room_bench.MESSAGES)]
        y = room.channel(fastones.encode(text, v, rate), rate, rng)
        f = "${TMP}/room-%s-%d.wav" % (v, seed)
        robotones.write_wav(f, y, rate)
        x, _ = robotones.read_wav(f)
        out.append(dict(voice=v, file=f, text=text, py=fastones.decode(x, rate)["text"] == text))
print(json.dumps(out))
`]));
const roomScore = {};
for (const m of made) {
  const w = C.readWav(fs.readFileSync(m.file));
  const r = C.decodeSamples(w.x, w.fs);
  const js = r.some(q => q.text === m.text);
  const wrong = r.filter(q => q.text !== m.text).length;
  roomScore[m.voice] = (roomScore[m.voice] || 0) + js;
  report(`${m.voice} room ${path.basename(m.file)} ${(w.fs / 1000)} kHz`, js === m.py && !wrong,
    `python ${m.py ? "read it" : "failed"}, js ${js ? "read it" : "failed"}${wrong ? `, ${wrong} WRONG` : ""}`);
}
report(`air reads at least 15 of ${ROOM_SEEDS.air} rooms`, roomScore.air >= 15, `${roomScore.air}/${ROOM_SEEDS.air}`);
console.log(`   (flash read ${roomScore.flash || 0}/${ROOM_SEEDS.flash} rooms: rooms are why air exists)`);

// ---- e. Reed-Solomon with lost bytes
console.log("e. Reed-Solomon with lost bytes, against Python's reedsolo");
const rsCases = [];
for (let t = 0; t < 150; t++) {
  const nsym = [8, 10, 13, 24, 64][t % 5], n = 1 + Math.floor(rand() * (t % 7 === 0 ? 300 : 40));
  const data = Array.from({ length: n }, () => Math.floor(rand() * 256));
  const bad = new C.RSCodec(nsym).encode(data), L = bad.length;
  const ne = Math.floor(rand() * (nsym / 2 + 3)), nerr = Math.floor(rand() * (nsym / 2 + 2));
  const erase = [...new Set(Array.from({ length: ne }, () => Math.floor(rand() * L)))].sort((a, b) => a - b);
  for (const q of erase) if (rand() < 0.7) bad[q] ^= 1 + Math.floor(rand() * 255);
  for (let k = 0; k < nerr; k++) bad[Math.floor(rand() * L)] ^= 1 + Math.floor(rand() * 255);
  rsCases.push({ nsym, bad, erase });
}
const rsPy = JSON.parse(py(["-c", `
import json, sys, reedsolo
out = []
for c in json.load(sys.stdin):
    try:
        out.append(list(reedsolo.RSCodec(c["nsym"]).decode(bytearray(c["bad"]), erase_pos=c["erase"] or None)[0]))
    except reedsolo.ReedSolomonError:
        out.append(None)
print(json.dumps(out))`], JSON.stringify(rsCases)));
let rsSame = 0, rsFixed = 0;
rsCases.forEach((c, i) => {
  let got;
  try { got = new C.RSCodec(c.nsym).decode(c.bad, c.erase).data; } catch (e) { if (!e.rs) throw e; got = null; }
  rsSame += JSON.stringify(got) === JSON.stringify(rsPy[i]);
  rsFixed += got !== null;
});
report("same repairs as reedsolo", rsSame === rsCases.length, `${rsSame}/${rsCases.length} agree, ${rsFixed} repaired`);

// ---- f. control signals
console.log("f. control signals: got it (ack) and say again, slower (nack)");
for (const k of C.CONTROL_KINDS) {
  const f = path.join(TMP, `py-${k}.wav`);
  py(["robotones.py", "control", k, "-o", f]);
  const w = C.readWav(fs.readFileSync(f));
  const mine = C.readWav(C.writeWav(C.encodeControl(k, 48000), 48000)).x;
  let diff = mine.length === w.x.length ? 0 : Infinity;
  for (let q = 0; q < mine.length && diff < Infinity; q++) diff = Math.max(diff, Math.abs(mine[q] - w.x[q]) * 32767);
  report(`${k} same samples as Python`, diff <= 1.01, `largest difference ${diff === Infinity ? "length differs" : diff.toFixed(0)}`);
  const jf = path.join(TMP, `js-${k}.wav`);
  fs.writeFileSync(jf, C.writeWav(C.encodeControl(k, 44100), 44100));
  const out = py(["robotones.py", "decode", jf]).trim();
  report(`${k} python hears the JS one`, out === `[${k}]`, out);
}
const ctlMade = JSON.parse(py(["-c", `
import json
import numpy as np
import fastones, robotones, room
out = []
for kind in ("ack", "nack"):
    for seed in range(16):
        rate = 44100 if seed % 4 == 0 else 48000
        rng = np.random.default_rng(2000 + seed)
        kw = room.HARD if seed % 2 else room.ORDINARY
        y = room.channel(fastones.encode_control(kind, rate), rate, rng, **kw)
        f = "${TMP}/ctl-%s-%d.wav" % (kind, seed)
        robotones.write_wav(f, y, rate)
        x, _ = robotones.read_wav(f)
        out.append(dict(kind=kind, file=f, hard=bool(seed % 2), py=[c["kind"] for c in fastones.find_controls(x, rate)]))
print(json.dumps(out))
`]));
let ctlOk = 0;
for (const m of ctlMade) {
  const w = C.readWav(fs.readFileSync(m.file));
  const got = [], events = [];
  const L = new C.Listener(w.fs, { onControl: c => got.push(c.kind), onMessage: r => events.push("message"),
    onEvent: e => { if (e.type === "whoop") events.push("whoop"); } });
  for (let q = 0; q < w.x.length; q += 4096) L.push(w.x.subarray(q, q + 4096));
  L.flush();
  const ok = got.length === 1 && got[0] === m.kind && !events.length;
  ctlOk += ok;
  report(`${m.kind} ${m.hard ? "hard" : "ordinary"} room ${path.basename(m.file)}`, ok,
    `js heard ${JSON.stringify(got)}, python ${JSON.stringify(m.py)}${events.length ? ", took it for a message start!" : ""}`);
}
let falseCtl = 0;
for (const m of made) {
  const w = C.readWav(fs.readFileSync(m.file));
  falseCtl += C.findControls(w.x, w.fs).length;
}
report(`no control "heard" inside ${made.length} room messages`, falseCtl === 0, `${falseCtl} false`);

// ---- noise alone must not produce messages, in any voice
const quiet = new Float32Array(48000 * 10);
for (let k = 0; k < quiet.length; k++) quiet[k] = 0.3 * gauss();
const ghosts = C.decodeSamples(quiet, 48000);
report("10 s of plain noise reads as nothing", ghosts.length === 0, `${ghosts.length} messages`);
const ghostCtl = C.findControls(quiet, 48000);
report("10 s of plain noise holds no control signal", ghostCtl.length === 0, `${ghostCtl.length} found`);

// ---- digital silence after sound must not read as a control signal. The window
// energy comes from a running sum; after loud sound a near-silent window used to
// read as exactly 0 and FFT rounding noise then scored up to 0.56 ("say again").
{
  const ack = C.encodeControl("ack", 44100), okMsg = C.encode("ok", 44100, "flash");
  const x = new Float32Array(ack.length + okMsg.length + 44100);
  x.set(ack); x.set(okMsg, ack.length);
  const got = C.findControls(x, 44100).map(c => c.kind);
  report("ack, flash message, then digital silence: only the ack", JSON.stringify(got) === '["ack"]', JSON.stringify(got));
  const q = C.encode("Robot 7 to base: battery 82%, all good.", 48000, "quick");
  const qs = new Float32Array(q.length + 48000); qs.set(q);
  const gotQ = C.findControls(qs, 48000).length + C.findControls(q, 48000).length;
  report("quick message, then digital silence or the end of the file: no control", gotQ === 0, `${gotQ} found`);
}

// ---- a damaged message must be reported quickly, so "say again, slower" reaches
// the sender before it stops waiting (3.5 s). Noise can pass another voice's
// header by chance, claiming a long message; once the best voice has failed,
// those get at most 1 s more audio. Before, these cases took 5 s or never came.
function damagedFlash(seed, text, rate) {
  const m = C.encode(text, rate, "flash");
  for (let i = Math.floor(m.length / 4); i < m.length; i++) m[i] = 0;
  const x = new Float32Array(m.length + 8 * rate);
  let s = seed >>> 0;
  const g = () => { s = (s * 1664525 + 1013904223) % 4294967296; return s / 4294967296; };
  for (let i = 0; i < x.length; i++) {
    const u = g() + 1e-12, v = g();
    x[i] = 0.003 * Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v) + (i < m.length ? m[i] : 0);
  }
  return x;
}
for (const [seed, text] of [[2, "Robot 7 to base: battery 82%, all good."], [10, "Hello, my name is home server."]]) {
  const x = damagedFlash(seed, text, 48000);
  let pushed = 0, whoop = null, fail = null, msgs = 0;
  const L = new C.Listener(48000, { onMessage: () => msgs++, onEvent: e => {
    if (e.type === "whoop" && whoop === null) whoop = e.start;
    if (e.type === "fail" && fail === null) fail = pushed / 48000;
  } });
  for (let i = 0; i < x.length; i += 1024) { pushed = Math.min(x.length, i + 1024); L.push(x.subarray(i, i + 1024)); }
  const lag = fail === null ? Infinity : fail - whoop;
  report(`damaged flash (seed ${seed}) reported as unreadable within 2 s`, msgs === 0 && lag < 2, `after ${lag.toFixed(2)} s`);
}

fs.rmSync(TMP, { recursive: true, force: true });
console.log(failures ? `\n${failures} FAILED` : "\nall passed");
process.exit(failures ? 1 : 0);
