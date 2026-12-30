use super::{
    code::{ARITY, N, QUERIES},
    field::F,
    *,
};
pub const CAP: usize = 256;
pub const CAP_BYTES: usize = CAP * 32;
pub const LEAF: usize = ARITY * LIMB * D;
pub fn depth(n: usize) -> usize {
    (n / CAP).ilog2() as usize
}
pub struct Tree {
    nodes: Vec<Hash>,
}
fn parent(a: &Hash, b: &Hash) -> Hash {
    tagged(2, &[a, b])
}
fn finish(nodes: &mut [Hash]) {
    let mut n = nodes.len() / 2;
    while n > 1 {
        let (dst, src) = nodes.split_at_mut(n);
        let target = &mut dst[n / 2..];
        for (v, pair) in target.iter_mut().zip(src.as_chunks::<2>().0) {
            *v = parent(&pair[0], &pair[1]);
        }

        n /= 2;
    }
}
pub fn hash_leaf(tag: u8, j: usize, data: &[u8]) -> Hash {
    tagged(tag, &[&(j as u32).to_le_bytes(), data])
}
impl Tree {
    pub fn build(n: usize, leaves: impl FnOnce(&mut [Hash])) -> Self {
        let mut nodes = vec![[0; 32]; 2 * n];
        leaves(&mut nodes[n..]);
        finish(&mut nodes);
        Self { nodes }
    }
    pub fn fields(word: &[F], tag: u8) -> Self {
        Self::build(word.len() / ARITY, |p| {
            let mut buf = Vec::with_capacity(LEAF);
            for (i, v) in p.iter_mut().enumerate() {
                let j = i;
                buf.clear();
                put_fields(&mut buf, &word[j * ARITY..][..ARITY]);
                *v = hash_leaf(tag, j, &buf);
            }
        })
    }
    pub fn root(&self) -> Hash {
        self.nodes[1]
    }
    pub fn cap(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.nodes[CAP..2 * CAP].as_flattened());
    }
    pub fn path(&self, out: &mut Vec<u8>, j: usize) {
        let mut i = self.nodes.len() / 2 + j;
        while i >= 2 * CAP {
            out.extend_from_slice(&self.nodes[i ^ 1]);
            i /= 2;
        }
    }
}
pub struct Top(Vec<Hash>);
impl Top {
    pub fn read(input: &mut &[u8], root: Hash) -> Result<Self> {
        let mut nodes = vec![[0; 32]; 2 * CAP];
        nodes[CAP..]
            .as_flattened_mut()
            .copy_from_slice(take(input, CAP_BYTES)?);
        finish(&mut nodes);
        if nodes[1] != root {
            return Err("cap");
        }
        Ok(Self(nodes))
    }
    pub fn check(&self, input: &mut &[u8], n: usize, j: usize, mut h: Hash) -> Result<()> {
        let mut i = n + j;
        while i >= 2 * CAP {
            let s: &Hash = take(input, 32)?.try_into().map_err(|_| "sibling")?;
            h = if i & 1 == 0 {
                parent(&h, s)
            } else {
                parent(s, &h)
            };
            i /= 2;
        }
        if self.0[i] != h {
            return Err("Merkle path");
        }
        Ok(())
    }
}
pub fn queries(seed: Hash) -> Result<Vec<usize>> {
    let mut c = Coins::new(tagged(21, &[&seed]));
    let mut seen = vec![false; N];
    let mut out = Vec::with_capacity(QUERIES);
    for _ in 0..QUERIES * 4 {
        let j = query(&mut c);
        if !seen[j] {
            out.push(j);
            seen[j] = true;
            if out.len() == QUERIES {
                return Ok(out);
            }
        }
    }
    Err("query sampling")
}
