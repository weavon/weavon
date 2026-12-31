use core::ops::{BitXor, BitXorAssign, Mul};

pub const D: usize = 7;
pub const BITS: usize = 32 * D;
pub struct Tables;
pub fn tables() -> Tables {
    Tables
}
impl Tables {
    #[inline(always)]
    pub fn prod(&self, x: u32, y: u32) -> u32 {
        let t = crate::binary16::tables();
        let (a, b) = (x as u16, (x >> 16) as u16);
        let (c, d) = (y as u16, (y >> 16) as u16);
        let ac = t.prod(a, c);
        let bd = t.prod(b, d);
        let high = t.prod(a ^ b, c ^ d) ^ ac;
        u32::from(ac ^ t.prod(bd, 0x2000)) | (u32::from(high) << 16)
    }
    pub fn inv(&self, x: u32) -> u32 {
        let mut y = x;
        for _ in 1..31 {
            y = self.prod(self.prod(y, y), x);
        }
        self.prod(y, y)
    }
}
#[derive(Debug, Default, Copy, Clone, Eq, PartialEq)]
pub struct F(pub [u32; D]);
pub const ZERO: F = F([0; D]);
pub const ONE: F = F([1, 0, 0, 0, 0, 0, 0]);
impl F {
    pub fn basis(i: usize) -> Self {
        let mut a = ZERO;
        a.0[i / 32] = 1 << (i % 32);
        a
    }
    pub fn scale(self, b: u32) -> Self {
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
    let mut c = [0u32; 2 * D - 1];
    for (i, x) in a.0.into_iter().enumerate() {
        for (j, y) in b.0.into_iter().enumerate() {
            c[i + j] ^= t.prod(x, y);
        }
    }
    for i in (D..2 * D - 1).rev() {
        c[i - D] ^= c[i];
        c[i - D + 1] ^= c[i];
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
    fn extension_basis() {
        for i in 0..BITS {
            let v = F::basis(i);
            assert_eq!(v * v.inv(), ONE);
            assert_eq!(v * ONE, v);
        }
        let mut y = F::basis(32);
        for _ in 0..32 {
            y = y * y
        }
        assert_ne!(y, F::basis(32));
        for _ in 32..BITS {
            y = y * y
        }
        assert_eq!(y, F::basis(32));
        assert_eq!(tables().prod(0x10000, 0x10000), 0x12000);
    }
}
