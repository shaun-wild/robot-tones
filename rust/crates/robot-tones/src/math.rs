//! Float helpers that work without `std`, so the crate runs on microcontrollers.

pub(crate) use libm::{ceil, cos, exp, floor, pow, sin, sqrt};

pub(crate) fn abs(x: f64) -> f64 {
    libm::fabs(x)
}

/// Rounds like Python's `round()`: halves go to the even neighbor.
pub(crate) fn py_round(x: f64) -> f64 {
    let f = floor(x);
    let d = x - f;
    let up = d > 0.5 || (d == 0.5 && f % 2.0 != 0.0);
    if up {
        f + 1.0
    } else {
        f
    }
}

pub(crate) fn round_i64(x: f64) -> i64 {
    py_round(x) as i64
}
