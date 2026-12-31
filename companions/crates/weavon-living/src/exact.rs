use crate::{Direction, Error, Fuel, Result, Tie};
use Error::Unrepresentable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignTest {
    pub direction: Direction,
    pub num: u128,
    pub den: u128,
    pub ci_low: i128,
    pub ci_high: i128,
    pub significant: bool,
}

pub fn paired_sign_95(sample: &[i128], f: &mut Fuel) -> Result<Option<SignTest>> {
    if !(1..=120).contains(&sample.len()) {
        return Err(Error::Invalid);
    }
    f.step(sample.len() * 8)?;
    let mut values = [0i128; 120];
    let mut n = 0;
    for &x in sample {
        if x != 0 {
            values[n] = x;
            n += 1;
        }
    }
    if n < 6 {
        return Ok(None);
    }
    let xs = &mut values[..n];
    xs.sort_unstable();
    let neg = xs.partition_point(|x| *x < 0);
    let r = neg.min(n - neg);
    let mut row = [0u128; 121];
    row[0] = 1;
    for i in 1..=n {
        f.step(i)?;
        for k in (1..=i).rev() {
            row[k] = row[k].checked_add(row[k - 1]).ok_or(Unrepresentable)?;
        }
    }
    let total = 1u128 << n;
    let mut cut = 0;
    let mut sum = 0;
    let mut tail = 0;
    for (k, &term) in row[..=n].iter().enumerate() {
        sum += term;
        if 40 * sum <= total {
            cut = k;
        }
        if k == r {
            tail = sum;
        }
    }
    let p = (2 * tail).min(total);
    let reduce = p.trailing_zeros();
    let a = xs[(n - 1) / 2];
    let b = xs[n / 2];
    let direction = match a.saturating_add(b).signum() {
        1 => Direction::Up,
        -1 => Direction::Down,
        _ => Direction::Flat,
    };
    Ok(Some(SignTest {
        direction,
        num: p >> reduce,
        den: total >> reduce,
        ci_low: xs[cut],
        ci_high: xs[n - 1 - cut],
        significant: p * 20 <= total,
    }))
}

pub fn rounded(x: i128, from: i8, to: i8, tie: Tie) -> Result<i128> {
    let exponent = i16::from(from) - i16::from(to);
    if x == 0 {
        return Ok(0);
    }
    if exponent >= 0 {
        return x
            .checked_mul(10i128.checked_pow(exponent as u32).ok_or(Unrepresentable)?)
            .ok_or(Unrepresentable);
    }
    let Some(divisor) = 10i128.checked_pow(exponent.unsigned_abs().into()) else {
        return Ok(0);
    };
    let q = x / divisor;
    let rem = (x % divisor).unsigned_abs() * 2;
    let d = divisor as u128;
    Ok(
        if rem > d || (rem == d && (tie == Tie::HalfAwayFromZero || q % 2 != 0)) {
            q + x.signum()
        } else {
            q
        },
    )
}

pub fn ratio(a: i128, b: i128, exponent: i16) -> Result<i128> {
    if b == 0 || !(-90..=90).contains(&exponent) {
        return Err(Unrepresentable);
    }
    if a == 0 {
        return Ok(0);
    }
    let (mut x, mut y) = (a.unsigned_abs(), b.unsigned_abs());
    let (mut u, mut v) = (x, y);
    while v != 0 {
        (u, v) = (v, u % v)
    }
    x /= u;
    y /= u;
    if exponent < 0 {
        if y != 1 {
            return Err(Unrepresentable);
        }
        for _ in exponent..0 {
            if x % 10 != 0 {
                return Err(Unrepresentable);
            }
            x /= 10;
        }
    } else {
        for _ in 0..exponent {
            for factor in [2, 5] {
                if y % factor == 0 {
                    y /= factor
                } else {
                    x = x.checked_mul(factor).ok_or(Unrepresentable)?
                }
            }
        }
    }
    if y != 1 {
        return Err(Unrepresentable);
    }
    let negative = (a < 0) != (b < 0);
    if negative && x == 1u128 << 127 {
        return Ok(i128::MIN);
    }
    let value = i128::try_from(x).map_err(|_| Unrepresentable)?;
    Ok(if negative { -value } else { value })
}

pub(crate) fn sum(xs: &[i128]) -> Result<i128> {
    let mut positives = xs.iter().copied().filter(|x| *x >= 0);
    let mut negatives = xs.iter().copied().filter(|x| *x < 0);
    let mut acc = 0i128;
    for _ in xs {
        let term = if acc >= 0 {
            negatives.next().or_else(|| positives.next())
        } else {
            positives.next().or_else(|| negatives.next())
        };
        acc = acc
            .checked_add(term.ok_or(Unrepresentable)?)
            .ok_or(Unrepresentable)?;
    }
    Ok(acc)
}
