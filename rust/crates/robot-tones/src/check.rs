//! Checksums and the bit scrambler.

use alloc::vec::Vec;

/// Returns the CRC-8 of `data` (polynomial 0x07, starting from 0xFF).
///
/// Starting from 0xFF makes all-zero data fail the check.
///
/// # Examples
///
/// ```
/// assert_eq!(robot_tones::check::crc8(b"123456789"), 0xFB);
/// ```
pub fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0xFFu8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

/// Returns the CRC-16/CCITT-FALSE of `data`.
///
/// # Examples
///
/// ```
/// assert_eq!(robot_tones::check::crc16(b"123456789"), 0x29B1);
/// ```
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// Mixes bits with a fixed pseudo-random pattern (PRBS-9).
///
/// Silence or a stuck tone then reads as random bits, which the checks
/// reject. Scrambling twice gives back the original bits. Each input value
/// must be 0 or 1.
///
/// # Examples
///
/// ```
/// use robot_tones::check::scramble;
/// let bits = vec![1, 0, 1, 1, 0, 0, 1];
/// assert_eq!(scramble(&scramble(&bits)), bits);
/// ```
pub fn scramble(bits: &[u8]) -> Vec<u8> {
    let mut reg: u16 = 0x1FF;
    bits.iter()
        .map(|&b| {
            let fb = ((reg >> 8) ^ (reg >> 4)) & 1;
            reg = ((reg << 1) | fb) & 0x1FF;
            b ^ fb as u8
        })
        .collect()
}
