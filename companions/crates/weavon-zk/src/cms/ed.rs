use super::fe::Fe;
use crate::{Error, Result};
use weavon_base::hash::Sha512;
const L_LOW: u128 = 27_742_317_777_372_353_535_851_937_790_883_648_493;
pub(crate) const L: [u64; 4] = [L_LOW as u64, (L_LOW >> 64) as u64, 0, 1 << 60];

pub(crate) const D: Fe = Fe::from_limbs([
    0x34dca135978a3,
    0x1a8283b156ebd,
    0x5e7a26001c029,
    0x739c663a03cbb,
    0x52036cee2b6ff,
]);

const D2: Fe = Fe::from_limbs([
    0x69b9426b2f159,
    0x35050762add7a,
    0x3cf44c0038052,
    0x6738cc7407977,
    0x2406d9dc56dff,
]);

pub(crate) const BASE: Point = Point {
    x: Fe::from_limbs([
        0x62d608f25d51a,
        0x412a4b4f6592a,
        0x75b7171a4b31d,
        0x1ff60527118fe,
        0x216936d3cd6e5,
    ]),
    y: Fe::from_limbs([
        0x6666666666658,
        0x4cccccccccccc,
        0x1999999999999,
        0x3333333333333,
        0x6666666666666,
    ]),
    z: Fe::ONE,
    t: Fe::from_limbs([
        0x68ab3a5b7dda3,
        0x00eea2a5eadbb,
        0x2af8df483c27e,
        0x332b375274732,
        0x67875f0fd78b7,
    ]),
};

#[derive(Clone, Copy)]
pub(crate) struct Point {
    pub(crate) x: Fe,
    pub(crate) y: Fe,
    pub(crate) z: Fe,
    t: Fe,
}

impl Point {
    pub(crate) const IDENTITY: Point = Point {
        x: Fe::ZERO,
        y: Fe::ONE,
        z: Fe::ONE,
        t: Fe::ZERO,
    };

    #[inline(never)]
    pub(crate) fn add(&self, other: &Point) -> Point {
        let a = self.y.sub(self.x).mul(other.y.sub(other.x));
        let b = self.y.add(self.x).mul(other.y.add(other.x));
        let c = self.t.mul(D2).mul(other.t);
        let d = self.z.add(self.z).mul(other.z);
        let (e, f, g, h) = (b.sub(a), d.sub(c), d.add(c), b.add(a));
        Point {
            x: e.mul(f),
            y: g.mul(h),
            t: e.mul(h),
            z: f.mul(g),
        }
    }

    #[inline(never)]
    pub(crate) fn double(&self) -> Point {
        let a = self.x.square();
        let b = self.y.square();
        let c = self.z.square().add(self.z.square());
        let h = a.add(b);
        let e = h.sub(self.x.add(self.y).square());
        let g = a.sub(b);
        let f = c.add(g);
        Point {
            x: e.mul(f),
            y: g.mul(h),
            t: e.mul(h),
            z: f.mul(g),
        }
    }

    fn select(self, other: Point, choice: u64) -> Point {
        Point {
            x: self.x.select(other.x, choice),
            y: self.y.select(other.y, choice),
            z: self.z.select(other.z, choice),
            t: self.t.select(other.t, choice),
        }
    }

    #[inline(never)]
    pub(crate) fn mul(&self, scalar: &[u8; 32]) -> Point {
        let mut result = Point::IDENTITY;
        for byte in scalar.iter().rev() {
            for bit in (0..8).rev() {
                result = result.double();
                let sum = result.add(self);
                result = result.select(sum, u64::from((byte >> bit) & 1));
            }
        }
        result
    }

    pub(crate) fn encode(&self) -> [u8; 32] {
        let z_inverse = self.z.invert();
        let mut bytes = self.y.mul(z_inverse).to_bytes();
        bytes[31] |= u8::from(self.x.mul(z_inverse).is_odd()) << 7;
        bytes
    }

