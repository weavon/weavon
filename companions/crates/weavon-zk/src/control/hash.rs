pub use crate::sha::*;
pub fn sha(data: &[u8]) -> Hash {
    weavon_base::hash::Sha256::digest(data).into_bytes()
}
pub fn tagged(tag: u8, parts: &[&[u8]]) -> Hash {
    let mut h = weavon_base::hash::Sha256::new();
    h.update(&[tag]);
    for part in parts {
        h.update(part);
    }
    h.finalize().into_bytes()
}
pub struct Coins {
    seed: Hash,
    buf: Hash,
    ctr: u64,
    pos: usize,
}
impl Coins {
    pub fn new(seed: Hash) -> Self {
        Self {
            seed,
            buf: [0; 32],
            ctr: 0,
            pos: 32,
        }
    }
    pub fn word(&mut self) -> u16 {
        if self.pos == 32 {
            self.buf = tagged(0xfe, &[&self.seed, &self.ctr.to_le_bytes()]);
            self.ctr += 1;
            self.pos = 0;
        }
        let p = self.pos;
        self.pos += 2;
        u16::from_le_bytes([self.buf[p], self.buf[p + 1]])
    }
    pub fn field(&mut self) -> crate::control::field::F {
        crate::control::field::F(core::array::from_fn(|_| self.word()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, vec};
    #[test]
    fn answers() {
        for (input, answer) in [
            (
                vec![],
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc".to_vec(),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                vec![b'a'; 1_000_000],
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
            ),
        ] {
            assert_eq!(sha(&input).map(|b| format!("{b:02x}")).concat(), answer);
        }
    }
}
