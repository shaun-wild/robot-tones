//! The frame: the bits sent after the start whoop.
//!
//! ```text
//! | header (1 or 3 bytes, as nibbles + repair nibbles) | text | CRC-8 or CRC-16 | Reed-Solomon repair bytes |
//! ```
//!
//! The header byte holds the packing flag (squashed or plain) and the length
//! (127 means "two more length bytes follow"). It is guarded by its own tiny
//! repair code on 4-bit pieces. Messages up to 32 bytes get a CRC-8, longer
//! ones a CRC-16; the checksum also covers the voice number and the header.
//! All bits are scrambled before they go out.

use alloc::vec::Vec;
use core::fmt;

use crate::check::{crc16, crc8, scramble};
use crate::rs::{coded_len, Codec, SymbolSize};
use crate::squash::{squash, Packing};
use crate::Voice;

/// Messages up to this many bytes get a CRC-8, longer ones a CRC-16.
pub const SHORT: usize = 32;
/// The longest message, in bytes after squashing.
pub const MAX_LEN: usize = 4095;

/// Says that a message is too long to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong {
    /// Bytes after squashing.
    pub bytes: usize,
}

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "message too long ({} bytes, max {MAX_LEN})", self.bytes)
    }
}

/// The bits of one frame, and how many go to each part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameBits {
    /// Every bit after the start whoop, scrambled, each 0 or 1.
    pub bits: Vec<u8>,
    /// Bits in the guarded header.
    pub header: usize,
    /// Bits of message bytes.
    pub text: usize,
    /// Bits of checksum.
    pub crc: usize,
    /// Bits of Reed-Solomon repair bytes.
    pub repair: usize,
    /// Whether the text was squashed.
    pub packing: Packing,
}

/// Returns the number of header bits for `nbytes` header bytes.
pub fn header_bits(v: Voice, nbytes: usize) -> usize {
    4 * (2 * nbytes + v.header_parity())
}

/// Returns the Reed-Solomon repair bytes used for a message of `n` bytes.
///
/// # Examples
///
/// ```
/// use robot_tones::{frame::fec_for, Voice};
/// assert_eq!(fec_for(Voice::Flash, 8), 2);
/// assert_eq!(fec_for(Voice::Air, 8), 8);
/// assert_eq!(fec_for(Voice::Calm, 2), 12);
/// ```
pub fn fec_for(v: Voice, n: usize) -> usize {
    let fec = v.base_fec();
    if v.grows_repair() {
        return 64.min(fec.max((2 * n).div_ceil(5) + fec - 8));
    }
    if n <= SHORT {
        fec
    } else {
        32.min(fec.max(2 * n.div_ceil(32)))
    }
}

/// Returns how many unclear bytes to treat as lost on each retry: 2, 4, ...
///
/// It always leaves room to fix at least one more wrong byte, so a retry
/// cannot turn random noise into a "message".
pub fn erase_tries(nsym: usize) -> impl Iterator<Item = usize> {
    (2..nsym.saturating_sub(1)).step_by(2)
}

pub(crate) fn header_codec(hpar: usize) -> Codec {
    Codec::new(hpar, SymbolSize::Nibble)
}

fn guard(data: &[u8], hpar: usize) -> Vec<u8> {
    let nib: Vec<u8> = data.iter().flat_map(|b| [b >> 4, b & 15]).collect();
    header_codec(hpar).encode(&nib)
}

pub(crate) fn unguard(nib: &[u8], hpar: usize) -> Option<Vec<u8>> {
    let good = header_codec(hpar).decode(nib, &[]).ok()?;
    Some(good.chunks(2).map(|p| (p[0] << 4) | p[1]).collect())
}

/// Returns the checksum bytes for a message: CRC-8 for short ones, CRC-16 for long.
pub fn checksum(v: Voice, head: &[u8], data: &[u8]) -> Vec<u8> {
    let mut blob = Vec::with_capacity(1 + head.len() + data.len());
    blob.push(v.index());
    blob.extend_from_slice(head);
    blob.extend_from_slice(data);
    if data.len() <= SHORT {
        alloc::vec![crc8(&blob)]
    } else {
        crc16(&blob).to_be_bytes().to_vec()
    }
}

fn push_bits(out: &mut Vec<u8>, values: &[u8], width: u32) {
    for &x in values {
        for k in (0..width).rev() {
            out.push((x >> k) & 1);
        }
    }
}

/// Returns everything sent after the start whoop, as scrambled bits.
///
/// The bits are the same as Python's `fastones.frame_bits` and the web
/// page's `frameBits`.
///
/// # Errors
///
/// Returns [`TooLong`] if the text squashes to more than [`MAX_LEN`] bytes.
///
/// # Examples
///
/// ```
/// use robot_tones::{frame::frame_bits, Voice};
/// let f = frame_bits("Hello, my name is home server.", Voice::Flash).unwrap();
/// assert_eq!(f.text, 64);
/// assert_eq!(f.bits.len(), f.header + f.text + f.crc + f.repair);
/// ```
///
/// [`TooLong`]: crate::frame::TooLong
/// [`MAX_LEN`]: crate::frame::MAX_LEN
pub fn frame_bits(text: &str, v: Voice) -> Result<FrameBits, TooLong> {
    let (packing, data) = squash(text);
    let n = data.len();
    if n > MAX_LEN {
        return Err(TooLong { bytes: n });
    }
    let mut head = alloc::vec![(packing.flag() << 7) | n.min(127) as u8];
    let mut hbits = Vec::new();
    push_bits(&mut hbits, &guard(&head, v.header_parity()), 4);
    if n >= 127 {
        let ext = (n as u16).to_be_bytes();
        push_bits(&mut hbits, &guard(&ext, v.header_parity()), 4);
        head.extend_from_slice(&ext);
    }
    let check = checksum(v, &head, &data);
    let nsym = fec_for(v, n);
    let mut body = data.clone();
    body.extend_from_slice(&check);
    if nsym > 0 {
        body = Codec::new(nsym, SymbolSize::Byte).encode(&body);
    }
    let header = hbits.len();
    let mut bits = hbits;
    push_bits(&mut bits, &body, 8);
    Ok(FrameBits {
        bits: scramble(&bits),
        header,
        text: 8 * n,
        crc: 8 * check.len(),
        repair: 8 * (body.len() - n - check.len()),
        packing,
    })
}

/// Returns the number of slots (chords) needed for `nbits` bits.
pub fn n_slots(nbits: usize, v: Voice) -> usize {
    nbits.div_ceil(v.slot_bits())
}

/// Returns the digits of each slot: one row of [`Voice::chord`] digits per slot.
///
/// [`Voice::chord`]: crate::Voice::chord
pub fn slot_digits(bits: &[u8], v: Voice) -> Vec<Vec<usize>> {
    let mut bits = bits.to_vec();
    while bits.len() % v.slot_bits() != 0 {
        bits.push(0);
    }
    let digits: Vec<usize> =
        bits.chunks(v.bits()).map(|c| c.iter().fold(0, |acc, &b| (acc << 1) | b as usize)).collect();
    digits.chunks(v.chord()).map(|c| c.to_vec()).collect()
}

pub(crate) fn body_len(v: Voice, n: usize) -> (usize, usize, usize) {
    let ncheck = if n <= SHORT { 1 } else { 2 };
    let nsym = fec_for(v, n);
    (ncheck, nsym, coded_len(n + ncheck, nsym))
}
