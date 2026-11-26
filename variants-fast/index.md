# Fast voices

Every file says "Hello, my name is home server." (30 characters). 44.1 kHz, 16-bit mono. Each was written, read back from disk and decoded by the normal listener (`robotones.py decode`), which works out the voice by itself.

Squashed text: 30 letters become 8 bytes, **2.13 bits per letter** (plain text is 8). All voices share it.

Tests, 5 tries each: **noise 0 dB** = hiss as loud as the signal plus a random 0-3 s start delay; **noise -10 dB** = hiss 10 times louder; **speaker** = tinny speaker (800 Hz - 6 kHz) with mild room echo, played 1.5% fast, hiss as loud as the signal; **speaker -10 dB** = the same with hiss 10 times louder. No test ever printed a wrong message.

| Name | Sound | Duration | Old fastest (burst) | Bits per letter | Round trip | Noise 0 dB | Noise -10 dB | Speaker | Speaker -10 dB |
|---|---|---|---|---|---|---|---|---|---|
| **sturdy** | 2-tone chords, pure sine | **0.64 s** | 2.5 s | 2.13 | yes | 5/5 | 5/5 | 5/5 | 5/5 |
| **quick** | 4-tone chords, pure sine | **0.38 s** | 2.5 s | 2.13 | yes | 5/5 | 5/5 | 5/5 | 5/5 |
| **flash** | 4-tone chords, short | **0.27 s** | 2.5 s | 2.13 | yes | 5/5 | 5/5 | 5/5 | 5/5 |
| **zip** | 8-tone chords, short | **0.22 s** | 2.5 s | 2.13 | yes | 5/5 | 5/5 | 5/5 | 4/5 |
| **chime** | bell chords, pentatonic | **0.82 s** | 2.5 s | 2.13 | yes | 5/5 | 5/5 | 5/5 | 5/5 |

From sturdiest to fastest: sturdy, chime, quick, flash, zip.

## Where the time went

Seconds for the same sentence. Old = before this change. Silence is the short quiet bit at each end of the file.

| Part | old modem | old burst | sturdy | quick | flash | zip | chime |
|---|---|---|---|---|---|---|---|
| silence | 0.20 | 0.20 | 0.04 | 0.04 | 0.04 | 0.04 | 0.04 |
| start/end markers | 0.42 | 0.42 | 0.06 | 0.06 | 0.06 | 0.06 | 0.06 |
| header | 0.42 | 0.28 | 0.07 | 0.03 | 0.02 | 0.02 | 0.11 |
| text | 1.80 | 1.20 | 0.29 | 0.14 | 0.10 | 0.06 | 0.43 |
| checksum | 0.12 | 0.08 | 0.04 | 0.02 | 0.01 | 0.01 | 0.05 |
| repair bytes | 0.48 | 0.32 | 0.14 | 0.07 | 0.02 | 0.02 | 0.11 |
| **total** | **3.50** | **2.54** | **0.64** | **0.38** | **0.27** | **0.22** | **0.82** |

(Parts are worked out from bit counts; the last slot of a message is rounded up, so they can add to a hair less than the total.)

Bits on air for the sentence: old 56 header + 240 text + 16 CRC + 64 repair = 376. New 16 header + 64 text + 8 CRC + 16 or 32 repair = 104 or 120.

## What each one is

- **sturdy**: 2 tones at once, 32 choices each, 40 ms slots, 4 repair bytes.
- **quick**: 4 tones at once, 16 choices each, 30 ms slots, 4 repair bytes.
- **flash**: 4 tones at once, 16 choices each, 20 ms slots, 2 repair bytes.
- **zip**: 8 tones at once, 8 choices each, 20 ms slots, 2 repair bytes.
- **chime**: 3 bell notes at once from a 12-note pentatonic scale, 40 ms slots.

Remake with `.venv/bin/python make_fast.py`. Decode any of them with `.venv/bin/python robotones.py decode variants-fast/NAME.wav`.
