//! The streaming listener: push blocks of samples in, get messages and
//! control signals out.
//!
//! It works like a doorbell camera that only records when someone walks up.
//! All the time it does one cheap job: it band-passes the sound, thins it to
//! about 12 kHz, and looks for the 50 ms start whoop, one new block at a
//! time, with an FFT matched filter at 7 speeds (97% to 103%). Every voice
//! starts with the same whoop. Only when it finds one does it read tones: it
//! ranks the voices by how clearly their tones stand out, reads the header in
//! each, best first, and then the whole message. It never goes back over old
//! audio. The same thinned stream is searched for the "got it" and "say
//! again, slower" signals.
//!
//! This is a step-by-step port of the web page's `Listener` (`codec.js`),
//! which reads what Python's `fastones.decode` reads. Two fixes were found
//! while porting it (and are now in the web page too):
//!
//! - Stretches of digital silence are not scored for whoops or control
//!   signals. There the score is rounding noise divided by almost nothing,
//!   which the web page can mistake for "say again, slower".
//! - When the best-ranked voice fails, the other voices' headers (which
//!   noise can pass by chance, claiming a long message) get at most one more
//!   second of audio. Otherwise "say again, slower" could wait for audio that
//!   never comes, and the sender would hear silence instead.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::f64::consts::PI;
use core::fmt;

use crate::check::scramble;
use crate::fft::{Direction, Fft, Spectrum};
use crate::frame::{body_len, checksum, erase_tries, header_bits, n_slots, unguard, MAX_LEN};
use crate::math::{ceil, cos, floor, py_round, round_i64, sqrt};
use crate::rs::{Codec, SymbolSize};
use crate::sound::{chirp_template, envelope, hanning, tone_gain, Control, MARK, MARK_GAP};
use crate::squash::{unsquash, Packing};
use crate::Voice;

/// Start-whoop match needed to count as a whoop (pure noise stays under about 0.18).
pub const WHOOP_THRESHOLD: f64 = 0.25;
/// Control-signal match needed (noise and messages stay under about 0.10).
pub const CONTROL_THRESHOLD: f64 = 0.13;
/// Mean square below which a window counts as digital silence (an RMS of a
/// third of one 16-bit step); such windows are not scored. The window energy
/// comes from a running sum, so after loud sound in the same block a
/// near-silent window reads as exactly 0, and FFT rounding noise divided by
/// the tiny guard then scored up to 0.56. Python sums each window directly.
const SILENCE: f64 = 1e-10;
const WHOOP_SPEEDS: [f64; 7] = [0.97, 0.98, 0.99, 1.0, 1.01, 1.02, 1.03];

/// Why a message could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// No voice's header passed its repair check.
    HeaderUnreadable,
    /// Reed-Solomon could not repair the message.
    TooManyErrors,
    /// The repaired message failed its checksum.
    ChecksumMismatch,
    /// The bytes passed every check but are not text.
    NotValidText,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ReadError::HeaderUnreadable => "header unreadable",
            ReadError::TooManyErrors => "too many errors to fix",
            ReadError::ChecksumMismatch => "checksum mismatch",
            ReadError::NotValidText => "not valid text",
        })
    }
}

/// A message the listener read.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// The text.
    pub text: String,
    /// The voice it came in.
    pub voice: Voice,
    /// Message bytes, after squashing.
    pub length: usize,
    /// Whether the text was squashed.
    pub packing: Packing,
    /// Reed-Solomon repair bytes it carried.
    pub fec: usize,
    /// Playback speed the listener measured (1.0 = exact).
    pub speed: f64,
    /// Bytes the repair code fixed.
    pub bytes_fixed: usize,
    /// Seconds from the first sample to the start whoop.
    pub start: f64,
    /// How well the start whoop matched (0 to 1).
    pub whoop: f64,
}

/// A control signal the listener heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeardControl {
    /// Which signal.
    pub kind: Control,
    /// Seconds from the first sample to its start.
    pub start: f64,
    /// How well it matched (0 to 1).
    pub score: f64,
}

/// Something the listener noticed.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A start whoop: a message may follow.
    Whoop {
        /// Seconds from the first sample.
        start: f64,
        /// How well it matched (0 to 1).
        score: f64,
        /// Playback speed the whoop suggests.
        speed: f64,
    },
    /// A message, read and checked.
    Message(Message),
    /// A start whoop whose message could not be read.
    Failed {
        /// Seconds from the first sample to the whoop.
        start: f64,
        /// Why it failed.
        error: ReadError,
    },
    /// A "got it" or "say again, slower" signal.
    Control(HeardControl),
}

