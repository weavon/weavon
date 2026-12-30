use super::{
    code::{K, N},
    tree::Tree,
    *,
};
pub struct Encoding(Vec<Base>);

impl Encoding {
    pub fn build(base: &[Base], salts: &[u8], code: &Code) -> (Self, Tree) {
        let n = base.len() / K;
        let mut encoded = vec![0; n * N];
        for (b, r) in encoded
            .as_chunks_mut::<N>()
            .0
            .iter_mut()
            .zip(base.as_chunks::<K>().0)
        {
            b[..K].copy_from_slice(r);
            code.encode(b, 0);
        }

        let tree = Tree::build(N, |p| {
            let mut tile = vec![0; 32 * n];
            let mut buf = Vec::with_capacity(32 + LIMB * n);
            for (idx, part) in p.chunks_mut(32).enumerate() {
                let j = 32 * idx;
                for (i, r) in encoded.as_chunks::<N>().0.iter().enumerate() {
                    for k in 0..part.len() {
                        tile[k * n + i] = r[j + k];
                    }
                }
                for (k, v) in part.iter_mut().enumerate() {
                    buf.clear();
                    buf.extend_from_slice(&salts[32 * (j + k)..][..32]);
                    put(&mut buf, &tile[n * k..][..n]);
                    *v = tree::hash_leaf(1, j + k, &buf);
                }
            }
        });

        (Self(encoded), tree)
    }

    pub fn selected(&self, _base: &[Base], _code: &Code, queries: &[usize]) -> Vec<Vec<Base>> {
        queries
            .iter()
            .map(|&j| self.0.as_chunks::<N>().0.iter().map(|r| r[j]).collect())
            .collect()
    }
}
