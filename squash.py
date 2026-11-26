"""squash: make short English text small before it goes out as tones.

Both robots carry the same fixed word list and letter table, so nothing
extra is sent. Common words get short codes and rare ones long codes (like
Morse code giving E a single dot), and an arithmetic coder packs those
codes tightly into bits.

    pack(text) -> bytes      unpack(bytes) -> text
    squash(text) -> (flag, bytes)   flag 1 = squashed, 0 = plain UTF-8
    unsquash(flag, bytes) -> text

How a message is cut into pieces:

- a word from the list: its number in the list, plus a case mark
  (as listed, Capitalised, ALL CAPS, or MiXeD with one mark per letter);
- a word not in the list: SPELL, then its letters one by one, each letter
  guessed from the one before it;
- a number: NUMBER, then its digits;
- punctuation: one piece each ( , . ! ? and friends );
- anything else (emoji, accents): CHAR, then its code number.

Spaces are free most of the time: a space is assumed between two words, and
after , . ! ? ; : ) before a word. GLUE removes that space, SPACE adds one.
END marks the end. After . ! ? the coder expects END, so it costs ~1 bit.
"""

# Roughly in order of how often each word shows up in everyday English,
# with home / robot words mixed in. Earlier = shorter code.
WORDS = """
the i you to a and is it of that in what we for me my this be on have
do not are with your can was just so but no it's i'm all yes he they like
get here at know if go there now ok okay how up out good about will one
don't she would come right want see then think hello hi please thanks
thank well time some from when could his did as or by an her us them
our more very back say tell where need why who which robot home server
going make got let's really been has had were their him can't that's
also look much any day today two new way take over than only still sure
something help work into these off down too should give find great
because yes same other first those three let call put things thing nice
again stop start done ready status battery power light lights door room
on off turn set check message test name is am morning night night
tonight tomorrow yesterday after before last next never always maybe
lot little big small long old young high low left open close closed
system online offline error warning alert update running running
sensor temperature level full empty charging charged low network
connected disconnected signal sound music play playing stopped started
kitchen bedroom bathroom garage garden office living hall house
water coffee food dinner lunch breakfast hot cold warm cool fan heat
watch watching wait waiting move moving moved finished ok okay
i'll you're isn't didn't doesn't i've there's what's he's she's we're
they're wasn't aren't couldn't wouldn't shouldn't haven't i'd you'll
we'll won't
man woman people person child children kid kids friend family mother
father mum mom dad brother sister baby boy girl guy guys
year years week weeks month hour hours minute minutes second seconds
morning evening afternoon minute moment
life world school car city country place part case point hand eye eyes
head face fact group number problem question answer idea story job
money book word words home house side kind end line way thing
mean means meant feel felt try tried trying keep kept leave left
leave seem seemed show showed showing hear heard play run ran
believe hold bring brought happen happened write wrote written sit
stand lose lost pay paid meet met include continue learn change
changed lead understand speak read spend grow open walk win offer
remember love loved consider appear buy wait serve die send sent
expect build stay fall cut reach kill remain suggest raise pass sell
require report decide pull
able bad best better big black blue certain clear different early
easy free hard human important large late local major national
real red social special strong true white whole wrong green yellow
own same such each every few many most much other several both
here there everything nothing anything someone everyone anyone
somewhere nowhere everywhere always often sometimes usually never
around away through during without again against under between
since until while though although
yeah yep nope hey bye goodbye sorry welcome
one two three four five six seven eight nine ten hundred thousand
zero half
mr mrs ms dr
went goes going gone came coming comes made making makes said says
saying knew known thought looked looking took taken gave given found
told asked used use using called calls want wanted wants needs needed
works worked working got gets getting
""".split()