impl Event {
    /// Returns the seconds from the first sample to the start of what was heard.
    pub fn start(&self) -> f64 {
        match self {
            Event::Whoop { start, .. } | Event::Failed { start, .. } => *start,
            Event::Message(m) => m.start,
            Event::Control(c) => c.start,
        }
    }
}

/// Whether the listener also searches for control signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Controls {
    /// Search for "got it" and "say again, slower" (costs most of the listening work).
    Listen,
    /// Only read messages.
    Ignore,
}

/// Settings for a [`Listener`].
///
/// # Examples
///
/// ```
/// use robot_tones::{Controls, Listener, ListenerConfig, Voice};
/// let config = ListenerConfig::default().voices(&Voice::WEB).controls(Controls::Ignore);
/// let listener = Listener::with_config(44100, config);
/// assert_eq!(listener.sample_rate(), 44100);
/// ```
///
/// [`Listener`]: crate::Listener
#[derive(Debug, Clone)]
pub struct ListenerConfig {
    voices: Vec<Voice>,
    controls: Controls,
    threshold: f64,
    keep_seconds: f64,
}

impl Default for ListenerConfig {
    fn default() -> Self {
        ListenerConfig {
            voices: Voice::ALL.to_vec(),
            controls: Controls::Listen,
            threshold: WHOOP_THRESHOLD,
            keep_seconds: 1.5,
        }
    }
}

impl ListenerConfig {
    /// Sets the voices to listen for (default: every voice).
    ///
    /// # Panics
    ///
    /// Panics if `voices` is empty.
    pub fn voices(mut self, voices: &[Voice]) -> Self {
        assert!(!voices.is_empty(), "listen for at least one voice");
        self.voices = voices.to_vec();
        self
    }

    /// Sets whether to search for control signals (default: yes).
    pub fn controls(mut self, controls: Controls) -> Self {
        self.controls = controls;
        self
    }

    /// Sets the start-whoop match needed (default [`WHOOP_THRESHOLD`]).
    ///
    /// [`WHOOP_THRESHOLD`]: crate::listen::WHOOP_THRESHOLD
    pub fn threshold(mut self, threshold: f64) -> Self {
        self.threshold = threshold;
        self
    }
}

struct Tape {
    a: Vec<f32>,
    base: i64,
}

impl Tape {
    fn new() -> Self {
        Tape { a: Vec::new(), base: 0 }
    }

    fn end(&self) -> i64 {
        self.base + self.a.len() as i64
    }

    fn push(&mut self, x: &[f32]) {
        self.a.extend_from_slice(x);
    }

    fn trim(&mut self, from: i64) {
        let d = from - self.base;
        if d <= 0 {
            return;
        }
        let d = (d as usize).min(self.a.len());
        self.a.drain(..d);
        self.base += d as i64;
    }

    fn at(&self, i: i64) -> f64 {
        let k = i - self.base;
        if k >= 0 && (k as usize) < self.a.len() {
            f64::from(self.a[k as usize])
        } else {
            0.0
        }
    }

    fn read(&self, i0: i64, out: &mut [f64]) {
        for (j, o) in out.iter_mut().enumerate() {
            *o = self.at(i0 + j as i64);
        }
    }
}

fn energies(src: &Tape, fs: f64, start: i64, speed: f64, v: Voice, first: usize, count: usize) -> Vec<f64> {
    let n = py_round(v.tone() / speed * fs) as usize;
    let win = if v.is_bell() {
        let tt: Vec<f64> = (0..n).map(|j| j as f64 / fs * speed).collect();
        envelope(v, &tt, fs)
    } else {
        hanning(n)
    };
    let (d, c) = (v.digits(), v.chord());
    let nt = d * c;
    let coef: Vec<f64> = (0..v.tone_count()).map(|t| 2.0 * cos(2.0 * PI * v.freq(t) * speed / fs)).collect();
    let gain: Vec<f64> = (0..v.tone_count()).map(|t| tone_gain(v.freq(t), fs)).collect();
    let mut seg = vec![0.0; n];
    let mut e = vec![0.0; count * nt];
    let mut tones = vec![0usize; nt];
    for k in 0..count {
        let s0 = round_i64(start as f64 + (MARK + MARK_GAP + (first + k) as f64 * v.slot()) / speed * fs);
        src.read(s0, &mut seg);
        for (s, w) in seg.iter_mut().zip(&win) {
            *s *= w;
        }
        let set = (first + k) % v.hop();
        for (slot, idx) in tones.iter_mut().enumerate() {
            *idx = v.tone_index(set, slot / c, slot % c);
        }
        for group in (0..nt).step_by(4) {
            let m = (nt - group).min(4);
            let mut cf = [0.0f64; 4];
            for (g, cfg) in cf.iter_mut().enumerate().take(m) {
                *cfg = coef[tones[group + g]];
            }
            let (mut s1, mut s2) = ([0.0f64; 4], [0.0f64; 4]);
            for &x in &seg {
                for g in 0..4 {
                    let s = x + cf[g] * s1[g] - s2[g];
                    s2[g] = s1[g];
                    s1[g] = s;
                }
            }
            for g in 0..m {
                let idx = tones[group + g];
                e[k * nt + group + g] = gain[idx] * gain[idx] * (s1[g] * s1[g] + s2[g] * s2[g] - cf[g] * s1[g] * s2[g]);
            }
        }
    }
    e
}

