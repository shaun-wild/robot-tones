//! Squash: makes short English text small before it is sent.
//!
//! Both robots carry the same fixed word list and letter tables (built into
//! the crate from `data/tables.json`, the same data as `squash.py`), so
//! nothing extra goes over the air. Common words get short codes and rare
//! ones long codes, and an arithmetic coder packs the codes into bits.
//! The output is byte-for-byte the same as Python's `squash.pack`.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::tables::*;

const FULL: i64 = (1 << BITS) - 1;
const HALF: i64 = 1 << (BITS - 1);
const QUARTER: i64 = 1 << (BITS - 2);
const TOTAL_I: i64 = TOTAL as i64;
const L_END: usize = 27;
const MAX_PIECES: usize = 20000;

/// Says that bytes could not have been made by [`pack`].
///
/// [`pack`]: crate::squash::pack
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotSquashed;

impl fmt::Display for NotSquashed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not squashed text")
    }
}

/// How the message bytes were made: squashed by [`pack`] or plain UTF-8.
///
/// [`pack`]: crate::squash::pack
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packing {
    /// Plain UTF-8 bytes (header flag 0).
    Plain,
    /// Squashed with [`pack`] (header flag 1).
    ///
    /// [`pack`]: crate::squash::pack
    Squashed,
}

impl Packing {
    /// Returns the header flag bit: 1 for squashed, 0 for plain.
    pub fn flag(self) -> u8 {
        match self {
            Packing::Plain => 0,
            Packing::Squashed => 1,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Begin,
    Stop,
    Mid,
}

impl Ctx {
    fn main(self) -> &'static [u32] {
        match self {
            Ctx::Begin => &MAIN_BEGIN,
            Ctx::Stop => &MAIN_STOP,
            Ctx::Mid => &MAIN_MID,
        }
    }

    fn case(self) -> &'static [u32] {
        match self {
            Ctx::Mid => &CASE_MID,
            _ => &CASE_START,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prev {
    Word,
    WantsSpace,
    Other,
}

const AS_IS: usize = 0;
const CAP: usize = 1;
const UPPER: usize = 2;
const MIXED: usize = 3;

struct Encoder {
    low: i64,
    high: i64,
    pending: usize,
    out: Vec<u8>,
}

impl Encoder {
    fn new() -> Self {
        Encoder { low: 0, high: FULL, pending: 0, out: Vec::new() }
    }

    fn bit(&mut self, b: u8) {
        self.out.push(b);
        for _ in 0..self.pending {
            self.out.push(1 - b);
        }
        self.pending = 0;
    }

    fn put(&mut self, cum: &[u32], sym: usize) {
        let lo = cum[sym] as i64;
        let hi = cum[sym + 1] as i64;
        debug_assert!(hi > lo, "symbol has no room in this table");
        let r = self.high - self.low + 1;
        self.high = self.low + r * hi / TOTAL_I - 1;
        self.low += r * lo / TOTAL_I;
        loop {
            if self.high < HALF {
                self.bit(0);
            } else if self.low >= HALF {
                self.bit(1);
                self.low -= HALF;
                self.high -= HALF;
            } else if self.low >= QUARTER && self.high < 3 * QUARTER {
                self.pending += 1;
                self.low -= QUARTER;
                self.high -= QUARTER;
            } else {
                break;
            }
            self.low *= 2;
            self.high = 2 * self.high + 1;
        }
    }

    fn raw_bits(&mut self, value: u32, n: u32) {
        let mut n = n;
        while n > 0 {
            let k = n.min(8);
            n -= k;
            let part = (value >> n) & ((1 << k) - 1);
            self.put(UNIFORM[k as usize - 1], part as usize);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.pending += 1;
        self.bit(if self.low < QUARTER { 0 } else { 1 });
        let mut out = self.out;
        while out.last() == Some(&0) {
            out.pop();
        }
        while out.len() % 8 != 0 {
            out.push(0);
        }
        out.chunks(8).map(|c| c.iter().fold(0u8, |acc, b| (acc << 1) | b)).collect()
    }
}

struct Decoder<'a> {
    data: &'a [u8],
    pos: usize,
    low: i64,
    high: i64,
    value: i64,
}

impl<'a> Decoder<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut d = Decoder { data, pos: 0, low: 0, high: FULL, value: 0 };
        for _ in 0..BITS {
            d.value = 2 * d.value + d.next_bit();
        }
        d
    }

    fn next_bit(&mut self) -> i64 {
        let i = self.pos;
        self.pos += 1;
        match self.data.get(i / 8) {
            Some(byte) => ((byte >> (7 - i % 8)) & 1) as i64,
            None => 0,
        }
    }

    fn get(&mut self, cum: &[u32]) -> usize {
        let r = self.high - self.low + 1;
        let target = ((self.value - self.low + 1) * TOTAL_I - 1).div_euclid(r);
        let (mut lo_i, mut hi_i) = (0usize, cum.len() - 1);
        while hi_i - lo_i > 1 {
            let mid = (lo_i + hi_i) / 2;
            if (cum[mid] as i64) <= target {
                lo_i = mid;
            } else {
                hi_i = mid;
            }
        }
        let sym = lo_i;
        let lo = cum[sym] as i64;
        let hi = cum[sym + 1] as i64;
        self.high = self.low + r * hi / TOTAL_I - 1;
        self.low += r * lo / TOTAL_I;
        loop {
            if self.high < HALF {
            } else if self.low >= HALF {
                self.low -= HALF;
                self.high -= HALF;
                self.value -= HALF;
            } else if self.low >= QUARTER && self.high < 3 * QUARTER {
                self.low -= QUARTER;
                self.high -= QUARTER;
                self.value -= QUARTER;
            } else {
                break;
            }
            self.low *= 2;
            self.high = 2 * self.high + 1;
            self.value = 2 * self.value + self.next_bit();
        }
        sym
    }

    fn raw_bits(&mut self, n: u32) -> u32 {
        let mut n = n;
        let mut v = 0u32;
        while n > 0 {
            let k = n.min(8);
            n -= k;
            let part = self.get(UNIFORM[k as usize - 1]) as u32;
            v = (v << k) | part;
        }
        v
    }

    fn overrun(&self) -> bool {
        self.pos > self.data.len() * 8 + 2 * BITS as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Number,
    Punct,
    Other,
    TrailingSpaces,
}

struct Piece<'a> {
    kind: Kind,
    chars: &'a [char],
    spaces: usize,
}

fn pieces(text: &[char]) -> Vec<Piece<'_>> {
    let (mut out, mut i, n, mut spaces) = (Vec::new(), 0, text.len(), 0);
    while i < n {
        let ch = text[i];
        if ch == ' ' {
            spaces += 1;
            i += 1;
            continue;
        }
        let mut j = i;
        let kind = if ch.is_ascii_alphabetic() {
            while j < n && (text[j].is_ascii_alphabetic() || text[j] == '\'') {
                j += 1;
            }
            while text[j - 1] == '\'' {
                j -= 1;
            }
            Kind::Word
        } else if ch.is_ascii_digit() {
            while j < n && text[j].is_ascii_digit() {
                j += 1;
            }
            Kind::Number
        } else {
            j = i + 1;
            if punct_id(ch).is_some() {
                Kind::Punct
            } else {
                Kind::Other
            }
        };
        out.push(Piece { kind, chars: &text[i..j], spaces });
        spaces = 0;
        i = j;
    }
    if spaces > 0 {
        out.push(Piece { kind: Kind::TrailingSpaces, chars: &[], spaces });
    }
    out
}

