use super::{
    field::{ONE, Scale, ZERO, tables},
    grid::{Grid, TILE},
    linear::{Linear, Octets},
    links::Links,
    pcs::Commitment,
    reduce::*,
    *,
};
use alloc::borrow::Cow;
pub(super) type Poly = [F; 6];
const PAIRS: usize = TILE * (TILE - 1) / 2;
const LOG: usize = HEIGHT.ilog2() as usize;
const COL: usize = WIDTH.ilog2() as usize;
pub(super) const GATE: usize = 19;
pub const ELEMENTS: usize = 4 * LOG + 3 + 4 * GATE + 3 + 3 * COL + 1;
pub struct Point {
    pub weights: Vec<F>,
    pub mask: Vec<F>,
    pub xs: Vec<F>,
    pub z: F,
}
pub fn expand(a: &mut Vec<F>, x: F) {
    let n = a.len();
    if n < 2048 {
        for i in 0..n {
            let b = a[i] * x;
            a[i] ^= b;
            a.push(b);
        }
    } else {
        let scale = Scale::new(x);
        a.resize(n * 2, ZERO);
        let (left, right) = a.split_at_mut(n);
        for (u, v) in left.iter_mut().zip(right) {
            *v = scale.apply(*u);
            *u ^= *v;
        }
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
#[cfg(test)]
impl Linear {
    fn new(g: &Grid, c: &Links) -> Self {
        let (weights, constant) = g.linear(c, HEIGHT);
        Self { weights, constant }
    }
    fn project(&self, w: &[F]) -> Vec<F> {
        let mut result = vec![ZERO; WIDTH];
        for (&s, row) in w.iter().zip(&self.weights) {
            for (x, &y) in result.iter_mut().zip(row) {
                *x ^= s * y
            }
        }
        result
    }
}
fn challenges(seed: Hash, g: &Grid) -> (Vec<F>, Vec<F>, Links) {
    let mut coins = Coins::new(tagged(3, &[&seed]));
    let gamma = (0..WIDTH).map(|_| coins.field()).collect();
    let beta = weights(&(0..LOG).map(|_| coins.field()).collect::<Vec<_>>());
    (gamma, beta, Links::new(seed, g.links.len()))
}
fn transpose(rows: &[Row]) -> Vec<u64> {
    let mut w = vec![0; WIDTH];
    for (j, r) in rows.iter().enumerate() {
        for (i, &a) in r.iter().enumerate() {
            let mut bits = a;
            while bits != 0 {
                w[i * 64 + bits.trailing_zeros() as usize] |= 1u64 << j;
                bits &= bits - 1
            }
        }
    }
    w
}
struct Tile {
    cross: Vec<F>,
    diagonal: Vec<F>,
}
fn pair(i: usize, j: usize) -> usize {
    i * (i - 1) / 2 + j
}
pub(super) fn table(g: &[F]) -> [F; 256] {
    let mut t = [ZERO; 256];
    for (j, &x) in g.iter().enumerate() {
        for i in 0..1 << j {
            t[i + (1 << j)] = t[i] ^ x;
        }
    }
    t
}
impl Tile {
    fn new(net: &net::Net, rows: &[Row], gamma: &[F]) -> Result<Self> {
        let mut t = Self {
            cross: vec![ZERO; PAIRS],
            diagonal: vec![ZERO; TILE],
        };
        let w = transpose(rows);
        let mut gates = Vec::with_capacity(net.gates());
        net.visit(&w, 0, !0, |a, b, c| {
            gates.push([a, b, c]);
            Ok(())
        })?;
        for (chunk, g) in gates.chunks(8).zip(gamma.chunks(8)) {
            let mut ab = [[0u8; 2]; TILE];
            let mut seen = false;
            for (k, &[a, b, c]) in chunk.iter().enumerate() {
                let mut residual = (a & b) ^ c;
                while residual != 0 {
                    t.diagonal[residual.trailing_zeros() as usize] ^= g[k];
                    residual &= residual - 1
                }
                if a == 0 || a == !0 || b == 0 || b == !0 {
                    continue;
                }
                seen = true;
                for (j, out) in ab.iter_mut().enumerate() {
                    out[0] |= (((a >> j) & 1) as u8) << k;
                    out[1] |= (((b >> j) & 1) as u8) << k;
                }
            }
            if !seen {
                continue;
            }
            let tab = table(g);
            let mut rest = t.cross.as_mut_slice();
            for (i, &[a, b]) in ab.iter().enumerate().skip(1) {
                let (dst, tail) = rest.split_at_mut(i);
                rest = tail;
                for (p, &[x, y]) in dst.iter_mut().zip(&ab[..i]) {
                    *p ^= tab[((a ^ x) & (b ^ y)) as usize];
                }
            }
        }
        Ok(t)
    }
}
fn product_poly(a: F, b: F, d: F, u: F, v: F) -> Poly {
    let delta = u ^ v;
    let slope = a ^ b ^ d;
    [
        a * u,
        (slope * u) ^ (a * delta),
        (d * u) ^ (slope * delta),
        d * delta,
        ZERO,
        ZERO,
    ]
}

fn early(
    rounds: &mut Rounds<'_>,
    rows: &[Row],
    g: &mut Grid,
    gamma: &[F],
    beta: &mut [F],
    links: &Links,
) -> Result<(Vec<F>, Linear)> {
    let mut tiles = Vec::new();
    for batch in &g.groups {
        for block in rows[batch.start..batch.start + batch.height()]
            .as_chunks::<TILE>()
            .0
        {
            tiles.push(Tile::new(&batch.net, block, gamma)?)
        }
    }
    let mut values: Vec<_> = tiles
        .iter()
        .flat_map(|t| t.diagonal.iter().copied())
        .collect();
    let octets = Octets::new(g, links, rows);
    let mut linear = None;
    while rounds.weights.len() < TILE {
        let mut p = match &linear {
            None => octets.round(&rounds.weights),
            Some(l) => octets.packed_round(l, &rounds.weights),
        };
        let w = &rounds.weights;
        let span = w.len() * 2;
        let mut coeff = vec![];
        for i in 1..span {
            for j in 0..i {
                coeff.push(w[i % w.len()] * w[j % w.len()]);
            }
        }
        let mut cross = vec![];
        for (i, a) in values.as_chunks::<2>().0.iter().enumerate() {
            let block = i * span / TILE;
            let start = i * span % TILE;
            let mut d = ZERO;
            for k in 1..span {
                let pos = pair(k + start, start);
                d ^= dot(&tiles[block].cross[pos..pos + k], &coeff[pair(k, 0)..]);
            }
            add_poly(
                &mut p,
                product_poly(a[0], a[1], d, beta[i * 2], beta[i * 2 + 1]),
            );
            cross.push(d)
        }
        let x = rounds.send(p, 3)?;
        for (i, d) in cross.into_iter().enumerate() {
            let a = values[2 * i];
            let b = values[2 * i + 1];
            values[i] = a ^ ((a ^ b) * x) ^ (d * x * (x ^ ONE));
            beta[i] = beta[2 * i] ^ ((beta[2 * i] ^ beta[2 * i + 1]) * x);
        }
        values.truncate(values.len() / 2);
        if rounds.weights.len() == linear::LANES {
            linear = Some(octets.project(g, links, &rounds.weights));
        } else if let Some(l) = &mut linear {
            l.fold(x);
        }
    }
    Ok((values, linear.ok_or("short tile")?))
}

#[derive(Clone, Copy)]
struct Pair(F, F);
impl core::ops::BitXor for Pair {
    type Output = Self;
    fn bitxor(self, b: Self) -> Self {
        Self(self.0 ^ b.0, self.1 ^ b.1)
    }
}
struct Layer<'a> {
    z: Cow<'a, [F]>,
    coeff: Vec<F>,
    q: Vec<F>,
}
fn project(rows: &[Row], w: &[F]) -> Vec<F> {
    let mut z = vec![ZERO; WIDTH];
    for (chunk, weights) in rows.chunks(8).zip(w.chunks(8)) {
        let tab = table(weights);
        for (i, dst) in z.as_chunks_mut::<64>().0.iter_mut().enumerate() {
            let mut words = [0u64; 8];
            for (word, r) in words.iter_mut().zip(chunk) {
                *word = r[i]
            }
            for x in dst {
                let mut idx = 0;
                for (i, b) in words.iter_mut().enumerate() {
                    idx |= (*b as usize & 1) << i;
                    *b >>= 1;
                }
                *x ^= tab[idx]
            }
        }
    }
    z
}
fn merge(g: &Grid, rows: &[Layer<'_>], p: &mut Poly, gamma: &[F]) -> Result<Vec<[F; 3]>> {
    let (left, right) = (&rows[0], &rows[1]);
    let w: Vec<_> = left
        .z
        .iter()
        .zip(right.z.iter())
        .map(|(&a, &b)| Pair(a, b))
        .collect();
    let mut polys = Vec::new();
    for (t, batch) in g.groups.iter().enumerate() {
        let a = left.coeff[t];
        let b = right.coeff[t];
        let mut u = if a == ZERO { ZERO } else { left.q[t] };
        let mut v = if b == ZERO { ZERO } else { right.q[t] };
        let mut d = ZERO;
        if a != ZERO || b != ZERO {
            let mut weights = gamma.iter();
            batch
                .net
                .visit(&w, Pair(ZERO, ZERO), Pair(ONE, ONE), |x, y, z| {
                    let r = *weights.next().ok_or("short gate weights")?;
                    if x.0 != x.1 && y.0 != y.1 {
                        d ^= r * ((x.0 ^ x.1) * (y.0 ^ y.1))
                    }
                    if a == ZERO {
                        u ^= r * ((x.0 * y.0) ^ z.0)
                    }
                    if b == ZERO {
                        v ^= r * ((x.1 * y.1) ^ z.1)
                    }
                    Ok(())
                })?;
            add_poly(p, product_poly(u, v, d, a, b));
        }
        polys.push([u, v, d]);
    }
    Ok(polys)
}
fn later(
    rounds: &mut Rounds<'_>,
    g: &Grid,
    rows: &[Row],
    gamma: &[F],
    (beta, values): (&[F], &[F]),
    linear: &mut Linear,
    blind: &[F],
) -> Result<(Vec<F>, Public, F)> {
    let mut layers = Vec::new();
    let padding = vec![ZERO; WIDTH];
    for (i, tile) in rows.as_chunks::<TILE>().0.iter().enumerate() {
        let mut coeff = vec![ZERO; g.groups.len()];
        let mut q = coeff.clone();
        for (j, b) in g.groups.iter().enumerate() {
            if (b.start..b.start + b.height()).contains(&(i * TILE)) {
                coeff[j] = beta[i];
                q[j] = values[i];
            }
        }
        layers.push(Layer {
            z: if i < values.len() {
                Cow::Owned(project(tile, &rounds.weights))
            } else {
                Cow::Borrowed(&padding)
            },
            coeff,
            q,
        });
    }
    while layers.len() > 2 {
        let mut poly = linear.round(|i, j| layers[i].z[j]);
        let cross: Vec<_> = layers
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| merge(g, pair, &mut poly, gamma))
            .collect::<Result<_>>()?;
        let x = rounds.send(poly, 3)?;
        let s = Scale::new(x);
        let mut next = Vec::with_capacity(layers.len() / 2);
        let mut it = layers.into_iter();
        for ps in cross {
            let mut left = it.next().ok_or("short layer pair")?;
            let right = it.next().ok_or("short layer pair")?;
            if let Cow::Owned(z) = &mut left.z {
                for (a, b) in z.iter_mut().zip(right.z.iter()) {
                    *a ^= s.apply(*a ^ *b);
                }
            }
            for (a, b) in left.coeff.iter_mut().zip(&right.coeff) {
                *a ^= s.apply(*a ^ *b);
            }
            for (q, [u, v, d]) in left.q.iter_mut().zip(ps) {
                *q = u ^ ((u ^ v) * x) ^ (d * x * (x ^ ONE));
            }
            next.push(left);
        }
        layers = next;
        linear.fold(x);
    }
    let at = |x: F, blind: &[F]| {
        let fac = x * (x ^ ONE);
        let lerp = |a: F, b: F| a ^ ((a ^ b) * x);
        let (a, b) = (&layers[0], &layers[1]);
        let wires: Vec<_> =
            a.z.iter()
                .zip(b.z.iter())
                .zip(blind)
                .map(|((&u, &v), &m)| lerp(u, v) ^ (m * fac))
                .collect();
        let coeff = a
            .coeff
            .iter()
            .zip(&b.coeff)
            .map(|(&u, &v)| lerp(u, v))
            .collect();
        let mut weights = vec![ZERO; WIDTH];
        for (i, w) in weights.iter_mut().enumerate() {
            let term = |j: usize| linear.weights[j].get(i).copied().unwrap_or(ZERO);
            *w = lerp(term(0), term(1));
        }
        (
            wires,
            Public {
                coeff,
                weights,
                constant: linear.constant * (x ^ ONE),
            },
            fac,
        )
    };
    let mut values = [ZERO; 6];
    for (i, v) in values.iter_mut().enumerate() {
        let (w, p, _) = at(ONE.scale(i as Base), blind);
        *v = p.eval(g, gamma, &w)?
    }
    let x = rounds.send(interpolate(values), 5)?;
    Ok(at(x, blind))
}
struct Public {
    coeff: Vec<F>,
    weights: Vec<F>,
    constant: F,
}
impl Public {
    fn eval(&self, g: &Grid, gamma: &[F], z: &[F]) -> Result<F> {
        let mut value = dot(&self.weights, z) ^ self.constant;
        for (b, &alpha) in g.groups.iter().zip(&self.coeff) {
            let mut sum = ZERO;
            let mut r = gamma.iter();
            b.net.visit(z, ZERO, ONE, |x, y, d| {
                sum ^= *r.next().ok_or("short gate weights")? * ((x * y) ^ d);
                Ok(())
            })?;
            value ^= sum * alpha;
        }
        Ok(value)
    }
    fn gates(&self, g: &Grid, gamma: &[F], z: &[F]) -> Result<Vec<[F; 4]>> {
        let mut gates = Vec::with_capacity(1 << GATE);
        for (b, &alpha) in g.groups.iter().zip(&self.coeff) {
            let mut r = gamma.iter();
            b.net.visit(z, ZERO, ONE, |x, y, d| {
                gates.push([x, y, d, alpha * *r.next().ok_or("short gate weights")?]);
                Ok(())
            })?;
        }
        gates.push([ZERO, ZERO, dot(&self.weights, z) ^ self.constant, ONE]);
        gates.resize(1 << GATE, [ZERO; 4]);
        Ok(gates)
    }
    fn factor(coeff: &[F], g: &Grid, w: &[F], gamma: &[F]) -> F {
        let mut pos = 0;
        let mut sums = vec![ZERO; WIDTH];
        for (b, &alpha) in g.groups.iter().zip(coeff) {
            let end = pos + b.net.gates();
            let scale = Scale::new(alpha);
            for (sum, &v) in sums.iter_mut().zip(&w[pos..end]) {
                *sum ^= scale.apply(v);
            }
            pos = end;
        }
        dot(&sums, gamma) ^ w[pos]
    }
    fn adjoint(g: &Grid, w: &[F], r: [F; 3]) -> Result<(Vec<F>, F, F)> {
        let mut col = vec![ZERO; WIDTH];
        let y = Scale::new(r[1]);
        let z = Scale::new(r[2]);
        let mut factors = w.iter().map(|&v| [v, y.apply(v), z.apply(v)]);
        let mut fixed = ZERO;
        for batch in &g.groups {
            fixed ^= batch.net.adjoint(&mut col, &mut factors)?;
        }
        let v = factors.next().ok_or("missing link coefficient")?[2];
        Ok((col, fixed, v))
    }
}

type Gate = [F; 4];
fn cubic(a: &[Gate]) -> [F; 4] {
    let mut g = [ZERO; 4];
    for &[u, v] in a.as_chunks::<2>().0 {
        let [x, y, z, w] = u;
        let [dx, dy, dz, dw] = core::array::from_fn(|i| u[i] ^ v[i]);
        let p = (x * y) ^ z;
        let q = (x * dy) ^ (y * dx) ^ dz;
        let s = dx * dy;
        g[0] ^= w * p;
        g[1] ^= (w * q) ^ (dw * p);
        g[2] ^= (w * s) ^ (dw * q);
        g[3] ^= dw * s;
    }
    g
}
fn mix(x: F) -> [F; 3] {
    [ONE, x, x * x]
}
fn columns(
    out: &mut Vec<u8>,
    state: &mut Hash,
    p: &Public,
    g: &Grid,
    gamma: &[F],
    mut z: Vec<F>,
) -> Result<Vec<F>> {
    let mut a = p.gates(g, gamma, &z)?;
    let mut xs = vec![];
    while a.len() > 1 {
        let x = send(out, state, &cubic(&a));
        xs.push(x);
        let factor = Scale::new(x);
        for i in 0..a.len() / 2 {
            let (u, v) = (a[2 * i], a[2 * i + 1]);
            a[i] = core::array::from_fn(|j| u[j] ^ factor.apply(u[j] ^ v[j]));
        }
        a.truncate(a.len() / 2);
    }
    let r = mix(send(out, state, &a[0][..3]));
    let (mut b, _, factor) = Public::adjoint(g, &weights(&xs), r)?;
    for (x, &y) in b.iter_mut().zip(&p.weights) {
        *x ^= factor * y;
    }
    xs.clear();

    while z.len() > 1 {
        let x = send(out, state, &product(&z, &b));
        xs.push(x);
        fold(&mut b, x);
        fold(&mut z, x);
    }
    send(out, state, &z);
    Ok(xs)
}
fn check_columns(
    input: &mut &[u8],
    state: &mut Hash,
    coeff: &[F],
    g: &Grid,
    gamma: &[F],
    mut claim: F,
    wiring: (&Links, &[F]),
) -> Result<(Vec<F>, F)> {
    let mut xs = vec![];
    for _ in 0..GATE {
        let (g, x) = read(input, state, 4)?;
        check(&g, &mut claim, x)?;
        xs.push(x);
    }
    let w = weights(&xs);
    let (v, x) = read(input, state, 3)?;
    let factor = Public::factor(coeff, g, &w, gamma);
    if (((v[0] * v[1]) ^ v[2]) * factor) != claim {
        return Err("column claim");
    }
    let r = mix(x);
    let (b, fixed, scale) = Public::adjoint(g, &w, r)?;
    xs.clear();
    let mut polys = Vec::with_capacity(COL);
    for _ in 0..COL {
        let (poly, x) = read(input, state, 3)?;
        polys.push(poly);
        xs.push(x);
    }
    let (linear, constant) = wiring.0.evaluate(g, wiring.1, &xs);
    claim = dot(&v, &r) ^ fixed ^ (scale * constant);
    for (poly, &x) in polys.iter().zip(&xs) {
        check(poly, &mut claim, x)?;
    }
    let (z, _) = read(input, state, 1)?;
    if (dot(&b, &weights(&xs)) ^ (scale * linear)) * z[0] != claim {
        return Err("wire claim");
    }
    Ok((xs, z[0]))
}
pub fn prove(
    seed: Hash,
    out: &mut Vec<u8>,
    g: &mut Grid,
    rows: &[Row],
    commit: &Commitment,
) -> Result<(Hash, Point, Vec<F>)> {
    let (gamma, mut beta, links) = challenges(seed, g);
    let mut rounds = Rounds {
        state: seed,
        out,
        masks: &commit.masks,
        alpha: vec![],
        carry: ZERO,
        weights: vec![ONE],
    };
    let (q, mut linear) = early(&mut rounds, rows, g, &gamma, &mut beta, &links)?;
    let (wires, p, z) = later(
        &mut rounds,
        g,
        rows,
        &gamma,
        (&beta, &q),
        &mut linear,
        &commit.blind,
    )?;
    send(rounds.out, &mut rounds.state, &[rounds.carry]);
    let xs = columns(rounds.out, &mut rounds.state, &p, g, &gamma, wires.clone())?;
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
pub fn verify(
    mut state: Hash,
    g: &Grid,
    root: Hash,
    input: &mut &[u8],
    code: &code::Code,
) -> Result<()> {
    let seed = state;
    let mut claim = ZERO;
    let mut w = vec![ONE];
    let mut mask = vec![];
    let mut z = ZERO;
    for k in 0..LOG {
        let degree = if k + 1 == LOG { 5 } else { 3 };
        let data = take(input, (degree + 1) * LIMB * D)?;
        let terms = fields(&mut &data[..], degree + 1)?;
        if terms[1..].iter().fold(ZERO, |s, &v| s ^ v) != claim {
            return Err("sumcheck");
        }
        let x = absorb(&mut state, data)?;
        check(&terms, &mut claim, x)?;
        for m in &mut mask {
            *m = *m * x
        }
        mask.push(ONE);
        for j in 2..=degree {
            mask.push(x.pow(j as u32) ^ x);
        }
        expand(&mut w, x);
        z = x * (x ^ ONE);
    }
    let (gamma, beta, links) = challenges(seed, g);
    let coeff = g
        .groups
        .iter()
        .map(|b| dot(&w[b.start..b.start + b.height()], &beta[b.start..]))
        .collect::<Vec<_>>();
    let (m, _) = read(input, &mut state, 1)?;
    let (xs, expected) = check_columns(
        input,
        &mut state,
        &coeff,
        g,
        &gamma,
        claim ^ m[0],
        (&links, &w),
    )?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::origin::support::{CASES, fuel};

    fn dense_weights(xs: &[F]) -> Vec<F> {
        let mut w = vec![ONE];
        for &x in xs {
            for i in 0..w.len() {
                let v = w[i] * x;
                w[i] ^= v;
                w.push(v);
            }
        }
        assert_eq!(weights(xs), w);
        w
    }

    fn check_gates(g: &Grid, c: &mut Coins) -> Result<()> {
        let gamma: Vec<_> = (0..WIDTH).map(|_| c.field()).collect();
        let coeff: Vec<_> = g.groups.iter().map(|_| c.field()).collect();
        let w = dense_weights(&core::array::from_fn::<_, GATE, _>(|_| c.field()));
        let r = mix(c.field());
        let mut factors = w.iter().map(|&v| [v, v * r[1], v * r[2]]);
        let mut columns = vec![ZERO; WIDTH];
        let mut fixed = ZERO;
        let mut pos = 0;
        let mut sum = ZERO;
        for (b, &alpha) in g.groups.iter().zip(&coeff) {
            let end = pos + b.net.gates();
            sum ^= alpha * dot(&w[pos..end], &gamma);
            pos = end;
            fixed ^= b.net.adjoint(&mut columns, &mut factors)?;
        }
        assert_eq!(Public::factor(&coeff, g, &w, &gamma), sum ^ w[pos]);
        assert_eq!(Public::adjoint(g, &w, r)?, (columns, fixed, w[pos] * r[2]));
        Ok(())
    }

    #[test]
    fn public_link_evaluations() -> crate::Result<()> {
        let mut c = Coins::new([91; 32]);
        for case in CASES {
            let path = case.origin_path();
            let projection = path.statement();
            let s = case.origin_statement(&path, &projection);
            check_grid(compile(&s, None, &mut fuel())?, &mut c)?;
        }
        for case in [support::multi::DOCS[1], support::multi::DOCS[3]] {
            let path = case.path();
            let projection = path.statement();
            let s = case.statement(&path, &projection);
            check_grid((multipage::PROFILE.compile)(&s, None, &mut fuel())?, &mut c)?;
        }
        Ok(())
    }
    fn check_grid(mut g: Grid, c: &mut Coins) -> crate::Result<()> {
        g.finish(HEIGHT)?;
        for _ in 0..2 {
            check_gates(&g, c).map_err(Error::Reduction)?;
            let seed = core::array::from_fn(|_| c.word() as u8);
            let links = Links::new(seed, g.links.len());
            let dense = Linear::new(&g, &links);
            let rows = dense_weights(&core::array::from_fn::<_, LOG, _>(|_| c.field()));
            let xs = core::array::from_fn::<_, COL, _>(|_| c.field());
            let actual = links.evaluate(&g, &rows, &xs);
            assert_eq!(
                actual,
                (
                    dot(&dense.project(&rows), &dense_weights(&xs)),
                    dense.constant * rows[0]
                )
            );
        }
        Ok(())
    }
}
