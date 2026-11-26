// Runs the WebAssembly build in node and cross-checks it with the web page's codec.js.
//
//   cargo build -p robot-tones-wasm --target wasm32-unknown-unknown --release
//   wasm-bindgen --target nodejs --out-dir OUT target/wasm32-unknown-unknown/release/robot_tones_wasm.wasm
//   node tools/wasm_check.cjs OUT
const path = require("path");
const W = require(path.resolve(process.argv[2], "robot_tones_wasm.js"));
const C = require(path.resolve(__dirname, "../../web/codec.js"));
let fails = 0;
function check(name, ok, detail) { if (!ok) fails++; console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? "  " + detail : ""}`); }

const texts = ["Hello, my name is home server.", "Robot 7 to base: battery 82%, all good.", "Beep boop 🤖🔊 all systems go ✓"];
for (const v of ["flash", "air", "calm"]) for (const t of texts) {
  const w = W.encode(t, v, 48000), j = C.encode(t, 48000, v);
  let diff = w.length === j.length ? 0 : Infinity;
  for (let i = 0; i < w.length && diff < Infinity; i++) diff = Math.max(diff, Math.abs(w[i] - j[i]));
  check(`${v} wasm samples = js samples ${JSON.stringify(t.slice(0, 20))}`, diff < 1e-6, `largest difference ${diff}`);
  const r = C.decodeSamples(w, 48000);
  check(`${v} js reads wasm`, r.length === 1 && r[0].text === t && r[0].voice === v);
  const t0 = performance.now();
  const mine = JSON.parse(W.decodeSamples(j, 48000));
  const ms = performance.now() - t0;
  check(`${v} wasm reads js`, mine.length === 1 && mine[0].text === t && mine[0].voice === v, `${ms.toFixed(0)} ms for ${(j.length / 48000).toFixed(2)} s`);
}
const L = new W.Listener(44100, "");
const ack = C.encodeControl("ack", 44100), msg = C.encode("ok", 44100, "flash");
const all = new Float32Array(ack.length + msg.length + 22050);
all.set(ack); all.set(msg, ack.length);
let evs = [];
for (let i = 0; i < all.length; i += 1024) evs = evs.concat(JSON.parse(L.push(all.subarray(i, i + 1024))));
evs = evs.concat(JSON.parse(L.flush()));
check("wasm listener hears js ack then message", evs.some(e => e.type === "control" && e.kind === "ack") && evs.some(e => e.type === "message" && e.text === "ok"),
  evs.map(e => e.type).join(","));
const S = new W.Station(48000, "flash");
S.send(0, "hi");
const outs = [];
for (let o; (o = S.poll()) !== undefined;) outs.push(JSON.parse(o));
check("wasm station asks to play", outs.some(o => o.type === "play") && S.sound().length > 1000, JSON.stringify(outs));
process.exit(fails ? 1 : 0);