fn punct_id(ch: char) -> Option<usize> {
    PUNCT.iter().position(|&p| p == ch)
}

fn word_id(word: &str) -> Option<usize> {
    WORDS_SORTED.binary_search_by(|(w, _)| (*w).cmp(word)).ok().map(|i| WORDS_SORTED[i].1 as usize)
}

fn letter_id(ch: char) -> usize {
    LETTERS.chars().position(|c| c == ch).expect("spelled letters are a-z or '")
}

fn apply_case(stored: &str, case: usize) -> String {
    match case {
        AS_IS if stored == "i" => String::from("I"),
        AS_IS => String::from(stored),
        CAP => {
            let mut s = String::with_capacity(stored.len());
            let mut cs = stored.chars();
            if let Some(c) = cs.next() {
                s.push(c.to_ascii_uppercase());
            }
            s.extend(cs);
            s
        }
        _ => stored.to_ascii_uppercase(),
    }
}

fn put_case(enc: &mut Encoder, word: &str, stored: &str, ctx: Ctx) -> bool {
    let table = ctx.case();
    let width = |c: usize| table[c + 1] - table[c];
    let mut best: Option<usize> = None;
    for c in [AS_IS, CAP, UPPER] {
        if apply_case(stored, c) != word {
            continue;
        }
        if best.is_none_or(|b| width(c) > width(b)) {
            best = Some(c);
        }
    }
    match best {
        Some(c) => {
            enc.put(table, c);
            false
        }
        None => {
            enc.put(table, MIXED);
            true
        }
    }
}

fn put_upbits(enc: &mut Encoder, word: &[char]) {
    for ch in word {
        enc.put(&UPBIT, usize::from(ch.is_uppercase()));
    }
}

fn get_upbits(dec: &mut Decoder<'_>, stored: &str) -> String {
    stored.chars().map(|ch| if dec.get(&UPBIT) == 1 { ch.to_ascii_uppercase() } else { ch }).collect()
}