fn clarity(e: &[f64], v: Voice) -> f64 {
    let (d, c) = (v.digits(), v.chord());
    let nt = d * c;
    let count = e.len() / nt;
    let mut sum = 0.0;
    for k in 0..count {
        for b in 0..c {
            let (mut mx, mut tot) = (0.0f64, 0.0f64);
            for dg in 0..d {
                let x = e[k * nt + dg * c + b];
                if x > mx {
                    mx = x;
                }
                tot += x;
            }
            sum += mx / (tot + 1e-30);
        }
    }
    sum / (count * c) as f64
}

#[derive(Clone, Copy)]
struct SpeedSearch {
    span: f64,
    step: f64,
}

const WIDE: SpeedSearch = SpeedSearch { span: 0.006, step: 0.001 };
const FINE: SpeedSearch = SpeedSearch { span: 0.0015, step: 0.00025 };

fn best_speed(src: &Tape, fs: f64, start: i64, s0: f64, v: Voice, count: usize, search: SpeedSearch) -> (f64, f64) {
    let SpeedSearch { span, step } = search;
    let mut best = (-1.0, s0);
    let steps = ceil((2.0 * span + 1e-9) / step) as usize;
    for i in 0..steps {
        let s = s0 + (-span + i as f64 * step);
        let c = clarity(&energies(src, fs, start, s, v, 0, count), v);
        if c > best.0 {
            best = (c, s);
        }
    }
    best
}

fn unclear_first(e: &[f64], v: Voice, pos: usize, nbytes: usize) -> Vec<usize> {
    let (d, c) = (v.digits(), v.chord());
    let nt = d * c;
    let count = e.len() / nt;
    let mut sc = Vec::with_capacity(count * c);
    for k in 0..count {
        for b in 0..c {
            let (mut m1, mut m2) = (0.0f64, 0.0f64);
            for dg in 0..d {
                let x = e[k * nt + dg * c + b];
                if x > m1 {
                    m2 = m1;
                    m1 = x;
                } else if x > m2 {
                    m2 = x;
                }
            }
            sc.push(m1 / (m2 + 1e-30));
        }
    }
    let bits = v.bits();
    let clear: Vec<f64> = (0..nbytes)
        .map(|i| {
            let lo = (pos + 8 * i) / bits;
            let hi = (pos + 8 * i + 7) / bits;
            sc[lo..=hi].iter().fold(f64::INFINITY, |m, &x| m.min(x))
        })
        .collect();
    let mut order: Vec<usize> = (0..nbytes).collect();
    order.sort_by(|&a, &b| clear[a].partial_cmp(&clear[b]).unwrap_or(Ordering::Equal).then(a.cmp(&b)));
    order
}

fn bits_from(e: &[f64], v: Voice) -> Vec<u8> {
    let (d, c) = (v.digits(), v.chord());
    let nt = d * c;
    let count = e.len() / nt;
    let mut bits = Vec::with_capacity(count * c * v.bits());
    for k in 0..count {
        for b in 0..c {
            let (mut bd, mut bx) = (0usize, -1.0f64);
            for dg in 0..d {
                let x = e[k * nt + dg * c + b];
                if x > bx {
                    bx = x;
                    bd = dg;
                }
            }
            for q in (0..v.bits()).rev() {
                bits.push(((bd >> q) & 1) as u8);
            }
        }
    }
    scramble(&bits)
}

fn to_bytes(bits: &[u8]) -> Vec<u8> {
    bits.chunks_exact(8).map(|c| c.iter().fold(0u8, |acc, &b| (acc << 1) | b)).collect()
}

fn nibbles(bits: &[u8]) -> Vec<u8> {
    bits.chunks(4).map(|c| c.iter().fold(0u8, |acc, &b| (acc << 1) | b)).collect()
}

fn probe_slots(v: Voice) -> usize {
    n_slots(header_bits(v, 1) + header_bits(v, 2), v)
}

