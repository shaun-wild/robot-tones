#!/usr/bin/env python3
"""robotones: send text between robots as tones.

Text -> UTF-8 bytes -> small numbers (base 64, 16, 8 or 4) -> one tone per
number. A listener finds the start sweep, reads the tones back and checks a
CRC. Several "voices" change how the tones sound.

    robotones.py encode "text" -o msg.wav [--voice modem|steady|...] [--fec N]
    robotones.py decode msg.wav [-v]
    robotones.py voices
"""
import argparse
import json
import sys
from dataclasses import dataclass

import numpy as np
import reedsolo
from scipy import signal
from scipy.io import wavfile

FS = 48000          # default sample rate we write
FADE = 0.005        # raised-cosine fade in/out on every tone, stops clicks
CHIRP = 0.200       # start/end marker length
CHIRP_GAP = 0.020   # silence after the start chirp
F_LO, F_HI = 1000.0, 5000.0   # marker sweep range
PEAK = 0.89         # output peak (-1 dBFS)
PAD = 0.1           # silence before and after the frame
FEC_LEVELS = [0, 4, 8, 12, 16, 24, 32, 48]      # RS parity bytes per block
HEADER_BYTES = 3                                # voice, fec + length
HEADER_PARITY = 4
MAX_LEN = 4095


class DecodeError(Exception):
    pass


# ---------------------------------------------------------------- voices

def note(midi):
    return 440.0 * 2 ** ((midi - 69) / 12)


def scale(root, steps, count):
    """`count` notes of a scale given as semitone steps within one octave."""
    out, octave = [], 0
    while len(out) < count:
        out += [note(root + 12 * octave + s) for s in steps]
        octave += 1
    return out[:count]


PENTATONIC = [0, 2, 4, 7, 9]
MAJOR = [0, 2, 4, 5, 7, 9, 11]
C6 = 84


@dataclass(frozen=True)
class Voice:
    name: str
    bits: int                 # bits per tone: 6 = base64, 4 = base16 ...
    f0: tuple                 # start frequency of each symbol's tone
    f1: tuple                 # end frequency (same as f0 for a flat tone)
    tone: float = 0.040       # seconds of sound per symbol
    gap: float = 0.005        # silence after each tone: splits "AA", lets echo fade
    harmonics: tuple = ((1, 1.0),)   # (multiple, amplitude) pairs
    bell: bool = False        # sharp attack then fade away, like a music box
    style: str = "pure sine"
    blurb: str = ""

    @property
    def sym(self):
        return self.tone + self.gap


def _linear(n, lo, step):
    f = tuple(lo + step * np.arange(n))
    return f, f


def _flat(freqs):
    return tuple(freqs), tuple(freqs)


VOICES = [
    Voice("modem", 6, *_linear(64, 1000, 62.5), style="pure sine",
          blurb="base64, 64 evenly spaced tones, 40 ms each"),
    Voice("steady", 4, *_linear(16, 1000, 250), style="pure sine",
          blurb="base16, 16 tones 250 Hz apart, 40 ms each"),
    Voice("beacon", 4, *_linear(16, 1000, 250), tone=0.080, gap=0.020,
          style="pure sine, slow",
          blurb="base16, slow and clear: 80 ms tones, 20 ms gaps"),
    Voice("burst", 6, *_linear(64, 1000, 62.5), tone=0.025, gap=0.005,
          style="pure sine, fast", blurb="base64, fast: 25 ms tones"),
    Voice("music-box", 3, *_flat(scale(C6, PENTATONIC, 8)), tone=0.070,
          gap=0.005, harmonics=((1, 1.0), (2, 0.35), (3, 0.12)), bell=True,
          style="bell, pentatonic notes",
          blurb="base8, each digit is a note of the C pentatonic scale"),
    Voice("chiptune", 4, *_flat(scale(C6, MAJOR, 16)), tone=0.050,
          harmonics=((1, 1.0), (3, 1 / 3), (5, 1 / 5), (7, 1 / 7)),
          style="square-ish, major scale",
          blurb="base16, 8-bit game sound on a C major scale"),
    Voice("droid", 2, (1400, 2600, 3000, 4600), (2600, 1400, 4600, 3000),
          tone=0.035, style="sweeps up/down",
          blurb="base4, every digit is a quick whistle up or down"),
    Voice("songbird", 4, tuple(1220 + 250 * np.arange(16)),
          tuple(1000 + 250 * np.arange(16)), tone=0.045,
          style="short falling chirps",
          blurb="base16, each tone is a little falling chirp"),
]
VOICE = {v.name: v for v in VOICES}
ALIASES = {"b64": "modem", "b16": "steady", "b8": "music-box", "b4": "droid"}


