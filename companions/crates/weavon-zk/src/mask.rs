use super::{
    code::{K, QUERIES},
    field::{BITS, ONE, ZERO},
    reduce::{dot, weights},
    sum::Point,
    *,
};
pub const COUNT: usize = PACK * BITS;
pub const BYTES: usize = COUNT * LIMB * D;

pub fn stripes(h: usize) -> usize {
    STRIPES.min(1 << ((K - QUERIES) / (h + BITS)).ilog2())
}
pub fn width(h: usize) -> usize {
    circuit::WIDTH / PACK / stripes(h)
}
pub fn offset(h: usize, s: usize) -> usize {
    QUERIES + s * (h + BITS)
}
pub struct Ring {
    bit: Vec<F>,
    stripe: Vec<F>,
    lane: Vec<F>,
}
impl Ring {
    pub fn new(p: &Point) -> Self {
        let b = PACK.ilog2() as usize;
        let s = stripes(p.weights.len()).ilog2() as usize;
        Self {
            bit: weights(&p.xs[..b]),
            stripe: weights(&p.xs[b..b + s]),
            lane: weights(&p.xs[b + s..]),
        }
    }
    pub fn tensor(&self, wires: &[F]) -> Vec<F> {
        let mut t = vec![ZERO; COUNT];
        for (chunk, &l) in wires.chunks_exact(PACK * self.stripe.len()).zip(&self.lane) {
            let mut values = [ZERO; PACK];
            for (b, &s) in chunk.as_chunks::<PACK>().0.iter().zip(&self.stripe) {
                for (x, &y) in values.iter_mut().zip(b) {
                    *x ^= y * s;
                }
            }
            for (j, v) in values.into_iter().enumerate() {
                for (k, mut a) in v.0.into_iter().enumerate() {
                    while a != 0 {
                        t[(PACK * k + a.trailing_zeros() as usize) * PACK + j] ^= l;
                        a &= a - 1;
                    }
                }
            }
        }
        t
    }
    pub fn recover(&self, t: &[F]) -> F {
        t.as_chunks::<PACK>()
            .0
            .iter()
            .enumerate()
            .fold(ZERO, |s, (i, row)| s ^ (dot(row, &self.bit) * F::basis(i)))
    }
    pub fn project(&self, p: &Point, t: &[F], seed: Hash) -> Projection {
        let mut c = Coins::new(tagged(13, &[&seed]));
        let theta: Vec<_> = (0..BITS).map(|_| c.field()).collect();
        let left = Map::new(&theta);
        let right = Map::new(&(0..BITS).map(|_| c.field()).collect::<Vec<_>>());
        let h = p.weights.len();
        let mut row = vec![ZERO; K];
        for (s, &w) in self.stripe.iter().enumerate() {
            let a = &mut row[offset(h, s)..];
            for (v, &y) in a.iter_mut().zip(&p.weights) {
                *v = left.apply(w * y);
            }
            for k in 0..BITS {
                a[h + k] = left.apply(w * p.z * F::basis(k));
            }
        }
        let col = self.lane[..width(h)]
            .iter()
            .map(|&v| right.apply(v))
            .collect();
        let target = theta
            .iter()
            .zip(t.as_chunks::<PACK>().0)
            .fold(ZERO, |s, (&a, r)| {
                let b = r
                    .iter()
                    .enumerate()
                    .fold(ZERO, |b, (j, &x)| b ^ right.apply(x).scale(1 << j));
                s ^ (b * a)
            });
        Projection { row, col, target }
    }
}
pub struct Projection {
    pub row: Vec<F>,
    pub col: Vec<F>,
    pub target: F,
}
struct Map(Vec<[F; 256]>);
impl Map {
    fn new(bits: &[F]) -> Self {
        let mut lut = Vec::new();
        for b in bits.as_chunks::<8>().0 {
            let mut t = [ZERO; 256];
            for i in 1..256usize {
                t[i] = t[i & (i - 1)] ^ b[i.trailing_zeros() as usize];
            }
            lut.push(t);
        }
        Self(lut)
    }
    fn apply(&self, v: F) -> F {
        v.0.iter()
            .zip(self.0.as_chunks::<LIMB>().0)
            .fold(ZERO, |s, (&a, t)| {
                t.iter()
                    .zip(a.to_le_bytes())
                    .fold(s, |x, (table, i)| x ^ table[i as usize])
            })
    }
}
pub fn row_masks(p: &Point) -> Vec<F> {
    let mut b = vec![ZERO; K];
    b[QUERIES..QUERIES + p.mask.len()].copy_from_slice(&p.mask);
    b
}
pub fn aux_weights(v: &mut Vec<F>, terms: &[F]) {
    for &t in terms {
        for j in 0..D {
            v.push(t * F::basis(PACK * j));
        }
    }
}
pub fn test_weights(seed: Hash, n: usize) -> Vec<F> {
    let mut c = Coins::new(tagged(15, &[&seed]));
    let mut a: Vec<_> = (0..n - D).map(|_| c.field()).collect();
    aux_weights(&mut a, &[ONE]);
    a
}
