use crate::{Error, R, V, grammar::charge};
use core::cmp::Ordering;
use weavon_base::Fuel;

/// Each part of a reduced fraction has at most 131,072 bits.
const LIMBS: usize = 4096;
/// A cross product before reduction has twice that size, a carry and a shift.
const SCRATCH: usize = 2 * LIMBS + 2;

/// A nonnegative integer in little-endian limbs without a zero top limb.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Magnitude(V<u32>);

fn zeroed(len: usize, f: &mut Fuel) -> R<V<u32>> {
    if len > SCRATCH {
        return Err(Error::Range);
    }
    f.step(len)?;
    let mut limbs = V::new();
    limbs.try_reserve_exact(len, f)?;
    for _ in 0..len {
        limbs.push(0, f)?;
    }
    Ok(limbs)
}

fn trimmed(mut limbs: V<u32>) -> Magnitude {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
    Magnitude(limbs)
}

impl Magnitude {
    pub(super) fn new(mut n: u128, f: &mut Fuel) -> R<Self> {
        let mut limbs = zeroed(4, f)?;
        for limb in limbs.iter_mut() {
            *limb = n as u32;
            n >>= 32;
        }
        Ok(trimmed(limbs))
    }
    pub(super) fn small(&self) -> Option<u128> {
        (self.0.len() <= 4).then(|| {
            self.0
                .iter()
                .rev()
                .fold(0, |n, &limb| n << 32 | u128::from(limb))
        })
    }
    /// Reject a part that a value may not keep.
    pub(super) fn bounded(self) -> R<Self> {
        if self.0.len() > LIMBS {
            return Err(Error::Range);
        }
        Ok(self)
    }
    pub(super) fn is_zero(&self) -> bool {
        self.0.is_empty()
    }
    pub(super) fn copy(&self, f: &mut Fuel) -> R<Self> {
        f.step(self.0.len())?;
        let mut limbs = V::new();
        limbs.try_reserve_exact(self.0.len(), f)?;
        limbs.extend_from_slice(&self.0, f)?;
        Ok(Self(limbs))
    }
    pub(super) fn cmp(&self, rhs: &Self, f: &mut Fuel) -> R<Ordering> {
        f.step(self.0.len().min(rhs.0.len()) + 1)?;
        let by_limb = || self.0.iter().rev().cmp(rhs.0.iter().rev());
        Ok(self.0.len().cmp(&rhs.0.len()).then_with(by_limb))
    }
    pub(super) fn add(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        let (long, short) = if self.0.len() < rhs.0.len() {
            (rhs, self)
        } else {
            (self, rhs)
        };
        let mut out = zeroed(long.0.len() + 1, f)?;
        let mut carry = 0;
        for (i, slot) in out.iter_mut().enumerate() {
            let limb = |n: &Self| u64::from(n.0.get(i).copied().unwrap_or(0));
            carry += limb(long) + limb(short);
            *slot = carry as u32;
            carry >>= 32;
        }
        Ok(trimmed(out))
    }
    /// The caller supplies `rhs <= self`.
    pub(super) fn sub(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        let mut out = zeroed(self.0.len(), f)?;
        let mut borrow = false;
        for (i, slot) in out.iter_mut().enumerate() {
            let (n, a) = self.0[i].overflowing_sub(rhs.0.get(i).copied().unwrap_or(0));
            let (n, b) = n.overflowing_sub(borrow.into());
            *slot = n;
            borrow = a || b;
        }
        if borrow {
            return Err(Error::Range);
        }
        Ok(trimmed(out))
    }
    pub(super) fn mul(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        charge(self.0.len(), rhs.0.len(), f)?;
        let mut out = zeroed(self.0.len() + rhs.0.len(), f)?;
        for (i, &a) in self.0.iter().enumerate() {
            let mut carry = 0;
            for (slot, &b) in out[i..].iter_mut().zip(rhs.0.iter()) {
                carry += u64::from(a) * u64::from(b) + u64::from(*slot);
                *slot = carry as u32;
                carry >>= 32;
            }
            if let Some(slot) = out.get_mut(i + rhs.0.len()) {
                *slot = carry as u32;
            }
        }
        Ok(trimmed(out))
    }
    fn shifted(&self, bits: u32, f: &mut Fuel) -> R<V<u32>> {
        let mut out = zeroed(self.0.len() + 1, f)?;
        let mut carry = 0;
        for (i, slot) in out.iter_mut().enumerate() {
            carry |= u64::from(self.0.get(i).copied().unwrap_or(0)) << bits;
            *slot = carry as u32;
            carry >>= 32;
        }
        Ok(out)
    }
    /// The quotient by a known divisor.
    pub(super) fn part(&self, divisor: &Self, f: &mut Fuel) -> R<Self> {
        if divisor.small() == Some(1) {
            return self.copy(f);
        }
        Ok(self.div_rem(divisor, f)?.0)
    }
    /// Quotient and remainder by Knuth's Algorithm D.
    pub(super) fn div_rem(&self, rhs: &Self, f: &mut Fuel) -> R<(Self, Self)> {
        let top = *rhs.0.last().ok_or(Error::ZeroDenominator)?;
        if self.cmp(rhs, f)? == Ordering::Less {
            return Ok((Self(V::new()), self.copy(f)?));
        }
        let n = rhs.0.len();
        let digits = self.0.len() - n + 1;
        charge(digits, n + 1, f)?;
        let mut quotient = zeroed(digits, f)?;
        if n == 1 {
            let mut rem = 0;
            for (slot, &limb) in quotient.iter_mut().zip(self.0.iter()).rev() {
                rem = rem << 32 | u64::from(limb);
                *slot = (rem / u64::from(top)) as u32;
                rem %= u64::from(top);
            }
            return Ok((trimmed(quotient), Self::new(rem.into(), f)?));
        }
        let bits = top.leading_zeros();
        let divisor = rhs.shifted(bits, f)?;
        let mut rest = self.shifted(bits, f)?;
        let (lead, next) = (u64::from(divisor[n - 1]), u64::from(divisor[n - 2]));
        for (j, slot) in quotient.iter_mut().enumerate().rev() {
            let head = u64::from(rest[j + n]) << 32 | u64::from(rest[j + n - 1]);
            let (mut guess, mut over) = (head / lead, head % lead);
            while guess >> 32 != 0 || guess * next > (over << 32 | u64::from(rest[j + n - 2])) {
                guess -= 1;
                over += lead;
                if over >> 32 != 0 {
                    break;
                }
            }
            let (mut carry, mut borrow) = (0, false);
            for (i, limb) in rest[j..=j + n].iter_mut().enumerate() {
                carry += guess * u64::from(divisor[i]);
                let (x, a) = limb.overflowing_sub(carry as u32);
                let (x, b) = x.overflowing_sub(borrow.into());
                *limb = x;
                borrow = a || b;
                carry >>= 32;
            }
            if borrow {
                guess -= 1;
                let mut carry = 0;
                for (i, limb) in rest[j..=j + n].iter_mut().enumerate() {
                    carry += u64::from(*limb) + u64::from(divisor[i]);
                    *limb = carry as u32;
                    carry >>= 32;
                }
            }
            *slot = guess as u32;
        }
        let mut rem = zeroed(n, f)?;
        for (i, slot) in rem.iter_mut().enumerate() {
            let wide = u64::from(rest[i + 1]) << 32 | u64::from(rest[i]);
            *slot = (wide >> bits) as u32;
        }
        Ok((trimmed(quotient), trimmed(rem)))
    }
    pub(super) fn gcd(&self, rhs: &Self, f: &mut Fuel) -> R<Self> {
        let (mut a, mut b) = (self.copy(f)?, rhs.copy(f)?);
        while !b.is_zero() {
            if let (Some(x), Some(y)) = (a.small(), b.small()) {
                return Self::new(gcd(x, y, f)?, f);
            }
            let (_, rem) = a.div_rem(&b, f)?;
            a = core::mem::replace(&mut b, rem);
        }
        Ok(a)
    }
}

pub(super) fn gcd(mut a: u128, mut b: u128, f: &mut Fuel) -> R<u128> {
    while b != 0 {
        f.step(1)?;
        (a, b) = match (u64::try_from(a), u64::try_from(b)) {
            (Ok(x), Ok(y)) => (b, u128::from(x % y)),
            _ => (b, a % b),
        };
    }
    Ok(a)
}
