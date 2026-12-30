use super::{
    grid::{Grid, bytes},
    net::{Bit, Bits, I, Kind, Logic, O, literal},
};
use crate::{
    Error, Result,
    cms::{
        ed::{BASE, D, L, Point, scalar_to_le},
        fe::Fe,
    },
};
use alloc::{vec, vec::Vec};

type Pair = [Bits; 2];

fn affine(table: &[Point], negate: bool) -> Vec<[u8; 64]> {
    let mut product = Fe::ONE;
    let mut prefix = Vec::with_capacity(table.len());
    for p in table {
        prefix.push(product);
        product = product.mul(p.z);
    }
    let mut inv = product.invert();
    let mut out = vec![[0; 64]; table.len()];
    for ((p, z), v) in table.iter().zip(prefix).zip(&mut out).rev() {
        let reciprocal = inv.mul(z);
        inv = inv.mul(p.z);
        let x = p.x.mul(reciprocal);
        v[..32].copy_from_slice(&if negate { x.neg() } else { x }.to_bytes());
        v[32..].copy_from_slice(&p.y.mul(reciprocal).to_bytes());
    }
    out
}

fn field(v: &[Bit]) -> Fe {
    let mut t = [0; 32];
    t.copy_from_slice(&bytes(&[v, &[O]].concat()));
    Fe::from_bytes(&t)
}

impl Grid {
    fn select_point(&mut self, index: &[Bit], table: &[[u8; 64]]) -> Pair {
        let start = self.xors.len();
        let mut flags = vec![I];
        for &bit in index {
            let n = flags.len();
            for i in 0..n {
                let flag = self.and(flags[i], bit);
                flags[i] = self.xor(flags[i], flag);
                flags.push(flag);
            }
        }
        let mut out = [O; 512];
        for (points, block) in table.chunks(8).zip(flags.chunks(8)) {
            let mut sums = [O; 256];
            for (j, &v) in block.iter().enumerate() {
                for k in 0..1 << j {
                    sums[k + (1 << j)] = self.xor(sums[k], v);
                }
            }
            for (i, b) in out.iter_mut().enumerate() {
                let m = points
                    .iter()
                    .rev()
                    .fold(0, |acc, p| (acc << 1) | ((p[i / 8] >> (i % 8)) & 1));
                *b = self.xor(*b, sums[m as usize]);
            }
        }
        self.selectors.push(start..self.xors.len());
        [out[..255].to_vec(), out[256..511].to_vec()]
    }
    fn mul_p(&mut self, x: &[Bit], y: &[Bit]) -> Bits {
        self.apply(Kind::Field, &[x, y].concat())
    }
    fn sum_p(&mut self, x: &[Bit], y: &[Bit]) -> Bits {
        self.apply(Kind::FieldSum, &[x, y].concat())
    }
    fn point_add(&mut self, [a, b]: &Pair, [u, v]: &Pair) -> Pair {
        let av = self.mul_p(a, v);
        let bu = self.mul_p(b, u);
        let au = self.mul_p(a, u);
        let bv = self.mul_p(b, v);
        let abuv = self.mul_p(&av, &bu);
        let t = self.mul_p(&abuv, &literal(&D.to_bytes())[..255]);
        let sx = self.sum_p(&av, &bu);
        let sy = self.sum_p(&au, &bv);
        let (x, y) = if self.proving {
            let d = field(&t);
            (
                field(&sx).mul(Fe::ONE.add(d).invert()).to_bytes(),
                field(&sy).mul(Fe::ONE.sub(d).invert()).to_bytes(),
            )
        } else {
            ([0; 32], [0; 32])
        };
        let mut x = self.input(&x);
        x.pop();
        let mut y = self.input(&y);
        y.pop();
        let xt = self.mul_p(&x, &t);
        let yt = self.mul_p(&y, &t);
        let left = self.sum_p(&x, &xt);
        let right = self.sum_p(&sy, &yt);
        self.equal(&left, &sx);
        self.equal(&right, &y);
        [x, y]
    }
    pub fn ed25519(&mut self, key: &[u8], msg: &[Bit], sig: &[Bit]) -> Result<()> {
        let key = key.try_into().map_err(|_| Error::Statement)?;
        let a = Point::decode(key).ok_or(Error::Statement)?;
        let order = scalar_to_le(L);
        if a.has_small_order() || a.mul(&order).encode() != Point::IDENTITY.encode() {
            return Err(Error::Statement);
        }
        let (r, s) = sig.split_at(256);
        let canonical = self.less(s, &literal(&order));
        self.equal(&[canonical], &[I]);
        let hash = self.sha(&[r, &literal(key), msg].concat(), true);
        let reduced = self.modulo(&hash, &order);
        let mut result: Option<Pair> = None;
        for (mut base, scalar, negate) in [(BASE, s, false), (a, reduced.as_slice(), true)] {
            for digit in scalar.chunks(8) {
                let mut table = Vec::with_capacity(256);
                let mut p = Point::IDENTITY;
                for _ in 0..256 {
                    table.push(p);
                    p = p.add(&base);
                }
                base = p;
                let point = self.select_point(digit, &affine(&table, negate));
                result = Some(match result {
                    None => point,
                    Some(acc) => self.point_add(&acc, &point),
                });
            }
        }
        let [x, y] = result.ok_or(Error::Constraint)?;
        let mut prime = [255; 32];
        prime[0] = 237;
        prime[31] = 127;
        let lt = self.less(&x, &literal(&prime)[..255]);
        self.equal(&[lt], &[I]);
        self.equal(&y, &r[..255]);
        self.equal(&[x[0]], &r[255..]);
        let mut zero = I;
        for bit in x {
            let inv = self.not(bit);
            zero = self.and(zero, inv);
        }
        self.zero(zero);
        Ok(())
    }
}
