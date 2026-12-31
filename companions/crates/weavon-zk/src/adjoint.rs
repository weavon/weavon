use super::{
    circuit::{self, WIDTH, WORDS, Wide, Word},
    field::{F, ZERO},
    reduce::dot,
    sum::{G, PublicPoint},
};
use alloc::{boxed::Box, vec, vec::Vec};
use core::{cell::RefCell, ops::BitXor};

enum Op {
    Input,
    Fixed(Box<Wide>),
    Xor(usize, usize),
    Rotate(usize, usize),
    Right(usize, usize),
    Left(usize),
}
#[derive(Clone, Copy)]
struct Expr<'a> {
    tape: &'a RefCell<Vec<Op>>,
    id: usize,
}
impl<'a> Expr<'a> {
    fn push(self, op: Op) -> Self {
        let mut t = self.tape.borrow_mut();
        let id = t.len();
        t.push(op);
        Self {
            tape: self.tape,
            id,
        }
    }
}
impl BitXor for Expr<'_> {
    type Output = Self;
    fn bitxor(self, b: Self) -> Self {
        self.push(Op::Xor(self.id, b.id))
    }
}
impl Word for Expr<'_> {
    fn con(self, x: u32) -> Self {
        self.push(Op::Fixed(Box::new(Wide::default().con(x))))
    }
    fn rot(self, n: u32) -> Self {
        self.push(Op::Rotate(self.id, n as usize))
    }
    fn right(self, n: u32) -> Self {
        self.push(Op::Right(self.id, n as usize))
    }
    fn left(self) -> Self {
        self.push(Op::Left(self.id))
    }
}
pub fn linear(p: &PublicPoint, lin: &[F], w: &[F], r: [F; 3]) -> (Vec<F>, F) {
    let tape = RefCell::new(Vec::new());
    let e = Expr { tape: &tape, id: 0 };
    let row: Vec<_> = (0..WORDS).map(|_| e.push(Op::Input)).collect();
    let mask = p.mask.map(|a| e.push(Op::Fixed(Box::new(a))));
    let known = p.known.map(|a| e.push(Op::Fixed(Box::new(a))));
    let mut gates = Vec::new();
    let output = circuit::evaluate(&row, &mask, &known, |a, b, c| {
        gates.push([a.id, b.id, c.id])
    });
    let mut coef = vec![Wide::default(); tape.borrow().len()];
    for (ids, weights) in gates.iter().zip(w.as_chunks::<32>().0) {
        for (&id, &v) in ids.iter().zip(&r) {
            for (a, &b) in coef[id].0.iter_mut().zip(weights) {
                *a ^= b * v;
            }
        }
    }
    let t = r[2] * w[G];
    let mut fixed = t * p.link.c;
    for (words, &s) in [&row[..8], &output[..], &row[8..16], &row[16..24]]
        .into_iter()
        .zip(&p.link.w)
    {
        let scale = s * t;
        for (v, bits) in words.iter().zip(lin.as_chunks::<32>().0) {
            for (x, &y) in coef[v.id].0.iter_mut().zip(bits) {
                *x ^= scale * y;
            }
        }
    }
    for (i, op) in tape.borrow().iter().enumerate().rev() {
        let v = coef[i];
        match *op {
            Op::Input => {}
            Op::Fixed(ref x) => fixed ^= dot(&v.0, &x.0),
            Op::Xor(a, b) => {
                coef[a] = coef[a] ^ v;
                coef[b] = coef[b] ^ v;
            }
            Op::Rotate(a, n) => coef[a] = coef[a] ^ v.rot((32 - n) as u32),
            Op::Right(a, n) => {
                for j in n..32 {
                    coef[a].0[j] ^= v.0[j - n];
                }
            }
            Op::Left(a) => coef[a] = coef[a] ^ v.right(1),
        }
    }
    let mut out = vec![ZERO; WIDTH.next_power_of_two()];
    for (a, b) in out.as_chunks_mut::<32>().0.iter_mut().zip(&coef[..WORDS]) {
        *a = b.0;
    }
    (out, fixed)
}
