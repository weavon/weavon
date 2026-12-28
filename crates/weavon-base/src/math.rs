//! Floating-point functions for document layout, colour and text, with the
//! same result bits on each target.
//!
//! They use only binary64 arithmetic and integer operations. Each NaN result is
//! the same quiet NaN. The functions of [`single`] round a binary64 result one
//! time.

mod srgb;
mod trig;
pub use srgb::srgb8_to_linear;
pub use trig::{acos, asin, atan, atan2, cos, sin, sin_cos, sin_cos_degrees, sin_cos_turns, tan};

use core::f64::consts::{LN_2, LN_10, LOG2_E, SQRT_2};
use core::ops::{Add, Div, Mul, Sub};

const LOG_TWO: Wide = Wide(LN_2, 2.3190468138462996e-17);
const LOG_TEN: Wide = Wide(LN_10, -2.1707562233822494e-16);

#[derive(Clone, Copy)]
struct Wide(f64, f64);

impl Wide {
    fn sum(a: f64, b: f64) -> Self {
        let high = a + b;
        let t = high - a;
        Self(high, (a - (high - t)) + (b - t))
    }

    fn product(a: f64, b: f64) -> Self {
        let split = |v: f64| {
            let hi = f64::from_bits(v.to_bits() & !0x07ff_ffff);
            (hi, v - hi)
        };
        let (ah, al) = split(a);
        let (bh, bl) = split(b);
        let high = a * b;
        Self(high, (((ah * bh - high) + ah * bl) + al * bh) + al * bl)
    }
}

impl From<f64> for Wide {
    fn from(x: f64) -> Self {
        Self(x, 0.0)
    }
}

impl Add for Wide {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        let Self(hi, lo) = Self::sum(self.0, rhs.0);
        Self::sum(hi, lo + (self.1 + rhs.1))
    }
}

impl Sub for Wide {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        self + Self(-rhs.0, -rhs.1)
    }
}

impl Mul for Wide {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        let Self(hi, lo) = Self::product(self.0, rhs.0);
        Self::sum(hi, lo + (self.0 * rhs.1 + self.1 * rhs.0))
    }
}

impl Div for Wide {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        let q = self.0 / rhs.0;
        let residual = self - Self::from(q) * rhs;
        Self::sum(q, residual.0 / rhs.0)
    }
}

fn power_of_two(e: i32) -> f64 {
    f64::from_bits(((e + 1023) as u64) << 52)
}

fn scale(x: f64, e: i32) -> f64 {
    if e < -1022 {
        x * power_of_two(e + 1022) * f64::MIN_POSITIVE
    } else if e > 1023 {
        x * power_of_two(e - 1023) * power_of_two(1023)
    } else {
        x * power_of_two(e)
    }
}

fn parts(x: f64) -> (f64, i32) {
    let (normal, bias) = if x < f64::MIN_POSITIVE {
        (x * power_of_two(54), 1077)
    } else {
        (x, 1023)
    };
    let bits = normal.to_bits();
    (
        f64::from_bits((bits & ((1 << 52) - 1)) | 1.0f64.to_bits()),
        (bits >> 52) as i32 - bias,
    )
}

/// Returns the square root, rounded to the nearest value.
pub fn sqrt(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 || x.is_infinite() {
        return x;
    }
    let (m, e) = parts(x);
    let significand = (m.to_bits() & ((1 << 52) - 1)) | (1 << 52);
    let square = (significand as u128) << (52 + (e & 1));
    let root = square.isqrt();
    let rounded = root + u128::from(square - root * root > root);
    rounded as f64 * power_of_two((e >> 1) - 52)
}

/// Returns the length of the hypotenuse, with no overflow of the squares.
pub fn hypot(x: f64, y: f64) -> f64 {
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let (hi, lo) = (x.abs().max(y.abs()), x.abs().min(y.abs()));
    if lo == 0.0 {
        return hi;
    }
    let (a, e) = parts(hi);
    let b = scale(lo, -e);
    scale(sqrt((Wide::product(a, a) + Wide::product(b, b)).0), e)
}

/// Returns the cube root.
pub fn cbrt(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 || x.is_infinite() {
        return x;
    }
    let (m, e) = parts(x.abs());
    let a = m * power_of_two(e.rem_euclid(3));
    let mut root = 1.0 + (a - 1.0) / 7.0;
    for _ in 0..5 {
        root += (a / (root * root) - root) / 3.0;
    }
    let square = Wide::product(root, root);
    let error = Wide::from(a) - square * Wide::from(root);
    scale(root + error.0 / (3.0 * square.0), e.div_euclid(3)).copysign(x)
}

