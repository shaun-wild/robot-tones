# Robot tones

A tiny sound language that lets robots send text to each other through a speaker and a microphone.

Text becomes numbers, each number becomes a beep at its own pitch, and the listening robot turns the beeps back into numbers and then text. Think of a piano where each key stands for a small piece of a letter: the sender plays a tune, and the listener writes down which keys it heard.

![modem voice spectrogram](hello.png)

*"Hello from the home server robot" in the default voice. Time runs left to right, and higher pitch is higher up. The slanted line on the left is the "a message starts here" sweep, each short dash is one tone, and the falling line on the right is the end marker.*

## Try it

```sh
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt
.venv/bin/python robotones.py encode "Hello robot" -o msg.wav                # default voice "modem" (base 64)
.venv/bin/python robotones.py encode "Hello robot" -o msg.wav --voice steady # base 16, tones further apart
.venv/bin/python robotones.py decode msg.wav        # prints the text
.venv/bin/python robotones.py decode msg.wav -v     # also prints the voice, speed, start time and bytes fixed
.venv/bin/python robotones.py voices                # lists all voices
.venv/bin/python robotones.py encode "Hello robot" -o msg.wav --voice flash  # a fast voice
```

The listener works out the voice by itself. It reads any WAV file (any sample rate, mono or stereo). `--mode b64` and `--mode b16` still work as other names for `modem` and `steady`.

Files:

- `robotones.py`: the library and the command line.
- `squash.py`: shrinks text before it is sent (see "Fast voices" below).
- `fastones.py`: the fast voices.
- `variants-fast/`: the fast voices saying "Hello, my name is home server.", with pictures, test results and a time breakdown in `variants-fast/index.md`. Remake with `make_fast.py`.
- `test_fast.py`: tests for the squasher and the fast voices.
- `talk.py`, `control_bench.py`, `test_talk.py`: the "got it" / "say again, slower" handshake (see below).
- `variants/`: one WAV per voice saying "Hello, my name is home server.", with a picture of each and a summary in `variants/index.md`.
- `hello.wav`, `hello-b16.wav` (+ `.png` pictures): the demo message in the modem and steady voices.
- `test_robotones.py`: quick tests (`.venv/bin/python -m pytest -q` runs these, `test_fast.py` and `test_talk.py`, about 3 minutes).
- `bench.py`: the robustness test below (`.venv/bin/python bench.py`, about 1 minute on one core).
- `make_demo.py`, `make_variants.py`: remake the demo files.
- `.venv`: made with `uv`. It uses the system numpy and scipy and adds `reedsolo` (error correction) and `pytest`.

## Rust version (use it anywhere)

`rust/` holds the same language as a Rust library that runs on chips, phones, servers and the web. It makes the same beeps as the Python and web versions, so they all understand each other. It also has a command-line tool, a web (wasm) build and a C interface. See `rust/README.md`.

## How it works, step by step

Worked example: the text `Hi!`.

**1. Text to bytes.** Every character becomes one or more bytes, using UTF-8 (the normal way computers store text). An emoji takes 4 bytes.

```
H        i        !
0x48     0x69     0x21
01001000 01101001 00100001
```

**2. Bytes to digits.** Cut the bits into equal chunks.

- **Base 64 (6 bits per chunk), digits 0 to 63.** This is exactly base64: `Hi!` in base64 is `SGkh`.

  ```
  010010 000110 100100 100001
    18      6     36     33       (S G k h)
  ```

- **Base 16 (4 bits per chunk), digits 0 to 15, one hex digit each.**

  ```
  0100 1000 0110 1001 0010 0001
    4    8    6    9    2    1
  ```

Some voices use base 8 (3 bits) or base 4 (2 bits) in the same way. If the last chunk is short, it is padded with zeros. The listener knows the true length, so it drops the padding.

**3. Digits to tones.** Each digit gets its own pitch.

- modem (base 64): tone = 1000 Hz + digit × 62.5 Hz. That gives 64 tones from 1000 to 4937.5 Hz.
- steady (base 16): tone = 1000 Hz + digit × 250 Hz. That gives 16 tones from 1000 to 4750 Hz.

```
modem   Hi!  ->  18       6        36       33
              ->  2125 Hz  1375 Hz  3250 Hz  3062.5 Hz

steady  Hi!  ->  4        8        6        9        2        1
              ->  2000 Hz  3000 Hz  2500 Hz  3250 Hz  1500 Hz  1250 Hz
```

Each tone plays for 40 ms, followed by 5 ms of silence. Every tone fades in and out over 5 ms, so the speaker does not click.

