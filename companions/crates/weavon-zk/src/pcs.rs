use super::{
    code::{K, N, QUERIES},
    field::{BITS, ZERO},
    reduce::*,
    ring::{Ring, offset, stripes, width},
    sum::Point,
    tree::{Top, Tree},
    *,
};
pub const LOG: usize = K.next_power_of_two().ilog2() as usize;
pub const REDUCTION: usize = (2 + 6 * LOG + 2 + 1) * LIMB * D;
pub fn lanes(h: usize) -> usize {
    width(h) + 4 * D
}
pub fn query_size(h: usize) -> usize {
    32 + LIMB * lanes(h) + tree::depth(N) * 32 + fri::path_size()
}
pub fn size(h: usize) -> usize {
    32 + ring::BYTES
        + REDUCTION
        + fri::SIZE
        + (FOLDS + 1) * tree::CAP_BYTES
        + QUERIES * query_size(h)
}
pub struct Commitment {
    base: Vec<Base>,
    encoded: lanes::Encoding,
    salts: Vec<u8>,
    tree: Tree,
    pub blind: Vec<F>,
    pub masks: Vec<F>,
    pub mode: Mode,
}
fn extract(a: &[Base], j: usize) -> F {
    F(core::array::from_fn(|i| a[i * K + j]))
}
fn project(base: &[Base], w: &[F]) -> Vec<F> {
    let mut out = vec![ZERO; K];
    project_columns(base, w, &mut out);

    out
}
fn random_pair(seed: Hash) -> Result<[F; 2]> {
    let mut c = Coins::new(tagged(14, &[&seed]));
    let mut nonzero = (0..8).map(|_| c.field()).filter(|&x| x != ZERO);
    let mut next = || nonzero.next().ok_or("nonzero sampling");
    Ok([next()?, next()?])
}
impl Commitment {
    pub fn build(
        rows: &[Row],
        code: &Code,
        mode: Mode,
        random_source: &mut Noise,
    ) -> crate::Result<Self> {
        let h = rows.len();
        let w = width(h);
        let n = lanes(h);
        let mut base = vec![0; n * K];
        let extra = K - h * stripes(h);
        let random = random_source.bytes(LIMB * (w * extra + 4 * D * K))?;
        let mut stream = random
            .as_chunks::<LIMB>()
            .0
            .iter()
            .map(|&a| Base::from_le_bytes(a));
        for (l, a) in base.as_chunks_mut::<K>().0.iter_mut().enumerate() {
            if l < w {
                for x in &mut a[..QUERIES] {
                    *x = stream.next().ok_or(crate::Error::Proof)?;
                }
                for s in 0..stripes(h) {
                    let start = offset(h, s);
                    let j = l * stripes(h) + s;
                    for (x, row) in a[start..].iter_mut().zip(rows) {
                        *x = (row[j / (64 / PACK)] >> (PACK * (j % (64 / PACK)))) as Base;
                    }
                    for x in &mut a[start + h..start + h + BITS] {
                        *x = stream.next().ok_or(crate::Error::Proof)?;
                    }
                }
                for x in &mut a[offset(h, stripes(h))..] {
                    *x = stream.next().ok_or(crate::Error::Proof)?;
                }
            } else {
                for x in a {
                    *x = stream.next().ok_or(crate::Error::Proof)?;
                }
            }
        }
        drop(random);
        let mut blind = vec![ZERO; circuit::WIDTH];
        for (j, b) in blind.as_chunks_mut::<PACK>().0.iter_mut().enumerate() {
            let start = j / stripes(h) * K + offset(h, j % stripes(h)) + h;
            for (k, &x) in base[start..start + BITS].iter().enumerate() {
                for (i, v) in b.iter_mut().enumerate() {
                    v.0[k / PACK] |= ((x >> i) & 1) << (k % PACK);
                }
            }
        }
        let masks = (0..3 * h.ilog2() as usize + 2)
            .map(|i| extract(&base[w * K..], QUERIES + i))
            .collect();
        let salts = random_source.bytes(32 * N)?;
        let (encoded, tree) = lanes::Encoding::build(&base, &salts, code);
        Ok(Self {
            base,
            encoded,
            salts,
            tree,
            blind,
            masks,
            mode,
        })
    }
    pub fn root(&self) -> Hash {
        self.tree.root()
    }
    pub fn open(
        &self,
        out: &mut Vec<u8>,
        mut seed: Hash,
        p: &Point,
        wires: &[F],
        code: &Code,
    ) -> Result<()> {
        let h = p.weights.len();
        let w = width(h);
        let ring = Ring::new(p);
        let t = ring.tensor(wires);
        #[cfg(test)]
        let t = if self.mode == Mode::BadRing {
            let mut bad = t;
            bad[0] ^= weights(&p.xs[..4])[1];
            bad[1] ^= weights(&p.xs[..4])[0];
            bad
        } else {
            t
        };
        send(out, &mut seed, &t);
        let pr = ring.project(p, &t, seed);
        let mut u = pr.row;
        let mut v = ring::row_masks(p);
        let aux = |i: usize| -> Vec<F> {
            (0..K)
                .map(|j| extract(&self.base[(w + i * D) * K..], j))
                .collect()
        };
        let mut a = project(&self.base, &pr.col);
        let mut b = aux(0);
        let ra = aux(1);
        let rb = aux(2);
        send(out, &mut seed, &[dot(&u, &ra), dot(&v, &rb)]);
        let [alpha, beta] = random_pair(seed)?;
        for i in 0..K {
            a[i] ^= ra[i] * alpha;
            b[i] ^= rb[i] * beta;
        }
        let mut aa = a.clone();
        let mut bb = b.clone();
        for y in [&mut aa, &mut bb, &mut u, &mut v] {
            y.resize(1 << LOG, ZERO);
        }
        let mut xs = Vec::new();
        for _ in 0..LOG {
            let x = send(
                out,
                &mut seed,
                [product(&aa, &u), product(&bb, &v)].as_flattened(),
            );
            xs.push(x);
            for y in [&mut aa, &mut bb, &mut u, &mut v] {
                fold(y, x);
            }
        }
        send(out, &mut seed, &[aa[0], bb[0]]);
        let eq = weights(&xs);
        let mut test = project(&self.base, &ring::test_weights(seed, lanes(h)));
        send(out, &mut seed, &[dot(&test, &eq)]);
        let [x, y] = random_pair(seed)?;
        for i in 0..K {
            test[i] ^= (x * a[i]) ^ (y * b[i]);
        }
        let opening = fri::prove(out, seed, test, eq, code, self.mode);
        self.tree.cap(out);
        opening.caps(out);
        let queries = tree::queries(opening.seed)?;
        let words = self.encoded.selected(&self.base, code, &queries);
        for (j, word) in queries.into_iter().zip(words) {
            out.extend_from_slice(&self.salts[32 * j..][..32]);
            put(out, &word);
            self.tree.path(out, j);
            opening.open(out, j);
        }
        Ok(())
    }
}
pub fn verify(
    input: &mut &[u8],
    mut seed: Hash,
    root: Hash,
    code: &Code,
    p: &Point,
    expected: F,
    mask: F,
) -> Result<()> {
    let h = p.weights.len();
    let ring = Ring::new(p);
    let (t, _) = read(input, &mut seed, ring::COUNT)?;
    if ring.recover(&t) != expected {
        return Err("ring claim");
    }
    let pr = ring.project(p, &t, seed);
    let (blind, _) = read(input, &mut seed, 2)?;
    let [alpha, beta] = random_pair(seed)?;
    let mut ca = pr.target ^ (blind[0] * alpha);
    let mut cb = mask ^ (blind[1] * beta);
    let mut xs = Vec::new();
    for _ in 0..LOG {
        let (g, x) = read(input, &mut seed, 6)?;
        check(&g[..3], &mut ca, x)?;
        check(&g[3..], &mut cb, x)?;
        xs.push(x);
    }
    let eq = weights(&xs);
    let (answer, _) = read(input, &mut seed, 2)?;
    if answer[0] * dot(&pr.row, &eq) != ca || answer[1] * dot(&ring::row_masks(p), &eq) != cb {
        return Err("projected claim");
    }
    let mut combo = ring::test_weights(seed, lanes(h));
    let (test, _) = read(input, &mut seed, 1)?;
    let [x, y] = random_pair(seed)?;
    let mut mix: Vec<_> = pr.col.into_iter().map(|v| v * x).collect();
    ring::aux_weights(&mut mix, &[y, alpha * x, beta * y]);
    for (dst, value) in combo.iter_mut().zip(mix) {
        *dst ^= value;
    }
    let claim = test[0] ^ (answer[0] * x) ^ (answer[1] * y);
    let check = fri::verify(input, seed, claim, eq, code)?;
    let top = Top::read(input, root)?;
    let caps = check.caps(input)?;
    for j in tree::queries(check.seed)? {
        let leaf = take(input, 32 + lanes(h) * LIMB)?;
        top.check(input, N, j, tree::hash_leaf(1, j, leaf))?;
        let point = combo
            .iter()
            .zip(leaf[32..].as_chunks::<LIMB>().0)
            .fold(ZERO, |s, (&w, &a)| s ^ w.scale(Base::from_le_bytes(a)));
        check.query(input, &caps, code, j, point)?;
    }
    Ok(())
}
