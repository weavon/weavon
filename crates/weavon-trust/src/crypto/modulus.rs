use std::cmp::Ordering;

pub(super) type Limbs = Vec<u64>;

/// An odd modulus `n` with Montgomery multiplication. `r` is 2 to the power
/// of the bits of the limbs, and [`Modulus::mul`] returns `a * b / r mod n`.
pub(super) struct Modulus {
    n: Limbs,
    minus_n_inverse: u64,
    r: Limbs,
    r_squared: Limbs,
    byte_len: usize,
}

impl Modulus {
    pub(super) fn new(bytes: &[u8]) -> Option<Self> {
        let first = bytes.iter().position(|&byte| byte != 0)?;
        let bytes = &bytes[first..];
        if bytes.last()? & 1 == 0 || bytes == [1] {
            return None;
        }
        let n = limbs_of(bytes, bytes.len().div_ceil(8));
        let mut inverse = 1u64;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(n[0].wrapping_mul(inverse)));
        }
        let mut modulus = Modulus {
            minus_n_inverse: inverse.wrapping_neg(),
            r: Vec::new(),
            r_squared: Vec::new(),
            byte_len: bytes.len(),
            n,
        };
        let bits = modulus.n.len() * 64;
        let mut power = vec![0; modulus.n.len()];
        power[0] = 1;
        for _ in 0..bits {
            power = modulus.add(&power, &power);
        }
        modulus.r = power.clone();
        for _ in 0..bits {
            power = modulus.add(&power, &power);
        }
        modulus.r_squared = power;
        Some(modulus)
    }

    pub(super) fn byte_len(&self) -> usize {
        self.byte_len
    }

    pub(super) fn number(&self, bytes: &[u8]) -> Option<Limbs> {
        let first = bytes
            .iter()
            .position(|&byte| byte != 0)
            .unwrap_or(bytes.len());
        let bytes = &bytes[first..];
        if bytes.len() > self.byte_len {
            return None;
        }
        let number = self.limbs(bytes);
        (compare(&number, &self.n) == Ordering::Less).then_some(number)
    }

    pub(super) fn limbs(&self, bytes: &[u8]) -> Limbs {
        limbs_of(bytes, self.n.len())
    }

    pub(super) fn reduce_once(&self, number: &[u64]) -> Limbs {
        match compare(number, &self.n) {
            Ordering::Less => number.to_vec(),
            _ => subtract(number, &self.n).0,
        }
    }

    pub(super) fn to_montgomery(&self, number: &[u64]) -> Limbs {
        self.mul(number, &self.r_squared)
    }

    pub(super) fn montgomery_reduce(&self, value: &[u64]) -> Limbs {
        let mut one = vec![0; self.n.len()];
        one[0] = 1;
        self.mul(value, &one)
    }

    pub(super) fn one(&self) -> Limbs {
        self.r.clone()
    }

    pub(super) fn add(&self, a: &[u64], b: &[u64]) -> Limbs {
        let mut carry = 0u128;
        let sum: Limbs = a
            .iter()
            .zip(b)
            .map(|(&a, &b)| {
                carry += u128::from(a) + u128::from(b);
                let limb = carry as u64;
                carry >>= 64;
                limb
            })
            .collect();
        if carry == 0 && compare(&sum, &self.n) == Ordering::Less {
            return sum;
        }
        subtract(&sum, &self.n).0
    }

    pub(super) fn sub(&self, a: &[u64], b: &[u64]) -> Limbs {
        match subtract(a, b) {
            (difference, false) => difference,
            (_, true) => subtract(a, &subtract(b, &self.n).0).0,
        }
    }

    pub(super) fn mul(&self, a: &[u64], b: &[u64]) -> Limbs {
        let len = self.n.len();
        let mut out = vec![0u64; len + 2];
        for &digit in a {
            let mut carry = 0u128;
            for (slot, &other) in out.iter_mut().zip(b) {
                carry += u128::from(*slot) + u128::from(digit) * u128::from(other);
                *slot = carry as u64;
                carry >>= 64;
            }
            carry += u128::from(out[len]);
            out[len] = carry as u64;
            out[len + 1] = (carry >> 64) as u64;

            let factor = u128::from(out[0].wrapping_mul(self.minus_n_inverse));
            let mut carry = (u128::from(out[0]) + factor * u128::from(self.n[0])) >> 64;
            for at in 1..len {
                carry += u128::from(out[at]) + factor * u128::from(self.n[at]);
                out[at - 1] = carry as u64;
                carry >>= 64;
            }
            carry += u128::from(out[len]);
            out[len - 1] = carry as u64;
            out[len] = out[len + 1] + (carry >> 64) as u64;
        }
        let high = out[len];
        out.truncate(len);
        if high == 0 && compare(&out, &self.n) == Ordering::Less {
            return out;
        }
        subtract(&out, &self.n).0
    }

    pub(super) fn pow(&self, value: &[u64], exponent: &[u8]) -> Limbs {
        let mut result = self.one();
        for byte in exponent {
            for bit in (0..8).rev() {
                result = self.mul(&result, &result);
                if byte >> bit & 1 == 1 {
                    result = self.mul(&result, value);
                }
            }
        }
        result
    }

    pub(super) fn invert_modulo_prime(&self, value: &[u64]) -> Limbs {
        let mut two = vec![0; self.n.len()];
        two[0] = 2;
        self.pow(value, &self.bytes(&subtract(&self.n, &two).0))
    }

    pub(super) fn sqrt_modulo_prime_3_mod_4(&self, value: &[u64]) -> Option<Limbs> {
        if self.n.first()? & 3 != 3 {
            return None;
        }
        let mut sum = self.n.clone();
        let mut carry = 1u64;
        for limb in &mut sum {
            let (next, overflow) = limb.overflowing_add(carry);
            *limb = next;
            carry = u64::from(overflow);
        }
        let mut exponent = vec![0u64; sum.len()];
        for at in 0..sum.len() {
            let high = sum.get(at + 1).copied().unwrap_or(carry);
            exponent[at] = (sum[at] >> 2) | (high << 62);
        }
        let root = self.pow(value, &self.bytes(&exponent));
        (self.mul(&root, &root) == value).then_some(root)
    }

    pub(super) fn bytes(&self, number: &[u64]) -> Vec<u8> {
        let mut bytes: Vec<u8> = number.iter().flat_map(|limb| limb.to_le_bytes()).collect();
        bytes.truncate(self.byte_len);
        bytes.reverse();
        bytes
    }
}

pub(super) fn is_zero(number: &[u64]) -> bool {
    number.iter().all(|&limb| limb == 0)
}

fn limbs_of(bytes: &[u8], len: usize) -> Limbs {
    let mut limbs: Limbs = bytes
        .rchunks(8)
        .map(|chunk| {
            chunk
                .iter()
                .fold(0, |limb, &byte| limb << 8 | u64::from(byte))
        })
        .collect();
    limbs.resize(len, 0);
    limbs
}

fn compare(a: &[u64], b: &[u64]) -> Ordering {
    a.iter().rev().cmp(b.iter().rev())
}

fn subtract(a: &[u64], b: &[u64]) -> (Limbs, bool) {
    let mut borrow = false;
    let difference = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| {
            let (first, under) = a.overflowing_sub(b);
            let (limb, under_again) = first.overflowing_sub(u64::from(borrow));
            borrow = under || under_again;
            limb
        })
        .collect();
    (difference, borrow)
}
