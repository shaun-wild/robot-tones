# Robot tones in Rust

Robots send each other short text as beeps, through a speaker and a microphone. This is the Rust version of the Python and web code in the folder above. It makes the same sounds, bit for bit, and reads the same sounds.

Think of a piano where each key stands for a small piece of a letter. The sender plays a tune of chords, and the listener writes down which keys it heard, fixes small mistakes and checks the result. If the listener could not read it, it beeps back "say again, slower", and the sender repeats the message in a slower, sturdier voice.

The core library has no operating system needs (`no_std`, it only needs memory), so the same code runs on servers, phones, the web and small computers.

## What is in here

| Folder | What it is |
|---|---|
| `crates/robot-tones` | The library: squash text, checksums, repair bytes (Reed-Solomon), all voices, the sound maker, the streaming listener, the "got it" / "say again" signals and the Talk handshake. |
| `crates/robot-tones-cli` | The `robot-tones` command: make and read WAV files, and talk over the computer's speaker and microphone. |
| `crates/robot-tones-wasm` | The library for web pages (WebAssembly). |
| `crates/robot-tones-ffi` | The library for C, and so for Swift, Kotlin, C++, Python `ctypes` and others. Header: `crates/robot-tones-ffi/include/robot_tones.h`. |
| `examples/` | A C program and a web page. Rust examples are in `crates/robot-tones/examples/`. |
| `tools/` | Scripts that check Rust against Python and JavaScript. |

## The voices

All voices start with the same short rising "whoop", so the listener works out the voice by itself.

| Voice | "Hello, my name is home server." | Sound |
|---|---|---|
| flash | 0.27 s | 4 short tones at once. Fastest. Needs the phones close in a quiet place. |
| air | 1.30 s | 2 tones at once, taking turns between 3 sets of notes. Made for real rooms. The default. |
| calm | 2.98 s | Like air, twice as slow, with more repair. The last step down. |
| quick | 0.38 s | 4 tones at once. |
| sturdy | 0.64 s | 2 tones at once, 32 choices each. |
| zip | 0.22 s | 8 tones at once. |
| chime | 0.82 s | 3 bell notes at once. Python has it; the web page does not. |

`robot-tones voices` prints this list.

## The command line

```sh
cargo build --release -p robot-tones-cli
target/release/robot-tones encode "Hello robot" -o msg.wav --voice air
target/release/robot-tones decode msg.wav            # prints: Hello robot
target/release/robot-tones decode *.wav --json       # one line of JSON per file
target/release/robot-tones control ack -o ack.wav    # "got it"; nack = "say again, slower"
target/release/robot-tones decode ack.wav            # prints: [ack]
```

With the computer's own speaker and microphone (needs the ALSA development files on Linux; they are on this server):

```sh
cargo build --release -p robot-tones-cli --features audio
target/release/robot-tones listen                    # prints everything it hears
target/release/robot-tones talk --voice flash        # type a line and press Enter to send it
```

`talk` behaves like the web page: it answers "got it" to every message it hears, and steps down flash, air, calm when asked to say it again.

## Use it from Rust

```toml
[dependencies]
robot-tones = { path = "crates/robot-tones" }
```

Make a sound and read it back:

```rust
use robot_tones::{decode_samples, encode, Voice};

let samples = encode("Battery at 82%", Voice::Air, 48000)?;    // Vec<f32>, -1..1
let heard = decode_samples(&samples, 48000, &[]);             // [] = any voice
assert_eq!(heard[0].text, "Battery at 82%");
```

Listen to a microphone, one block at a time:

```rust
use robot_tones::{Event, Listener};

let mut ears = Listener::new(48000);
// in the microphone callback:
for event in ears.push(&block) {
    match event {
        Event::Message(m) => println!("{} ({})", m.text, m.voice),
        Event::Control(c) => println!("[{}]", c.kind),          // ack or nack
        Event::Failed { error, .. } => println!("heard a start, could not read it: {error}"),
        Event::Whoop { .. } => {}
    }
}
```

The "got it" / "say again, slower" handshake comes in two layers:

- `talk::Talk` is pure logic. It never touches a clock, a speaker or a microphone. You tell it the time, what the listener heard, and when your sound finished playing. It tells you what to play and what happened (sending, slowing down, delivered, failed, received).
- `talk::Station` is a `Talk` joined to a `Listener` and the sound maker. You only move samples:

