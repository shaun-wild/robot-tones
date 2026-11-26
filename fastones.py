"""fastones: the fast robot tone protocol (version 2).

Same idea as robotones, tuned for short messages:

- the text is squashed first (squash.py), about 2-3 bits per letter;
- a short 50 ms start whoop, and no end whoop;
- a 1-byte header (squashed? + length), guarded by its own tiny repair code;
- CRC-8 for short messages, and only 2-4 Reed-Solomon repair bytes;
- chords: 2 to 8 tones play at once, so each time slot carries more digits;
- the "air" voice is built for real rooms (see room.py): slow 40 ms tones
  with 20 ms gaps, only 2 at once, and it takes turns between 3 sets of
  tones, so a slot never uses a note the room is still ringing with from
  the slot before. It also sends more repair bytes, and when repair fails
  it tries again treating the least clear bytes as lost.

    encode(text, voice) -> samples        decode(samples, fs) -> dict
"""
from dataclasses import dataclass

import numpy as np
import reedsolo

import robotones as rt
import squash

MARK = 0.050        # start whoop, 1 -> 5 kHz
MARK_GAP = 0.010    # silence after it
PAD = 0.02          # silence before and after the message in the file
SHORT = 32          # messages up to this many bytes get CRC-8, longer CRC-16
MAX_LEN = 4095


@dataclass(frozen=True)
class FastVoice:
    name: str
    bits: int            # bits per tone
    chord: int           # tones played at once
    freqs: tuple         # all chord * 2**bits tones; tone (digit d, band b) = freqs[d * chord + b]
    tone: float          # seconds of sound per slot
    gap: float           # silence after each slot
    fec: int = 2         # Reed-Solomon repair bytes for a short message
    hop: int = 1         # tone sets taken in turn, one per slot (beats room echo)
    block: bool = False  # each band's tones side by side (True) or woven together
    hpar: int = 2        # repair pieces guarding the header
    grow: bool = False   # repair bytes grow with length: 2 for every 5 bytes
    erase: bool = False  # if repair fails, retry treating unclear bytes as lost
    bell: bool = False   # sharp attack then fade, like a music box
    harmonics: tuple = ((1, 1.0),)
    style: str = ""
    blurb: str = ""

    @property
    def sym(self):
        return self.tone + self.gap

    @property
    def slot_bits(self):
        return self.bits * self.chord

    @property
    def table(self):
        """table[h, d, b] = index into freqs of digit d in band b, tone set h."""
        D, C, H = 2 ** self.bits, self.chord, self.hop
        h, d, b = np.meshgrid(np.arange(H), np.arange(D), np.arange(C), indexing="ij")
        return b * D * H + d * H + h if self.block else (d * C + b) * H + h

    # fields robotones' tone helpers use
    @property
    def f0(self):
        return self.freqs

    f1 = f0


def _grid(n, lo, step):
    return tuple(float(f) for f in lo + step * np.arange(n))


# 12 notes of the C major pentatonic scale, C6 (1047 Hz) to D8 (4699 Hz).
# Any mix of pentatonic notes sounds pleasant together, so every chord does.
PENTA12 = tuple(rt.scale(84, [0, 2, 4, 7, 9], 12))

