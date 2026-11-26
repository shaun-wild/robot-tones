//! Turning frames and control signals into samples.

use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::PI;

use crate::frame::{frame_bits, n_slots, slot_digits, TooLong};
use crate::math::{abs, cos, exp, floor, py_round, sin};
use crate::Voice;

/// Seconds of the rising start whoop (1 to 5 kHz) that begins every message.
pub const MARK: f64 = 0.050;
/// Seconds of silence after the start whoop.
pub const MARK_GAP: f64 = 0.010;
/// Seconds of silence before and after a message or control signal.
pub const PAD: f64 = 0.02;
/// Seconds of the raised-cosine fade in and out of every tone.
pub const FADE: f64 = 0.005;
/// Peak level of the output (-1 dBFS).
pub const PEAK: f64 = 0.89;
/// Lowest pitch of the start whoop, in Hz.
pub const F_LO: f64 = 1000.0;
/// Highest pitch of the start whoop, in Hz.
pub const F_HI: f64 = 5000.0;

pub(crate) fn fade(n: usize, fs: f64) -> Vec<f64> {
    let mut w = vec![1.0; n];
    let k = (floor(FADE * fs) as usize).min(n / 2);
    for i in 0..k {
        let r = 0.5 - 0.5 * cos(PI * i as f64 / k as f64);
        w[i] = r;
        w[n - 1 - i] = r;
    }
    w
}

pub(crate) fn envelope(v: Voice, t: &[f64], fs: f64) -> Vec<f64> {
    let mut w = fade(t.len(), fs);
    if v.is_bell() {
        for (wi, &ti) in w.iter_mut().zip(t) {
            *wi = *wi * exp(-ti / (v.tone() / 3.0)) * (ti / 0.002).min(1.0);
        }
    }
    w
}

pub(crate) fn hanning(n: usize) -> Vec<f64> {
    if n == 1 {
        return vec![1.0];
    }
    (0..n).map(|i| 0.5 - 0.5 * cos(2.0 * PI * i as f64 / (n - 1) as f64)).collect()
}

fn chirp_phase(t: f64, up: bool, dur: f64) -> f64 {
    let (f0, f1) = if up { (F_LO, F_HI) } else { (F_HI, F_LO) };
    2.0 * PI * (f0 * t + (f1 - f0) / (2.0 * dur) * t * t)
}

fn chirp_wave(fs: f64, dur: f64) -> Vec<f64> {
    let n = floor(dur * fs) as usize;
    let w = fade(n, fs);
    (0..n).map(|i| sin(chirp_phase(i as f64 / fs, true, dur)) * w[i]).collect()
}

/// The start whoop as heard `speed` times too fast, as (real, imaginary) parts.
pub(crate) fn chirp_template(fs: f64, speed: f64, dur: f64) -> (Vec<f64>, Vec<f64>) {
    let n = floor(dur / speed * fs) as usize;
    let w = fade(n, fs);
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    for i in 0..n {
        let ph = chirp_phase(i as f64 / fs * speed, true, dur);
        re[i] = cos(ph) * w[i];
        im[i] = sin(ph) * w[i];
    }
    (re, im)
}

/// Returns 1 if a tone at `freq` can be played at sample rate `fs`, else 0.
///
/// As Python's `_harmonic_amps`: tones at or above 0.45 times the sample
/// rate are left out rather than aliased.
pub(crate) fn tone_gain(freq: f64, fs: f64) -> f64 {
    if freq < 0.45 * fs {
        1.0
    } else {
        0.0
    }
}

fn normalize(x: &[f64]) -> Vec<f32> {
    let peak = x.iter().fold(0.0f64, |m, &s| m.max(abs(s)));
    let peak = if peak > 0.0 { peak } else { 1.0 };
    x.iter().map(|&s| (PEAK * s / peak) as f32).collect()
}

/// Turns text into samples at sample rate `fs`, in voice `v`.
///
/// The samples match Python's `fastones.encode` to within float rounding
/// (well under one 16-bit step).
///
/// # Errors
///
/// Returns [`TooLong`] if the text squashes to more than 4095 bytes.
///
/// # Examples
///
/// ```
/// use robot_tones::{encode, Voice};
/// let samples = encode("Hello robot", Voice::Air, 48000).unwrap();
/// assert!(samples.len() > 48000 / 2);
/// assert!(samples.iter().all(|s| s.abs() <= 0.89));
/// ```
///
/// [`TooLong`]: crate::frame::TooLong
pub fn encode(text: &str, v: Voice, fs: u32) -> Result<Vec<f32>, TooLong> {
    let frame = frame_bits(text, v)?;
    Ok(encode_bits(&frame.bits, v, fs))
}

