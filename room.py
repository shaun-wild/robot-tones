"""room: a pretend room between two phones, for testing.

The old bench (bench.py) only adds hiss, offsets and speed changes, and
every voice passes it. Real phone-to-phone sound goes through much worse:

1. the sending phone's amplifier clips when it is loud;
2. its tiny speaker is weak below ~800 Hz and above ~6 kHz, and bumpy
   (some notes up to 6 dB louder or quieter than others) in between;
3. the room echoes: a few strong early bounces (table, walls) in the first
   ~25 ms, then a fading tail that rings for 0.3-0.6 s (RT60, the time to
   fade by 60 dB). At 1-2 m from a phone the echo carries about as much
   energy as the direct sound, often more;
4. the listening phone hears room hiss, with its clock a little off
   (here up to 2% fast or slow, far worse than real phones, to be safe);
5. it records 16-bit audio, starting at a random moment.

    y = room.channel(x, fs, rng)            # one random ordinary room
    y = room.channel(x, fs, rng, **room.HARD)   # the worst room we aim for

Everything is random but seeded, so a failure can be replayed.
"""
import numpy as np
from scipy import signal


def speaker_filter(fs, rng, ripple_db=6.0):
    """FIR taps for a small phone speaker: band 800 Hz-6 kHz, bumpy inside."""
    f = np.linspace(0, fs / 2, 513)
    # smooth random bumps: random dB values every ~1/4 octave, interpolated
    pts = np.geomspace(300, fs / 2, 28)
    bumps = np.interp(np.log(np.maximum(f, 1)), np.log(pts), rng.uniform(-ripple_db, ripple_db, len(pts)))
    lo = 1 / np.sqrt(1 + (800 / np.maximum(f, 1)) ** 4)        # 2nd order high-pass
    hi = 1 / np.sqrt(1 + (f / 6000) ** 6)                       # 3rd order low-pass
    gain = lo * hi * 10 ** (bumps / 20)
    gain[0] = 0
    return signal.firwin2(511, f, gain, fs=fs)


def room_response(fs, rng, rt60=0.45, drr_db=-2.0, early=8):
    """Impulse response of a room: direct sound, early bounces, fading tail.

    drr_db is how much louder the direct sound is than all the echo together
    (negative: the echo is louder, as it is a couple of metres away)."""
    n = int(max(rt60 * 1.2, 0.03) * fs)
    t = np.arange(n) / fs
    h = np.zeros(n)
    # early bounces: table, walls, ceiling, 1-25 ms after the direct sound
    for _ in range(early):
        d = int(rng.uniform(0.001, 0.025) * fs)
        h[d] += rng.uniform(0.2, 0.7) * rng.choice([-1, 1])
    # late tail: noise fading by 60 dB over rt60, starting at ~5 ms,
    # high notes fading a bit faster than low ones (air and soft furniture)
    tail = rng.normal(0, 1, n) * np.exp(-6.9 * t / rt60)
    tail[:int(0.005 * fs)] *= np.linspace(0, 1, int(0.005 * fs))
    tail = signal.sosfilt(signal.butter(1, 5000, fs=fs, output="sos"), tail) * 0.6 + tail * 0.4
    h += tail * np.sqrt(np.sum(h ** 2) + 1) / np.sqrt(np.sum(tail ** 2)) * 0.8
    echo = np.sum(h ** 2)
    h *= np.sqrt(10 ** (-drr_db / 10) / echo)      # set the echo level
    h[0] = 1.0                                       # the direct sound
    return h


def change_speed(x, factor):
    """Play back `factor` times too fast (pitch and timing both move)."""
    up, down = 1000, int(round(1000 * factor))
    return signal.resample_poly(x, up, down)


def channel(x, fs, rng, rt60=None, drr_db=None, clip=None, snr_db=None, speed=None,
            ripple_db=6.0):
    """Send samples x through a random phone-room-phone path. Any value left
    as None is drawn at random from an ordinary-room range."""
    rt60 = rng.uniform(0.3, 0.6) if rt60 is None else rt60
    drr_db = rng.uniform(-6, 3) if drr_db is None else drr_db
    clip = rng.uniform(1.0, 2.5) if clip is None else clip
    snr_db = rng.uniform(10, 20) if snr_db is None else snr_db
    speed = rng.uniform(0.98, 1.02) if speed is None else speed
    y = np.clip(x / np.abs(x).max() * clip, -1, 1)            # loud amp clips
    y = signal.fftconvolve(y, speaker_filter(fs, rng, ripple_db))
    y = signal.fftconvolve(y, room_response(fs, rng, rt60, drr_db))
    y = change_speed(y, speed)
    # silence before and after, then room hiss (pinkish: more at low notes)
    pre = np.zeros(int(rng.uniform(0.1, 1.0) * fs))
    y = np.concatenate([pre, y, np.zeros(int(0.3 * fs))])
    p = np.mean(y[len(pre):len(pre) + len(x)] ** 2)
    hiss = rng.normal(0, 1, len(y))
    hiss = signal.sosfilt(signal.butter(1, 2000, fs=fs, output="sos"), hiss) + 0.3 * hiss
    hiss *= np.sqrt(p / 10 ** (snr_db / 10) / np.mean(hiss ** 2))
    y = y + hiss
    y = 0.5 * y / np.abs(y).max()
    return np.round(y * 32767) / 32767                         # 16-bit


ORDINARY = {}                                        # everything random
HARD = dict(rt60=0.6, drr_db=-6.0, clip=2.5, snr_db=10.0)   # worst corner (speed still random)
