//! Reed-Solomon repair bytes, matching Python's `reedsolo` exactly.
//!
//! The code works over GF(2^8) (primitive polynomial 0x11d) or GF(2^4)
//! (polynomial 19, reedsolo's choice), with generator 2 and first
//! consecutive root 0. Long data is cut into blocks of 255 (or 15) symbols,
//! as reedsolo does. Decoding fixes wrong symbols and, when told which
//! symbols are unreliable, lost ones too: each lost symbol costs one repair
//! symbol, each wrong one costs two. The algorithms (Berlekamp-Massey,
//! Chien search, Forney) and their failure checks follow reedsolo step by
//! step, so a damaged block is repaired, or refused, exactly as Python does.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

/// Says that a block had more damage than its repair symbols can fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooManyErrors;

impl fmt::Display for TooManyErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("too many errors to fix")
    }
}

/// Symbol size of a [`Codec`]: 8-bit bytes or 4-bit nibbles.
///
/// [`Codec`]: crate::rs::Codec
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolSize {
    /// GF(2^8): bytes, blocks of up to 255.
    Byte,
    /// GF(2^4): nibbles (values 0 to 15), blocks of up to 15.
    Nibble,
}

#[derive(Clone)]
struct Field {
    charac: usize,
    exp: Vec<u8>,
    log: Vec<usize>,
}

impl Field {
    fn new(size: SymbolSize) -> Self {
        let (prim, bits) = match size {
            SymbolSize::Byte => (0x11d, 8),
            SymbolSize::Nibble => (19, 4),
        };
        let charac = (1usize << bits) - 1;
        let mut exp = vec![0u8; charac * 2];
        let mut log = vec![0usize; charac + 1];
        let mut x = 1usize;
        for (i, e) in exp.iter_mut().take(charac).enumerate() {
            *e = x as u8;
            log[x] = i;
            x <<= 1;
            if x & (charac + 1) != 0 {
                x ^= prim;
            }
        }
        for j in charac..charac * 2 {
            exp[j] = exp[j - charac];
        }
        Field { charac, exp, log }
    }

    fn mul(&self, x: u8, y: u8) -> u8 {
        if x == 0 || y == 0 {
            return 0;
        }
        self.exp[(self.log[x as usize] + self.log[y as usize]) % self.charac]
    }

    fn div(&self, x: u8, y: u8) -> u8 {
        if x == 0 {
            return 0;
        }
        self.exp[(self.log[x as usize] + self.charac - self.log[y as usize]) % self.charac]
    }

    fn pow(&self, x: u8, p: i64) -> u8 {
        let m = self.charac as i64;
        self.exp[((self.log[x as usize] as i64 * p) % m + m) as usize % self.charac]
    }

    fn inverse(&self, x: u8) -> u8 {
        self.exp[self.charac - self.log[x as usize]]
    }

    fn poly_scale(&self, p: &[u8], x: u8) -> Vec<u8> {
        p.iter().map(|&v| self.mul(v, x)).collect()
    }

    fn poly_add(&self, p: &[u8], q: &[u8]) -> Vec<u8> {
        let n = p.len().max(q.len());
        let mut r = vec![0u8; n];
        for (i, &v) in p.iter().enumerate() {
            r[i + n - p.len()] = v;
        }
        for (i, &v) in q.iter().enumerate() {
            r[i + n - q.len()] ^= v;
        }
        r
    }

    fn poly_mul(&self, p: &[u8], q: &[u8]) -> Vec<u8> {
        let mut r = vec![0u8; p.len() + q.len() - 1];
        for (j, &qj) in q.iter().enumerate() {
            for (i, &pi) in p.iter().enumerate() {
                r[i + j] ^= self.mul(pi, qj);
            }
        }
        r
    }

    fn poly_eval(&self, poly: &[u8], x: u8) -> u8 {
        let mut y = poly[0];
        for &c in &poly[1..] {
            y = self.mul(y, x) ^ c;
        }
        y
    }
}

/// A Reed-Solomon code with a fixed number of repair symbols per block.
///
/// # Examples
///
/// ```
/// use robot_tones::rs::{Codec, SymbolSize};
/// let rs = Codec::new(4, SymbolSize::Byte);
/// let mut sent = rs.encode(b"hello");
/// assert_eq!(sent.len(), 9);
/// sent[1] ^= 0x55;
/// sent[3] ^= 0x0f;
/// assert_eq!(rs.decode(&sent, &[]).unwrap(), b"hello");
/// ```
#[derive(Clone)]
pub struct Codec {
    field: Field,
    nsym: usize,
    nsize: usize,
    gen: Vec<u8>,
}