VOICES = [
    FastVoice("sturdy", 5, 2, _grid(64, 1000, 62.5), tone=0.040, gap=0.005, fec=4,
              style="2-tone chords, pure sine",
              blurb="2 tones at once, 32 choices each, 40 ms slots, 4 repair bytes"),
    FastVoice("quick", 4, 4, _grid(64, 1000, 62.5), tone=0.030, gap=0.005, fec=4,
              style="4-tone chords, pure sine",
              blurb="4 tones at once, 16 choices each, 30 ms slots, 4 repair bytes"),
    FastVoice("flash", 4, 4, _grid(64, 1000, 75.0), tone=0.020, gap=0.004, fec=2,
              style="4-tone chords, short",
              blurb="4 tones at once, 16 choices each, 20 ms slots, 2 repair bytes"),
    FastVoice("zip", 3, 8, _grid(64, 1000, 75.0), tone=0.020, gap=0.004, fec=2,
              style="8-tone chords, short",
              blurb="8 tones at once, 8 choices each, 20 ms slots, 2 repair bytes"),
    FastVoice("chime", 2, 3, PENTA12, tone=0.035, gap=0.005, fec=2, bell=True,
              style="bell chords, pentatonic",
              blurb="3 bell notes at once from a 12-note pentatonic scale, 40 ms slots"),
    # Made for phones in a room. 96 tones 50 Hz apart from 1000 Hz: band 0
    # is 1000-3350 Hz, band 1 is 3400-5750 Hz. Each slot uses one of 3 sets,
    # in turn, so neighbouring slots are 50 Hz apart: exactly where the
    # listener's 40 ms window is deaf to the previous slot's ringing.
    FastVoice("air", 4, 2, _grid(96, 1000, 50.0), tone=0.040, gap=0.020, fec=8,
              hop=3, block=True, hpar=4, grow=True, erase=True,
              style="2-tone chords, hopping, for rooms",
              blurb="2 tones at once from 3 sets in turn, 40 ms tones + 20 ms gaps, 8+ repair bytes"),
    # air, twice as slow: 80 ms tones + 40 ms gaps, and more repair bytes.
    # The last step of the "say again, slower" ladder. 50 Hz is 4 / 80 ms,
    # so the listener's window is still deaf to the neighbouring tone set.
    FastVoice("calm", 4, 2, _grid(96, 1000, 50.0), tone=0.080, gap=0.040, fec=12,
              hop=3, block=True, hpar=4, grow=True, erase=True,
              style="2-tone chords, hopping, slow",
              blurb="like air but twice as slow (80 ms tones + 40 ms gaps), 12+ repair bytes"),
]
VOICE = {v.name: v for v in VOICES}


# --------------------------------------------------------------- checks

def crc8(data: bytes) -> int:
    """CRC-8 (polynomial 0x07, starting from 0xFF so all-zero data fails)."""
    crc = 0xFF
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = ((crc << 1) ^ 0x07) & 0xFF if crc & 0x80 else (crc << 1) & 0xFF
    return crc


_RS16 = {p: reedsolo.RSCodec(p, c_exp=4) for p in (2, 4)}   # repair code on 4-bit pieces


def _guard(data: bytes, hpar=2) -> list:
    """Bytes -> 4-bit pieces plus hpar repair pieces (fixes hpar/2 wrong pieces)."""
    nib = [n for b in data for n in (b >> 4, b & 15)]
    return list(_RS16[hpar].encode(bytearray(nib)))


def _unguard(nib, hpar=2) -> bytes:
    try:
        good = _RS16[hpar].decode(bytearray(int(n) for n in nib))[0]
    except reedsolo.ReedSolomonError as e:
        raise rt.DecodeError("header unreadable") from e
    return bytes((good[i] << 4) | good[i + 1] for i in range(0, len(good), 2))


def header_bits(v: FastVoice, nbytes: int) -> int:
    return 4 * (2 * nbytes + v.hpar)


