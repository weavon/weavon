use super::{Wide, parts, power_of_two, sqrt};
use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};

const QUARTER: Wide = Wide(FRAC_PI_2, 6.123233995736766e-17);

const TWO_OVER_PI: [u64; 20] = [
    0xf0cfbc209af4361d,
    0x56033046fc7b6bab,
    0x6bfb5fb11f8d5d08,
    0x3d0739f78a5292ea,
    0x7527bac7ebe5f17b,
    0x4f463f669e5fea2d,
    0x6d367ecf27cb09b7,
    0xef2f118b5a0a6d1f,
    0x1ff897ffde05980f,
    0x9c845f8bbdf9283b,
    0x3991d639835339f4,
    0xe99c7026b45f7e41,
    0xe88235f52ebb4484,
    0xfe1deb1cb129a73e,
    0x06492eea09d1921c,
    0xb7246e3a424dd2e0,
    0xfe5163abdebbc561,
    0xdb6295993c439041,
    0xfc2757d1f534ddc0,
    0xa2f9836e4e441529,
];

fn reduce(x: f64) -> (u8, Wide) {
    if x <= FRAC_PI_4 {
        return (0, Wide::from(x));
    }
    let (m, e) = parts(x);
    let significand = (m * power_of_two(52)) as u128;
    let mut digits = [0u64; 22];
    let mut carry = 0;
    for (digit, factor) in digits.iter_mut().zip(TWO_OVER_PI) {
        let p = significand * factor as u128 + carry;
        *digit = p as u64;
        carry = p >> 64;
    }
    digits[20] = carry as u64;
    let point = (1280 + 52 - e) as usize;
    let word = |bit: usize| {
        let i = bit / 64;
        let pair = digits[i] as u128 | ((digits[i + 1] as u128) << 64);
        (pair >> (bit % 64)) as u64
    };
    let fraction = ((word(point - 64) as u128) << 64 | word(point - 128) as u128) as i128;
    let quadrant = (word(point) as u8 & 3) + u8::from(fraction < 0);
    let magnitude = fraction.unsigned_abs();
    let high = magnitude >> 76;
    let low = magnitude - (high << 76);
    let part = Wide::sum(
        high as f64 * power_of_two(-52),
        low as f64 * power_of_two(-128),
    );
    let angle = part * QUARTER;
    (
        quadrant,
        if fraction < 0 {
            Wide(-angle.0, -angle.1)
        } else {
            angle
        },
    )
}

fn kernel(angle: Wide) -> (Wide, Wide) {
    let z = angle * angle;
    let mut s = 1.0;
    let mut c = 1.0;
    for i in (2..=10).rev() {
        let k = (i * 2) as f64;
        s = 1.0 - z.0 * s / (k * (k + 1.0));
        c = 1.0 - z.0 * c / (k * (k - 1.0));
    }
    (
        angle - angle * z * Wide::from(s / 6.0),
        Wide::from(1.0) - z * Wide::from(c * 0.5),
    )
}

fn quadrant(q: u8, angle: Wide) -> (f64, f64) {
    let (s, c) = kernel(angle);
    match q & 3 {
        0 => (s.0, c.0),
        1 => (c.0, -s.0),
        2 => (-s.0, -c.0),
        _ => (-c.0, s.0),
    }
}

/// Returns the sine and the cosine of an angle in radians. Payne-Hanek
/// reduction keeps large angles exact.
pub fn sin_cos(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    if x.abs() < 1e-9 {
        return (x, 1.0);
    }
    let (q, r) = reduce(x.abs());
    let (s, c) = quadrant(q, r);
    (if x < 0.0 { -s } else { s }, c)
}

/// Returns the sine of an angle in radians.
pub fn sin(x: f64) -> f64 {
    sin_cos(x).0
}
/// Returns the cosine of an angle in radians.
pub fn cos(x: f64) -> f64 {
    sin_cos(x).1
}
/// Returns the tangent of an angle in radians.
pub fn tan(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    if x.abs() < 1e-9 {
        return x;
    }
    let (q, r) = reduce(x.abs());
    let (s, c) = kernel(r);
    let t = if q & 1 == 0 { (s / c).0 } else { -(c / s).0 };
    if x < 0.0 { -t } else { t }
}

