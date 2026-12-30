use super::field::F;
pub use crate::sha::Hash;
use weavon_base::hash::Sha256;

pub(super) const DOMAIN: &[u8] = b"weavon.zk.form.208.v2\0";
fn prefix(domain: &[u8], role: u8, count: u8) -> Sha256 {
    let mut h = Sha256::new();
    h.update(domain);
    h.update(&[role, count]);
    h
}

pub fn tagged(role: u8, parts: &[&[u8]]) -> Hash {
    framed(DOMAIN, role, parts)
}
pub(super) fn framed(domain: &[u8], role: u8, parts: &[&[u8]]) -> Hash {
    let mut h = prefix(domain, role, parts.len() as u8);
    for p in parts {
        h.update(&(p.len() as u64).to_be_bytes());
        h.update(p);
    }
    h.finalize().into_bytes()
}

pub fn leaf(j: usize, len: usize) -> Sha256 {
    let mut h = prefix(DOMAIN, 1, 2);
    h.update(&4u64.to_be_bytes());
    h.update(&(j as u32).to_le_bytes());
    h.update(&(len as u64).to_be_bytes());
    h
}

pub struct Coins {
    prefix: Sha256,
    block: [u16; 16],
    count: u64,
    index: usize,
}
impl Coins {
    pub fn new(seed: Hash) -> Self {
        let mut prefix = prefix(DOMAIN, 254, 2);
        prefix.update(&32u64.to_be_bytes());
        prefix.update(&seed);
        prefix.update(&8u64.to_be_bytes());
        Self {
            prefix,
            block: [0; 16],
            count: 0,
            index: 16,
        }
    }
    pub fn word(&mut self) -> u16 {
        if self.index == 16 {
            let mut h = self.prefix.clone();
            h.update(&self.count.to_le_bytes());
            let block = h.finalize().into_bytes();
            self.block = core::array::from_fn(|i| u16::from_le_bytes(block.as_chunks::<2>().0[i]));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_hashes_match_framed_inputs() {
        let seed = [163; 32];
        let mut coins = Coins::new(seed);
        for i in 0..3u64 {
            let digest = tagged(254, &[&seed, &i.to_le_bytes()]);
            for &bytes in digest.as_chunks::<2>().0 {
                assert_eq!(coins.word(), u16::from_le_bytes(bytes));
            }
        }
        let bytes = [23; 2152];
        let mut h = leaf(65535, bytes.len());
        for block in bytes.chunks(64) {
            h.update(block);
        }
        assert_eq!(
            h.finalize().into_bytes(),
            tagged(1, &[&65535u32.to_le_bytes(), &bytes])
        );
    }
}