def fec_for(v: FastVoice, n: int) -> int:
    """Repair bytes: the voice's few for short messages, more for long ones."""
    if v.grow:
        return min(64, max(v.fec, -(-2 * n // 5) + v.fec - 8))
    return v.fec if n <= SHORT else min(32, max(v.fec, 2 * -(-n // 32)))


def erase_tries(nsym: int) -> list:
    """How many unclear bytes to treat as lost on each retry: 2, 4, ...
    always leaving room to fix at least one more wrong byte, so a retry
    cannot turn random noise into a 'message'."""
    return list(range(2, nsym - 1, 2))


def _check(v, head, data):
    blob = bytes([VOICES.index(v)]) + head + data
    if len(data) <= SHORT:
        return bytes([crc8(blob)])
    return rt.crc16(blob).to_bytes(2, "big")


def scramble(bits):
    """XOR with a fixed pseudo-random pattern (PRBS-9). Silence or a stuck
    tone then reads as random bits, which the checks reject, and repeated
    letters do not make repeated chords. Doing it twice undoes it."""
    out, reg = [], 0x1FF
    for b in bits:
        fb = ((reg >> 8) ^ (reg >> 4)) & 1
        reg = ((reg << 1) | fb) & 0x1FF
        out.append(b ^ fb)
    return out


def _bits(nibbles_or_bytes, width):
    return [int(c) for x in nibbles_or_bytes for c in f"{x:0{width}b}"]


def frame_bits(text: str, voice="quick"):
    """Everything sent after the start whoop, as a list of bits, plus a
    breakdown of how many bits each part takes."""
    v = VOICE[voice]
    flag, data = squash.squash(text)
    n = len(data)
    if n > MAX_LEN:
        raise ValueError(f"message too long ({n} bytes, max {MAX_LEN})")
    head = bytes([(flag << 7) | min(n, 127)])
    hbits = _bits(_guard(head, v.hpar), 4)
    if n >= 127:                            # long message: 2 more length bytes
        ext = n.to_bytes(2, "big")
        hbits += _bits(_guard(ext, v.hpar), 4)
        head += ext
    check = _check(v, head, data)
    nsym = fec_for(v, n)
    body = bytes(reedsolo.RSCodec(nsym).encode(data + check)) if nsym else data + check
    parts = {"header": len(hbits), "text": 8 * n, "crc": 8 * len(check),
             "repair": 8 * (len(body) - n - len(check)), "squashed": flag}
    return scramble(hbits + _bits(body, 8)), parts


def n_slots(nbits, v):
    return -(-nbits // v.slot_bits)


def _slot_symbols(bits, v):
    bits = bits + [0] * (-len(bits) % v.slot_bits)
    syms = [int("".join(map(str, bits[i:i + v.bits])), 2)
            for i in range(0, len(bits), v.bits)]
    return np.array(syms).reshape(-1, v.chord)


def encode(text: str, voice="quick", fs=rt.FS) -> np.ndarray:
    v = VOICE[voice]
    bits, _ = frame_bits(text, voice)
    slots = _slot_symbols(bits, v)
    t = np.arange(int(round(v.tone * fs))) / fs
    env = rt.envelope(v, t, fs)
    ph = rt.tone_phase(v, t)
    amps = rt._harmonic_amps(v, fs)
    k = np.arange(len(v.freqs))
    offset = np.pi * k * k / len(k)          # spread tone phases: lower peaks
    gap = np.zeros(int(round(v.sym * fs)) - len(t))
    parts = [np.zeros(int(PAD * fs)), 0.6 * rt.chirp_wave(fs, True, MARK),
             np.zeros(int(round(MARK_GAP * fs)))]
    table = v.table
    for k, row in enumerate(slots):
        idx = table[k % v.hop, row, np.arange(v.chord)]
        w = sum(a[i] * np.sin(h * ph[:, i] + offset[i]) for h, a in amps for i in idx)
        parts += [env * w / max(np.abs(w).max(), 1e-9), gap]
    parts.append(np.zeros(int(PAD * fs)))
    x = np.concatenate(parts)
    return rt.PEAK * x / np.abs(x).max()


def duration(text: str, voice="quick") -> float:
    v = VOICE[voice]
    bits, _ = frame_bits(text, voice)
    return 2 * PAD + MARK + MARK_GAP + n_slots(len(bits), v) * v.sym


# --------------------------------------------------------------- listen

def energies(x, fs, start, speed, v, first, count):
    """Energy of every tone in each slot: shape (count, digits, chord)."""
    n = int(round(v.tone / speed * fs))
    k = np.arange(first, first + count)
    starts = np.round(start + (MARK + MARK_GAP + k * v.sym) / speed * fs).astype(int)
    idx = starts[:, None] + np.arange(n)[None, :]
    xp = np.concatenate([x, np.zeros(n + 1)])
    tt = np.arange(n) / fs * speed
    win = rt.envelope(v, tt, fs) if v.bell else np.hanning(n)
    segs = xp[np.clip(idx, 0, len(xp) - 1)] * win
    ph = rt.tone_phase(v, tt)
    e = 0
    for h, a in rt._harmonic_amps(v, fs):
        e = e + a ** 2 * np.abs(segs @ np.exp(-1j * h * ph)) ** 2
    sets = v.table[k % v.hop]                     # (count, digits, chord)
    return e[np.arange(count)[:, None, None], sets]


def _clarity(e):
    """How clearly one tone wins in each band (1 = perfectly clear)."""
    return float(np.mean(e.max(axis=1) / (e.sum(axis=1) + 1e-30)))


def best_speed(x, fs, start, s0, v, count, span=0.006, step=0.001):
    best = (-1, s0)
    for s in s0 + np.arange(-span, span + 1e-9, step):
        c = _clarity(energies(x, fs, start, s, v, 0, count))
        if c > best[0]:
            best = (c, float(s))
    return best


def _bits_from(e, v):
    syms = e.argmax(axis=1)                       # (slots, chord)
    return scramble([int(c) for s in syms.ravel() for c in f"{s:0{v.bits}b}"])


def _clearness(e):
    """For every tone read: loudest / second loudest in its band."""
    o = np.sort(e, axis=1)
    return (o[:, -1] / (o[:, -2] + 1e-30)).ravel()


def byte_clearness(e, v, pos, nbytes):
    """How clearly each body byte was heard: the least clear tone it uses."""
    c = _clearness(e)
    return [float(c[(pos + 8 * i) // v.bits:(pos + 8 * i + 7) // v.bits + 1].min())
            for i in range(nbytes)]


def unclear_first(clear):
    """Byte positions, least clear first (ties: earlier byte first)."""
    return sorted(range(len(clear)), key=lambda i: (clear[i], i))


def _to_bytes(bits):
    return bytes(int("".join(map(str, bits[i:i + 8])), 2)
                 for i in range(0, len(bits) - 7, 8))


def _nib(bits):
    return [int("".join(map(str, bits[i:i + 4])), 2) for i in range(0, len(bits), 4)]


def decode_with(x, fs, start, speed, v):
    """Try to read one message in voice v. Returns a result dict."""
    h1, h2 = header_bits(v, 1), header_bits(v, 2)
    probe = n_slots(h1 + h2, v)
    _, sp = best_speed(x, fs, start, speed, v, probe)
    bits = _bits_from(energies(x, fs, start, sp, v, 0, probe), v)
    head = _unguard(_nib(bits[:h1]), v.hpar)
    flag, n = head[0] >> 7, head[0] & 127
    pos = h1
    if n == 127:
        ext = _unguard(_nib(bits[h1:h1 + h2]), v.hpar)
        n, head, pos = int.from_bytes(ext, "big"), head + ext, h1 + h2
        if n < 127 or n > MAX_LEN:
            raise rt.DecodeError("header unreadable")
    ncheck = 1 if n <= SHORT else 2
    nsym = fec_for(v, n)
    nbody = rt.coded_len(n + ncheck, nsym)
    total = n_slots(pos + 8 * nbody, v)
    if total > 4:      # long enough to pin the speed down better
        _, sp = best_speed(x, fs, start, sp, v, total, span=0.0015, step=0.00025)
    e = energies(x, fs, start, sp, v, 0, total)
    raw = _to_bytes(_bits_from(e, v)[pos:pos + 8 * nbody])
    info = dict(voice=v.name, length=n, squashed=bool(flag), fec=nsym,
                speed=round(sp, 5))
    if not nsym:
        return _finish(v, head, flag, n, ncheck, raw, 0, info)
    tries = [[]]
    if v.erase:
        order = unclear_first(byte_clearness(e, v, pos, nbody))
        tries += [sorted(order[:k]) for k in erase_tries(nsym)]
    result = {"text": None, "error": "too many errors to fix", **info}
    for lost in tries:
        try:
            dec, _, errata = reedsolo.RSCodec(nsym).decode(raw, erase_pos=lost or None)
        except reedsolo.ReedSolomonError:
            continue
        fixed = sum(a != b for a, b in zip(raw, reedsolo.RSCodec(nsym).encode(dec)))
        r = _finish(v, head, flag, n, ncheck, bytes(dec), fixed, info)
        if r["text"] is not None:
            return r
        result = r
    return result


def _finish(v, head, flag, n, ncheck, body, fixed, info):
    data, check = body[:n], body[n:n + ncheck]
    if _check(v, head, data) != check:
        return {"text": None, "error": "checksum mismatch", **info}
    try:
        text = squash.unsquash(flag, data)
    except (ValueError, UnicodeDecodeError):
        return {"text": None, "error": "not valid text", **info}
    return {"text": text, "error": None, "bytes_fixed": fixed, **info}


def decode(x, fs, voice=None, prepared=False):
    """Decode one fast message. Returns a dict; 'text' is None on failure."""
    if not prepared:
        x = np.asarray(x, dtype=float)
        if x.ndim > 1:
            x = x.mean(axis=1)
        x = x - x.mean()
        x = x / (np.abs(x).max() + 1e-12)
    voices = [VOICE[voice]] if voice else VOICES
    result = {"text": None, "error": "no start marker found"}
    for start, speed, score in rt.find_start(x, fs, dur=MARK):
        info = dict(start_s=round(start / fs, 4), marker_score=round(score, 1))
        # try the voice whose tones stand out most clearly first
        ranked = []
        for v in voices:
            c, sp = best_speed(x, fs, start, speed, v, n_slots(header_bits(v, 1) + header_bits(v, 2), v))
            ranked.append((c, v.name, v, sp))
        for _, _, v, sp in sorted(ranked, reverse=True):
            try:
                r = decode_with(x, fs, start, sp, v)
            except rt.DecodeError as e:
                r = {"text": None, "error": str(e)}
            if r["text"] is not None:
                return {**r, **info}
            if result.get("voice") is None:
                result = {**r, **info}
    return result


# --------------------------------------------------------------- control signals
#
# Two short signals for the handshake, much sturdier than any message:
#
#   "got it" (ACK):              one slow falling whoop, 5 -> 1 kHz in 0.3 s
#   "say again, slower" (NACK):  two quicker falling whoops, 0.15 s each
#
# Both are 0.3 s long and both fall, so neither looks like the rising start
# whoop of a message. The listener slides a copy of each along the sound
# (a matched filter) at 21 speeds and keeps the best match. A long sweep
# adds up 0.3 s of sound, so it stands out of hiss and echo far better than
# a 40 ms tone can. The two sweep at different rates, so each one barely
# matches the other's copy.

CONTROLS = {
    "ack": ((0.0, 0.30, 5000.0, 1000.0),),
    "nack": ((0.0, 0.15, 5000.0, 1000.0), (0.15, 0.15, 5000.0, 1000.0)),
}
CONTROL_SPEEDS = tuple(float(s) for s in np.round(np.arange(0.975, 1.02501, 0.0025), 4))
CONTROL_MIN = 0.13          # match needed (noise and messages stay under ~0.10)


def _control_wave(kind, fs, speed=1.0, analytic=False):
    """The control sweeps as heard `speed` times too fast."""
    segs = CONTROLS[kind]
    total = max(s + d for s, d, _, _ in segs)
    x = np.zeros(int(total / speed * fs), complex if analytic else float)
    for s, d, f0, f1 in segs:
        i0, m = int(s / speed * fs), int(d / speed * fs)
        t = np.arange(m) / fs * speed
        ph = 2 * np.pi * (f0 * t + (f1 - f0) / (2 * d) * t * t)
        w = np.ones(m)
        k = min(int(rt.FADE * fs), m // 2)
        w[:k] = w[m - k:][::-1] = 0.5 - 0.5 * np.cos(np.pi * np.arange(k) / k)
        x[i0:i0 + m] += w * (np.exp(1j * ph) if analytic else np.sin(ph))
    return x


def encode_control(kind, fs=rt.FS):
    """'ack' or 'nack' -> samples (with the same short silences as a message)."""
    x = np.concatenate([np.zeros(int(PAD * fs)), _control_wave(kind, fs), np.zeros(int(PAD * fs))])
    return rt.PEAK * x / np.abs(x).max()


def control_duration(kind):
    return 2 * PAD + max(s + d for s, d, _, _ in CONTROLS[kind])


def control_scores(x, fs):
    """How well each control matches at each moment: {kind: array}, at ~12 kHz."""
    from scipy import signal
    x = np.asarray(x, dtype=float)
    q = max(1, int(fs // 12000))
    xd = signal.decimate(x, q, ftype="fir") if q > 1 else x
    fsd = fs / q
    out = {}
    for kind in CONTROLS:
        best = np.zeros(len(xd))
        for s in CONTROL_SPEEDS:
            t = _control_wave(kind, fsd, s, analytic=True)
            if len(t) >= len(xd):
                continue
            c = np.abs(signal.fftconvolve(xd, np.conj(t[::-1]), "valid"))
            e = np.convolve(xd ** 2, np.ones(len(t)), "valid") * np.sum(np.abs(t) ** 2)
            r = c / np.sqrt(e + 1e-20)
            best[:len(r)] = np.maximum(best[:len(r)], r)
        out[kind] = best
    return out, fsd


def find_controls(x, fs, threshold=CONTROL_MIN):
    """Every control signal in a recording: list of dicts {kind, start_s, score},
    in time order. Where both match, the better one wins."""
    sc, fsd = control_scores(x, fs)
    kinds = list(sc)
    both = np.stack([sc[k] for k in kinds])
    best, which = both.max(axis=0), both.argmax(axis=0)
    found, work = [], best.copy()
    gap = int(0.35 * fsd)                   # one control per 0.35 s
    while True:
        i = int(np.argmax(work))
        if work[i] < threshold:
            break
        found.append({"kind": kinds[which[i]], "start_s": round(i / fsd, 4),
                      "score": round(float(best[i]), 3)})
        work[max(0, i - gap):i + gap] = 0
    return sorted(found, key=lambda f: f["start_s"])


def decode_control(x, fs):
    """The strongest control signal in a recording, or None."""
    found = find_controls(np.asarray(x, dtype=float), fs)
    return max(found, key=lambda f: f["score"]) if found else None
