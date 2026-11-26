# Voice variants

Every file says "Hello, my name is home server." (30 characters). 44.1 kHz, 16-bit mono, peak -1 dB. Each was written, read back from disk and decoded to the same text.

Noise test: 5 tries each with white noise 10 dB louder than the signal (SNR -10 dB) plus a random 0-3 s start delay. Speaker test: 5 tries through a tinny speaker with mild room echo, played 1.5% fast, with SNR -10 dB noise.

| Name | Base | Tone style | Duration | Chars/sec | Round trip | Noise test | Speaker test |
|---|---|---|---|---|---|---|---|
| modem | 64 | pure sine | 3.5 s | 8.6 | yes | 5/5 | 5/5 |
| steady | 16 | pure sine | 4.8 s | 6.2 | yes | 5/5 | 5/5 |
| beacon | 16 | pure sine, slow | 10.0 s | 3.0 | yes | 5/5 | 5/5 |
| burst | 64 | pure sine, fast | 2.5 s | 11.8 | yes | 5/5 | 5/5 |
| music-box | 8 | bell, pentatonic notes | 10.1 s | 3.0 | yes | 5/5 | 5/5 |
| chiptune | 16 | square-ish, major scale | 5.8 s | 5.2 | yes | 5/5 | 5/5 |
| droid | 4 | sweeps up/down | 8.1 s | 3.7 | yes | 5/5 | 5/5 |
| songbird | 16 | short falling chirps | 5.3 s | 5.6 | yes | 5/5 | 5/5 |

What each one is:

- **modem**: base64, 64 evenly spaced tones, 40 ms each.
- **steady**: base16, 16 tones 250 Hz apart, 40 ms each.
- **beacon**: base16, slow and clear: 80 ms tones, 20 ms gaps.
- **burst**: base64, fast: 25 ms tones.
- **music-box**: base8, each digit is a note of the C pentatonic scale.
- **chiptune**: base16, 8-bit game sound on a C major scale.
- **droid**: base4, every digit is a quick whistle up or down.
- **songbird**: base16, each tone is a little falling chirp.

Remake with `.venv/bin/python make_variants.py`. Decode any of them with `.venv/bin/python robotones.py decode variants/NAME.wav` (the listener works out the voice by itself).