```rust
use robot_tones::talk::{Station, StationOutput, TalkConfig};

let mut robot = Station::new(48000, TalkConfig::default());     // first voice: air
robot.send(now, "Door locked")?;
loop {
    robot.push_audio(now, &mic_block);   // it ignores the mic while it is beeping
    robot.tick(now);
    while let Some(out) = robot.poll() {
        match out {
            StationOutput::Play(samples) => speaker.play(samples),   // call robot.played(now) when it ends
            StationOutput::Event(e) => println!("{}", e.to_json()),
        }
    }
}
```

Examples you can run:

```sh
cargo run --release --example encode_wav -- "Hello robot" air hello.wav
cargo run --release --example stream          # a stream with two messages and a "got it"
cargo run --release --example conversation    # two robots; flash gets damaged, they step down to air
cargo run --release --example cpu_cost        # how much work listening takes
```

## Use it from C (and Swift, Kotlin, ...)

```sh
cargo build --release -p robot-tones-ffi       # target/release/librobot_tones.so and .a
cc examples/c/hello.c -Icrates/robot-tones-ffi/include -Ltarget/release -lrobot_tones -lm -o hello
LD_LIBRARY_PATH=target/release ./hello
```

```c
size_t n;
float *x = rt_encode("Hello from C", "air", 48000, &n);
RtListener *ears = rt_listener_new(48000, NULL);
char *events = rt_listener_push(ears, x, n);   /* JSON: [{"type":"message","text":"Hello from C",...}] */
rt_free_string(events);
rt_listener_free(ears);
rt_free_samples(x, n);
```

There is also `RtStation` for the handshake. Every event comes back as one JSON string. Swift can import the header through a module map; Kotlin on Android calls it through JNI or JNA.

## Use it from a web page

```sh
cargo build -p robot-tones-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir examples/web/pkg target/wasm32-unknown-unknown/release/robot_tones_wasm.wasm
python3 -m http.server -d examples/web 8000
```

```js
import init, { encode, Listener, Station } from "./pkg/robot_tones_wasm.js";
await init();
const samples = encode("Hello robot", "air", 48000);     // Float32Array
const ears = new Listener(48000, "");                    // "" = every voice
for (const e of JSON.parse(ears.push(samples))) console.log(e);
```

`examples/web/index.html` is a small two-phone chat page built on `Station`. The WebAssembly file is about 280 KB. `tools/web_check.cjs` drives it in headless Chrome with a fake microphone: it hears a message and answers, and a sent message is delivered on "got it". In Node, the WebAssembly listener costs about 58 ms per second of audio, against 66 ms for the web page's own JavaScript listener (measured on a busy machine).

## How much work listening takes

Measured with `cargo run --release --example cpu_cost` (one core of this server, 60 s of hiss with 3 messages and 2 signals, 1024-sample blocks):

| Sample rate | Messages and "got it" / "say again" | Messages only |
|---|---|---|
| 48 kHz | 32 ms per second of audio (3.2% of one core) | 7 ms (0.7%) |
| 44.1 kHz | 36 ms (3.6%) | 7.5 ms (0.75%) |
| 16 kHz | 37 ms (3.7%) | 5.4 ms (0.5%) |

Most of the work is the always-on search for "got it" and "say again" (42 matched filters). Reading one message, from the start whoop to the checked text, takes about 50 to 90 ms (the whole `robot-tones decode` command for a flash, air or calm message). The web page's JavaScript listener does the same work at about 66 ms per second of audio; the WebAssembly build at about 58 ms.

## Small computers (embedded)

The library is `#![no_std]` with `alloc`. It builds for a Cortex-M0 (`thumbv6m-none-eabi`), Android, WASI and Windows. You supply a memory allocator.

What it needs:

- **Making sound** is small. The output is one `f32` per sample, so 1.3 s of air at 16 kHz is about 83 KB.
- **Listening** keeps about 1.5 s of sound and some matched filters. Measured with `cargo run --release --example memory`:

  | Sample rate | Listening for | At rest | Peak while reading a message |
  |---|---|---|---|
  | 48 kHz | messages only (`Controls::Ignore`) | 0.4 MB | 2.0 MB |
  | 48 kHz | messages and "got it" / "say again" | 6.5 MB | 8.1 MB |
  | 16 kHz | messages only | 0.8 MB | 1.6 MB |
  | 16 kHz | messages and signals | 12.9 MB | 13.9 MB |

  Most of the "signals" memory is the 42 matched filters for "got it" and "say again" (2 signals at 21 speeds). Below 24 kHz the listener cannot thin the sound to 12 kHz first, so its filters get longer.
