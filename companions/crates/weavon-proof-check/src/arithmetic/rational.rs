use super::integer::{Magnitude, gcd};
use crate::{Error, R};
use core::cmp::Ordering;
use weavon_base::Fuel;

/// An untrusted wire fraction. [`BigRational::from_wire`] checks its form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fraction {
    pub num: i128,
    pub den: i128,
}

impl Fraction {
    pub const ZERO: Self = Self::integer(0);
    pub const fn integer(num: i128) -> Self {
        Self { num, den: 1 }
    }
}

impl From<i128> for Fraction {
    fn from(num: i128) -> Self {
        Self::integer(num)
    }
}

/// A reduced fraction with a positive denominator.
#[derive(Debug, PartialEq, Eq)]
pub struct BigRational {
    inner: ReducedRatio,
}

/// `Wide` holds only values that do not fit `Small`, so equality is structural.
#[derive(Debug, PartialEq, Eq)]
enum ReducedRatio {
    Small { num: i128, den: i128 },
    Wide(Wide),
}
use ReducedRatio::Small;

#[derive(Debug, PartialEq, Eq)]
struct Wide {
    negative: bool,
    num: Magnitude,
    den: Magnitude,
}

fn small(num: i128, den: i128) -> BigRational {
    BigRational {
        inner: Small { num, den },
    }
}

fn reduced(num: i128, den: i128, f: &mut Fuel) -> R<(i128, i128)> {
    if den == 1 {
        return Ok((num, den));
    }
    let common = gcd(num.unsigned_abs(), den.unsigned_abs(), f)?;
    let common = i128::try_from(common).map_err(|_| Error::Range)?;
    Ok((num / common, den / common))
}

fn signed(negative: bool, n: &Magnitude) -> Option<i128> {
    let n = n.small()?;
    if negative {
        0i128.checked_sub_unsigned(n)
    } else {
        n.try_into().ok()
    }
}

impl Wide {
    fn of(x: &BigRational, f: &mut Fuel) -> R<Self> {
        Ok(match &x.inner {
            Small { num, den } => Self {
                negative: *num < 0,
                num: Magnitude::new(num.unsigned_abs(), f)?,
                den: Magnitude::new(den.unsigned_abs(), f)?,
            },
            ReducedRatio::Wide(x) => Self {
                negative: x.negative,
                num: x.num.copy(f)?,
                den: x.den.copy(f)?,
            },
        })
    }
    /// Store two parts without a common factor in the form that fits.
    fn settle(negative: bool, num: Magnitude, den: Magnitude) -> R<BigRational> {
        if let (Some(num), Some(den)) = (signed(negative, &num), signed(false, &den)) {
            return Ok(small(num, den));
        }
        Ok(BigRational {
            inner: ReducedRatio::Wide(Self {
                negative,
                num: num.bounded()?,
                den: den.bounded()?,
            }),
        })
    }
    fn sum(a: Self, b: Self, f: &mut Fuel) -> R<BigRational> {
        let shared = a.den.gcd(&b.den, f)?;
        let (a_den, b_den) = (a.den.part(&shared, f)?, b.den.part(&shared, f)?);
        let left = a.num.mul(&b_den, f)?;
        let right = b.num.mul(&a_den, f)?;
        let (negative, num) = if a.negative == b.negative {
            (a.negative, left.add(&right, f)?)
        } else if left.cmp(&right, f)? == Ordering::Less {
            (b.negative, right.sub(&left, f)?)
        } else {
            (a.negative, left.sub(&right, f)?)
        };
        // Both inputs are reduced, so only the shared factor can still cancel.
        let common = num.gcd(&shared, f)?;
        let den = a_den.mul(&b.den.part(&common, f)?, f)?;
        Self::settle(negative, num.part(&common, f)?, den)
    }
    /// Cancel across the two reduced inputs first, so no factor is multiplied in vain.
    fn product(a: Self, b: Self, f: &mut Fuel) -> R<BigRational> {
        let (left, right) = (a.num.gcd(&b.den, f)?, b.num.gcd(&a.den, f)?);
        let num = a.num.part(&left, f)?.mul(&b.num.part(&right, f)?, f)?;
        let den = a.den.part(&right, f)?.mul(&b.den.part(&left, f)?, f)?;
        Self::settle(a.negative != b.negative, num, den)
    }
}