# common ones the plain list above might miss
WORDS += """
fine okay please ping pong beep boop bot bots machine computer phone
laptop camera screen speaker microphone mic tone tones code data file
files wifi internet online backup disk memory cpu reboot restart
shutdown login password user users admin service services task tasks
job jobs agent agents dashboard alarm timer clock weather rain sun
sunny cloudy snow wind outside inside upstairs downstairs front
""".split()


def _dedupe(seq):
    seen, out = set(), []
    for w in seq:
        if w not in seen:
            seen.add(w)
            out.append(w)
    return out


WORDS = _dedupe(WORDS)
WORD_ID = {w: i for i, w in enumerate(WORDS)}

STOPS = ".!?"
# punctuation that wants a space after it before the next word
SPACE_AFTER = ",.!?;:)]"
PUNCT = [",", ".", "?", "!", "'", '"', "-", ":", ";", "(", ")", "/", "%",
         "\n", "&", "+", "=", "*", "@", "#", "$", "[", "]", "_", "~", "<",
         ">", "\t", "^", "|", "\\", "`", "{", "}"]
PUNCT_ID = {p: i for i, p in enumerate(PUNCT)}

# token numbers in the main table
END, SPELL, NUMBER, CHAR, SPACE, GLUE = range(6)
P0 = 6                       # first punctuation token
W0 = P0 + len(PUNCT)         # first word token

TOTAL = 1 << 20              # every table's counts add up to this


def _table(weights):
    """Integer counts adding up to TOTAL, every one at least 1, then the
    running totals the coder needs."""
    s = sum(weights)
    freq = [max(1, int(w * TOTAL / s)) for w in weights]
    freq[max(range(len(freq)), key=lambda i: freq[i])] += TOTAL - sum(freq)
    cum = [0]
    for f in freq:
        cum.append(cum[-1] + f)
    return cum


def _main_weights(ctx):
    """ctx: 'begin' (start of message), 'stop' (after . ! ?), 'mid'."""
    p = {",": 450, ".": 400, "?": 60, "!": 60, "'": 30, '"': 30, "-": 40,
         ":": 30, ";": 10, "(": 20, ")": 20, "/": 10, "%": 10, "\n": 40}
    w = [0.0] * (W0 + len(WORDS))
    w[END] = {"begin": 5, "stop": 9000, "mid": 100}[ctx]
    w[SPELL], w[NUMBER], w[CHAR], w[SPACE], w[GLUE] = 500, 150, 30, 30, 40
    for tok, i in PUNCT_ID.items():
        w[P0 + i] = p.get(tok, 3)
    if ctx != "mid":                      # sentences rarely start with , .
        for tok in ",.;:)!?":
            w[P0 + PUNCT_ID[tok]] /= 20
    # Zipf's law: the r-th most common word turns up about 1/r as often
    for r in range(len(WORDS)):
        w[W0 + r] = 7800 / (r + 3) / 5.6
    return w


MAIN = {c: _table(_main_weights(c)) for c in ("begin", "stop", "mid")}

# case marks: as listed / Capitalised / ALL CAPS / MiXeD
AS_IS, CAP, UPPER, MIXED = range(4)
CASE = {"start": _table([10, 85, 3, 2]), "mid": _table([90, 7, 2, 1])}
UPBIT = _table([7, 3])               # mixed case: is this letter upper?

# spelling: letters a-z and ', then end of word
LETTERS = "abcdefghijklmnopqrstuvwxyz'"
L_END = len(LETTERS)


def _letter_tables():
    counts = [[1] * (L_END + 1) for _ in range(L_END + 1)]  # row L_END = start
    for word in WORDS:
        prev = L_END
        for ch in word:
            i = LETTERS.index(ch)
            counts[prev][i] += 4
            prev = i
        counts[prev][L_END] += 4
    counts[L_END][L_END] = 0         # a spelled word is never empty
    return [_table(row) if any(row) else None for row in counts]