fn after_punct(ch: char, ctx: Ctx) -> (Prev, Ctx) {
    let prev = if SPACE_AFTER.contains(ch) { Prev::WantsSpace } else { Prev::Other };
    let ctx = if STOPS.contains(ch) || ch == '\n' {
        Ctx::Stop
    } else if ctx == Ctx::Begin && "\"'(".contains(ch) {
        Ctx::Begin
    } else {
        Ctx::Mid
    };
    (prev, ctx)
}

/// Squashes text into bytes; works for any text, unusual characters just cost more.
///
/// The bytes are the same as Python's `squash.pack`.
///
/// # Examples
///
/// ```
/// let bytes = robot_tones::squash::pack("Hello, my name is home server.");
/// assert_eq!(bytes.len(), 8);
/// assert_eq!(robot_tones::squash::unpack(&bytes).unwrap(), "Hello, my name is home server.");
/// ```
pub fn pack(text: &str) -> Vec<u8> {
    let chars: Vec<char> = text.chars().collect();
    let mut enc = Encoder::new();
    let (mut prev, mut ctx) = (Prev::Other, Ctx::Begin);
    for piece in pieces(&chars) {
        let word_like = matches!(piece.kind, Kind::Word | Kind::Number);
        let auto = word_like && matches!(prev, Prev::Word | Prev::WantsSpace);
        let mut need = piece.spaces as isize - isize::from(auto);
        if need < 0 {
            enc.put(ctx.main(), TOKEN_GLUE);
            need = 0;
        }
        for _ in 0..need {
            enc.put(ctx.main(), TOKEN_SPACE);
        }
        match piece.kind {
            Kind::TrailingSpaces => break,
            Kind::Word => {
                let word: String = piece.chars.iter().collect();
                let low = word.to_ascii_lowercase();
                match word_id(&low) {
                    Some(id) => {
                        enc.put(ctx.main(), TOKEN_W0 + id);
                        if put_case(&mut enc, &word, &low, ctx) {
                            put_upbits(&mut enc, piece.chars);
                        }
                    }
                    None => {
                        enc.put(ctx.main(), TOKEN_SPELL);
                        let mixed = put_case(&mut enc, &word, &low, ctx);
                        let mut prev_l = L_END;
                        for ch in low.chars() {
                            let i = letter_id(ch);
                            enc.put(SPELLT[prev_l], i);
                            prev_l = i;
                        }
                        enc.put(SPELLT[prev_l], L_END);
                        if mixed {
                            put_upbits(&mut enc, piece.chars);
                        }
                    }
                }
                (prev, ctx) = (Prev::Word, Ctx::Mid);
            }
            Kind::Number => {
                enc.put(ctx.main(), TOKEN_NUMBER);
                let digit = |c: char| c.to_digit(10).unwrap() as usize;
                enc.put(&DIGIT1, digit(piece.chars[0]));
                for &d in &piece.chars[1..] {
                    enc.put(&DIGITN, digit(d));
                }
                enc.put(&DIGITN, 10);
                (prev, ctx) = (Prev::Word, Ctx::Mid);
            }
            Kind::Punct => {
                let ch = piece.chars[0];
                enc.put(ctx.main(), TOKEN_P0 + punct_id(ch).unwrap());
                (prev, ctx) = after_punct(ch, ctx);
            }
            Kind::Other => {
                enc.put(ctx.main(), TOKEN_CHAR);
                let cp = piece.chars[0] as u32;
                let cls = CHAR_BITS.iter().position(|&b| cp < (1 << b)).unwrap();
                enc.put(&CHAR_CLASS, cls);
                enc.raw_bits(cp, CHAR_BITS[cls]);
                (prev, ctx) = (Prev::Other, Ctx::Mid);
            }
        }
    }
    enc.put(ctx.main(), TOKEN_END);
    enc.finish()
}

