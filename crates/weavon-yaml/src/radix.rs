//! The decimal digits of a long hexadecimal or octal integer, in almost
//! linear time. A large number is a list of limbs in base 10^6, the lowest
//! limb first.

const BASE: u64 = 1_000_000;
const LIMB_DIGITS: usize = 6;
const LEAF_BITS: u32 = 60;

const TRANSFORM_MIN_LIMBS: usize = 128;

/// The prime 2^64 - 2^32 + 1 of the transform, and a generator of its
/// multiplicative group, which has elements of the order 2^32.
const PRIME: u64 = 0xffff_ffff_0000_0001;
const GENERATOR: u64 = 7;

const MAX_FACTOR_LIMBS: usize = 1 << 24;
const _: () = assert!((MAX_FACTOR_LIMBS as u128) * (BASE as u128).pow(2) < PRIME as u128);

pub(crate) fn to_decimal(digits: &str, radix: u32) -> String {
    let leaf = (LEAF_BITS / radix.trailing_zeros()) as usize;
    let mut powers: Vec<Vec<u64>> = Vec::new();
    while leaf << powers.len() < digits.len() {
        let next = powers
            .last()
            .map_or_else(|| limbs(1 << LEAF_BITS), |p| mul(p, p));
        powers.push(next);
    }
    let value = to_limbs(digits.as_bytes(), radix, leaf, &powers);
    let mut limbs = value.iter().rev();
    let mut out = limbs.next().map_or_else(|| "0".into(), u64::to_string);
    for limb in limbs {
        out.push_str(&format!("{limb:0LIMB_DIGITS$}"));
    }
    out
}

fn to_limbs(digits: &[u8], radix: u32, leaf: usize, powers: &[Vec<u64>]) -> Vec<u64> {
    match powers.split_last() {
        Some((power, rest)) if leaf << rest.len() < digits.len() => {
            let (high, low) = digits.split_at(digits.len() - (leaf << rest.len()));
            let mut out = mul(&to_limbs(high, radix, leaf, rest), power);
            add_at(&mut out, &to_limbs(low, radix, leaf, rest), 0);
            out
        }
        Some((_, rest)) => to_limbs(digits, radix, leaf, rest),
        None => limbs(digits.iter().fold(0, |value, b| {
            value * u64::from(radix) + u64::from(char::from(*b).to_digit(radix).unwrap_or(0))
        })),
    }
}

fn limbs(mut value: u64) -> Vec<u64> {
    let mut out = Vec::new();
    while value > 0 {
        out.push(value % BASE);
        value /= BASE;
    }
    out
}

fn mul(a: &[u64], b: &[u64]) -> Vec<u64> {
    let (a, b) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if a.len() > MAX_FACTOR_LIMBS {
        let (low, high) = a.split_at(a.len() / 2);
        let mut out = mul(low, b);
        add_at(&mut out, &mul(high, b), low.len());
        return out;
    }
    let mut out = if a.len() < TRANSFORM_MIN_LIMBS {
        convolve_pairs(a, b)
    } else {
        convolve_by_transform(a, b)
    };
    let mut carry = 0;
    for limb in &mut out {
        let value = *limb + carry;
        *limb = value % BASE;
        carry = value / BASE;
    }
    while out.last() == Some(&0) {
        out.pop();
    }
    out
}

fn convolve_pairs(a: &[u64], b: &[u64]) -> Vec<u64> {
    crate::steps::add(a.len() * b.len());
    let mut out = vec![0; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        for (o, y) in out.iter_mut().skip(i).zip(b) {
            *o += x * y;
        }
    }
    out
}

fn convolve_by_transform(a: &[u64], b: &[u64]) -> Vec<u64> {
    let size = (a.len() + b.len()).next_power_of_two();
    let transformed = |x: &[u64]| {
        let mut values = x.to_vec();
        values.resize(size, 0);
        transform(&mut values);
        values
    };
    let mut out = transformed(a);
    for (x, y) in out.iter_mut().zip(transformed(b)) {
        *x = mul_mod(*x, y);
    }
    inverse_transform(&mut out);
    out.truncate(a.len() + b.len());
    out
}

fn transform(values: &mut [u64]) {
    let mut half = values.len() / 2;
    while half > 0 {
        crate::steps::add(values.len());
        let twiddles = powers_of_root(half, false);
        for block in values.chunks_exact_mut(2 * half) {
            let (low, high) = block.split_at_mut(half);
            for ((x, y), w) in low.iter_mut().zip(high).zip(&twiddles) {
                (*x, *y) = (add_mod(*x, *y), mul_mod(sub_mod(*x, *y), *w));
            }
        }
        half /= 2;
    }
}

fn inverse_transform(values: &mut [u64]) {
    let mut half = 1;
    while half < values.len() {
        crate::steps::add(values.len());
        let twiddles = powers_of_root(half, true);
        for block in values.chunks_exact_mut(2 * half) {
            let (low, high) = block.split_at_mut(half);
            for ((x, y), w) in low.iter_mut().zip(high).zip(&twiddles) {
                let odd = mul_mod(*y, *w);
                (*x, *y) = (add_mod(*x, odd), sub_mod(*x, odd));
            }
        }
        half *= 2;
    }
    let scale = pow_mod(values.len() as u64, PRIME - 2);
    for value in values {
        *value = mul_mod(*value, scale);
    }
}

/// The first `half` powers of a root of unity of the order `2 * half`, or of
/// its inverse.
fn powers_of_root(half: usize, inverse: bool) -> Vec<u64> {
    let step = (PRIME - 1) / (2 * half as u64);
    let root = pow_mod(GENERATOR, if inverse { PRIME - 1 - step } else { step });
    std::iter::successors(Some(1), |w| Some(mul_mod(*w, root)))
        .take(half)
        .collect()
}

fn add_mod(a: u64, b: u64) -> u64 {
    let room = PRIME - b;
    if a >= room { a - room } else { a + b }
}

fn sub_mod(a: u64, b: u64) -> u64 {
    if a >= b { a - b } else { a + (PRIME - b) }
}

/// Uses 2^64 = 2^32 - 1 and 2^96 = -1 modulo `PRIME`.
fn mul_mod(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    let (low, high) = (product as u64, (product >> 64) as u64);
    let low = if low >= PRIME { low - PRIME } else { low };
    let middle = (high & 0xffff_ffff) * 0xffff_ffff;
    add_mod(sub_mod(low, high >> 32), middle)
}

fn pow_mod(mut base: u64, mut exponent: u64) -> u64 {
    let mut out = 1;
    while exponent > 0 {
        if exponent & 1 == 1 {
            out = mul_mod(out, base);
        }
        base = mul_mod(base, base);
        exponent >>= 1;
    }
    out
}

fn add_at(out: &mut Vec<u64>, x: &[u64], shift: usize) {
    crate::steps::add(x.len());
    let end = shift + x.len();
    if out.len() < end {
        out.resize(end, 0);
    }
    let mut carry = 0;
    for (i, o) in out.iter_mut().enumerate().skip(shift) {
        let value = *o + x.get(i - shift).copied().unwrap_or(0) + carry;
        *o = value % BASE;
        carry = value / BASE;
        if carry == 0 && i + 1 >= end {
            break;
        }
    }
    if carry > 0 {
        out.push(carry);
    }
}
