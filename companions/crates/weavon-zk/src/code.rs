use super::{
    Base, F, FOLDS,
    field::{ZERO, tables},
};
use alloc::{vec, vec::Vec};

pub const K: usize = super::DIMENSION;
pub const N: usize = super::LENGTH;
pub const QUERIES: usize = super::Q;
pub const ARITY: usize = 8;
pub const STEPS: usize = 3;
pub const LAST: usize = N >> (FOLDS * STEPS);
pub struct Code {
    factor: Vec<Vec<Base>>,
}
impl Code {
    pub fn new() -> Self {
        let t = tables();
        let mut x: Vec<_> = (0..N).map(|i| i as Base).collect();
        let mut factor = Vec::new();
        for level in 0..N.ilog2() {
            let h = 1 << level;
            let b = x[h];
            let inv = t.inv(b);
            factor.push(x.iter().step_by(h * 2).map(|&a| t.prod(a, inv)).collect());
            for a in &mut x {
                *a = t.prod(*a, *a ^ b);
            }
        }
        Self { factor }
    }
    pub fn encode(&self, a: &mut [Base], start: usize) {
        let t = tables();
        for (i, tab) in self.factor[start..].iter().enumerate().rev() {
            let h = 1 << i;
            for (pair, &m) in a.chunks_exact_mut(h * 2).zip(tab) {
                let (lo, hi) = pair.split_at_mut(h);
                for (u, v) in lo.iter_mut().zip(hi) {
                    *u ^= t.prod(m, *v);
                    *v ^= *u;
                }
            }
        }
    }
    pub fn extend(&self, src: &[F], start: usize) -> Vec<F> {
        let n = N >> start;
        let mut a = vec![0; n];
        let mut out = vec![ZERO; n];
        for j in 0..super::D {
            for (v, x) in a.iter_mut().zip(src) {
                *v = x.0[j]
            }
            a[src.len()..].fill(0);
            self.encode(&mut a, start);
            for (y, &x) in out.iter_mut().zip(&a) {
                y.0[j] = x;
            }
        }
        out
    }
    pub fn decode_final(&self, a: &mut [F]) {
        for (i, tab) in self.factor[FOLDS * STEPS..].iter().enumerate() {
            let h = 1 << i;
            for (pair, &m) in a.chunks_exact_mut(h * 2).zip(tab) {
                let (lo, hi) = pair.split_at_mut(h);
                for (u, v) in lo.iter_mut().zip(hi) {
                    *v ^= *u;
                    *u ^= v.scale(m);
                }
            }
        }
    }
    pub fn fold(&self, mut coset: [F; ARITY], mut group: usize, start: usize, xs: &[F]) -> F {
        #[cfg(test)]
        let expected = super::reference::fold(coset, group, start, xs);
        group *= ARITY;
        for (i, &x) in xs.iter().enumerate() {
            group >>= 1;
            for j in 0..(ARITY >> (i + 1)) {
                let b = coset[2 * j] ^ coset[2 * j + 1];
                let a = coset[2 * j] ^ b.scale(self.factor[start + i][group + j]);
                coset[j] = a ^ ((a ^ b) * x);
            }
        }
        #[cfg(test)]
        assert_eq!(coset[0], expected);
        coset[0]
    }
}
#[cfg(test)]
mod tests {
    use super::super::{Coins, field::ONE};
    use super::*;
    #[test]
    fn additive_code() {
        let c = Code::new();
        let mut rng = Coins::new([3; 32]);
        let mut a: Vec<_> = (0..K).map(|_| rng.field()).collect();
        for start in (0..FOLDS * STEPS).step_by(STEPS) {
            let f = c.extend(&a, start);
            let x: [_; STEPS] = core::array::from_fn(|_| rng.field());
            for &r in &x {
                a = a
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| p[0] ^ ((p[0] ^ p[1]) * r))
                    .collect();
            }
            let mut y = c.extend(&a, start + STEPS);
            for (j, v) in f.as_chunks::<ARITY>().0.iter().enumerate().step_by(17) {
                assert_eq!(c.fold(*v, j, start, &x), y[j]);
            }
            if start + STEPS == FOLDS * STEPS {
                c.decode_final(&mut y);
                assert_eq!(y[..a.len()], a);
                assert!(y[a.len()..].iter().all(|&v| v == ZERO));
            }
        }
        let mut basis = vec![ZERO; K];
        basis[1] = ONE;
        let f = c.extend(&basis, 0);
        for (j, x) in f.into_iter().enumerate() {
            assert_eq!(x, ONE.scale(j as Base));
        }
    }
}