- The maths uses 64-bit floats, the same as Python and JavaScript, so the results match exactly. Chips without a 64-bit float unit (most microcontrollers) do this slowly in software.

So listening suits phones, single-board computers and chips with several MB of RAM (for example an ESP32-S3 with 8 MB PSRAM). On a small microcontroller, sending works, and listening for messages only needs about 2 MB. Running it on a real chip has not been tested.

## How it was checked against Python and JavaScript

The Python code (`../fastones.py`, `../squash.py`) is the reference. The checks:

- **Same bits.** `tools/make_golden.py` asks Python for squashed bytes, CRCs, scrambled bits, Reed-Solomon output (including repair with errors and lost bytes, and refusals), and the frame bits of 28 texts in all 7 voices. Rust matches every byte and bit (`cargo test`).
- **Same sound.** Rust's samples match Python's to within 1e-6 (a 16-bit step is 3e-5), at 8, 16, 22.05, 44.1 and 48 kHz, for every voice and both signals. In WebAssembly, the samples match the web page's to about 1e-13.
- **Reads theirs.** Rust reads 11 WAVs made by Python (all 7 voices and both signals) and 7 made by the web page, in the right voice, and finds the same "got it" / "say again" signals Python finds. It reads 24 pretend-room recordings exactly as Python and the web page do.
- **They read Rust's.** `tools/cross_check.py`: Python and the web page read all 37 Rust-made WAVs (7 voices, 5 texts, 44.1 and 48 kHz, both signals) in the right voice: 37/37.
- **Pretend rooms.** `tools/room_bench.py` makes Python's pretend-room recordings (`../room.py`, the same seeds as `../room_bench.py`) and has Python, Rust and the web page read the same files. Results: `room-results-rust.md`. In 2400 recordings across all 7 voices (2200 for the web page, which has no chime), Rust and the web page read exactly the same ones, Rust and Python differ on one (a flash recording only Python reads), and nobody ever accepted a wrong text.
- **Whole conversations.** `tools/talk_bench.py` runs Python's conversation (`../talk.py`) with Rust listening on both sides: 300 per room, the same results as Python (`talk-results-rust.md`).

### Two small fixes compared with the web page

The listener is a step-by-step copy of the web page's listener, with two fixes:

1. **Silence is not a signal.** The listener works out each window's loudness from a running total. Right after loud sound, a nearly silent window comes out as exactly 0, and the match score becomes rounding noise divided by almost nothing (up to 0.56), so it could "hear" a "say again, slower" that nobody sent. This happened after a message followed by silence, which the phone page also feeds its listener while it beeps. Windows quieter than a third of one 16-bit step are now skipped. Python never had this problem (it adds up each window directly). **This fix is now in the web page too** (`web/codec.js`, with a test in `web/test.mjs` and `test_talk.py`).
2. **No long wait for a bad guess.** When a message is damaged, another voice's header can pass its check by chance and claim a long message. The web page then waited for that audio before saying "say again, slower", often longer than the sender waits for an answer (3.5 s), so the sender heard silence and repeated in the same voice instead of slowing down. Now, once the best-matching voice has failed, the other voices get at most one more second. In a test with 180 damaged flash messages, late answers went from 28 to 11. **This fix is now in the web page too.** The 11 left are cases where the damaged voice's own header was lost and a chance header ranked first; fixing those would need a new check (for example "the sound stopped, so the message is over") and is not done.

Neither fix changes what is read from any test recording or pretend room.

## Tests

```sh
cargo test --workspace               # about 15 s; unit, golden, listener, talk, C ABI and doc tests
cargo clippy --workspace --all-targets
../.venv/bin/python tools/cross_check.py               # Python and JS read Rust's WAVs (needs node)
../.venv/bin/python tools/room_bench.py --trials 300   # pretend rooms, about an hour
node tools/wasm_check.cjs <wasm-bindgen output folder> # WebAssembly against the web page
node tools/web_check.cjs http://localhost:8000/        # the web example in headless Chrome
../.venv/bin/python tools/talk_bench.py --trials 300   # whole conversations, Rust listening
```

Run `tools/make_golden.py` only when the Python reference changes on purpose.

## What it does not do

- The old, slow voices from `../robotones.py` (modem, steady, beacon, music-box and others) are not ported. They use a different frame.
- The `listen` / `talk` commands and the web page were not tried with a real speaker and microphone. On this server `listen` starts, but the default microphone is not available ("The requested device is no longer available"). The web page was only tried with a fake microphone in headless Chrome.
- Android and iOS builds were only type-checked; linking an Android library needs the Android NDK.