def get_voice(name):
    return VOICE[ALIASES.get(name, name)]


# --------------------------------------------------------------- numbers

def crc16(data: bytes) -> int:
    """CRC-16/CCITT-FALSE."""
    crc = 0xFFFF
    for b in data:
        crc ^= b << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) if crc & 0x8000 else (crc << 1)
            crc &= 0xFFFF
    return crc


def bytes_to_symbols(data: bytes, bits: int) -> list:
    bitstr = "".join(f"{b:08b}" for b in data)
    bitstr += "0" * (-len(bitstr) % bits)
    return [int(bitstr[i:i + bits], 2) for i in range(0, len(bitstr), bits)]


def symbols_to_bytes(syms, bits: int, nbytes: int) -> bytes:
    bitstr = "".join(f"{s:0{bits}b}" for s in syms)
    return bytes(int(bitstr[i:i + 8], 2) for i in range(0, nbytes * 8, 8))


def n_symbols(nbytes: int, bits: int) -> int:
    return -(-nbytes * 8 // bits)


def header_syms(v: Voice) -> int:
    return n_symbols(HEADER_BYTES + HEADER_PARITY, v.bits)


def _rs(nsym):
    return reedsolo.RSCodec(nsym)


def coded_len(nbytes: int, nsym: int) -> int:
    """Bytes on air for nbytes of data+CRC after Reed-Solomon."""
    if nsym == 0:
        return nbytes
    return nbytes + nsym * -(-nbytes // (255 - nsym))


# ---------------------------------------------------------------- sound

def _fade(n, fs):
    w = np.ones(n)
    k = min(int(FADE * fs), n // 2)
    ramp = 0.5 - 0.5 * np.cos(np.pi * np.arange(k) / k)
    w[:k], w[n - k:] = ramp, ramp[::-1]
    return w


def envelope(v: Voice, t, fs):
    """Loudness shape of one tone; t is time in seconds from its start."""
    w = _fade(len(t), fs)
    if v.bell:
        w = w * np.exp(-t / (v.tone / 3)) * np.minimum(t / 0.002, 1)
    return w


def tone_phase(v: Voice, t):
    """Phase of every symbol's tone at times t: shape (len(t), 2**bits)."""
    f0, f1 = np.array(v.f0), np.array(v.f1)
    return 2 * np.pi * (np.outer(t, f0) + np.outer(t * t, (f1 - f0) / (2 * v.tone)))


def _harmonic_amps(v: Voice, fs):
    """Amplitude of each harmonic for each symbol, 0 if it would alias."""
    top = np.maximum(v.f0, v.f1)
    return [(h, np.where(h * top < 0.45 * fs, a, 0.0)) for h, a in v.harmonics]


def chirp_phase(t, up=True, dur=CHIRP):
    f0, f1 = (F_LO, F_HI) if up else (F_HI, F_LO)
    return 2 * np.pi * (f0 * t + (f1 - f0) / (2 * dur) * t * t)


def chirp_wave(fs, up=True, dur=CHIRP):
    t = np.arange(int(dur * fs)) / fs
    return np.sin(chirp_phase(t, up, dur)) * _fade(len(t), fs)


def chirp_template(fs, speed, up=True, dur=CHIRP):
    """Complex chirp as heard when played `speed` times too fast."""
    t = np.arange(int(dur / speed * fs)) / fs
    return np.exp(1j * chirp_phase(t * speed, up, dur)) * _fade(len(t), fs)


def encode_symbols(text: str, voice="modem", fec=8):
    """Return (header symbols, payload symbols)."""
    v = get_voice(voice)
    data = text.encode("utf-8")
    if len(data) > MAX_LEN:
        raise ValueError(f"message too long ({len(data)} bytes, max {MAX_LEN})")
    if fec not in FEC_LEVELS:
        raise ValueError(f"--fec must be one of {FEC_LEVELS}")
    word = (FEC_LEVELS.index(fec) << 12) | len(data)
    head = bytes([VOICES.index(v)]) + word.to_bytes(2, "big")
    head = bytes(_rs(HEADER_PARITY).encode(head))
    body = data + crc16(data).to_bytes(2, "big")
    if fec:
        body = bytes(_rs(fec).encode(body))
    return bytes_to_symbols(head, v.bits), bytes_to_symbols(body, v.bits)


def encode(text: str, voice="modem", fec=8, fs=FS) -> np.ndarray:
    v = get_voice(voice)
    hdr, pay = encode_symbols(text, v.name, fec)
    t = np.arange(int(round(v.tone * fs))) / fs
    env = envelope(v, t, fs)
    ph = tone_phase(v, t)
    amps = _harmonic_amps(v, fs)
    gap = np.zeros(int(round(v.sym * fs)) - len(t))
    parts = [np.zeros(int(PAD * fs)), 0.7 * chirp_wave(fs, up=True),
             np.zeros(int(round(CHIRP_GAP * fs)))]
    for s in hdr + pay:
        w = sum(a[s] * np.sin(h * ph[:, s]) for h, a in amps)
        parts += [env * w / max(np.abs(w).max(), 1e-9), gap]
    parts += [0.7 * chirp_wave(fs, up=False), np.zeros(int(PAD * fs))]
    x = np.concatenate(parts)
    return PEAK * x / np.abs(x).max()


# --------------------------------------------------------------- listen

def _corr(x, tmpl):
    """|cross-correlation| of real x with complex template, 'valid' part."""
    c = np.abs(signal.fftconvolve(x, np.conj(tmpl[::-1]), mode="valid"))
    return c / np.sqrt(len(tmpl))


def find_start(x, fs, max_drift=0.04, n_cand=3, dur=CHIRP):
    """Find the rising chirp. Returns list of (sample, speed, score)."""
    q = max(1, int(fs // 12000))           # sweep stays under 6 kHz: shrink first
    xd = signal.decimate(x, q, ftype="fir") if q > 1 else x
    fsd = fs / q
    best = None
    for s in np.arange(1 - max_drift, 1 + max_drift + 1e-9, 0.002):
        tmpl = chirp_template(fsd, s, dur=dur)
        if len(tmpl) >= len(xd):
            continue
        c = _corr(xd, tmpl)
        c = np.pad(c, (0, len(xd) - len(c)))
        if best is None:
            best, best_s = c, np.full(len(c), s)
        else:
            m = c > best
            best[m], best_s[m] = c[m], s
    if best is None:
        return []
    floor = np.median(best) + 1e-12
    cands, work = [], best.copy()
    for _ in range(n_cand):
        i = int(np.argmax(work))
        if work[i] <= 0:
            break
        cands.append((i * q, float(best_s[i]), float(work[i] / floor)))
        work[max(0, i - int(dur * fsd)):i + int(dur * fsd)] = 0
    # fine search at full rate around each candidate
    out = []
    for pos, s0, score in cands:
        lo = max(0, pos - 4 * q - int(0.002 * fs))
        top = (0, pos, s0)
        for s in np.arange(s0 - 0.002, s0 + 0.002 + 1e-9, 0.0002):
            tmpl = chirp_template(fs, s, dur=dur)
            seg = x[lo:lo + len(tmpl) + 8 * q + int(0.004 * fs)]
            if len(seg) < len(tmpl):
                continue
            c = _corr(seg, tmpl)
            j = int(np.argmax(c))
            if c[j] > top[0]:
                top = (c[j], lo + j, float(s))
        out.append((top[1], top[2], score))
    return out


def find_end(x, fs, start, speed, v: Voice, n_total):
    """Locate the falling end chirp; return refined speed (or None)."""
    nominal = CHIRP + CHIRP_GAP + n_total * v.sym
    guess = start + nominal / speed * fs
    margin = int((0.004 * nominal + 0.02) * fs)
    lo = max(0, int(guess) - margin)
    top = (0, None)
    for s in np.arange(speed - 0.001, speed + 0.001 + 1e-9, 0.0002):
        tmpl = chirp_template(fs, s, up=False)
        seg = x[lo:lo + len(tmpl) + 2 * margin]
        if len(seg) < len(tmpl):
            continue
        c = _corr(seg, tmpl)
        j = int(np.argmax(c))
        if c[j] > top[0]:
            top = (c[j], lo + j)
    if top[1] is None or top[1] <= start:
        return None
    new = nominal * fs / (top[1] - start)
    return new if abs(new - speed) < 0.003 else None


def demod(x, fs, start, speed, v: Voice, first, count):
    """Pick the best-matching tone in each symbol slot. Returns (symbols, score)."""
    n = int(round(v.tone / speed * fs))
    k = np.arange(first, first + count)
    starts = np.round(start + (CHIRP + CHIRP_GAP + k * v.sym) / speed * fs).astype(int)
    idx = starts[:, None] + np.arange(n)[None, :]
    xp = np.concatenate([x, np.zeros(n + 1)])
    tt = np.arange(n) / fs * speed           # time as the sender saw it
    win = envelope(v, tt, fs) if v.bell else np.hanning(n)
    segs = xp[np.clip(idx, 0, len(xp) - 1)] * win
    ph = tone_phase(v, tt)
    score = norm = 0
    for h, a in _harmonic_amps(v, fs):
        score = score + a ** 2 * np.abs(segs @ np.exp(-1j * h * ph)) ** 2
        norm = norm + a ** 2
    score = score / norm
    return score.argmax(axis=1), score


def read_header(syms, v: Voice):
    raw = symbols_to_bytes(syms, v.bits, HEADER_BYTES + HEADER_PARITY)
    try:
        head = bytes(_rs(HEADER_PARITY).decode(raw)[0])
    except reedsolo.ReedSolomonError as e:
        raise DecodeError("header unreadable") from e
    if head[0] >= len(VOICES) or VOICES[head[0]] is not v:
        raise DecodeError("header is for another voice")
    word = int.from_bytes(head[1:], "big")
    if (word >> 12) >= len(FEC_LEVELS):
        raise DecodeError("header unreadable")
    return FEC_LEVELS[word >> 12], word & 0xFFF


def decode(x, fs, voice=None):
    """Decode one message. Returns a dict; 'text' is None if it failed.
    voice=None tries every voice."""
    x = np.asarray(x, dtype=float)
    if x.ndim > 1:
        x = x.mean(axis=1)
    x = x - x.mean()
    x = x / (np.abs(x).max() + 1e-12)
    import fastones                     # the fast voices (protocol 2)
    if voice in fastones.VOICE:
        return fastones.decode(x, fs, voice, prepared=True)
    voices = [get_voice(voice)] if voice else VOICES
    result = {"text": None, "error": "no start marker found"}
    for start, speed, score in find_start(x, fs):
        info = dict(start_s=round(start / fs, 4), marker_score=round(score, 1))
        for v in voices:
            nh = header_syms(v)
            hdr, _ = demod(x, fs, start, speed, v, 0, nh)
            try:
                fec, length = read_header(hdr, v)
            except DecodeError as e:
                if result.get("voice") is None:
                    result = {"text": None, "error": str(e), **info}
                continue
            nbytes = coded_len(length + 2, fec)
            npay = n_symbols(nbytes, v.bits)
            refined = find_end(x, fs, start, speed, v, nh + npay)
            sp = refined or speed
            pay, _ = demod(x, fs, start, sp, v, nh, npay)
            info.update(voice=v.name, fec=fec, length=length, speed=round(sp, 5),
                        speed_from_end_marker=bool(refined),
                        symbols=[int(s) for s in hdr] + [int(s) for s in pay])
            body = symbols_to_bytes(pay, v.bits, nbytes)
            fixed = 0
            if fec:
                try:
                    dec, _, errata = _rs(fec).decode(body)
                    body, fixed = bytes(dec), len(errata)
                except reedsolo.ReedSolomonError:
                    result = {"text": None, "error": "too many errors to fix", **info}
                    continue
            data, crc = body[:length], int.from_bytes(body[length:length + 2], "big")
            if crc16(data) != crc:
                result = {"text": None, "error": "checksum mismatch", **info}
                continue
            try:
                text = data.decode("utf-8")
            except UnicodeDecodeError:
                result = {"text": None, "error": "not valid UTF-8", **info}
                continue
            return {"text": text, "error": None, "bytes_fixed": fixed, **info}
    if voice is None:                   # not an old-style message: try the fast ones
        fast = fastones.decode(x, fs, prepared=True)
        if fast["text"] is not None:
            return fast
    return result


# ------------------------------------------------------------------- io

def write_wav(path, x, fs=FS):
    wavfile.write(path, fs, (np.clip(x, -1, 1) * 32767).astype(np.int16))


def read_wav(path):
    fs, x = wavfile.read(path)
    if np.issubdtype(x.dtype, np.integer):
        x = x / float(np.iinfo(x.dtype).max)
    return x.astype(float), fs


def main(argv=None):
    import fastones
    names = [v.name for v in VOICES] + list(ALIASES) + [v.name for v in fastones.VOICES]
    p = argparse.ArgumentParser(description="Send text as tones.")
    sub = p.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("encode", help="text to WAV")
    e.add_argument("text")
    e.add_argument("-o", "--out", default="msg.wav")
    e.add_argument("--voice", "--mode", choices=names, default="modem")
    e.add_argument("--fec", type=int, default=8,
                   help=f"Reed-Solomon parity bytes, one of {FEC_LEVELS}")
    e.add_argument("--rate", type=int, default=FS, help="sample rate")
    d = sub.add_parser("decode", help="WAV to text")
    d.add_argument("wav")
    d.add_argument("-v", "--verbose", action="store_true")
    sub.add_parser("voices", help="list voices")
    c = sub.add_parser("control", help="a handshake signal to WAV: ack (got it) or nack (say again, slower)")
    c.add_argument("kind", choices=["ack", "nack"])
    c.add_argument("-o", "--out", default=None)
    c.add_argument("--rate", type=int, default=FS, help="sample rate")
    a = p.parse_args(argv)

    if a.cmd == "voices":
        for v in VOICES:
            print(f"{v.name:10s} base{2 ** v.bits:<3d} {v.style:28s} {v.blurb}")
        print("fast voices (squashed text, chords):")
        for v in fastones.VOICES:
            print(f"{v.name:10s} {v.chord}x{2 ** v.bits:<4d} {v.style:28s} {v.blurb}")
        return 0
    if a.cmd == "control":
        out = a.out or f"{a.kind}.wav"
        x = fastones.encode_control(a.kind, a.rate)
        write_wav(out, x, a.rate)
        print(f"{out}: {'got it' if a.kind == 'ack' else 'say again, slower'} ({a.kind}), {len(x) / a.rate:.2f} s")
        return 0
    if a.cmd == "encode" and a.voice in fastones.VOICE:
        x = fastones.encode(a.text, a.voice, a.rate)
        write_wav(a.out, x, a.rate)
        flag, data = fastones.squash.squash(a.text)
        print(f"{a.out}: {len(a.text)} characters squashed to {len(data)} bytes, "
              f"{len(x) / a.rate:.2f} s, voice {a.voice}")
        return 0
    if a.cmd == "encode":
        x = encode(a.text, a.voice, a.fec, a.rate)
        write_wav(a.out, x, a.rate)
        n = len(a.text.encode("utf-8"))
        print(f"{a.out}: {n} bytes, {len(x) / a.rate:.2f} s, voice "
              f"{get_voice(a.voice).name}, fec {a.fec}")
        return 0
    x, fs = read_wav(a.wav)
    r = decode(x, fs)
    if a.verbose:
        print(json.dumps({k: v for k, v in r.items() if k != "symbols"}, indent=1,
                         ensure_ascii=False), file=sys.stderr)
    if r["text"] is None:
        ctl = fastones.decode_control(x, fs)   # no message: maybe a handshake signal
        if ctl:
            if a.verbose:
                print(json.dumps(ctl), file=sys.stderr)
            print(f"[{ctl['kind']}]")
            return 0
        print(f"decode failed: {r['error']}", file=sys.stderr)
        return 1
    print(r["text"])
    return 0


if __name__ == "__main__":
    sys.exit(main())
