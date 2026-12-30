use super::{
    circuit::{self, GATES, Reveal, Row, WIDTH, Wide},
    field::{ONE, ZERO, tables},
    pcs::Commitment,
    *,
};
pub struct Point {
    pub weights: Vec<F>,
    pub mask: Vec<F>,
    pub xs: Vec<F>,
    pub z: F,
}
pub struct Chunk {
    pub count: usize,
    pub reveal: Vec<Reveal>,
    pub left: Option<Hash>,
    pub right: Option<Hash>,
    pub digest: Hash,
}
pub const TILE: usize = 64;
const PAIRS: usize = TILE * (TILE - 1) / 2;
pub const G: usize = GATES * 32;
type Product = [F; 2];
type Poly = [F; 6];
#[derive(Default, Clone, Copy)]
pub struct Link {
    pub w: [F; L],
    pub c: F,
}
#[derive(Default, Clone, Copy)]
pub(super) struct Scalar {
    q: F,
    pub(super) beta: F,
    pub(super) link: Link,
    y: [F; L],
}
impl Scalar {
    fn round(self, b: Self, cross: F) -> Poly {
        let db = self.beta ^ b.beta;
        let dq = self.q ^ b.q ^ cross;
        let mut p = [
            (self.beta * self.q) ^ self.link.c,
            (self.beta * dq) ^ (db * self.q) ^ self.link.c ^ b.link.c,
            (self.beta * cross) ^ (db * dq),
            db * cross,
            ZERO,
            ZERO,
        ];
        for i in 0..L {
            let a = self.y[i];
            let d = a ^ b.y[i];
            let c = self.link.w[i];
            let e = c ^ b.link.w[i];
            p[0] ^= a * c;
            p[1] ^= (a * e) ^ (d * c);
            p[2] ^= d * e;
        }
        p
    }
    fn fold(self, b: Self, cross: F, x: F) -> Self {
        let lerp = |a: F, b: F| a ^ (x * (b ^ a));
        let mut s = self;
        s.q = lerp(self.q, b.q) ^ (x * (x ^ ONE) * cross);
        s.beta = lerp(self.beta, b.beta);
        s.link.c = lerp(self.link.c, b.link.c);
        for i in 0..L {
            s.y[i] = lerp(self.y[i], b.y[i]);
            s.link.w[i] = lerp(self.link.w[i], b.link.w[i]);
        }
        s
    }
}
pub(super) fn bitsum(v: &[u32], w: &[F]) -> F {
    let mut s = ZERO;
    for (&a, r) in v.iter().zip(w.as_chunks::<32>().0.iter()) {
        let mut u = a;
        while u != 0 {
            s ^= r[u.trailing_zeros() as usize];
            u &= u - 1;
        }
    }
    s
}
pub(super) fn pin(d: Hash, w: &[F]) -> F {
    bitsum(
        &d.as_chunks::<4>()
            .0
            .iter()
            .map(|a| u32::from_be_bytes(*a))
            .collect::<Vec<_>>(),
        w,
    )
}
pub struct PublicPoint {
    pub mask: [Wide; 16],
    pub known: [Wide; 16],
    pub beta: F,
    pub link: Link,
}
pub struct Challenges {
    pub gamma: Vec<F>,
    pub lin: Vec<F>,
    scalars: Vec<Scalar>,
}
impl Challenges {
    fn new(c: &Chunk, seed: Hash) -> Self {
        let mut coins = Coins::new(tagged(3, &[&seed]));
        let gamma: Vec<_> = (0..G).map(|_| coins.field()).collect();
        let lin: Vec<_> = (0..256).map(|_| coins.field()).collect();
        let mut scalars = vec![Scalar::default(); c.reveal.len()];
        schedule(c, &mut coins, &lin, &mut scalars);
        Self {
            gamma,
            lin,
            scalars,
        }
    }
    fn public(&self, c: &Chunk, weights: &[F]) -> PublicPoint {
        let mut mask = [Wide::default(); 16];
        let mut known = mask;
        let mut beta = ZERO;
        let mut link = Link::default();
        for ((&w, s), r) in weights.iter().zip(&self.scalars).zip(&c.reveal) {
            beta ^= w * s.beta;
            link.c ^= w * s.link.c;
            for i in 0..L {
                link.w[i] ^= w * s.link.w[i];
            }
            for (data, out) in [(&r.mask, &mut mask), (&r.known, &mut known)] {
                for (&x, y) in data.iter().zip(out) {
                    let mut a = x;
                    while a != 0 {
                        y.0[a.trailing_zeros() as usize] ^= w;
                        a &= a - 1;
                    }
                }
            }
        }
        PublicPoint {
            mask,
            known,
            beta,
            link,
        }
    }
    pub fn gates(&self, p: &PublicPoint, z: &[F]) -> Vec<[F; 4]> {
        let row: Vec<_> = z.as_chunks::<32>().0.iter().map(|a| Wide(*a)).collect();
        let mut gates = Vec::with_capacity(G + 1);
        let out = circuit::evaluate(&row, &p.mask, &p.known, |a, b, d| {
            for i in 0..32 {
                let gamma = self.gamma[gates.len()] * p.beta;
                gates.push([a.0[i], b.0[i], d.0[i], gamma]);
            }
        });
        let mut chain = p.link.c;
        for (words, &w) in [&row[..8], &out[..], &row[8..16], &row[16..24]]
            .into_iter()
            .zip(&p.link.w)
        {
            let agg = words
                .iter()
                .flat_map(|a| a.0)
                .zip(&self.lin)
                .fold(ZERO, |s, (a, &b)| s ^ (a * b));
            chain ^= agg * w;
        }
        gates.push([ZERO, ZERO, chain, ONE]);
        gates
    }
}
struct Binary {
    a: [u32; GATES],
    b: [u32; GATES],
}
fn lookup(gamma: &[F]) -> Vec<[F; 256]> {
    gamma
        .as_chunks::<8>()
        .0
        .iter()
        .map(|g| {
            let mut t = [ZERO; 256];
            for i in 1..256usize {
                t[i] = t[i & (i - 1)] ^ g[i.trailing_zeros() as usize];
            }
            t
        })
        .collect()
}
#[inline(never)]
fn tile(
    rows: &[Row],
    public: &[Reveal],
    ch: &Challenges,
    table: &[[F; 256]],
    start: usize,
) -> ([Scalar; TILE], [F; PAIRS]) {
    let mut binary = Vec::with_capacity(TILE);
    let mut s = [Scalar::default(); TILE];
    let mut pairs = [ZERO; PAIRS];
    for (i, (row, r)) in rows.iter().zip(public).enumerate() {
        let row = circuit::unpack(row);
        let mut v = Binary {
            a: [0; GATES],
            b: [0; GATES],
        };
        let mut j = 0;
        let mut residual = [0u32; GATES];
        let out = circuit::evaluate(&row, &r.mask, &r.known, |a, b, c| {
            v.a[j] = a;
            v.b[j] = b;
            residual[j] = (a & b) ^ c;
            j += 1;
        });
        s[i] = ch.scalars[start + i];
        s[i].q = bitsum(&residual, &ch.gamma);
        s[i].y.copy_from_slice(
            &[
                bitsum(&row[..8], &ch.lin),
                bitsum(&out, &ch.lin),
                bitsum(&row[8..16], &ch.lin),
                bitsum(&row[16..24], &ch.lin),
            ][..L],
        );
        binary.push(v);
    }
    for (k, tab) in table.as_chunks::<4>().0.iter().enumerate() {
        let mut n = 0;
        for i in 1..TILE {
            let a = binary[i].a[k];
            let b = binary[i].b[k];
            for v in &binary[..i] {
                let x = ((a ^ v.a[k]) & (b ^ v.b[k])).to_le_bytes();
                pairs[n] ^= tab[0][x[0] as usize]
                    ^ tab[1][x[1] as usize]
                    ^ tab[2][x[2] as usize]
                    ^ tab[3][x[3] as usize];
                n += 1;
            }
        }
    }
    (s, pairs)
}
pub fn expand(a: &mut Vec<F>, x: F) {
    let n = a.len();
    for i in 0..n {
        let b = a[i] * x;
        a[i] ^= b;
        a.push(b);
    }
}
fn add_poly(a: &mut Poly, b: Poly) {
    for (v, w) in a.iter_mut().zip(b) {
        *v ^= w;
    }
}
fn absorb(state: &mut Hash, encoded: &[u8]) -> Result<F> {
    *state = tagged(4, &[state, encoded]);
    let mut coins = Coins::new(*state);
    (0..8)
        .map(|_| coins.field())
        .find(|&x| x != ZERO && x != ONE)
        .ok_or("row sampling")
}
struct Rounds<'a> {
    state: Hash,
    out: &'a mut Vec<u8>,
    masks: &'a [F],
    alpha: Vec<F>,
    carry: F,
    weights: Vec<F>,
}
impl Rounds<'_> {
    fn send(&mut self, mut poly: Poly, n: usize) -> Result<F> {
        let i = self.alpha.len();
        poly[0] ^= self.masks[i];
        poly[1] ^= self.carry;
        for j in 2..=n {
            let v = self.masks[i + j - 1];
            poly[1] ^= v;
            poly[j] ^= v;
        }
        let start = self.out.len();
        put_fields(self.out, &poly[..=n]);
        let x = absorb(&mut self.state, &self.out[start..])?;
        self.carry = (self.carry * x) ^ self.masks[i];
        for a in &mut self.alpha {
            *a = *a * x;
        }
        self.alpha.push(ONE);
        for j in 2..=n {
            let w = x.pow(j as u32) ^ x;
            self.carry ^= self.masks[i + j - 1] * w;
            self.alpha.push(w);
        }
        expand(&mut self.weights, x);
        Ok(x)
    }
}
fn group(rounds: &mut Rounds, rows: &[Row], c: &Chunk, ch: &Challenges) -> Result<Vec<Scalar>> {
    let table = lookup(&ch.gamma);
    let mut groups = vec![([Scalar::default(); TILE], [ZERO; PAIRS]); rows.len() / TILE];
    for (offset, v) in groups.iter_mut().enumerate() {
        let i = offset * TILE;
        *v = tile(&rows[i..i + TILE], &c.reveal[i..i + TILE], ch, &table, i);
    }

    let mut scalars: Vec<_> = groups.iter().flat_map(|v| v.0).collect();
    while rounds.weights.len() < TILE {
        let w = &rounds.weights;
        let m = w.len() * 2;
        let mut factors = Vec::new();
        for i in 1..m {
            for j in 0..i {
                factors.push(w[i % w.len()] * w[j % w.len()]);
            }
        }
        let mut poly = [ZERO; 6];
        let mut cross = vec![];
        for ((_, pairs), s) in groups.iter().zip(scalars.chunks_exact(TILE / w.len())) {
            for (k, ab) in s.as_chunks::<2>().0.iter().enumerate() {
                let mut x = ZERO;
                let mut j = 0;
                for i in k * m + 1..(k + 1) * m {
                    for v in &pairs[i * (i - 1) / 2 + k * m..i * (i - 1) / 2 + i] {
                        x ^= *v * factors[j];
                        j += 1;
                    }
                }
                add_poly(&mut poly, ab[0].round(ab[1], x));
                cross.push(x);
            }
        }
        let x = rounds.send(poly, 3)?;
        scalars = scalars
            .as_chunks::<2>()
            .0
            .iter()
            .zip(cross)
            .map(|(ab, d)| ab[0].fold(ab[1], d, x))
            .collect();
    }
    Ok(scalars)
}
fn project(rows: &[Row], w: &[F]) -> Vec<F> {
    let mut result = vec![ZERO; WIDTH];
    for (r, &a) in rows.iter().zip(w) {
        for (&v, part) in r.iter().zip(result.as_chunks_mut::<64>().0.iter_mut()) {
            let mut mask = v;
            while mask != 0 {
                part[mask.trailing_zeros() as usize] ^= a;
                mask &= mask - 1;
            }
        }
    }

    result
}
fn wide_rows(rows: &[Row], c: &Chunk, w: &[F]) -> Vec<Product> {
    let mut buf = vec![[ZERO; 2]; rows.len() / TILE * G];
    for (offset, dst) in buf.as_chunks_mut::<G>().0.iter_mut().enumerate() {
        let i = offset * TILE;
        let data = project(&rows[i..i + TILE], w);
        let row: Vec<_> = data.as_chunks::<32>().0.iter().map(|a| Wide(*a)).collect();
        let mut mask = [Wide::default(); 16];
        for (r, &v) in c.reveal[i..].iter().zip(w) {
            for (a, &b) in mask.iter_mut().zip(&r.mask) {
                let mut m = b;
                while m != 0 {
                    a.0[m.trailing_zeros() as usize] ^= v;
                    m &= m - 1;
                }
            }
        }
        let chunks = dst.as_chunks_mut::<32>().0;
        let mut col = 0;
        circuit::evaluate(&row, &mask, &[Wide::default(); 16], |a, b, _| {
            for (k, v) in chunks[col].iter_mut().enumerate() {
                *v = [a.0[k], b.0[k]];
            }
            col += 1;
        });
    }

    buf
}
#[inline(never)]
fn quadratic(a: &[Product], b: &[Product], weights: &[F]) -> F {
    let mut total = ZERO;
    for ((&[x, y], &[u, v]), &w) in a.iter().zip(b).zip(weights) {
        total ^= w * ((x ^ u) * (y ^ v));
    }
    total
}
fn reduce(
    rounds: &mut Rounds,
    s: &mut Vec<Scalar>,
    mut buf: Vec<Product>,
    ch: &Challenges,
) -> Result<()> {
    while s.len() > 2 {
        let mut cross = vec![ZERO; s.len() / 2];
        for (v, pair) in cross.iter_mut().zip(buf.as_chunks::<{ 2 * G }>().0.iter()) {
            *v = quadratic(&pair[..G], &pair[G..], &ch.gamma);
        }

        let mut poly = [ZERO; 6];
        for (ab, &d) in s.as_chunks::<2>().0.iter().zip(&cross) {
            add_poly(&mut poly, ab[0].round(ab[1], d));
        }
        let x = rounds.send(poly, 3)?;
        *s = s
            .as_chunks::<2>()
            .0
            .iter()
            .zip(cross)
            .map(|(ab, d)| ab[0].fold(ab[1], d, x))
            .collect();
        if s.len() == 2 {
            break;
        }
        for pair in buf.as_chunks_mut::<{ G * 2 }>().0 {
            let (a, b) = pair.split_at_mut(G);
            for (u, v) in a.iter_mut().zip(b) {
                for j in 0..2 {
                    u[j] ^= (u[j] ^ v[j]) * x;
                }
            }
        }

        for i in 1..s.len() {
            buf.copy_within(i * 2 * G..i * 2 * G + G, i * G);
        }
        buf.truncate(s.len() * G);
    }
    Ok(())
}
fn interpolate(values: Poly) -> Poly {
    let mut a = [ZERO; 6];
    let t = tables();
    for i in 0..6 as Base {
        let mut basis = [0 as Base; 6];
        basis[0] = 1;
        let mut d = 1;
        for j in 0..6 as Base {
            if j != i {
                d = t.prod(d, i ^ j);
                for k in (1..6).rev() {
                    basis[k] = basis[k - 1] ^ t.prod(basis[k], j);
                }
                basis[0] = t.prod(basis[0], j);
            }
        }
        let y = values[i as usize].scale(t.inv(d));
        for k in 0..6 {
            a[k] ^= y.scale(basis[k]);
        }
    }
    a
}
pub fn prove(
    seed: Hash,
    out: &mut Vec<u8>,
    c: &Chunk,
    rows: &[Row],
    commit: &Commitment,
) -> Result<(Hash, Point, Vec<F>)> {
    let ch = Challenges::new(c, seed);
    let mut rounds = Rounds {
        state: seed,
        out,
        masks: &commit.masks,
        alpha: vec![],
        carry: ZERO,
        weights: vec![ONE],
    };
    let mut s = group(&mut rounds, rows, c, &ch)?;
    if s.len() > 2 {
        let buf = wide_rows(rows, c, &rounds.weights);
        reduce(&mut rounds, &mut s, buf, &ch)?;
    }
    let half = rows.len() / 2;
    let a = project(&rows[..half], &rounds.weights);
    let b = project(&rows[half..], &rounds.weights);
    let make = |x: F| {
        let mut weights = rounds.weights.clone();
        expand(&mut weights, x);
        let z = x * (x ^ ONE);
        let wires: Vec<_> = a
            .iter()
            .zip(&b)
            .zip(&commit.blind)
            .map(|((&a, &b), &m)| a ^ ((a ^ b) * x) ^ (z * m))
            .collect();
        (weights, wires)
    };
    let mut v = [ZERO; 6];
    for (i, y) in v.iter_mut().enumerate() {
        let (w, z) = make(ONE.scale(i as Base));
        *y = ch
            .gates(&ch.public(c, &w), &z)
            .iter()
            .fold(ZERO, |s, &[a, b, d, g]| s ^ (((a * b) ^ d) * g));
    }

    let x = rounds.send(interpolate(v), 5)?;
    let z = x * (x ^ ONE);
    let wires: Vec<_> = a
        .iter()
        .zip(&b)
        .zip(&commit.blind)
        .map(|((&a, &b), &m)| a ^ ((a ^ b) * x) ^ (z * m))
        .collect();
    let public = ch.public(c, &rounds.weights);
    reduce::send(rounds.out, &mut rounds.state, &[rounds.carry]);
    let xs = column::prove(
        rounds.out,
        &mut rounds.state,
        &public,
        &ch,
        wires.clone(),
        commit.mode,
    );
    Ok((
        rounds.state,
        Point {
            weights: rounds.weights,
            mask: rounds.alpha,
            xs,
            z,
        },
        wires,
    ))
}
pub fn size(h: usize) -> usize {
    (h.ilog2() as usize * 4 + 3) * LIMB * D + column::SIZE
}
pub fn verify(
    mut state: Hash,
    c: &Chunk,
    root: Hash,
    input: &mut &[u8],
    code: &code::Code,
) -> Result<()> {
    let ch = Challenges::new(c, state);
    let mut claim = ZERO;
    let mut w = vec![ONE];
    let mut mask = vec![];
    let mut z = ZERO;
    while w.len() < c.reveal.len() {
        let degree = if w.len() * 2 == c.reveal.len() { 5 } else { 3 };
        let data = take(input, (degree + 1) * LIMB * D)?;
        let g = fields(&mut &data[..], degree + 1)?;
        if g[1..].iter().fold(ZERO, |s, &v| s ^ v) != claim {
            return Err("sumcheck");
        }
        let x = absorb(&mut state, data)?;
        let next = F::eval(&g, x);
        #[cfg(test)]
        super::reference::round(&g, claim, x, next);
        claim = next;
        for v in &mut mask {
            *v = *v * x;
        }
        mask.push(ONE);
        for j in 2..=degree {
            mask.push(x.pow(j as u32) ^ x);
        }
        expand(&mut w, x);
        z = x * (x ^ ONE);
    }
    let (m, _) = reduce::read(input, &mut state, 1)?;
    let public = ch.public(c, &w);
    let (xs, expected) = column::verify(input, &mut state, &public, &ch, claim ^ m[0])?;
    pcs::verify(
        input,
        state,
        root,
        code,
        &Point {
            weights: w,
            mask,
            xs,
            z,
        },
        expected,
        m[0],
    )
}