    #[inline(never)]
    pub(crate) fn decode(bytes: &[u8; 32]) -> Option<Point> {
        let mut y_bytes = *bytes;
        let sign = y_bytes[31] >> 7 == 1;
        y_bytes[31] &= 0x7f;
        let y = Fe::from_bytes(&y_bytes);
        if y.to_bytes() != y_bytes {
            return None;
        }
        recover(y, sign)
    }

    pub(crate) fn has_small_order(&self) -> bool {
        let eight = self.double().double().double();
        eight.x.is_zero() && eight.y.equals(eight.z)
    }
}

fn recover(y: Fe, sign: bool) -> Option<Point> {
    let y2 = y.square();
    let u = y2.sub(Fe::ONE);
    let v = D.mul(y2).add(Fe::ONE);
    let v3 = v.square().mul(v);
    let v7 = v3.square().mul(v);
    let mut x = u.mul(v3).mul(u.mul(v7).pow_p58());
    let vx2 = v.mul(x.square());
    if vx2.equals(u.neg()) {
        x = x.mul(Fe::SQRT_MINUS_ONE);
    } else if !vx2.equals(u) {
        return None;
    }
    if x.is_zero() && sign {
        return None;
    }
    if x.is_odd() != sign {
        x = x.neg();
    }
    Some(Point {
        x,
        y,
        z: Fe::ONE,
        t: x.mul(y),
    })
}

fn scalar_from_le(bytes: &[u8]) -> [u64; 8] {
    let mut limbs = [0u64; 8];
    for (limb, word) in limbs.iter_mut().zip(bytes.as_chunks::<8>().0) {
        *limb = u64::from_le_bytes(*word);
    }
    limbs
}

pub(crate) fn scalar_to_le(limbs: [u64; 4]) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    for (word, limb) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(limbs) {
        *word = limb.to_le_bytes();
    }
    bytes
}

fn is_canonical_scalar(bytes: &[u8; 32]) -> bool {
    let limbs = scalar_from_le(bytes);
    for i in (0..4).rev() {
        if limbs[i] != L[i] {
            return limbs[i] < L[i];
        }
    }
    false
}

fn reduce(wide: [u64; 8]) -> [u64; 4] {
    let mut r = [0u64; 4];
    for limb in wide.iter().rev() {
        for bit in (0..64).rev() {
            let mut carry = (limb >> bit) & 1;
            for word in &mut r {
                let next = *word >> 63;
                *word = (*word << 1) | carry;
                carry = next;
            }
            let mut diff = [0u64; 4];
            let mut borrow = 0u64;
            for i in 0..4 {
                let (d1, b1) = r[i].overflowing_sub(L[i]);
                let (d2, b2) = d1.overflowing_sub(borrow);
                diff[i] = d2;
                borrow = u64::from(b1 | b2);
            }
            let keep = borrow.wrapping_neg();
            for (word, d) in r.iter_mut().zip(diff) {
                *word = (*word & keep) | (d & !keep);
            }
        }
    }
    r
}

pub(super) fn check(pk: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
    let public: &[u8; 32] = pk.try_into().map_err(|_| Error::Signature)?;
    let (rb, sb) = signature.split_at_checked(32).ok_or(Error::Signature)?;
    let rb: &[u8; 32] = rb.try_into().map_err(|_| Error::Signature)?;
    let sb: &[u8; 32] = sb.try_into().map_err(|_| Error::Signature)?;
    let a = Point::decode(public).ok_or(Error::Signature)?;
    let r = Point::decode(rb).ok_or(Error::Signature)?;
    if a.has_small_order() || r.has_small_order() || !is_canonical_scalar(sb) {
        return Err(Error::Signature);
    }
    let mut hash = Sha512::new();
    hash.update(rb);
    hash.update(pk);
    hash.update(message);
    let k = scalar_to_le(reduce(scalar_from_le(hash.finalize().as_bytes())));
    if BASE.mul(sb).encode() != r.add(&a.mul(&k)).encode() {
        return Err(Error::Signature);
    }
    Ok(())
}