SPELLT = _letter_tables()
DIGIT1 = _table([1] * 10)                 # first digit of a number
DIGITN = _table([1] * 10 + [4])           # later digits, or 10 = number ends
# CHAR: how many bits its code number needs (7, 11, 16 or 21), then the bits
CHAR_CLASS = _table([3, 2, 4, 3])
CHAR_BITS = [7, 11, 16, 21]

for _w in WORDS:
    assert _w and all(c in LETTERS for c in _w), _w


# ------------------------------------------------- arithmetic coder

BITS = 32
FULL = (1 << BITS) - 1
HALF = 1 << (BITS - 1)
QUARTER = 1 << (BITS - 2)


class _Enc:
    def __init__(self):
        self.low, self.high, self.pending, self.out = 0, FULL, 0, []

    def _bit(self, b):
        self.out.append(b)
        self.out.extend([1 - b] * self.pending)
        self.pending = 0

    def put(self, cum, sym):
        lo, hi = cum[sym], cum[sym + 1]
        assert hi > lo, "symbol has no room in this table"
        r = self.high - self.low + 1
        self.high = self.low + r * hi // TOTAL - 1
        self.low = self.low + r * lo // TOTAL
        while True:
            if self.high < HALF:
                self._bit(0)
            elif self.low >= HALF:
                self._bit(1)
                self.low -= HALF
                self.high -= HALF
            elif self.low >= QUARTER and self.high < 3 * QUARTER:
                self.pending += 1
                self.low -= QUARTER
                self.high -= QUARTER
            else:
                break
            self.low, self.high = 2 * self.low, 2 * self.high + 1

    def bits(self, value, n):
        """n raw bits, 8 at a time."""
        while n > 0:
            k = min(8, n)
            n -= k
            part = (value >> n) & ((1 << k) - 1)
            self.put(_UNIFORM[k], part)

    def finish(self):
        self.pending += 1
        self._bit(0 if self.low < QUARTER else 1)
        out = self.out
        while out and out[-1] == 0:      # the reader pads with zeros anyway
            out.pop()
        out += [0] * (-len(out) % 8)
        return bytes(int("".join(map(str, out[i:i + 8])), 2)
                     for i in range(0, len(out), 8))


_UNIFORM = {k: _table([1] * (1 << k)) for k in range(1, 9)}


class _Dec:
    def __init__(self, data):
        self.bits_in = [int(b) for byte in data for b in f"{byte:08b}"]
        self.pos = 0
        self.low, self.high, self.value = 0, FULL, 0
        for _ in range(BITS):
            self.value = 2 * self.value + self._next()

    def _next(self):
        b = self.bits_in[self.pos] if self.pos < len(self.bits_in) else 0
        self.pos += 1
        return b

    def get(self, cum):
        r = self.high - self.low + 1
        target = ((self.value - self.low + 1) * TOTAL - 1) // r
        lo_i, hi_i = 0, len(cum) - 1        # find sym with cum[sym] <= target
        while hi_i - lo_i > 1:
            mid = (lo_i + hi_i) // 2
            if cum[mid] <= target:
                lo_i = mid
            else:
                hi_i = mid
        sym = lo_i
        lo, hi = cum[sym], cum[sym + 1]
        self.high = self.low + r * hi // TOTAL - 1
        self.low = self.low + r * lo // TOTAL
        while True:
            if self.high < HALF:
                pass
            elif self.low >= HALF:
                self.low -= HALF
                self.high -= HALF
                self.value -= HALF
            elif self.low >= QUARTER and self.high < 3 * QUARTER:
                self.low -= QUARTER
                self.high -= QUARTER
                self.value -= QUARTER
            else:
                break
            self.low, self.high = 2 * self.low, 2 * self.high + 1
            self.value = 2 * self.value + self._next()
        return sym

    def bits(self, n):
        v = 0
        while n > 0:
            k = min(8, n)
            n -= k
            part = self.get(_UNIFORM[k])
            v = (v << k) | part
        return v

    def overrun(self):
        """Read far past the end: the data was not made by pack()."""
        return self.pos > len(self.bits_in) + 2 * BITS