fn logarithm(x: f64) -> Wide {
    let (mut m, mut e) = parts(x);
    if m > SQRT_2 {
        m *= 0.5;
        e += 1;
    }
    let t = Wide::from(m - 1.0) / Wide::sum(m, 1.0);
    let square = t * t;
    let mut atanh_series = Wide::from(0.0);
    for i in (0..21).rev() {
        atanh_series = Wide::from(1.0) / Wide::from((2 * i + 1) as f64) + square * atanh_series;
    }
    LOG_TWO * Wide::from(e as f64) + Wide::from(2.0) * t * atanh_series
}

fn log_base(x: f64, divisor: Wide) -> f64 {
    if x.is_nan() || x < 0.0 {
        f64::NAN
    } else if x == 0.0 {
        f64::NEG_INFINITY
    } else if x.is_infinite() {
        x
    } else {
        (logarithm(x) / divisor).0
    }
}

/// Returns the natural logarithm.
pub fn ln(x: f64) -> f64 {
    log_base(x, Wide::from(1.0))
}
/// Returns the logarithm to base 2.
pub fn log2(x: f64) -> f64 {
    log_base(x, LOG_TWO)
}
/// Returns the logarithm to base 10.
pub fn log10(x: f64) -> f64 {
    log_base(x, LOG_TEN)
}

fn exponential(x: Wide) -> f64 {
    if x.0 > 710.0 {
        return f64::INFINITY;
    }
    if x.0 < -746.0 {
        return 0.0;
    }
    let n = (x.0 * LOG2_E + 0.5f64.copysign(x.0)) as i32;
    let r = x - LOG_TWO * Wide::from(n as f64);
    let mut tail = 1.0;
    for k in (2..=16).rev() {
        tail = 1.0 + r.0 * tail / (k as f64);
    }
    scale((Wide::from(1.0) + r * Wide::from(tail)).0, n)
}

/// Returns e raised to `x`.
pub fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    exponential(Wide::from(x))
}

/// Returns 2 raised to `x`.
pub fn exp2(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x >= 1024.0 {
        return f64::INFINITY;
    }
    if x <= -1075.0 {
        return 0.0;
    }
    exponential(LOG_TWO * Wide::from(x))
}

/// Returns `x` raised to `y`.
pub fn powf(x: f64, y: f64) -> f64 {
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if y == 1.0 {
        return x;
    }
    let a = x.abs();
    let b = y.abs();
    let integral = b >= power_of_two(53) || b as u64 as f64 == b;
    let odd = b < power_of_two(53) && integral && b as u64 & 1 == 1;
    if x < 0.0 && x.is_finite() && !integral {
        return f64::NAN;
    }
    let value = if a == 0.0 || a.is_infinite() || b >= power_of_two(64) {
        if a == 1.0 {
            1.0
        } else if (a > 1.0) == (y > 0.0) {
            f64::INFINITY
        } else {
            0.0
        }
    } else {
        exponential(logarithm(a) * Wide::from(y))
    };
    if x.is_sign_negative() && odd {
        -value
    } else {
        value
    }
}

pub use powf as pow;

/// Returns the exponent of the shortest decimal form of `value`, or `None` for
/// zero, an infinity and a NaN.
pub fn decimal_exponent(value: f64) -> Option<i32> {
    let x = value.abs();
    if x == 0.0 || !x.is_finite() {
        return None;
    }
    let (_, e) = parts(x);
    let k = (e * 78913) >> 18;
    Some(if x >= pow10(k + 1) {
        k + 1
    } else if x < pow10(k) {
        k - 1
    } else {
        k
    })
}

/// Returns the value nearest to 10 raised to `e`.
pub fn pow10(e: i32) -> f64 {
    if e > 308 {
        return f64::INFINITY;
    }
    if e < -324 {
        return 0.0;
    }
    let n = e.unsigned_abs();
    let bytes = [
        b'1',
        b'e',
        if e < 0 { b'-' } else { b'+' },
        b'0' + (n / 100) as u8,
        b'0' + (n / 10 % 10) as u8,
        b'0' + (n % 10) as u8,
    ];
    if let Ok(digits) = core::str::from_utf8(&bytes)
        && let Ok(value) = digits.parse()
    {
        return value;
    }
    f64::NAN
}

/// Converts an sRGB channel from 0 to 1 to linear light.
pub fn srgb_to_linear(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x <= 0.04045 {
        return x / 12.92;
    }
    if x > 1e130 {
        return f64::INFINITY;
    }
    let base = (Wide::product(x, 200.0) + Wide::from(11.0)) / Wide::from(211.0);
    let log = logarithm(base.0) + Wide::from(base.1 / base.0);
    exponential(log * Wide::from(12.0) / Wide::from(5.0))
}

/// Converts a linear-light channel from 0 to 1 to sRGB.
pub fn linear_to_srgb(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x <= 0.0031308 {
        return x * 12.92;
    }
    if x.is_infinite() {
        return x;
    }
    let root = exponential(logarithm(x) * Wide::from(5.0) / Wide::from(12.0));
    ((Wide::product(211.0, root) - Wide::from(11.0)) / Wide::from(200.0)).0
}

pub mod single;