fn rotation(x: f64, quarter: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    if x == 0.0 {
        return (x, 1.0);
    }
    let mut a = x.abs();
    if a >= power_of_two(50) {
        let (m, e) = parts(a);
        let modulus = (quarter * 16.0) as u64;
        let mut residue = (m * power_of_two(52)) as u64 % modulus;
        for _ in 0..e - 50 {
            residue = (residue * 2) % modulus;
        }
        a = residue as f64 * 0.25;
    }
    let q = (a / quarter + 0.5) as u64;
    let remainder = a - q as f64 * quarter;
    let (s, c) = quadrant(
        q as u8,
        Wide::from(remainder) * (QUARTER / Wide::from(quarter)),
    );
    (if x < 0.0 { -s } else { s }, c)
}

/// Returns the sine and the cosine of an angle in degrees. Each multiple of 90
/// gives an exact result.
pub fn sin_cos_degrees(x: f64) -> (f64, f64) {
    rotation(x, 90.0)
}

/// Returns the sine and the cosine of an angle in full turns. Each multiple of
/// 0.25 gives an exact result.
pub fn sin_cos_turns(x: f64) -> (f64, f64) {
    rotation(x, 0.25)
}

fn acute(y: f64, x: f64) -> Wide {
    let r = y / x;
    if r < 1e-9 {
        return Wide::from(r);
    }
    let (a, e) = parts(x);
    let b = super::scale(y, -e);
    let (base, t) = if r > SQRT_2 - 1.0 {
        (
            QUARTER * Wide::from(0.5),
            Wide::from(b - a) / Wide::sum(b, a),
        )
    } else {
        (Wide::from(0.0), Wide::from(b) / Wide::from(a))
    };
    let square = t.0 * t.0;
    let mut series = 0.0;
    for k in (1..=24).rev() {
        series = 1.0 / ((2 * k + 1) as f64) - square * series;
    }
    base + t - t * Wide::from(square * series)
}

/// Returns the angle of the point (`x`, `y`) in radians, from -π to π.
pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let a = x.abs();
    let b = y.abs();
    let angle = if b == 0.0 || (a.is_infinite() && b.is_finite()) {
        Wide::from(0.0)
    } else if a == 0.0 || (b.is_infinite() && a.is_finite()) {
        QUARTER
    } else if a == b {
        QUARTER * Wide::from(0.5)
    } else if b > a {
        QUARTER - acute(a, b)
    } else {
        acute(b, a)
    };
    let result = if x.is_sign_negative() {
        Wide(PI, QUARTER.1 * 2.0) - angle
    } else {
        angle
    };
    result.0.copysign(y)
}

/// Returns the arctangent in radians.
pub fn atan(x: f64) -> f64 {
    atan2(x, 1.0)
}
fn inverse_sine(x: f64) -> Wide {
    let a = x.abs();
    let square = Wide::from(1.0) - Wide::product(a, a);
    let h = sqrt(square.0);
    let error = (square - Wide::product(h, h)).0 / (2.0 * h);
    let angle = if a <= h {
        acute(a, h)
    } else {
        QUARTER - acute(h, a)
    };
    let angle = angle - Wide::from(a * error);
    if x < 0.0 {
        Wide(-angle.0, -angle.1)
    } else {
        angle
    }
}

/// Returns the arcsine in radians.
pub fn asin(x: f64) -> f64 {
    if x.abs() >= 1.0 || x.is_nan() {
        return if x.abs() == 1.0 {
            FRAC_PI_2.copysign(x)
        } else {
            f64::NAN
        };
    }
    if x == 0.0 {
        return x;
    }
    inverse_sine(x).0
}

/// Returns the arccosine in radians.
pub fn acos(x: f64) -> f64 {
    if x.abs() > 1.0 || x.is_nan() {
        return f64::NAN;
    }
    if x.abs() == 1.0 {
        return if x < 0.0 { PI } else { 0.0 };
    }
    (QUARTER - inverse_sine(x)).0
}