**Why these numbers:**

- **1 to 5 kHz:** phone and laptop speakers and microphones handle this range well. Below 1 kHz, tiny speakers go quiet. Above 5 kHz, cheap microphones start to lose sound.
- **Tone spacing:** a 40 ms tone can only be told apart from its neighbour if they are at least 1 / 0.040 s = 25 Hz apart. modem uses 62.5 Hz (2.5 times that). steady uses 250 Hz (10 times that).
- **The 5 ms gap solves the "AA" problem.** Two equal tones in a row still have a short silence between them, which also gives echoes a moment to fade. I chose a gap over alternating between two sets of tones, because two sets would halve the room each tone gets: base 64 would need 128 tones in the same range, only 31 Hz apart.

## The voices

All voices use the same frame, error correction and listener. Only the sound of each tone changes. Listen to them in `variants/`.

| Voice | Base | Sound | "Hello, my name is home server." |
|---|---|---|---|
| modem | 64 | pure sine, 40 ms | 3.5 s |
| steady | 16 | pure sine, 40 ms, wide spacing | 4.8 s |
| beacon | 16 | pure sine, slow: 80 ms tones and 20 ms gaps | 10.0 s |
| burst | 64 | pure sine, fast: 25 ms tones | 2.5 s |
| music-box | 8 | bell (quick attack, fades, with soft overtones), notes of the C pentatonic scale | 10.1 s |
| chiptune | 16 | square-ish 8-bit sound, notes of the C major scale | 5.8 s |
| droid | 4 | each digit is a quick whistle up or down, at a low or a high pitch | 8.1 s |
| songbird | 16 | each tone is a short falling chirp | 5.3 s |

For voices with overtones (music-box, chiptune), the listener adds up the energy at each candidate note's overtones, not just at its main pitch. For voices that sweep (droid, songbird), it matches each slot against the exact sweep shape. That way it can tell an up-whistle from a down-whistle over the same pitches.

## Fast voices (short messages)

The voices above take 2.5 to 10 s to say "Hello, my name is home server." The fast voices say it in **0.2 to 0.8 s** and still work through hiss as loud as the message and a tinny speaker.

| Voice | "Hello, my name is home server." | Sound |
|---|---|---|
| sturdy | 0.64 s | 2 tones at once |
| chime | 0.82 s | 3 bell notes at once, pentatonic, sounds like a music box |
| quick | 0.38 s | 4 tones at once |
| flash | 0.27 s | 4 short tones at once |
| zip | 0.22 s | 8 short tones at once (fastest, least sturdy) |
| air | 1.30 s | 2 tones at once, taking turns between 3 sets of notes; made for real rooms (see below) |
| calm | 2.98 s | air, twice as slow, more repair; the last step when asked to slow down |

Four things make them fast:

1. **Squash the text first.** Plain text costs 8 bits per letter. Both robots carry the same list of about 600 common words ("the", "is", "my", "name", "hello", "robot", "battery"...). A common word is sent as its place in the list, and the commonest words get the shortest codes, the way Morse code gives E a single dot. Spaces between words are assumed, so they cost almost nothing. A word that is not in the list is spelled out letter by letter, and each letter is guessed from the one before it. An arithmetic coder (a way to pack these codes into the fewest whole bits) puts it all together. "Hello, my name is home server." shrinks from 30 bytes to 8, about **2.1 bits per letter**. Everyday sentences with rarer words come out at 3 to 4.5 bits per letter. Emoji and other unusual text are sent as plain UTF-8 instead, and one bit in the header says which way was used.
2. **Less overhead.** The old voices spend about 1.5 s on markers, header and checks. The fast ones use a 50 ms start whoop and no end whoop. The header is 1 byte (squashed or not, plus the length), guarded by a tiny repair code that fixes one wrong tone. Short messages use a 1-byte checksum (CRC-8) and only 2 or 4 Reed-Solomon repair bytes. Without the end whoop, the listener works out the playback speed by trying a few speeds near the start whoop's guess and keeping the one where the tones stand out most clearly.
3. **Chords.** Several tones play at once, like pressing several piano keys together. Each one picks from its own set of pitches, so one time slot carries 2 to 8 digits instead of 1. The sets are interleaved, so neighbouring pitches belong to different sets and are never confused with each other.
4. **Shorter tones.** flash and zip use 20 ms tones.

All bits are mixed with a fixed pseudo-random pattern before sending. That way silence, or a stuck tone, reads as nonsense that the checks reject, instead of a valid empty message.

Where the time went, "Hello, my name is home server.":

