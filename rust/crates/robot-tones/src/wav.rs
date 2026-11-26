//! Reading and writing WAV files, without `std`.

use alloc::vec::Vec;
use core::fmt;

/// Says why bytes could not be read as a WAV file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavError {
    /// The bytes do not start like a WAV file.
    NotWav,
    /// The file has no format or no audio chunk.
    NoAudio,
    /// The sample format is not PCM 8/16/24/32-bit or float 32/64-bit.
    Unsupported,
}

impl fmt::Display for WavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WavError::NotWav => "not a WAV file",
            WavError::NoAudio => "WAV file has no audio",
            WavError::Unsupported => "WAV sample format not supported",
        })
    }
}

/// Mono samples and their sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    /// Samples per second.
    pub sample_rate: u32,
    /// Samples, each from -1 to 1; channels are averaged into one.
    pub samples: Vec<f32>,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Reads a WAV file (PCM 8/16/24/32-bit or float, any number of channels) as mono.
///
/// Integer samples are divided by their largest positive value, as Python's
/// `robotones.read_wav` does.
///
/// # Errors
///
/// Returns [`WavError`] if the bytes are not a WAV file this can read.
///
/// # Examples
///
/// ```
/// use robot_tones::wav::{read_wav, write_wav};
/// let bytes = write_wav(&[0.0, 0.5, -0.5], 8000);
/// let audio = read_wav(&bytes).unwrap();
/// assert_eq!(audio.sample_rate, 8000);
/// assert_eq!(audio.samples.len(), 3);
/// ```
///
/// [`WavError`]: crate::wav::WavError
pub fn read_wav(bytes: &[u8]) -> Result<Audio, WavError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::NotWav);
    }
    let mut o = 12;
    let mut fmt: Option<(u16, usize, u32, usize)> = None;
    let mut data: Option<(usize, usize)> = None;
    while o + 8 <= bytes.len() {
        let id = &bytes[o..o + 4];
        let size = u32_at(bytes, o + 4) as usize;
        let body = o + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            let mut format = u16_at(bytes, body);
            if format == 0xFFFE && size >= 26 && body + 26 <= bytes.len() {
                format = u16_at(bytes, body + 24);
            }
            fmt = Some((
                format,
                usize::from(u16_at(bytes, body + 2)),
                u32_at(bytes, body + 4),
                usize::from(u16_at(bytes, body + 14)),
            ));
        } else if id == b"data" {
            data = Some((body, size.min(bytes.len() - body)));
        }
        o = body.saturating_add(size).saturating_add(size & 1);
    }
    let (Some((format, channels, sample_rate, bits)), Some((start, len))) = (fmt, data) else {
        return Err(WavError::NoAudio);
    };
    let bps = bits / 8;
    let float = format == 3;
    let supported = channels > 0
        && match (float, bps) {
            (true, 4 | 8) => true,
            (false, 1..=4) => format == 1,
            _ => false,
        };
    if !supported {
        return Err(WavError::Unsupported);
    }
    let frame = bps * channels;
    let n = len / frame;
    let mut samples = Vec::with_capacity(n);
    for i in 0..n {
        let mut acc = 0.0f64;
        for c in 0..channels {
            let p = start + i * frame + c * bps;
            let b = &bytes[p..p + bps];
            acc += match (float, bps) {
                (true, 8) => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
                (true, _) => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                (false, 1) => (f64::from(b[0]) - 128.0) / 128.0,
                (false, 2) => f64::from(i16::from_le_bytes([b[0], b[1]])) / 32767.0,
                (false, 3) => f64::from(i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) / 8388607.0,
                (false, _) => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])) / 2147483647.0,
            };
        }
        samples.push((acc / channels as f64) as f32);
    }
    Ok(Audio { sample_rate, samples })
}

/// Writes mono samples as a 16-bit WAV file.
///
/// Samples are clipped to -1..1 and rounded toward zero, as Python's
/// `robotones.write_wav` does.
///
/// # Examples
///
/// ```
/// let bytes = robot_tones::wav::write_wav(&[0.0; 100], 48000);
/// assert_eq!(bytes.len(), 44 + 200);
/// ```
pub fn write_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let n = samples.len() as u32;
    let mut out = Vec::with_capacity(44 + 2 * samples.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + 2 * n).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(2 * n).to_le_bytes());
    for &s in samples {
        let s = f64::from(s).clamp(-1.0, 1.0);
        out.extend_from_slice(&((s * 32767.0) as i16).to_le_bytes());
    }
    out
}
