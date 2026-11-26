//! Shared helpers for the integration tests: seeded noise and a speed change.

#![allow(dead_code)]

pub struct Rng(pub u64);

impl Rng {
    pub fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    pub fn gauss(&mut self) -> f64 {
        (-2.0 * self.uniform().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.uniform()).cos()
    }
}

/// Plays `x` `speed` times too fast (windowed-sinc resampling, as the web tests do).
pub fn resample(x: &[f32], speed: f64) -> Vec<f32> {
    let n = (x.len() as f64 / speed) as usize;
    let a = 16i64;
    (0..n)
        .map(|i| {
            let p = i as f64 * speed;
            let c = p.floor() as i64;
            let mut acc = 0.0;
            for k in c - a + 1..=c + a {
                if k < 0 || k >= x.len() as i64 {
                    continue;
                }
                let d = p - k as f64;
                let s = if d == 0.0 { 1.0 } else { (std::f64::consts::PI * d).sin() / (std::f64::consts::PI * d) };
                let w = 0.5 + 0.5 * (std::f64::consts::PI * d / a as f64).cos();
                acc += f64::from(x[k as usize]) * s * w;
            }
            acc as f32
        })
        .collect()
}

/// Puts `x` at a random moment in hiss as loud as the signal, `speed` times too fast.
pub fn noisy(x: &[f32], fs: u32, speed: f64, rng: &mut Rng) -> (Vec<f32>, f64) {
    let pad = (0.02 * fs as f64) as usize;
    let power = x[pad..x.len() - pad].iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / (x.len() - 2 * pad) as f64;
    let sigma = power.sqrt();
    let y = resample(x, speed);
    let off = (rng.uniform() * 2.0 * fs as f64) as usize;
    let len = off + y.len() + fs as usize / 2;
    let out = (0..len)
        .map(|k| {
            let s = if k >= off && k - off < y.len() { f64::from(y[k - off]) } else { 0.0 };
            (sigma * rng.gauss() + s) as f32
        })
        .collect();
    (out, off as f64 / fs as f64)
}
