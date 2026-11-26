//! A small radix-2 FFT, enough for the listener's matched filters.

use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::PI;

use crate::math::{cos, sin};

pub(crate) struct Fft {
    n: usize,
    rev: Vec<u32>,
    stages: Vec<(Vec<f64>, Vec<f64>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Forward,
    Inverse,
}

impl Fft {
    pub(crate) fn new(n: usize) -> Self {
        assert!(n.is_power_of_two(), "FFT size must be a power of two");
        let bits = n.trailing_zeros();
        let rev = (0..n as u32).map(|i| if bits == 0 { 0 } else { i.reverse_bits() >> (32 - bits) }).collect();
        let half = n / 2;
        let cos: Vec<f64> = (0..half).map(|k| cos(2.0 * PI * k as f64 / n as f64)).collect();
        let sin: Vec<f64> = (0..half).map(|k| sin(2.0 * PI * k as f64 / n as f64)).collect();
        let mut stages = Vec::new();
        let mut size = 2;
        while size <= n {
            let step = n / size;
            let h = size / 2;
            stages.push(((0..h).map(|j| cos[j * step]).collect(), (0..h).map(|j| sin[j * step]).collect()));
            size <<= 1;
        }
        Fft { n, rev, stages }
    }

    pub(crate) fn run(&self, re: &mut [f64], im: &mut [f64], dir: Direction) {
        let n = self.n;
        for i in 0..n {
            let j = self.rev[i] as usize;
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = match dir {
            Direction::Forward => -1.0,
            Direction::Inverse => 1.0,
        };
        for (cos, sin) in &self.stages {
            let half = cos.len();
            for (re, im) in re.chunks_exact_mut(2 * half).zip(im.chunks_exact_mut(2 * half)) {
                let (ra, rb) = re.split_at_mut(half);
                let (ia, ib) = im.split_at_mut(half);
                for j in 0..half {
                    let wr = cos[j];
                    let wi = sign * sin[j];
                    let xr = rb[j] * wr - ib[j] * wi;
                    let xi = rb[j] * wi + ib[j] * wr;
                    rb[j] = ra[j] - xr;
                    ib[j] = ia[j] - xi;
                    ra[j] += xr;
                    ia[j] += xi;
                }
            }
        }
        if dir == Direction::Inverse {
            let scale = n as f64;
            re.iter_mut().for_each(|x| *x /= scale);
            im.iter_mut().for_each(|x| *x /= scale);
        }
    }
}

pub(crate) struct Spectrum {
    pub re: Vec<f64>,
    pub im: Vec<f64>,
    pub len: usize,
    pub energy: f64,
}

impl Spectrum {
    pub(crate) fn of_template(fft: &Fft, re: &[f64], im: &[f64]) -> Self {
        let n = fft.n;
        let mut sre = vec![0.0; n];
        let mut sim = vec![0.0; n];
        sre[..re.len()].copy_from_slice(re);
        sim[..im.len()].copy_from_slice(im);
        let energy = re.iter().zip(im).map(|(a, b)| a * a + b * b).sum();
        fft.run(&mut sre, &mut sim, Direction::Forward);
        Spectrum { re: sre, im: sim, len: re.len(), energy }
    }
}