| Part | old modem | flash |
|---|---|---|
| silence at the ends | 0.20 s | 0.04 s |
| start/end markers | 0.42 s | 0.06 s |
| header | 0.42 s | 0.02 s |
| text | 1.80 s | 0.10 s |
| checksum | 0.12 s | 0.01 s |
| repair bytes | 0.48 s | 0.02 s |
| **total** | **3.50 s** | **0.27 s** |

The trade-off: a chord splits the loudness between its tones. The fast voices pass every test with hiss up to 10 times louder than the message (-10 dB). With hiss 30 times louder (-15 dB), quick, flash and zip fail and chime gets about half through. sturdy and the old voices still get through. For a far-away or very noisy robot, use an old voice. Long messages work too; they just get more repair bytes and a 2-byte checksum.

`robotones.py decode` works out by itself whether a recording is an old or a fast voice.

## The air voice (real rooms)

Phone to phone in a real room, flash heard the start whoop but almost never got the message through. The fast voices were only ever tested with hiss, speed errors and a mild echo. `room.py` is a harsher pretend room: a clipping amplifier, a small bumpy phone speaker (weak below 800 Hz and above 6 kHz, ±6 dB bumps), early bounces off the table and walls, a room echo that fades over 0.3 to 0.6 s and is often louder than the direct sound, hiss, and speed up to 2% off.

Turning each part on alone showed that **room echo is the whole problem**: speaker, clipping, hiss and speed alone all pass, but echo alone breaks flash. Each 24 ms chord lands on the ringing of the last few chords, and the wrong notes win.

The fix was picked by measuring dozens of variants. What mattered, biggest first:

1. **Take turns between tone sets.** Slot 1 uses set A, slot 2 set B, slot 3 set C, then A again. The ringing from the last slot is then on notes the listener is not looking at. This alone took a 2-tone voice from 70% to 100% in ordinary rooms.
2. **Longer tones with a gap:** 40 ms tones, 20 ms quiet.
3. **Each band's notes side by side** (band 1: 1000-3350 Hz, band 2: 3400-5750 Hz), rather than woven together. The speaker's bumps then hurt less.
4. **More repair, and retrying with "lost" bytes.** 8 repair bytes at least, 2 more for every 5 message bytes. If repair fails, the listener retries treating the 2, 4, 6... least clear bytes as lost (it never marks so many that random noise could pass).

Things that did not help: dividing each note by its average loudness (made it worse), subtracting the last slot's ringing (about 1% better, not worth the extra work), 4 or 3 tones at once (too much ringing to dodge).

air: 2 tones at once, 16 notes each, 96 notes 50 Hz apart from 1000 Hz, 40 ms tones + 20 ms gaps, a header guarded by 4 repair pieces (fixes 2 wrong tones), CRC-8 or CRC-16, 8+ Reed-Solomon repair bytes. About 133 bits per second. "Hello, my name is home server." takes 1.30 s.

Results from `room_bench.py`, 300 random rooms and messages per cell, the listener not told the voice. No wrong message was ever accepted:

| Voice | Hello message | ordinary room | hard room |
|---|---|---|---|
| air | 1.30 s | 100.0% (300/300) | 99.3% (298/300) |
| flash | 0.27 s | 9.0% (27/300) | 0.0% (0/300) |
| quick | 0.38 s | 17.7% (53/300) | 1.0% (3/300) |
| sturdy | 0.64 s | 21.3% (64/300) | 2.3% (7/300) |
| zip | 0.22 s | 1.7% (5/300) | 0.0% (0/300) |
| chime | 0.82 s | 19.0% (57/300) | 0.3% (1/300) |

This is still a model. Real phones and rooms will differ, so the web page has a "Save what I heard" button to collect real recordings.

## Talking back: "got it" and "say again, slower"

Robots can now check they were heard, like people on a radio saying "roger" or "say again".

After a robot sends a message, it listens. The other robot answers with one of two short signals:

- **"got it"** (ACK): one slow falling whoop, high to low (5 to 1 kHz) in 0.3 s. Sent when the message passed every check.
- **"say again, slower"** (NACK): two quicker falling whoops, 0.15 s each. Sent when it heard a message start, but the message failed repair or its checksum.

Then the sender does this:

1. "got it": done, the message is **delivered**.
2. "say again, slower": send the same message again in the next slower voice: **flash, then air, then calm**. At calm it stays at calm.
3. Silence: try once more in the same voice. Silence again: give up and say so.
4. At most 5 tries for one message.