#[derive(Clone)]
struct Header {
    speed: f64,
    packing: Packing,
    n: usize,
    head: Vec<u8>,
    pos: usize,
    ncheck: usize,
    nsym: usize,
    nbody: usize,
    total: usize,
}

fn read_header(src: &Tape, fs: f64, start: i64, speed: f64, v: Voice) -> Result<Header, ReadError> {
    let probe = probe_slots(v);
    let (h1, h2) = (header_bits(v, 1), header_bits(v, 2));
    let sp = best_speed(src, fs, start, speed, v, probe, WIDE).1;
    let bits = bits_from(&energies(src, fs, start, sp, v, 0, probe), v);
    let mut head = unguard(&nibbles(&bits[..h1]), v.header_parity()).ok_or(ReadError::HeaderUnreadable)?;
    let packing = if head[0] >> 7 == 1 { Packing::Squashed } else { Packing::Plain };
    let mut n = usize::from(head[0] & 127);
    let mut pos = h1;
    if n == 127 {
        let ext = unguard(&nibbles(&bits[h1..h1 + h2]), v.header_parity()).ok_or(ReadError::HeaderUnreadable)?;
        n = (usize::from(ext[0]) << 8) | usize::from(ext[1]);
        head.extend_from_slice(&ext);
        pos = h1 + h2;
        if !(127..=MAX_LEN).contains(&n) {
            return Err(ReadError::HeaderUnreadable);
        }
    }
    let (ncheck, nsym, nbody) = body_len(v, n);
    Ok(Header { speed: sp, packing, n, head, pos, ncheck, nsym, nbody, total: n_slots(pos + 8 * nbody, v) })
}

struct BodyRead {
    speed: f64,
    outcome: Result<(String, usize), ReadError>,
}

fn read_body(src: &Tape, fs: f64, start: i64, h: &Header, v: Voice) -> BodyRead {
    let mut sp = h.speed;
    if h.total > 4 {
        sp = best_speed(src, fs, start, sp, v, h.total, FINE).1;
    }
    let e = energies(src, fs, start, sp, v, 0, h.total);
    let bits = bits_from(&e, v);
    let raw = to_bytes(&bits[h.pos..h.pos + 8 * h.nbody]);
    if h.nsym == 0 {
        return BodyRead { speed: sp, outcome: finish(v, h, &raw, 0) };
    }
    let mut tries: Vec<Vec<usize>> = vec![Vec::new()];
    if v.retries_lost_bytes() {
        let order = unclear_first(&e, v, h.pos, h.nbody);
        for k in erase_tries(h.nsym) {
            let mut lost = order[..k].to_vec();
            lost.sort_unstable();
            tries.push(lost);
        }
    }
    let rs = Codec::new(h.nsym, SymbolSize::Byte);
    let mut outcome = Err(ReadError::TooManyErrors);
    for lost in &tries {
        let Ok(dec) = rs.decode(&raw, lost) else { continue };
        let fixed = raw.iter().zip(rs.encode(&dec)).filter(|(a, b)| **a != *b).count();
        let got = finish(v, h, &dec, fixed);
        if got.is_ok() {
            return BodyRead { speed: sp, outcome: got };
        }
        outcome = got;
    }
    BodyRead { speed: sp, outcome }
}

fn finish(v: Voice, h: &Header, body: &[u8], fixed: usize) -> Result<(String, usize), ReadError> {
    let data = &body[..h.n];
    let check = &body[h.n..h.n + h.ncheck];
    if checksum(v, &h.head, data) != check {
        return Err(ReadError::ChecksumMismatch);
    }
    let text = unsquash(h.packing, data).map_err(|_| ReadError::NotValidText)?;
    Ok((text, fixed))
}

fn need_end(fs: f64, start: i64, speed: f64, v: Voice, slots: usize) -> i64 {
    ceil(start as f64 + (MARK + MARK_GAP + slots as f64 * v.slot()) / (speed - 0.007) * fs) as i64 + 4
}

struct Candidate {
    voice: Voice,
    header: Header,
    tried: bool,
}

struct Pending {
    start: i64,
    speed: f64,
    rho: f64,
    cands: Option<Vec<Candidate>>,
    done: bool,
    first_err: Option<ReadError>,
    best_failed_end: Option<i64>,
}

type Template = (Vec<f64>, Vec<f64>);

#[derive(Clone, Copy)]
struct Peak {
    i: i64,
    rho: f64,
    which: usize,
}

