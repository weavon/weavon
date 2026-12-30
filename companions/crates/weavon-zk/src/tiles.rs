use super::{
    Coins, F, HEIGHT, Hash, Row, SCHEDULE,
    circuit::{self, Reveal},
    hash::IV,
    reduce, sum,
};
use crate::WITNESS_BYTES;
use alloc::vec::Vec;
pub const BLOCKS: usize = WITNESS_BYTES.div_ceil(64);
const END: usize = WITNESS_BYTES % 64;
const fn pad() -> [u8; 64] {
    let mut b = [0; 64];
    b[0] = 128;
    let n = (((SCHEDULE - 1) * 64 * 8) as u64).to_be_bytes();
    let mut j = 0;
    while j < 8 {
        b[56 + j] = n[j];
        j += 1
    }
    b
}

pub(super) fn instance(ctx: Hash, seal: Hash) -> sum::Chunk {
    let mut reveal = Vec::with_capacity(HEIGHT);
    let mut mask = [0; 64];
    mask[..32].fill(255);
    let mut prefix = [0; 64];
    prefix[..32].copy_from_slice(&ctx);
    reveal.push(Reveal::new(&mask, &prefix));
    for i in 0..2 * BLOCKS {
        let mut required = [0; 64];
        if i % BLOCKS == BLOCKS - 1 && END != 0 {
            required[END..].fill(255)
        }
        reveal.push(Reveal::new(&required, &[0; 64]));
    }
    reveal.push(Reveal::new(&[255; 64], &pad()));
    reveal.resize(HEIGHT, Reveal::new(&[255; 64], &[0; 64]));
    sum::Chunk {
        count: SCHEDULE,
        reveal,
        left: None,
        right: None,
        digest: seal,
    }
}

pub(super) fn rows(ctx: Hash, nonce: Hash, tape: &[u8]) -> (Vec<Row>, Hash) {
    let mut rows = Vec::with_capacity(HEIGHT);
    let mut block = [0; 64];
    block[..32].copy_from_slice(&ctx);
    block[32..].copy_from_slice(&nonce);
    let (first, mut state) = circuit::trace(IV, &block, false);
    rows.push(first);
    for _ in 0..2 {
        for bytes in tape.chunks(64) {
            block.fill(0);
            block[..bytes.len()].copy_from_slice(bytes);
            let (row, next) = circuit::trace(state, &block, false);
            rows.push(row);
            state = next;
        }
    }
    let (last, seal) = circuit::trace(state, &pad(), false);
    rows.push(last);
    rows.resize(HEIGHT, circuit::trace(IV, &[0; 64], false).0);
    (rows, crate::sha::bytes(seal))
}

pub(super) fn schedule(c: &sum::Chunk, coins: &mut Coins, lin: &[F], scalars: &mut [sum::Scalar]) {
    debug_assert!(c.left.is_none() && c.right.is_none());
    let xs: Vec<_> = (0..HEIGHT.ilog2()).map(|_| coins.field()).collect();
    for (s, w) in scalars.iter_mut().zip(reduce::weights(&xs)) {
        s.beta = w
    }
    let iv = sum::bitsum(&IV, lin);
    for i in 0..HEIGHT {
        let r = coins.field();
        scalars[i].link.w[0] = r;
        if i == 0 || i >= c.count {
            scalars[i].link.c ^= r * iv
        } else {
            scalars[i - 1].link.w[1] = r
        }
    }
    let r = coins.field();
    scalars[c.count - 1].link.w[1] = r;
    scalars[c.count - 1].link.c ^= r * sum::pin(c.digest, lin);
    for i in 1..=BLOCKS {
        for half in 2..4 {
            let r = coins.field();
            scalars[i].link.w[half] = r;
            scalars[i + BLOCKS].link.w[half] = r;
        }
    }
}
