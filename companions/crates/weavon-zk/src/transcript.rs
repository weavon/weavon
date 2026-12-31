use super::field::F;
pub use crate::sha::*;
use weavon_base::hash::Sha256;

pub fn tagged(role: u8, parts: &[&[u8]]) -> Hash {
    let mut h = Sha256::new();
    h.update(b"weavon.zk.aggregate.224.v1\0");
    h.update(&[role, parts.len() as u8]);
    for p in parts {
        h.update(&(p.len() as u64).to_be_bytes());
        h.update(p);
    }
    h.finalize().into_bytes()
}

pub struct Coins {
    seed: Hash,
    block: [u32; 8],
    count: u64,
    index: usize,
}
impl Coins {
    pub fn new(seed: Hash) -> Self {
        Self {
            seed,
            block: [0; 8],
            count: 0,
            index: 8,
        }
    }
    pub fn word(&mut self) -> u32 {
        if self.index == 8 {
            let block = tagged(254, &[&self.seed, &self.count.to_le_bytes()]);
            self.block = core::array::from_fn(|i| u32::from_le_bytes(block.as_chunks::<4>().0[i]));
            self.index = 0;
            self.count += 1;
        }
        let v = self.block[self.index];
        self.index += 1;
        v
    }
    pub fn field(&mut self) -> F {
        F(core::array::from_fn(|_| self.word()))
    }
}