/// Undoes [`pack`].
///
/// # Errors
///
/// Returns [`NotSquashed`] for bytes [`pack`] could not have made.
///
/// # Examples
///
/// ```
/// use robot_tones::squash::{pack, unpack};
/// assert_eq!(unpack(&pack("ok")).unwrap(), "ok");
/// ```
///
/// [`pack`]: crate::squash::pack
/// [`NotSquashed`]: crate::squash::NotSquashed
pub fn unpack(data: &[u8]) -> Result<String, NotSquashed> {
    let mut dec = Decoder::new(data);
    let mut out: Vec<String> = Vec::new();
    let (mut prev, mut ctx) = (Prev::Other, Ctx::Begin);
    loop {
        if dec.overrun() || out.len() > MAX_PIECES {
            return Err(NotSquashed);
        }
        let tok = dec.get(ctx.main());
        if tok == TOKEN_END {
            break;
        }
        if tok == TOKEN_GLUE {
            prev = Prev::Other;
            continue;
        }
        if tok == TOKEN_SPACE {
            out.push(String::from(" "));
            continue;
        }
        if tok >= TOKEN_W0 || tok == TOKEN_SPELL || tok == TOKEN_NUMBER {
            if matches!(prev, Prev::Word | Prev::WantsSpace) {
                out.push(String::from(" "));
            }
            if tok >= TOKEN_W0 {
                let stored = WORDS[tok - TOKEN_W0];
                let case = dec.get(ctx.case());
                out.push(if case == MIXED { get_upbits(&mut dec, stored) } else { apply_case(stored, case) });
            } else if tok == TOKEN_SPELL {
                let case = dec.get(ctx.case());
                let mut low = String::new();
                let mut prev_l = L_END;
                loop {
                    let i = dec.get(SPELLT[prev_l]);
                    if i == L_END {
                        break;
                    }
                    low.push(LETTERS.as_bytes()[i] as char);
                    prev_l = i;
                    if dec.overrun() || low.len() > MAX_PIECES {
                        return Err(NotSquashed);
                    }
                }
                out.push(if case == MIXED { get_upbits(&mut dec, &low) } else { apply_case(&low, case) });
            } else {
                let mut digits = String::new();
                digits.push(char::from(b'0' + dec.get(&DIGIT1) as u8));
                loop {
                    let d = dec.get(&DIGITN);
                    if d == 10 {
                        break;
                    }
                    digits.push(char::from(b'0' + d as u8));
                    if dec.overrun() || digits.len() > MAX_PIECES {
                        return Err(NotSquashed);
                    }
                }
                out.push(digits);
            }
            (prev, ctx) = (Prev::Word, Ctx::Mid);
        } else if tok >= TOKEN_P0 {
            let ch = PUNCT[tok - TOKEN_P0];
            out.push(String::from(ch));
            (prev, ctx) = after_punct(ch, ctx);
        } else {
            let cls = dec.get(&CHAR_CLASS);
            let cp = dec.raw_bits(CHAR_BITS[cls]);
            let Some(ch) = char::from_u32(cp) else {
                return Err(NotSquashed);
            };
            out.push(String::from(ch));
            (prev, ctx) = (Prev::Other, Ctx::Mid);
        }
    }
    Ok(out.concat())
}

/// Squashes text when that makes it shorter, otherwise keeps plain UTF-8.
///
/// Matches Python's `squash.squash`: the squashed form is used only when it
/// reads back exactly and is shorter than the UTF-8 bytes.
///
/// # Examples
///
/// ```
/// use robot_tones::squash::{squash, Packing};
/// let (packing, bytes) = squash("Hello, my name is home server.");
/// assert_eq!(packing, Packing::Squashed);
/// assert_eq!(bytes.len(), 8);
/// let (packing, _) = squash("🤖");
/// assert_eq!(packing, Packing::Plain);
/// ```
pub fn squash(text: &str) -> (Packing, Vec<u8>) {
    let raw = text.as_bytes();
    let packed = pack(text);
    if packed.len() < raw.len() && unpack(&packed).is_ok_and(|t| t == text) {
        return (Packing::Squashed, packed);
    }
    (Packing::Plain, raw.to_vec())
}

/// Turns message bytes back into text.
///
/// # Errors
///
/// Returns [`NotSquashed`] if squashed bytes do not unpack, or plain bytes
/// are not UTF-8.
///
/// # Examples
///
/// ```
/// use robot_tones::squash::{squash, unsquash};
/// let (packing, bytes) = squash("battery low");
/// assert_eq!(unsquash(packing, &bytes).unwrap(), "battery low");
/// ```
///
/// [`NotSquashed`]: crate::squash::NotSquashed
pub fn unsquash(packing: Packing, data: &[u8]) -> Result<String, NotSquashed> {
    match packing {
        Packing::Squashed => unpack(data),
        Packing::Plain => core::str::from_utf8(data).map(String::from).map_err(|_| NotSquashed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_everyday_text() {
        for t in ["", "ok", "I think I'm ready. Are you?", "  two  spaces ", "Mixed CaSe words", "x'", "1234 56"] {
            assert_eq!(unpack(&pack(t)).unwrap(), t, "{t:?}");
        }
    }

    #[test]
    fn round_trips_unusual_characters() {
        let t = "Beep boop 🤖🔊 all systems go ✓ — café";
        assert_eq!(unpack(&pack(t)).unwrap(), t);
    }

    #[test]
    fn rejects_garbage_without_panicking() {
        for seed in 0u32..200 {
            let bytes: Vec<u8> =
                (0..(seed % 9)).map(|i| (seed.wrapping_mul(2654435761).wrapping_add(i * 97) >> 8) as u8).collect();
            let _ = unpack(&bytes);
        }
    }
}