impl Codec {
    /// Creates a codec adding `nsym` repair symbols to each block.
    ///
    /// # Panics
    ///
    /// Panics if `nsym` does not leave room for data in a block.
    pub fn new(nsym: usize, size: SymbolSize) -> Self {
        let field = Field::new(size);
        let nsize = field.charac;
        assert!(nsym < nsize, "too many repair symbols for this block size");
        let mut gen = vec![1u8];
        for i in 0..nsym {
            gen = field.poly_mul(&gen, &[1, field.pow(2, i as i64)]);
        }
        Codec { field, nsym, nsize, gen }
    }

    /// Returns the number of repair symbols per block.
    pub fn nsym(&self) -> usize {
        self.nsym
    }

    fn encode_block(&self, msg: &[u8]) -> Vec<u8> {
        let f = &self.field;
        let mut out = msg.to_vec();
        out.resize(msg.len() + self.gen.len() - 1, 0);
        for i in 0..msg.len() {
            let coef = out[i];
            if coef != 0 {
                let lc = f.log[coef as usize];
                for j in 1..self.gen.len() {
                    out[i + j] ^= f.exp[lc + f.log[self.gen[j] as usize]];
                }
            }
        }
        out[..msg.len()].copy_from_slice(msg);
        out
    }

    /// Returns `data` followed by repair symbols, block by block.
    ///
    /// # Examples
    ///
    /// ```
    /// use robot_tones::rs::{Codec, SymbolSize};
    /// let nibbles = Codec::new(2, SymbolSize::Nibble).encode(&[9, 3]);
    /// assert_eq!(nibbles.len(), 4);
    /// ```
    pub fn encode(&self, data: &[u8]) -> Vec<u8> {
        let step = self.nsize - self.nsym;
        data.chunks(step).flat_map(|c| self.encode_block(c)).collect()
    }

    fn syndromes(&self, msg: &[u8]) -> Vec<u8> {
        let f = &self.field;
        let mut s = vec![0u8];
        s.extend((0..self.nsym).map(|i| f.poly_eval(msg, f.pow(2, i as i64))));
        s
    }

    fn berlekamp_massey(&self, fsynd: &[u8], rounds: usize) -> Vec<u8> {
        let f = &self.field;
        let mut err_loc = vec![1u8];
        let mut old_loc = vec![1u8];
        for i in 0..rounds {
            let mut delta = fsynd[i];
            for j in 1..err_loc.len() {
                let si = if i >= j { i - j } else { fsynd.len() + i - j };
                delta ^= f.mul(err_loc[err_loc.len() - 1 - j], fsynd[si]);
            }
            old_loc.push(0);
            if delta != 0 {
                if old_loc.len() > err_loc.len() {
                    let new_loc = f.poly_scale(&old_loc, delta);
                    old_loc = f.poly_scale(&err_loc, f.inverse(delta));
                    err_loc = new_loc;
                }
                err_loc = f.poly_add(&err_loc, &f.poly_scale(&old_loc, delta));
            }
        }
        let lead = err_loc.iter().take_while(|&&c| c == 0).count();
        err_loc.drain(..lead);
        err_loc
    }

    fn chien(&self, err_loc: &[u8], n: usize) -> Vec<usize> {
        let f = &self.field;
        let rev: Vec<u8> = err_loc.iter().rev().copied().collect();
        (0..n).filter(|&k| f.poly_eval(&rev, f.pow(2, k as i64)) == 0).map(|k| n - 1 - k).collect()
    }

    fn errata(&self, msg: &mut [u8], synd: &[u8], pos: &[usize]) -> Result<(), TooManyErrors> {
        let f = &self.field;
        let n = msg.len();
        let coef_pos: Vec<usize> = pos.iter().map(|&p| n - 1 - p).collect();
        let mut e_loc = vec![1u8];
        for &c in &coef_pos {
            e_loc = f.poly_mul(&e_loc, &f.poly_add(&[1], &[f.pow(2, c as i64), 0]));
        }
        let rsynd: Vec<u8> = synd.iter().rev().copied().collect();
        let prod = f.poly_mul(&rsynd, &e_loc);
        let mut err_eval: Vec<u8> = prod[prod.len() - e_loc.len()..].to_vec();
        err_eval.reverse();
        let x: Vec<u8> = coef_pos.iter().map(|&c| f.pow(2, -((f.charac - c) as i64))).collect();
        let eval_rev: Vec<u8> = err_eval.iter().rev().copied().collect();
        let mut fixes = vec![0u8; n];
        for (a, &xa) in x.iter().enumerate() {
            let xi_inv = f.inverse(xa);
            let mut prime = 1u8;
            for (b, &xb) in x.iter().enumerate() {
                if b != a {
                    prime = f.mul(prime, 1 ^ f.mul(xi_inv, xb));
                }
            }
            if prime == 0 {
                return Err(TooManyErrors);
            }
            let y = f.mul(xa, f.poly_eval(&eval_rev, xi_inv));
            fixes[pos[a]] = f.div(y, prime);
        }
        for (m, e) in msg.iter_mut().zip(fixes) {
            *m ^= e;
        }
        Ok(())
    }