Why these signals: both are much longer than one 40 ms tone, so the listener adds up 0.3 s of sound and they stand out of hiss and echo far better. Both fall in pitch, while every message starts with a rising whoop, so a signal is never taken for a message start. The two fall at different speeds, so each barely matches the other.

**calm** is a new voice for the bottom of the ladder: air, but twice as slow (80 ms tones, 40 ms gaps) and with 4 more repair bytes. "Hello, my name is home server." takes 3.0 s.

Results in pretend rooms (`talk-results.md`), no wrong message or signal ever accepted:

| Test | ordinary room | hard room |
|---|---|---|
| "got it" heard right | 100% (300/300) | 100% (300/300) |
| "say again, slower" heard right | 100% (300/300) | 100% (300/300) |
| whole conversation, starting at flash, delivered | 100% (300/300) | 100% (300/300) |
| calm voice alone | 100% (150/150) | 100% (150/150) |

In the hard room, flash always failed, the listener asked "say again, slower", and air got through: 2 tries and about 2.4 s of sound in total. No signal was ever "heard" inside 500 messages or in plain hiss.

Try it:

```sh
.venv/bin/python talk.py "Hello robot"                # one pretend conversation in a hard room
.venv/bin/python talk.py --bench 300 --jobs 20        # many conversations
.venv/bin/python control_bench.py --trials 300        # the signals alone
.venv/bin/python robotones.py control ack -o ack.wav  # make a "got it" (or nack)
.venv/bin/python robotones.py decode ack.wav          # prints [ack]
```

Files: `talk.py` (the conversation), `control_bench.py`, `test_talk.py`, `talk-results.md`. The signals live in `fastones.py`.

## The frame (what one message sounds like)

```
| 0.1 s silence | START sweep | 20 ms | HEADER   | PAYLOAD          | END sweep | 0.1 s silence |
                  1->5 kHz              7 bytes    text + CRC + RS     5->1 kHz
                  200 ms                                               200 ms
```

- **Start sweep:** a 200 ms "whoop" rising from 1 to 5 kHz. A sweep is easy to find even when it is buried in noise: the listener slides a copy of it along the recording and looks for the best match. It also tells the listener the playback speed (see below).
- **Header**, in the voice's own tones: 3 bytes holding the voice number, how much error correction is used, and the message length (up to 4095 bytes). They are followed by 4 Reed-Solomon repair bytes, so the header survives 2 wrong bytes.
- **Payload:** the message bytes, then a 2-byte CRC-16 checksum (a fingerprint of the message), then the Reed-Solomon repair bytes. By default that is 8 repair bytes per block of up to 247 bytes; change it with `--fec 0|4|8|12|16|24|32|48`. 8 repair bytes can fix up to 4 wrong bytes per block. The checksum then catches anything the repair missed, so a damaged message is rejected instead of being printed wrong.
- **End sweep:** a falling sweep. The listener uses the distance between the two sweeps to measure the playback speed exactly.

**What the listener does, in order:**

1. It slides copies of the start sweep along the recording at 41 speeds, from 96% to 104%, and picks the best match. This finds where the message starts, wherever that is, and roughly how fast it was played.
2. It reads the header tones. For each slot, it measures how strongly every possible tone is there (a small Fourier transform) and keeps the strongest. It tries each voice in turn until a header passes its repair check and names that same voice.
3. It looks for the end sweep where the header says it should be. The gap between the two sweeps gives the speed to within about 0.02%.
4. It reads the payload tones, repairs them with Reed-Solomon, checks the CRC and turns the bytes back into text.

**Why speed matters so much.** If a recording plays 2% fast, every tone is also 2% higher. At 4.9 kHz that is about 100 Hz, which is more than one whole modem step (62.5 Hz). Without speed correction, a 2% speed error would turn many tones into their neighbours. The listener scales its tone list by the measured speed, so this does not happen.

## Speed

Raw speed while tones are playing:

| Voice | Bits per tone | Tone + gap | Raw speed | Characters per second |
|---|---|---|---|---|
| burst | 6 | 30 ms | 200 bits/s | 25 |
| modem | 6 | 45 ms | 133 bits/s | 16.7 |
| steady | 4 | 45 ms | 89 bits/s | 11.1 |
| chiptune | 4 | 55 ms | 73 bits/s | 9.1 |
| beacon | 4 | 100 ms | 40 bits/s | 5.0 |
| music-box | 3 | 75 ms | 40 bits/s | 5.0 |
| droid | 2 | 40 ms | 50 bits/s | 6.3 |

The real speed is lower, because each message also carries the two sweeps, the header, the checksum and the repair bytes. That adds about 1.5 s per message, so short messages are slower per character:

| Message | modem | steady |
|---|---|---|
| 32 characters ("Hello from the home server robot") | 3.4 s, **9.4 chars/s** | 4.8 s, **6.6 chars/s** |
| 500 characters | 32.5 s, **15.4 chars/s** | 48.4 s, **10.3 chars/s** |

## Test results

Each test sends "Robot 7 to base: battery 82%, all good." through a simulated bad channel and tries to decode it. **Success** means the exact text came back. **Bit errors** counts the wrong bits in the raw tones, before Reed-Solomon repairs them. In no test was a wrong message ever accepted: the listener either got the exact text or said it failed.

SNR means how loud the signal is compared with the hiss. 0 dB means they are equally loud, and -20 dB means the hiss is 100 times more powerful than the signal. The hiss covers all frequencies, but each tone is only listened to in a narrow slice of about 25 Hz, so the listener ignores most of it.

| Test | modem (b64) success | modem bit errors | steady (b16) success | steady bit errors |
|---|---|---|---|---|
| clean | 1/1 | 0.00% | 1/1 | 0.00% |
| noise SNR 0 dB | 6/6 | 0.00% | 6/6 | 0.00% |
| noise SNR -10 dB | 6/6 | 0.00% | 6/6 | 0.00% |
| noise SNR -15 dB | 6/6 | 0.00% | 6/6 | 0.00% |
| noise SNR -18 dB | 6/6 | 0.48% | 6/6 | 0.22% |
| noise SNR -20 dB | 0/6 | 6.21% | 3/6 | 3.09% |
| noise SNR -25 dB | 0/6 | 49.38% | 0/6 | 44.38% |
| random start offset 0-3 s | 6/6 | 0.00% | 6/6 | 0.00% |
| speed -2% | 6/6 | 0.00% | 6/6 | 0.00% |
| speed -1% | 6/6 | 0.00% | 6/6 | 0.00% |
| speed +1% | 6/6 | 0.00% | 6/6 | 0.00% |
| speed +2% | 6/6 | 0.00% | 6/6 | 0.00% |
| volume x0.01 (16-bit) | 6/6 | 0.00% | 6/6 | 0.00% |
| volume x4, clipped | 6/6 | 0.00% | 6/6 | 0.00% |
| volume wobble 0.2-1.0 | 6/6 | 0.00% | 6/6 | 0.00% |
| small speaker + mild echo (direct 6 dB louder) | 6/6 | 0.00% | 6/6 | 0.00% |
| strong echo (echo as loud as direct) | 3/6 | 2.74% | 5/6 | 2.12% |
| very strong echo (echo 6 dB louder) | 0/6 | 11.33% | 0/6 | 10.90% |
| all at once: speaker, echo, speed +1.5%, noise -10 dB, offset | 6/6 | 0.00% | 6/6 | 0.00% |

Message: "Robot 7 to base: battery 82%, all good." (39 bytes), 6 trials per test, fec 8, run took 79 s.
Bit errors are counted on the raw tones, before error correction.

The echo tests mix in a 250 ms room echo tail at the given strength. The "small speaker" test cuts everything below 800 Hz and above 6 kHz.

Every voice in `variants/` also passed a smaller check, 5 tries each: heavy noise (SNR -10 dB) with a random start delay, and the small speaker with echo, played 1.5% fast, with noise. See `variants/index.md`.

## What surprised me

- **Playback speed matters more than noise.** A 2% speed error moves the top tones by about 100 Hz, more than one modem step. Measuring the speed from the two sweeps fixes this completely: ±2% speed gives zero errors.
- **Base 16 is barely sturdier than base 64 against hiss.** Both break at about SNR -20 dB. Each tone is still listened to for the same 40 ms, so it picks up the same amount of noise. Wider spacing helps against pitch errors, not hiss. To make a voice that really is sturdier, use longer tones (like the beacon voice), not just fewer of them.
- **Strong room echo is the real weak point.** With echo as loud as the direct sound, about half the messages fail in both bases, because the tail of one tone spills into the next slot. The 5 ms gap is too short for a 250 ms room echo. If that turns out to matter in real rooms, the fix is longer gaps (beacon) or alternating two tone sets, so the previous tone's echo can never win the next slot.
- **The header first used fixed base-16 tones** for every voice. That made every variant start with the same robot noise, so I moved the header into each voice's own tones, and the listener now tries each voice in turn.

## License

MIT or Apache-2.0, your choice. See `LICENSE-MIT` and `LICENSE-APACHE`.
