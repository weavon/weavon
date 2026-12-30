use super::{
    Base, Code, LIMB,
    code::{K, N},
    hash,
    tree::Tree,
};
use alloc::{vec, vec::Vec};

pub struct Encoding;

fn encode(code: &Code, row: &[Base], word: &mut [Base]) {
    word[..K].copy_from_slice(row);
    word[K..].fill(0);
    code.encode(word, 0);
}
impl Encoding {
    pub fn build(base: &[Base], salts: &[u8], code: &Code) -> (Self, Tree) {
        let rows = base.as_chunks::<K>().0;
        let mut states: Vec<_> = salts
            .as_chunks::<32>()
            .0
            .iter()
            .enumerate()
            .map(|(j, salt)| {
                let mut state = hash::leaf(j, 32 + rows.len() * LIMB);
                state.update(salt);
                state
            })
            .collect();
        let mut words = vec![0; 32 * N];
        for group in rows.chunks(32) {
            for (row, word) in group.iter().zip(words.as_chunks_mut::<N>().0) {
                encode(code, row, word);
            }
            for (index, chunk) in states.chunks_mut(32).enumerate() {
                let mut tile = [[0; 64]; 32];
                for (i, word) in words
                    .as_chunks::<N>()
                    .0
                    .iter()
                    .take(group.len())
                    .enumerate()
                {
                    for (dest, v) in tile.iter_mut().zip(&word[index * 32..]) {
                        dest[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
                    }
                }
                for (state, bytes) in chunk.iter_mut().zip(&tile) {
                    state.update(&bytes[..group.len() * LIMB]);
                }
            }
        }
        let tree = Tree::build(N, |leaves| {
            for (leaf, state) in leaves.iter_mut().zip(states) {
                *leaf = state.finalize().into_bytes();
            }
        });
        (Self, tree)
    }

    pub fn selected(&self, base: &[Base], code: &Code, queries: &[usize]) -> Vec<Vec<Base>> {
        let mut word = vec![0; N];
        let mut values = vec![vec![0; base.len() / K]; queries.len()];
        for (i, row) in base.as_chunks::<K>().0.iter().enumerate() {
            encode(code, row, &mut word);
            for (out, &j) in values.iter_mut().zip(queries) {
                out[i] = word[j];
            }
        }
        values
    }
}