impl BigRational {
    pub fn integer(n: i128, f: &mut Fuel) -> R<Self> {
        f.step(1)?;
        Ok(small(n, 1))
    }
    /// Accept only a reduced fraction with a positive denominator.
    pub fn from_wire(x: Fraction, f: &mut Fuel) -> R<Self> {
        f.step(1)?;
        if x.den == 0 {
            return Err(Error::ZeroDenominator);
        }
        if x.den < 0 || x.den != 1 && gcd(x.num.unsigned_abs(), x.den.unsigned_abs(), f)? != 1 {
            return Err(Error::Range);
        }
        Ok(small(x.num, x.den))
    }
    /// Reject a component outside `i128`.
    pub fn to_wire(&self, f: &mut Fuel) -> R<Fraction> {
        f.step(1)?;
        match self.inner {
            Small { num, den } => Ok(Fraction { num, den }),
            ReducedRatio::Wide(_) => Err(Error::Range),
        }
    }
    pub fn copy(&self, f: &mut Fuel) -> R<Self> {
        f.step(1)?;
        match self.inner {
            Small { num, den } => Ok(small(num, den)),
            ReducedRatio::Wide(_) => Ok(Self {
                inner: ReducedRatio::Wide(Wide::of(self, f)?),
            }),
        }
    }
    pub fn add(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        f.step(1)?;
        if let (Small { num: a, den: b }, Small { num: c, den: d }) = (&self.inner, &rhs.inner)
            && let Some((num, den)) = small_sum(*a, *b, *c, *d)
        {
            let (num, den) = reduced(num, den, f)?;
            return Ok(small(num, den));
        }
        Wide::sum(Wide::of(self, f)?, Wide::of(rhs, f)?, f)
    }
    pub fn sub(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        self.add(&rhs.neg(f)?, f)
    }
    pub fn mul(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        f.step(1)?;
        if let (Small { num: a, den: b }, Small { num: c, den: d }) = (&self.inner, &rhs.inner) {
            let ((a, d), (c, b)) = (reduced(*a, *d, f)?, reduced(*c, *b, f)?);
            if let (Some(num), Some(den)) = (a.checked_mul(c), b.checked_mul(d)) {
                return Ok(small(num, den));
            }
        }
        Wide::product(Wide::of(self, f)?, Wide::of(rhs, f)?, f)
    }
    pub fn div(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        if rhs.signum() == 0 {
            return Err(Error::ZeroDenominator);
        }
        if let Small { num, den } = rhs.inner
            && let Some(size) = num.checked_abs()
        {
            return self.mul(&small(den * num.signum(), size), f);
        }
        let Wide { negative, num, den } = Wide::of(rhs, f)?;
        let inverse = Wide {
            negative,
            num: den,
            den: num,
        };
        Wide::product(Wide::of(self, f)?, inverse, f)
    }
    /// Multiply by a power of ten.
    pub(crate) fn shift10(&self, power: i128, f: &mut Fuel) -> R<Self> {
        let mut out = self.copy(f)?;
        let mut left = power.unsigned_abs();
        while left > 0 {
            let part = left.min(38);
            let factor = Self::integer(10i128.pow(part as u32), f)?;
            out = if power < 0 {
                out.div(&factor, f)?
            } else {
                out.mul(&factor, f)?
            };
            left -= part;
        }
        Ok(out)
    }
    pub fn neg(&self, f: &mut Fuel) -> R<Self> {
        f.step(1)?;
        if let Small { num, den } = self.inner
            && let Some(num) = num.checked_neg()
        {
            return Ok(small(num, den));
        }
        let Wide { negative, num, den } = Wide::of(self, f)?;
        Wide::settle(!negative, num, den)
    }
    pub fn cmp(&self, rhs: &Self, f: &mut Fuel) -> R<Ordering> {
        f.step(1)?;
        let signs = self.signum().cmp(&rhs.signum());
        if signs != Ordering::Equal {
            return Ok(signs);
        }
        if let (Small { num: a, den: b }, Small { num: c, den: d }) = (&self.inner, &rhs.inner)
            && let (Some(left), Some(right)) = (a.checked_mul(*d), c.checked_mul(*b))
        {
            return Ok(left.cmp(&right));
        }
        // The cross products need no reduction, so any two stored values compare.
        let (a, b) = (Wide::of(self, f)?, Wide::of(rhs, f)?);
        let left = a.num.mul(&b.den, f)?;
        let right = b.num.mul(&a.den, f)?;
        let order = left.cmp(&right, f)?;
        Ok(if a.negative { order.reverse() } else { order })
    }
    /// Round toward negative infinity.
    pub fn floor(&self, f: &mut Fuel) -> R<Self> {
        f.step(1)?;
        if let Small { num, den } = self.inner {
            return Ok(small(num.div_euclid(den), 1));
        }
        let wide = Wide::of(self, f)?;
        let (mut num, rem) = wide.num.div_rem(&wide.den, f)?;
        let one = Magnitude::new(1, f)?;
        if wide.negative && !rem.is_zero() {
            num = num.add(&one, f)?;
        }
        Wide::settle(wide.negative, num, one)
    }
    pub fn is_integer(&self) -> bool {
        match &self.inner {
            Small { den, .. } => *den == 1,
            ReducedRatio::Wide(x) => x.den.small() == Some(1),
        }
    }
    pub fn signum(&self) -> i8 {
        match &self.inner {
            Small { num, .. } => num.signum() as i8,
            ReducedRatio::Wide(x) if x.negative => -1,
            ReducedRatio::Wide(_) => 1,
        }
    }
}

fn small_sum(a: i128, b: i128, c: i128, d: i128) -> Option<(i128, i128)> {
    if b == d {
        return Some((a.checked_add(c)?, b));
    }
    let num = a.checked_mul(d)?.checked_add(c.checked_mul(b)?)?;
    Some((num, b.checked_mul(d)?))
}
