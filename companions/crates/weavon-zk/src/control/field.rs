use crate::binary16::P;
use core::ops::{BitXor, BitXorAssign, Mul};

pub use crate::binary16::tables;
pub const D: usize = 11;
pub const BITS: usize = 16 * D;
#[derive(Debug, Default, Copy, Clone, Eq, PartialEq)]
pub struct F(pub [u16; D]);
pub const ZERO: F = F([0; D]);
pub const ONE: F = F([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
impl F {
    pub fn basis(i: usize) -> Self {
        let mut a = ZERO;
        a.0[i / 16] = 1 << (i % 16);
        a
    }
    pub fn scale(self, b: u16) -> Self {
        let t = tables();
        F(self.0.map(|x| t.prod(x, b)))
    }
    pub fn pow(self, mut n: u32) -> Self {
        let mut x = self;
        let mut r = ONE;
        while n != 0 {
            if n & 1 == 1 {
                r = r * x;
            }
            x = x * x;
            n >>= 1;
        }
        r
    }
    #[cfg(test)]
    pub fn inv(self) -> Self {
        assert_ne!(self, ZERO);
        let mut x = self;
        for _ in 1..BITS - 1 {
            x = x * x * self;
        }
        x * x
    }
    pub fn eval(a: &[F], x: F) -> F {
        a.iter().rev().fold(ZERO, |s, &v| (s * x) ^ v)
    }
}
impl BitXorAssign for F {
    #[inline(always)]
    fn bitxor_assign(&mut self, b: Self) {
        for i in 0..D {
            self.0[i] ^= b.0[i]
        }
    }
}
impl BitXor for F {
    type Output = Self;
    #[inline(always)]
    fn bitxor(mut self, b: Self) -> Self {
        self ^= b;
        self
    }
}
fn product(a: F, b: F) -> F {
    let t = tables();
    let mut c = [0u16; 2 * D - 1];
    let l = b.0.map(|v| t.log[v as usize]);
    for (i, x) in a.0.into_iter().enumerate() {
        let offset = t.log[x as usize] as usize;
        let e = &t.exp[offset..=offset + 2 * P];
        for j in 0..D {
            c[i + j] ^= e[l[j] as usize];
        }
    }
    for i in (D..2 * D - 1).rev() {
        c[i - D] ^= c[i];
        c[i - D + 2] ^= c[i];
    }
    F(core::array::from_fn(|i| c[i]))
}
impl Mul for F {
    type Output = F;
    fn mul(self, b: F) -> F {
        product(self, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fields() {
        let t = tables();
        for i in 1..=u16::MAX {
            assert_eq!(t.prod(i, t.inv(i)), 1);
        }
        let mut x = F::basis(16);
        for _ in 0..BITS {
            x = x * x;
        }
        assert_eq!(x, F::basis(16));
        for i in 0..BITS {
            let a = F::basis(i);
            assert_eq!(a * a.inv(), ONE);
            assert_eq!(a * (a ^ ONE), (a * a) ^ a);
        }
        let mut y = F::basis(16);
        for _ in 0..16 {
            y = y * y;
        }
        assert_ne!(y, F::basis(16));
    }
}