struct Matcher {
    fft: Fft,
    n: usize,
    hop: usize,
    templates: Vec<(usize, Spectrum)>,
    at: i64,
    window: i64,
    cand: Option<Peak>,
    re: Vec<f64>,
    im: Vec<f64>,
    cre: Vec<f64>,
    cim: Vec<f64>,
    pre: Vec<f64>,
    best: Vec<f64>,
    best_which: Vec<usize>,
}

impl Matcher {
    fn new(templates: Vec<(usize, Template)>, min_size: impl Fn(usize) -> usize, window: i64) -> Self {
        let longest = templates.iter().map(|(_, t)| t.0.len()).max().unwrap_or(1);
        let mut n = 1;
        while n < min_size(longest) {
            n <<= 1;
        }
        let fft = Fft::new(n);
        let templates = templates.into_iter().map(|(k, (re, im))| (k, Spectrum::of_template(&fft, &re, &im))).collect();
        let hop = n - longest + 1;
        Matcher {
            fft,
            n,
            hop,
            templates,
            at: 0,
            window,
            cand: None,
            re: vec![0.0; n],
            im: vec![0.0; n],
            cre: vec![0.0; n],
            cim: vec![0.0; n],
            pre: vec![0.0; n + 1],
            best: vec![0.0; hop],
            best_which: vec![0; hop],
        }
    }

    fn ready(&self, y: &Tape, is_final: bool) -> bool {
        self.at + self.n as i64 <= y.end() || (is_final && self.at < y.end())
    }

    fn block(&mut self, y: &Tape) {
        let (n, b) = (self.n, self.at);
        self.pre[0] = 0.0;
        for j in 0..n {
            let s = y.at(b + j as i64);
            self.re[j] = s;
            self.im[j] = 0.0;
            self.pre[j + 1] = self.pre[j] + s * s;
        }
        self.fft.run(&mut self.re, &mut self.im, Direction::Forward);
        self.best.iter_mut().for_each(|x| *x = 0.0);
        self.best_which.iter_mut().for_each(|x| *x = 0);
        for (which, t) in &self.templates {
            for j in 0..n {
                self.cre[j] = self.re[j] * t.re[j] + self.im[j] * t.im[j];
                self.cim[j] = self.im[j] * t.re[j] - self.re[j] * t.im[j];
            }
            self.fft.run(&mut self.cre, &mut self.cim, Direction::Inverse);
            let floor = SILENCE * t.len as f64;
            for j in 0..self.hop {
                let ey = self.pre[j + t.len] - self.pre[j];
                if ey <= floor {
                    continue;
                }
                let rho = sqrt((self.cre[j] * self.cre[j] + self.cim[j] * self.cim[j]) / (ey * t.energy + 1e-20));
                if rho > self.best[j] {
                    self.best[j] = rho;
                    self.best_which[j] = *which;
                }
            }
        }
    }
}

/// The streaming listener.
///
/// Push blocks of samples in with [`push`]; it returns what it heard. Call
/// [`flush`] at the end of a recording to read whatever is left. It works at
/// any sample rate (44.1 or 48 kHz are typical), so nothing needs resampling.
///
/// # Examples
///
/// ```
/// use robot_tones::{encode, Event, Listener, Voice};
/// let fs = 48000;
/// let sound = encode("Hello robot", Voice::Air, fs).unwrap();
/// let mut listener = Listener::new(fs);
/// let mut heard = Vec::new();
/// for block in sound.chunks(1024) {
///     heard.extend(listener.push(block));
/// }
/// heard.extend(listener.flush());
/// let texts: Vec<_> = heard.iter().filter_map(|e| match e {
///     Event::Message(m) => Some(m.text.as_str()),
///     _ => None,
/// }).collect();
/// assert_eq!(texts, ["Hello robot"]);
/// ```
///
/// [`push`]: crate::Listener::push
/// [`flush`]: crate::Listener::flush
pub struct Listener {
    fs: f64,
    fs_hz: u32,
    voices: Vec<Voice>,
    threshold: f64,
    keep: i64,
    x: Tape,
    q: i64,
    d: i64,
    taps: Vec<f64>,
    next_m: i64,
    y: Tape,
    whoop: Matcher,
    controls: Option<Matcher>,
    pending: Vec<Pending>,
    busy_until: i64,
    fallback_wait: i64,
    level: f32,
    events: Vec<Event>,
}

impl Listener {
    /// Creates a listener for sound at `fs` samples per second, with default settings.
    pub fn new(fs: u32) -> Self {
        Listener::with_config(fs, ListenerConfig::default())
    }