# ------------------------------------------------------- cutting up

def _pieces(text):
    """Split text into (kind, value, spaces_before) pieces.
    kind: 'w' word (letters and '), 'n' number, 'p' punctuation, 'c' other."""
    out, i, n, spaces = [], 0, len(text), 0
    while i < n:
        ch = text[i]
        if ch == " ":
            spaces += 1
            i += 1
            continue
        j = i
        if ch.isascii() and ch.isalpha():
            while j < n and text[j].isascii() and (text[j].isalpha() or text[j] == "'"):
                j += 1
            while text[j - 1] == "'":        # a trailing ' is punctuation
                j -= 1
            out.append(("w", text[i:j], spaces))
        elif ch.isdigit() and ch.isascii():
            while j < n and text[j].isascii() and text[j].isdigit():
                j += 1
            out.append(("n", text[i:j], spaces))
        else:
            j = i + 1
            out.append(("p" if ch in PUNCT_ID else "c", ch, spaces))
        spaces = 0
        i = j
    if spaces:
        out.append(("e", "", spaces))          # spaces at the very end
    return out


def _case_of(word, stored):
    if word == stored:
        return AS_IS
    if word == stored[:1].upper() + stored[1:]:
        return CAP
    if word == stored.upper():
        return UPPER
    return MIXED


def _put_case(enc, word, stored, start):
    """Write the case mark. Returns True for MiXeD: the caller then writes
    one upper/lower mark per letter (after the letters, for spelled words)."""
    table = CASE["start" if start else "mid"]
    # pick the cheapest mark that gives back the exact word
    options = [c for c in (AS_IS, CAP, UPPER) if _apply_case(stored, c) == word]
    if options:
        c = max(options, key=lambda c: table[c + 1] - table[c])
        enc.put(table, c)
        return False
    enc.put(table, MIXED)
    return True


def _put_upbits(enc, word):
    for ch in word:
        enc.put(UPBIT, int(ch.isupper()))


def _apply_case(stored, c):
    if c == AS_IS:
        return "I" if stored == "i" else stored      # "I" is listed as "i"
    if c == CAP:
        return stored[:1].upper() + stored[1:]
    return stored.upper()


def _get_case(dec, stored, start):
    c = dec.get(CASE["start" if start else "mid"])
    if c != MIXED:
        return _apply_case(stored, c)
    return "".join(ch.upper() if dec.get(UPBIT) else ch for ch in stored)


def pack(text: str) -> bytes:
    """Squash text into bytes. Works for any text; unusual characters just
    cost more."""
    enc = _Enc()
    prev = "o"            # kind of the last piece: 'w' word-like, 'a' wants space after, 'o' other
    ctx = "begin"
    for kind, val, spaces in _pieces(text):
        word_like = kind in "wn"
        auto = word_like and prev in "wa"
        need = spaces - (1 if auto else 0)
        if need < 0:
            enc.put(MAIN[ctx], GLUE)
            need = 0
        for _ in range(need):
            enc.put(MAIN[ctx], SPACE)
        if kind == "e":
            break
        start = ctx != "mid"
        if kind == "w":
            low = val.lower()
            if low in WORD_ID:
                enc.put(MAIN[ctx], W0 + WORD_ID[low])
                if _put_case(enc, val, low, start):
                    _put_upbits(enc, val)
            else:
                enc.put(MAIN[ctx], SPELL)
                mixed = _put_case(enc, val, low, start)
                prev_l = L_END
                for ch in low:
                    i = LETTERS.index(ch)
                    enc.put(SPELLT[prev_l], i)
                    prev_l = i
                enc.put(SPELLT[prev_l], L_END)
                if mixed:
                    _put_upbits(enc, val)
            prev, ctx = "w", "mid"
        elif kind == "n":
            enc.put(MAIN[ctx], NUMBER)
            enc.put(DIGIT1, int(val[0]))
            for d in val[1:]:
                enc.put(DIGITN, int(d))
            enc.put(DIGITN, 10)
            prev, ctx = "w", "mid"
        elif kind == "p":
            enc.put(MAIN[ctx], P0 + PUNCT_ID[val])
            prev = "a" if val in SPACE_AFTER else "o"
            if val in STOPS or val == "\n":
                ctx = "stop"
            elif ctx == "begin" and val in "\"'(":
                pass
            else:
                ctx = "mid"
        else:
            enc.put(MAIN[ctx], CHAR)
            cp = ord(val)
            cls = next(k for k, b in enumerate(CHAR_BITS) if cp < (1 << b))
            enc.put(CHAR_CLASS, cls)
            enc.bits(cp, CHAR_BITS[cls])
            prev, ctx = "o", "mid"
    enc.put(MAIN[ctx], END)
    return enc.finish()