    fn correct_block(&self, block: &[u8]) -> Result<Vec<u8>, TooManyErrors> {
        let n = block.len();
        let mut msg = block.to_vec();
        let synd = self.syndromes(&msg);
        if synd.iter().all(|&s| s == 0) {
            msg.truncate(n - self.nsym);
            return Ok(msg);
        }
        let err_loc = self.berlekamp_massey(&synd[1..], self.nsym);
        let errs = err_loc.len() - 1;
        if errs * 2 > self.nsym {
            return Err(TooManyErrors);
        }
        let err_pos = self.chien(&err_loc, n);
        if err_pos.len() != errs {
            return Err(TooManyErrors);
        }
        self.errata(&mut msg, &synd, &err_pos)?;
        if self.syndromes(&msg).iter().any(|&s| s != 0) {
            return Err(TooManyErrors);
        }
        msg.truncate(n - self.nsym);
        Ok(msg)
    }

    fn correct_block_erased(&self, block: &[u8], erase: &[usize]) -> Result<Vec<u8>, TooManyErrors> {
        let f = &self.field;
        let n = block.len();
        if erase.len() > self.nsym {
            return Err(TooManyErrors);
        }
        let mut msg = block.to_vec();
        for &p in erase {
            msg[p] = 0;
        }
        let synd = self.syndromes(&msg);
        if synd.iter().all(|&s| s == 0) {
            msg.truncate(n - self.nsym);
            return Ok(msg);
        }
        let mut fsynd = synd[1..].to_vec();
        for &p in erase {
            let x = f.pow(2, (n - 1 - p) as i64);
            for j in 0..fsynd.len() - 1 {
                fsynd[j] = f.mul(fsynd[j], x) ^ fsynd[j + 1];
            }
        }
        let ec = erase.len();
        let err_loc = self.berlekamp_massey(&fsynd, self.nsym - ec);
        let errs = err_loc.len() - 1;
        if (errs as isize - ec as isize) * 2 + ec as isize > self.nsym as isize {
            return Err(TooManyErrors);
        }
        let err_pos = self.chien(&err_loc, n);
        if err_pos.len() != errs {
            return Err(TooManyErrors);
        }
        let mut all: Vec<usize> = erase.to_vec();
        all.extend(err_pos);
        self.errata(&mut msg, &synd, &all)?;
        if self.syndromes(&msg).iter().any(|&s| s != 0) {
            return Err(TooManyErrors);
        }
        msg.truncate(n - self.nsym);
        Ok(msg)
    }

    /// Repairs `data` (data and repair symbols, block by block) and returns the data.
    ///
    /// `erase` lists positions known to be unreliable, in increasing order;
    /// pass an empty slice when none are known.
    ///
    /// # Errors
    ///
    /// Returns [`TooManyErrors`] if any block cannot be repaired.
    ///
    /// # Examples
    ///
    /// ```
    /// use robot_tones::rs::{Codec, SymbolSize};
    /// let rs = Codec::new(4, SymbolSize::Byte);
    /// let mut sent = rs.encode(b"robot");
    /// sent[0] = 0;
    /// sent[2] = 0;
    /// sent[4] = 0;
    /// assert!(rs.decode(&sent, &[]).is_err());
    /// assert_eq!(rs.decode(&sent, &[0, 2, 4]).unwrap(), b"robot");
    /// ```
    ///
    /// [`TooManyErrors`]: crate::rs::TooManyErrors
    pub fn decode(&self, data: &[u8], erase: &[usize]) -> Result<Vec<u8>, TooManyErrors> {
        let mut out = Vec::with_capacity(data.len());
        let mut lost: Vec<usize> = erase.to_vec();
        for block in data.chunks(self.nsize) {
            let fixed = if lost.is_empty() {
                self.correct_block(block)?
            } else {
                let mine: Vec<usize> = lost.iter().copied().filter(|&p| p < self.nsize).collect();
                lost = lost.iter().filter(|&&p| p >= self.nsize).map(|&p| p - self.nsize).collect();
                if mine.is_empty() {
                    self.correct_block(block)?
                } else {
                    self.correct_block_erased(block, &mine)?
                }
            };
            out.extend(fixed);
        }
        Ok(out)
    }
}

/// Returns how many bytes go on air for `nbytes` of data after adding `nsym` repair bytes per block.
///
/// # Examples
///
/// ```
/// assert_eq!(robot_tones::rs::coded_len(10, 8), 18);
/// assert_eq!(robot_tones::rs::coded_len(300, 8), 316);
/// ```
pub fn coded_len(nbytes: usize, nsym: usize) -> usize {
    if nsym == 0 {
        return nbytes;
    }
    nbytes + nsym * nbytes.div_ceil(255 - nsym)
}