    /// Creates a listener with the given settings.
    ///
    /// # Panics
    ///
    /// Panics if `fs` is zero.
    pub fn with_config(fs: u32, config: ListenerConfig) -> Self {
        assert!(fs > 0, "sample rate must be above zero");
        let fs_hz = fs;
        let fs = f64::from(fs);
        let q = ((fs / 12000.0) as i64).max(1);
        let fsd = fs / q as f64;
        let k = 2 * (floor(1.35 * fs / 1000.0) as i64) + 1;
        let d = (k - 1) / 2;
        let lo = 700.0 / fs;
        let hi = 5600.0f64.min(0.47 * fsd) / fs;
        let taps = (0..k)
            .map(|i| {
                let m = (i - d) as f64;
                let sinc = |fc: f64| if m == 0.0 { 2.0 * fc } else { crate::math::sin(2.0 * PI * fc * m) / (PI * m) };
                (sinc(hi) - sinc(lo)) * (0.54 - 0.46 * cos(2.0 * PI * i as f64 / (k - 1) as f64))
            })
            .collect();
        let whoop_templates =
            WHOOP_SPEEDS.iter().enumerate().map(|(i, &s)| (i, chirp_template(fsd, s, MARK))).collect();
        let whoop = Matcher::new(whoop_templates, |l| 3 * l, round_i64(MARK * fsd));
        let controls = match config.controls {
            Controls::Ignore => None,
            Controls::Listen => {
                let mut templates = Vec::new();
                for (ki, kind) in Control::ALL.into_iter().enumerate() {
                    for cs in 0..=20 {
                        let sp = 0.975 + 0.0025 * cs as f64;
                        templates.push((ki, kind.wave(fsd, sp, true)));
                    }
                }
                Some(Matcher::new(templates, |l| 2 * l, round_i64(0.35 * fsd)))
            }
        };
        Listener {
            fs,
            fs_hz,
            voices: config.voices,
            threshold: config.threshold,
            keep: ceil(config.keep_seconds * fs) as i64,
            x: Tape::new(),
            q,
            d,
            taps,
            next_m: 0,
            y: Tape::new(),
            whoop,
            controls,
            pending: Vec::new(),
            busy_until: -1,
            fallback_wait: fs as i64,
            level: 0.0,
            events: Vec::new(),
        }
    }

    /// Returns the sample rate the listener was made for.
    pub fn sample_rate(&self) -> u32 {
        self.fs_hz
    }

    /// Returns the loudest sample in the last block pushed (for a level meter).
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Feeds a block of samples in; returns what was heard in it, in time order.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Event> {
        if samples.is_empty() {
            return Vec::new();
        }
        self.level = samples.iter().fold(0.0f32, |m, &s| m.max(if s < 0.0 { -s } else { s }));
        self.trim();
        self.x.push(samples);
        self.thin(false);
        self.blocks(false);
        self.scan_controls(false);
        self.work(false);
        self.take_events()
    }

    fn take_events(&mut self) -> Vec<Event> {
        let mut events = core::mem::take(&mut self.events);
        events.sort_by(|a, b| a.start().total_cmp(&b.start()));
        events
    }

    /// Ends the recording: reads whatever is left, padding with silence.
    pub fn flush(&mut self) -> Vec<Event> {
        self.thin(true);
        self.blocks(true);
        if let Some(c) = self.whoop.cand.take() {
            self.found(c);
        }
        self.scan_controls(true);
        self.work(true);
        self.take_events()
    }

    fn thin(&mut self, is_final: bool) {
        let (q, d) = (self.q, self.d);
        let k = self.taps.len() as i64;
        let end = self.x.end();
        let limit = if is_final { (end - 1).div_euclid(q) } else { (end - 1 - d).div_euclid(q) };
        if limit < self.next_m {
            return;
        }
        let (base, nn) = (self.x.base, self.x.a.len() as i64);
        let mut out = Vec::with_capacity((limit - self.next_m + 1) as usize);
        for m in self.next_m..=limit {
            let i0 = m * q - d;
            let k_start = (base - i0).max(0);
            let k_end = k.min(base + nn - i0);
            let mut acc = 0.0f64;
            for kk in k_start..k_end {
                acc += self.taps[kk as usize] * f64::from(self.x.a[(i0 + kk - base) as usize]);
            }
            out.push(acc as f32);
        }
        self.next_m = limit + 1;
        self.y.push(&out);
    }

    fn blocks(&mut self, is_final: bool) {
        while self.whoop.ready(&self.y, is_final) {
            self.whoop.block(&self.y);
            let b = self.whoop.at;
            for j in 0..self.whoop.hop {
                let (rho, which) = (self.whoop.best[j], self.whoop.best_which[j]);
                self.peak(b + j as i64, rho, which);
            }
            self.whoop.at += self.whoop.hop as i64;
        }
    }