def unpack(data: bytes, max_chars=20000) -> str:
    """Undo pack(). Raises ValueError on data pack() could not have made."""
    dec = _Dec(data)
    out = []
    prev, ctx = "o", "begin"
    while True:
        if dec.overrun() or len(out) > max_chars:
            raise ValueError("not squashed text")
        tok = dec.get(MAIN[ctx])
        if tok == END:
            break
        if tok == GLUE:
            prev = "o"
            continue
        if tok == SPACE:
            out.append(" ")
            continue
        start = ctx != "mid"
        if tok >= W0 or tok in (SPELL, NUMBER):
            if prev in "wa":
                out.append(" ")
            if tok >= W0:
                out.append(_get_case(dec, WORDS[tok - W0], start))
            elif tok == SPELL:
                case = dec.get(CASE["start" if start else "mid"])
                letters, prev_l = [], L_END
                while True:
                    i = dec.get(SPELLT[prev_l])
                    if i == L_END:
                        break
                    letters.append(LETTERS[i])
                    prev_l = i
                    if dec.overrun() or len(letters) > max_chars:
                        raise ValueError("not squashed text")
                low = "".join(letters)
                if case == MIXED:
                    out.append("".join(ch.upper() if dec.get(UPBIT) else ch for ch in low))
                else:
                    out.append(_apply_case(low, case))
            else:
                digits = [str(dec.get(DIGIT1))]
                while True:
                    d = dec.get(DIGITN)
                    if d == 10:
                        break
                    digits.append(str(d))
                    if dec.overrun() or len(digits) > max_chars:
                        raise ValueError("not squashed text")
                out.append("".join(digits))
            prev, ctx = "w", "mid"
        elif tok >= P0:
            val = PUNCT[tok - P0]
            out.append(val)
            prev = "a" if val in SPACE_AFTER else "o"
            if val in STOPS or val == "\n":
                ctx = "stop"
            elif ctx == "begin" and val in "\"'(":
                pass
            else:
                ctx = "mid"
        else:                                   # CHAR
            cls = dec.get(CHAR_CLASS)
            cp = dec.bits(CHAR_BITS[cls])
            if cp > 0x10FFFF:
                raise ValueError("not squashed text")
            out.append(chr(cp))
            prev, ctx = "o", "mid"
    return "".join(out)


def squash(text: str):
    """(flag, bytes): flag 1 = squashed, 0 = plain UTF-8 (used when squashing
    does not help, or for text it cannot represent)."""
    raw = text.encode("utf-8")
    try:
        packed = pack(text)
        if unpack(packed) == text and len(packed) < len(raw):
            return 1, packed
    except (ValueError, UnicodeError):
        pass
    return 0, raw


def unsquash(flag: int, data: bytes) -> str:
    return unpack(data) if flag else data.decode("utf-8")


def bits_per_letter(text: str) -> float:
    flag, data = squash(text)
    return 8 * len(data) / max(1, len(text))
