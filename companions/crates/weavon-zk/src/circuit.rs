use super::{
    field::{F, ONE, ZERO},
    hash::{K, words},
};
use core::ops::BitXor;
pub const WORDS: usize = 752;
pub const GATES: usize = WORDS - 24 + 16;
pub const WIDTH: usize = WORDS * 32;
pub type Row = [u64; WORDS / 2];
pub fn unpack(row: &Row) -> [u32; WORDS] {
    core::array::from_fn(|i| (row[i / 2] >> (32 * (i % 2))) as u32)
}
#[derive(Clone)]
pub struct Reveal {
    pub mask: [u32; 16],
    pub known: [u32; 16],
}
impl Reveal {
    pub fn new(mask: &[u8], known: &[u8]) -> Self {
        Self {
            mask: words(mask),
            known: words(known),
        }
    }
}
pub trait Word: Copy + BitXor<Output = Self> {
    fn con(self, x: u32) -> Self;
    fn rot(self, n: u32) -> Self;
    fn right(self, n: u32) -> Self;
    fn left(self) -> Self;
}
impl Word for u32 {
    fn con(self, x: u32) -> Self {
        x
    }
    fn rot(self, n: u32) -> Self {
        self.rotate_right(n)
    }
    fn right(self, n: u32) -> Self {
        self >> n
    }
    fn left(self) -> Self {
        self << 1
    }
}
#[derive(Clone, Copy, Default)]
pub struct Wide(pub [F; 32]);
impl BitXor for Wide {
    type Output = Self;
    fn bitxor(mut self, b: Self) -> Self {
        for i in 0..32 {
            self.0[i] ^= b.0[i];
        }
        self
    }
}
impl Word for Wide {
    fn con(self, x: u32) -> Self {
        Self(core::array::from_fn(|i| {
            if x >> i & 1 == 1 { ONE } else { ZERO }
        }))
    }
    fn rot(self, n: u32) -> Self {
        Self(core::array::from_fn(|i| self.0[(i + n as usize) % 32]))
    }
    fn right(self, n: u32) -> Self {
        Self(core::array::from_fn(|i| {
            self.0.get(i + n as usize).copied().unwrap_or_default()
        }))
    }
    fn left(self) -> Self {
        let mut out = Self::default();
        out.0[1..].copy_from_slice(&self.0[..31]);
        out
    }
}
fn add<W: Word>(product: &mut impl FnMut(W, W, bool) -> W, v: &[W]) -> W {
    let (mut a, mut b) = (v[0], v[1]);
    for &c in &v[2..] {
        let carry = product(a ^ c, b ^ c, false) ^ c;
        a = a ^ b ^ c;
        b = carry.left();
    }
    a ^ b ^ product(a, b, true).left()
}
fn run<W: Word>(input: [W; 8], msg: [W; 16], mut product: impl FnMut(W, W, bool) -> W) -> [W; 8] {
    let mut schedule = [input[0].con(0); 64];
    schedule[..16].copy_from_slice(&msg);
    let mut state = input;
    for i in 16..64 {
        let x = schedule[i - 15];
        let y = schedule[i - 2];
        schedule[i] = add(
            &mut product,
            &[
                schedule[i - 16],
                x.rot(7) ^ x.rot(18) ^ x.right(3),
                schedule[i - 7],
                y.rot(17) ^ y.rot(19) ^ y.right(10),
            ],
        );
    }
    for i in 0..64 {
        let [a, b, c, d, e, f, g, h] = state;
        let ch = g ^ product(e, f ^ g, false);
        let maj = c ^ product(a ^ c, b ^ c, false);
        let t = add(
            &mut product,
            &[
                h,
                e.rot(6) ^ e.rot(11) ^ e.rot(25),
                ch,
                input[0].con(K[i]),
                schedule[i],
            ],
        );
        let new_a = add(&mut product, &[t, a.rot(2) ^ a.rot(13) ^ a.rot(22), maj]);
        let new_e = add(&mut product, &[t, d]);
        state = [new_a, a, b, c, new_e, e, f, g];
    }
    core::array::from_fn(|i| input[i] ^ state[i] ^ product(input[i], state[i], true).left())
}
pub fn trace(input: [u32; 8], block: &[u8], flip: bool) -> (Row, [u32; 8]) {
    let msg = words(block);
    let mut row = [0; WORDS];
    row[..8].copy_from_slice(&input);
    row[8..24].copy_from_slice(&msg);
    let mut next = 24;
    let out = run(input, msg, |a, b, chain| {
        let mut v = if chain {
            (((a as u64 + b as u64) ^ ((a ^ b) as u64)) >> 1) as u32
        } else {
            a & b
        };
        if flip && next == 24 + 144 + 32 * 9 + 7 {
            v ^= 1 << 4;
        }
        row[next] = v;
        next += 1;
        v
    });
    assert_eq!(next, WORDS);
    (
        core::array::from_fn(|i| u64::from(row[2 * i]) | (u64::from(row[2 * i + 1]) << 32)),
        out,
    )
}
pub fn evaluate<W: Word>(
    row: &[W],
    mask: &[W],
    known: &[W],
    mut gate: impl FnMut(W, W, W),
) -> [W; 8] {
    let input = core::array::from_fn(|i| row[i]);
    let msg = core::array::from_fn(|i| row[8 + i]);
    let mut next = 24;
    let out = run(input, msg, |a, b, chain| {
        let c = row[next];
        next += 1;
        if chain {
            let z = c.left();
            gate(a ^ z, b ^ z, c ^ z);
        } else {
            gate(a, b, c);
        }
        c
    });
    for i in 0..16 {
        gate(row[8 + i], mask[i], known[i]);
    }
    out
}
#[cfg(test)]
mod tests {
    use super::super::hash::{IV, compress};
    use super::*;
    #[test]
    fn carries() {
        let mut s = IV;
        for j in 0..100 {
            let b: [u8; 64] = core::array::from_fn(|i| (i * 73 + j * 53) as u8);
            for flip in [false, true] {
                let (row, out) = trace(s, &b, flip);
                let mut bad = 0;
                let mut count = 0;
                let y = evaluate(&unpack(&row), &[u32::MAX; 16], &words(&b), |a, b, c| {
                    count += 1;
                    bad += (a & b ^ c).count_ones();
                });
                assert_eq!(y, out);
                assert_eq!(count, GATES);
                assert_eq!(bad == 0, !flip);
                if !flip {
                    let mut z = s;
                    compress(&mut z, &b);
                    assert_eq!(out, z);
                }
            }
            compress(&mut s, &b);
        }
    }
}