    fn peak(&mut self, i: i64, rho: f64, which: usize) {
        if let Some(c) = self.whoop.cand {
            if i > c.i + self.whoop.window {
                self.whoop.cand = None;
                self.found(c);
            }
        }
        if rho < self.threshold || i * self.q < self.busy_until {
            return;
        }
        if self.whoop.cand.is_none_or(|c| rho > c.rho) {
            self.whoop.cand = Some(Peak { i, rho, which });
        }
    }

    fn found(&mut self, c: Peak) {
        let fs = self.fs;
        let pos = c.i * self.q;
        let m = 2 * self.q + round_i64(0.0015 * fs);
        let coarse = WHOOP_SPEEDS[c.which];
        let (mut best_score, mut best_start, mut best_speed) = (-1.0f64, pos, coarse);
        let mut ds = -0.006;
        while ds <= 0.006 + 1e-9 {
            let s = coarse + ds;
            let (tr, ti) = chirp_template(fs, s, MARK);
            let l = tr.len();
            let mut seg = vec![0.0; l + 2 * m as usize];
            self.x.read(pos - m, &mut seg);
            let norm = sqrt(l as f64);
            for p in 0..=(2 * m) as usize {
                let (mut ar, mut ai) = (0.0f64, 0.0f64);
                for j in 0..l {
                    let v = seg[p + j];
                    ar += v * tr[j];
                    ai -= v * ti[j];
                }
                let sc = sqrt(ar * ar + ai * ai) / norm;
                if sc > best_score {
                    best_score = sc;
                    best_start = pos - m + p as i64;
                    best_speed = s;
                }
            }
            ds += 0.002;
        }
        self.pending.push(Pending {
            start: best_start,
            speed: best_speed,
            rho: c.rho,
            cands: None,
            done: false,
            first_err: None,
            best_failed_end: None,
        });
        self.events.push(Event::Whoop { start: best_start as f64 / fs, score: c.rho, speed: best_speed });
    }

    fn scan_controls(&mut self, is_final: bool) {
        let Some(ctl) = self.controls.as_mut() else { return };
        while ctl.ready(&self.y, is_final) {
            ctl.block(&self.y);
            let b = ctl.at;
            for j in 0..ctl.hop {
                let (i, rho, which) = (b + j as i64, ctl.best[j], ctl.best_which[j]);
                if let Some(c) = ctl.cand {
                    if i > c.i + ctl.window {
                        ctl.cand = None;
                        self.events.push(control_event(c, self.q, self.fs));
                    }
                }
                if rho < CONTROL_THRESHOLD {
                    continue;
                }
                if ctl.cand.is_none_or(|c| rho > c.rho) {
                    ctl.cand = Some(Peak { i, rho, which });
                }
            }
            ctl.at += ctl.hop as i64;
        }
        if is_final {
            if let Some(c) = ctl.cand.take() {
                self.events.push(control_event(c, self.q, self.fs));
            }
        }
    }

