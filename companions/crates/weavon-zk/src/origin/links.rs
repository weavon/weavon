use super::{
    F, Hash, WIDTH,
    field::ZERO,
    grid::{Grid, XOR},
    hash::{Coins, tagged},
    net::Bit,
    reduce::weights,
};
use alloc::{vec, vec::Vec};

const BLOCK: usize = 256;
const LOW: usize = 256;
const RUN: usize = 8;

fn consecutive(pairs: &[[Bit; 2]]) -> Option<[usize; 2]> {
    let pairs: &[[Bit; 2]; RUN] = pairs.try_into().ok()?;
    let [x, y] = pairs[0].map(|b| b.0);
    for start in [x, y] {
        if !(2..XOR).contains(&start) || start as usize % LOW > LOW - RUN {
            return None;
        }
    }
    pairs
        .iter()
        .enumerate()
        .all(|(j, &[a, b])| a.0 == x + j as u32 && b.0 == y + j as u32)
        .then_some([x as usize, y as usize])
}

pub(super) struct Links {
    high: Vec<F>,
    low: Vec<F>,
}

impl Links {
    pub fn new(seed: Hash, n: usize) -> Self {
        let mut c = Coins::new(tagged(22, &[&seed, &(n as u64).to_le_bytes()]));
        Self {
            high: (0..n.div_ceil(BLOCK)).map(|_| c.field()).collect(),
            low: (0..BLOCK).map(|_| c.field()).collect(),
        }
    }
    pub fn weights(&self) -> impl Iterator<Item = F> + '_ {
        self.high
            .iter()
            .flat_map(|&a| self.low.iter().map(move |&b| a * b))
    }

    pub fn evaluate(&self, g: &Grid, rows: &[F], xs: &[F]) -> (F, F) {
        let (lo, hi) = xs.split_at(LOW.ilog2() as usize);
        let lo = weights(lo);
        let hi = weights(hi);
        let products: Vec<F> = self
            .low
            .iter()
            .flat_map(|&a| lo.iter().map(move |&b| a * b))
            .collect();
        let table = products.as_chunks::<LOW>().0;
        let mut runs = vec![[ZERO; LOW]; BLOCK / RUN];
        for (r, chunk) in runs.iter_mut().zip(table.as_chunks::<RUN>().0) {
            for (delta, row) in chunk.iter().enumerate() {
                for (dst, &v) in r.iter_mut().zip(&row[delta..]) {
                    *dst ^= v;
                }
            }
        }
        let mut p = Projection::new(g, rows, &hi, &lo);
        let mut fixed = ZERO;
        let mut total = ZERO;
        for (chunk, &a) in g.links.chunks(BLOCK).zip(&self.high) {
            let mut c = ZERO;
            for (k, pairs) in chunk.chunks(RUN).enumerate() {
                if let Some([x, y]) = consecutive(pairs) {
                    p.wire(x, &runs[k]);
                    p.wire(y, &runs[k]);
                    continue;
                }
                for (j, &[x, y]) in pairs.iter().enumerate() {
                    let j = RUN * k + j;
                    if x.value() != y.value() {
                        c ^= self.low[j];
                    }
                    p.add(x, &table[j], self.low[j]);
                    p.add(y, &table[j], self.low[j]);
                }
            }
            if c != ZERO {
                fixed ^= a * c;
            }
            total ^= a * p.flush();
        }
        (total, fixed * rows[0])
    }
}

struct Projection<'a> {
    grid: &'a Grid,
    starts: Vec<usize>,
    high: Vec<F>,
    sums: Vec<F>,
    touched: Vec<usize>,
    active: Vec<bool>,
    selectors: Vec<(usize, Vec<F>)>,
    extra: F,
}
impl<'a> Projection<'a> {
    fn new(g: &'a Grid, rows: &[F], hi: &[F], lo: &[F]) -> Self {
        let mut widths = vec![0; rows.len()];
        for b in &g.groups {
            for (i, w) in widths[b.start..b.start + b.height()].iter_mut().enumerate() {
                *w = b.linked_columns(b.start + i).div_ceil(LOW);
            }
        }
        let mut high = vec![];
        let mut starts = vec![];
        for &r in &g.row_ids {
            starts.push(high.len());
            high.extend(hi[..widths[r]].iter().map(|&v| v * rows[r]));
        }
        let mut selectors = vec![];
        let mut cache = vec![(0, ZERO); 2048];
        for range in &g.selectors {
            let mut values = Vec::with_capacity(range.len());
            for &[x, y] in &g.xors[range.clone()] {
                let mut eval = |bit: Bit| {
                    let x = bit.raw() as usize;
                    if x < 2 {
                        ZERO
                    } else if x < XOR as usize {
                        let entry = &mut cache[x % 2048];
                        if entry.0 != x {
                            *entry = (x, high[starts[x / WIDTH] + x % WIDTH / LOW] * lo[x % LOW]);
                        }
                        entry.1
                    } else {
                        values[x - XOR as usize - range.start]
                    }
                };
                values.push(eval(x) ^ eval(y));
            }
            selectors.push((range.start, values));
        }
        Self {
            grid: g,
            starts,
            sums: vec![ZERO; high.len()],
            touched: vec![],
            active: vec![false; high.len()],
            high,
            selectors,
            extra: ZERO,
        }
    }

    #[inline(always)]
    fn add(&mut self, bit: Bit, values: &[F; LOW], low: F) {
        let x = bit.raw() as usize;
        if x >= XOR as usize {
            self.alias(x - XOR as usize, values, low);
        } else if x >= 2 {
            self.wire(x, values);
        }
    }
    #[inline(always)]
    fn wire(&mut self, x: usize, values: &[F; LOW]) {
        let i = self.starts[x / WIDTH] + x % WIDTH / LOW;
        if !self.active[i] {
            self.active[i] = true;
            self.touched.push(i);
        }
        self.sums[i] ^= values[x % LOW];
    }

    #[inline(never)]
    fn alias(&mut self, i: usize, values: &[F; LOW], low: F) {
        let k = self.selectors.partition_point(|(start, _)| *start <= i);
        if k > 0 {
            let (start, vals) = &self.selectors[k - 1];
            if let Some(&v) = vals.get(i - start) {
                self.extra ^= low * v;
                return;
            }
        }
        let [x, y] = self.grid.xors[i];
        self.add(x, values, low);
        self.add(y, values, low);
    }

    fn flush(&mut self) -> F {
        let mut s = core::mem::take(&mut self.extra);
        for i in self.touched.drain(..) {
            self.active[i] = false;
            s ^= self.high[i] * core::mem::take(&mut self.sums[i]);
        }
        s
    }
}