/// Turns frame bits (as made by [`frame_bits`]) into samples.
///
/// [`frame_bits`]: crate::frame::frame_bits
pub fn encode_bits(bits: &[u8], v: Voice, fs: u32) -> Vec<f32> {
    let fs = f64::from(fs);
    let slots = slot_digits(bits, v);
    let n = py_round(v.tone() * fs) as usize;
    let t: Vec<f64> = (0..n).map(|j| j as f64 / fs).collect();
    let env = envelope(v, &t, fs);
    let nt = v.tone_count();
    let offset: Vec<f64> = (0..nt).map(|k| PI * (k * k) as f64 / nt as f64).collect();
    let gain: Vec<f64> = (0..nt).map(|k| tone_gain(v.freq(k), fs)).collect();
    let gap_n = py_round(v.slot() * fs) as usize - n;
    let pad_n = floor(PAD * fs) as usize;
    let mark = chirp_wave(fs, MARK);
    let mark_gap_n = py_round(MARK_GAP * fs) as usize;
    let total = 2 * pad_n + mark.len() + mark_gap_n + slots.len() * (n + gap_n);
    let mut x = vec![0.0f64; total];
    let mut pos = pad_n;
    for (i, &m) in mark.iter().enumerate() {
        x[pos + i] = 0.6 * m;
    }
    pos += mark.len() + mark_gap_n;
    let mut w = vec![0.0f64; n];
    for (s, row) in slots.iter().enumerate() {
        w.iter_mut().for_each(|x| *x = 0.0);
        let set = s % v.hop();
        for (band, &digit) in row.iter().enumerate() {
            let idx = v.tone_index(set, digit, band);
            let f = v.freq(idx);
            for (j, wj) in w.iter_mut().enumerate() {
                *wj += gain[idx] * sin(2.0 * PI * (t[j] * f) + offset[idx]);
            }
        }
        let m = w.iter().fold(1e-9f64, |m, &s| m.max(abs(s)));
        for j in 0..n {
            x[pos + j] = env[j] * w[j] / m;
        }
        pos += n + gap_n;
    }
    normalize(&x)
}

/// Returns the length in seconds of `text` sent in voice `v`.
///
/// # Errors
///
/// Returns [`TooLong`] if the text squashes to more than 4095 bytes.
///
/// # Examples
///
/// ```
/// use robot_tones::{duration, Voice};
/// let d = duration("Hello, my name is home server.", Voice::Air).unwrap();
/// assert!((d - 1.30).abs() < 0.01);
/// ```
///
/// [`TooLong`]: crate::frame::TooLong
pub fn duration(text: &str, v: Voice) -> Result<f64, TooLong> {
    let frame = frame_bits(text, v)?;
    Ok(2.0 * PAD + MARK + MARK_GAP + n_slots(frame.bits.len(), v) as f64 * v.slot())
}

/// A short handshake signal.
///
/// # Examples
///
/// ```
/// use robot_tones::Control;
/// assert_eq!(Control::from_name("ack"), Some(Control::Ack));
/// assert_eq!(Control::Nack.meaning(), "say again, slower");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    /// "Got it": one slow falling whoop, 5 to 1 kHz in 0.3 s.
    Ack,
    /// "Say again, slower": two quicker falling whoops, 0.15 s each.
    Nack,
}

/// One falling sweep of a control signal: (start s, length s, from Hz, to Hz).
type Sweep = (f64, f64, f64, f64);

const ACK_SWEEPS: [Sweep; 1] = [(0.0, 0.30, 5000.0, 1000.0)];
const NACK_SWEEPS: [Sweep; 2] = [(0.0, 0.15, 5000.0, 1000.0), (0.15, 0.15, 5000.0, 1000.0)];

impl Control {
    /// Both control signals, in the order the listener tries them.
    pub const ALL: [Control; 2] = [Control::Ack, Control::Nack];

    /// Returns "ack" or "nack".
    pub fn name(self) -> &'static str {
        match self {
            Control::Ack => "ack",
            Control::Nack => "nack",
        }
    }

    /// Returns what the signal means in plain words.
    pub fn meaning(self) -> &'static str {
        match self {
            Control::Ack => "got it",
            Control::Nack => "say again, slower",
        }
    }

    /// Returns the signal called `name` ("ack" or "nack").
    pub fn from_name(name: &str) -> Option<Control> {
        Control::ALL.into_iter().find(|c| c.name() == name)
    }

    fn sweeps(self) -> &'static [Sweep] {
        match self {
            Control::Ack => &ACK_SWEEPS,
            Control::Nack => &NACK_SWEEPS,
        }
    }

    fn length(self) -> f64 {
        self.sweeps().iter().fold(0.0f64, |m, s| m.max(s.0 + s.1))
    }

    /// Returns the length in seconds of the encoded signal, silences included.
    pub fn duration(self) -> f64 {
        2.0 * PAD + self.length()
    }

    /// The sweeps as heard `speed` times too fast: real part, and the
    /// imaginary part too when `analytic` is set.
    pub(crate) fn wave(self, fs: f64, speed: f64, analytic: bool) -> (Vec<f64>, Vec<f64>) {
        let n = floor(self.length() / speed * fs) as usize;
        let mut re = vec![0.0; n];
        let mut im = if analytic { vec![0.0; n] } else { Vec::new() };
        for &(s, d, f0, f1) in self.sweeps() {
            let i0 = floor(s / speed * fs) as usize;
            let m = floor(d / speed * fs) as usize;
            let w = fade(m, fs);
            for i in 0..m.min(n.saturating_sub(i0)) {
                let t = i as f64 / fs * speed;
                let ph = 2.0 * PI * (f0 * t + (f1 - f0) / (2.0 * d) * t * t);
                if analytic {
                    re[i0 + i] += w[i] * cos(ph);
                    im[i0 + i] += w[i] * sin(ph);
                } else {
                    re[i0 + i] += w[i] * sin(ph);
                }
            }
        }
        (re, im)
    }

    /// Returns the signal as samples at sample rate `fs`, with the same short silences as a message.
    ///
    /// # Examples
    ///
    /// ```
    /// use robot_tones::Control;
    /// let x = Control::Ack.encode(48000);
    /// assert_eq!(x.len(), 960 + 14400 + 960);
    /// ```
    pub fn encode(self, fs: u32) -> Vec<f32> {
        let fs = f64::from(fs);
        let (wave, _) = self.wave(fs, 1.0, false);
        let pad_n = floor(PAD * fs) as usize;
        let mut x = vec![0.0; pad_n];
        x.extend(wave);
        x.resize(x.len() + pad_n, 0.0);
        normalize(&x)
    }
}

impl core::fmt::Display for Control {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.name())
    }
}