    fn work(&mut self, is_final: bool) {
        let fs = self.fs;
        let end = self.x.end();
        let mut pending = core::mem::take(&mut self.pending);
        for p in pending.iter_mut() {
            if p.done {
                continue;
            }
            if p.start < self.busy_until {
                p.done = true;
                continue;
            }
            if p.cands.is_none() {
                let ready =
                    is_final || self.voices.iter().all(|&v| end >= need_end(fs, p.start, p.speed, v, probe_slots(v)));
                if !ready {
                    continue;
                }
                let mut ranked: Vec<(f64, f64, Voice)> = self
                    .voices
                    .iter()
                    .map(|&v| {
                        let (c, sp) = best_speed(&self.x, fs, p.start, p.speed, v, probe_slots(v), WIDE);
                        (c, sp, v)
                    })
                    .collect();
                ranked.sort_by(|a, b| {
                    b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal).then_with(|| b.2.name().cmp(a.2.name()))
                });
                let cands: Vec<Candidate> = ranked
                    .iter()
                    .filter_map(|&(_, sp, v)| {
                        read_header(&self.x, fs, p.start, sp, v).ok().map(|header| Candidate {
                            voice: v,
                            header,
                            tried: false,
                        })
                    })
                    .collect();
                let no_candidates = cands.is_empty();
                p.cands = Some(cands);
                if no_candidates {
                    self.fail(p, ReadError::HeaderUnreadable);
                    continue;
                }
            }
            let cands = p.cands.as_mut().unwrap();
            for cd in cands.iter_mut() {
                if p.done {
                    break;
                }
                if cd.tried {
                    continue;
                }
                let need = need_end(fs, p.start, cd.header.speed, cd.voice, cd.header.total);
                if p.best_failed_end.is_some_and(|best| need > best + self.fallback_wait) {
                    cd.tried = true;
                    continue;
                }
                if !is_final && end < need {
                    break;
                }
                cd.tried = true;
                let read = read_body(&self.x, fs, p.start, &cd.header, cd.voice);
                let (text, bytes_fixed) = match read.outcome {
                    Ok(ok) => ok,
                    Err(e) => {
                        p.first_err.get_or_insert(e);
                        p.best_failed_end.get_or_insert(need);
                        continue;
                    }
                };
                p.done = true;
                self.busy_until = need;
                self.events.push(Event::Message(Message {
                    text,
                    voice: cd.voice,
                    length: cd.header.n,
                    packing: cd.header.packing,
                    fec: cd.header.nsym,
                    speed: read.speed,
                    bytes_fixed,
                    start: p.start as f64 / fs,
                    whoop: p.rho,
                }));
            }
            if !p.done && p.cands.as_ref().unwrap().iter().all(|c| c.tried) {
                let error = p.first_err.unwrap_or(ReadError::HeaderUnreadable);
                self.fail(p, error);
            }
        }
        pending.retain(|p| !p.done);
        pending.append(&mut self.pending);
        self.pending = pending;
    }

    fn fail(&mut self, p: &mut Pending, error: ReadError) {
        p.done = true;
        self.events.push(Event::Failed { start: p.start as f64 / self.fs, error });
    }

    fn trim(&mut self) {
        let mut keep_from = self.x.end() - self.keep;
        keep_from = keep_from.min(self.next_m * self.q - self.d - 1);
        if let Some(c) = self.whoop.cand {
            keep_from = keep_from.min(c.i * self.q - self.fs as i64);
        }
        for p in &self.pending {
            keep_from = keep_from.min(p.start - 64);
        }
        if keep_from - self.x.base > (self.x.a.len() as i64 / 2).max(self.fs as i64) {
            self.x.trim(keep_from);
        }
        let ctl_at = self.controls.as_ref().map_or(i64::MAX, |c| c.at);
        let y_from = self.whoop.at.min(ctl_at) - 16;
        if y_from - self.y.base > (self.y.a.len() as i64 / 2).max(4096) {
            self.y.trim(y_from);
        }
    }
}

fn control_event(c: Peak, q: i64, fs: f64) -> Event {
    Event::Control(HeardControl { kind: Control::ALL[c.which], start: (c.i * q) as f64 / fs, score: c.rho })
}

/// Reads every message in a whole recording.
///
/// Leave `voices` empty to accept any voice.
///
/// # Examples
///
/// ```
/// use robot_tones::{decode_samples, encode, Voice};
/// let x = encode("ok", Voice::Flash, 44100).unwrap();
/// let found = decode_samples(&x, 44100, &[]);
/// assert_eq!(found[0].text, "ok");
/// assert_eq!(found[0].voice, Voice::Flash);
/// ```
pub fn decode_samples(samples: &[f32], fs: u32, voices: &[Voice]) -> Vec<Message> {
    let mut config = ListenerConfig::default().controls(Controls::Ignore);
    if !voices.is_empty() {
        config = config.voices(voices);
    }
    let mut listener = Listener::with_config(fs, config);
    let mut out = Vec::new();
    let mut take = |events: Vec<Event>| {
        out.extend(events.into_iter().filter_map(|e| match e {
            Event::Message(m) => Some(m),
            _ => None,
        }))
    };
    for block in samples.chunks(4096) {
        take(listener.push(block));
    }
    take(listener.flush());
    out
}

/// Returns every control signal in a whole recording, in time order.
///
/// # Examples
///
/// ```
/// use robot_tones::{find_controls, Control};
/// let x = Control::Nack.encode(48000);
/// let found = find_controls(&x, 48000);
/// assert_eq!(found.len(), 1);
/// assert_eq!(found[0].kind, Control::Nack);
/// ```
pub fn find_controls(samples: &[f32], fs: u32) -> Vec<HeardControl> {
    let config = ListenerConfig::default().voices(&[Voice::Air]).threshold(f64::INFINITY);
    let mut listener = Listener::with_config(fs, config);
    let mut out = Vec::new();
    let mut take = |events: Vec<Event>| {
        out.extend(events.into_iter().filter_map(|e| match e {
            Event::Control(c) => Some(c),
            _ => None,
        }))
    };
    for block in samples.chunks(4096) {
        take(listener.push(block));
    }
    take(listener.flush());
    out
}
