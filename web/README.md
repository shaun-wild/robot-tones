# Robot Tones web page

One web page that lets two phones chat in robot beeps. Open it on both phones and press **Start talking** on each. Now each phone listens and can send.

- **Send:** type a message and press Send. The phone beeps it, then listens for an answer.
  - The other phone beeps back **"got it"** (one slow falling whoop) when the message arrived whole.
  - If it only half heard it, it beeps **"say again, slower"** (two quick falling whoops). The sender then repeats the message in the next slower voice: flash, then air, then calm.
  - If nothing comes back, the sender tries once more in the same voice, then gives up.
- **Chat log:** every message shows who sent it, the voice it went or arrived in, and its status: sending, asked to slow down, delivered, or failed. If the same message arrives twice (because a "got it" got lost), it shows once, with "heard 2 times".
- **First voice:** pick where to start. **air** (the default) is made for a room. **flash** is fastest but needs the phones close in a quiet place; if it fails, the other phone asks for air anyway. **calm** is the slowest and sturdiest. The listener works out the voice by itself.
- **A phone can't hear while it beeps.** Echo cancelling is off (it mangles beeps), so each phone hears its own sound. The page ignores the microphone while it plays and for 0.3 s after, and the answering phone waits 0.8 s before it replies. So talk one phone at a time.
- **Save WAV:** downloads the message as a sound file, in the first voice.
- **Save what I heard:** downloads the last 10 seconds the microphone heard, as a WAV file. If something fails, press it and send us the file.
- **Load file:** drop or pick a recording to read the messages and "got it" / "say again" signals in it.

If the microphone is blocked or missing, sending still works, but the phone can't hear an answer.

## Why air exists

Phone to phone in a real room, flash failed almost every time. The cause is **room echo**. A room keeps ringing for 0.3 to 0.6 s after a sound stops. flash plays a new chord every 24 ms, so each chord lands on top of the echo of the last few, and the wrong notes win.

air fixes this three ways:

1. **It takes turns between 3 sets of notes.** One slot uses set 1, the next set 2, then set 3, then set 1 again. So a slot never uses a note the room is still loudly ringing with from the slot before. The sets sit 50 Hz apart, which is exactly where the listener is deaf to its neighbours.
2. **Fewer, longer notes.** 2 notes at once (not 4), each 40 ms long, then 20 ms of quiet.
3. **More repair.** At least 8 repair bytes, and more for longer messages (2 for every 5 bytes). If the repair fails, the listener tries again, treating the least clear bytes as lost. Repair can fix twice as many lost bytes as wrong ones.

## How well it works (pretend rooms)

`../room.py` is a pretend room: it clips the sound like a loud phone amplifier, plays it through a small bumpy speaker (weak below 800 Hz and above 6 kHz), adds room echo and early bounces, adds hiss, and plays it up to 2% too fast or slow. 300 random rooms and messages each:

| Voice | "Hello, my name is home server." | ordinary room | hard room |
|---|---|---|---|
| air | 1.30 s | 100% | 99.3% |
| flash | 0.27 s | 9% | 0% |

The full table for every voice is in `../room-results.md` (`../.venv/bin/python room_bench.py`). This is a model, not a real room. Real phones still need testing.

## Files

- `index.html`: the finished page, one file with nothing loaded from the internet. **Built, don't edit it by hand.**
- `public/index.html`: the copy that is served on the home network. Copy `index.html` there after each build.
- `page.html`: the page's layout, style and buttons.
- `codec.js`: the sound language itself (squash, checks, repair bytes, beeps, listener). The same file runs in node for the tests.
- `tables.json`: the word list and letter tables, copied out of `../squash.py`.
- `build.py`: makes `tables.json` and glues everything into `index.html`.
- `test.mjs`: the cross-checks against the Python version.
- `test_page.cjs`: optional. Opens the page in headless Chrome with a pretend microphone and checks the chat: "say again" steps flash to air, "got it" delivers, a repeat shows once, a broken message gets "say again", silence gives up, and the phone ignores its own beeps. It needs playwright-core and a Playwright Chromium (paths at the top).

## Build and test

```sh
cd web
../.venv/bin/python build.py     # after changing page.html, codec.js or ../squash.py
cp index.html public/index.html  # put it live
node test.mjs                    # a few minutes
node test_page.cjs               # optional: the chat page in headless Chrome, about 40 s
```

The test checks, for air, flash and calm, that JavaScript and Python make the exact same bits and sound. Python reads the sounds JavaScript makes, and JavaScript reads the sounds Python makes. JavaScript must read messages with hiss as loud as the message, a random start time and the speed 1% off. Python records messages in pretend rooms, and JavaScript must read exactly the same ones Python does. The listener is never told the voice. It also checks that "got it" and "say again, slower" sound the same in both, are heard right in pretend rooms, are never taken for a message start, and are never "heard" inside a message.

## How "got it" and "say again" are heard

The listener slides a copy of each signal along the sound, at 21 speeds from 97.5% to 102.5%, and keeps the best match. Where both match, the better one wins; it needs a match of at least 0.13 (noise and messages stay under about 0.10, real signals in a hard room score 0.16 or more). This runs on the same thinned 12 kHz sound as the start-whoop search. It costs about 40 ms of work per second of sound on the server, so expect a bit more on a phone.

Two fixes found while porting the listener to Rust (`../rust`), both covered by `test.mjs`:

- **Silence is not a signal.** Each window's loudness comes from a running total. Right after loud sound, a nearly silent window used to come out as exactly 0, and the match score became rounding noise divided by almost nothing, so the page could "hear" a "say again, slower" nobody sent. Windows quieter than a third of a 16-bit step are now skipped.
- **"Say again" in time.** When a message is damaged, noise can pass another voice's header by chance and claim a long message. The page used to wait for that audio before saying "say again, slower", often longer than the sender waits (3.5 s), so the sender heard silence and repeated in the same voice. Once the best voice has failed, other voices now get at most 1 s more. In a test with 180 damaged flash messages, late answers went from 28 to 11. The 11 left are cases where the damaged voice's own header was lost and a chance header ranked first.

## How the listener stays light

It works like a doorbell camera that only records when someone walks up. All the time, it does one cheap job: it thins the sound to 12 kHz and looks for the 50 ms start whoop, one new block at a time. Every voice starts with the same whoop. Only when it finds one does it read the tones: it checks which voice's notes stand out most clearly, reads the header in each voice, best first, and then the rest. It never goes back over old audio. On the server, listening costs about 8 ms of work per second of sound, and reading one message about 0.1 to 0.2 s.

The listener works at whatever sample rate the phone gives (44.1 or 48 kHz), so nothing needs resampling. "Save what I heard" keeps its own 10 s loop of the raw microphone sound, separate from the listener.
