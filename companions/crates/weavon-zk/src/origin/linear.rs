use super::{
    F, HEIGHT, Row, WIDTH,
    field::{Scale, ZERO},
    grid::{Grid, XOR},
    links::Links,
    net::Bit,
    sum::{Poly, table},
};
use alloc::{vec, vec::Vec};

pub(super) const LANES: usize = 8;

pub(super) struct Octets {
    columns: Vec<Vec<u8>>,
    matrix: [[F; LANES]; LANES],
    constant: F,
}

struct Scatter<'a, T> {
    grid: &'a Grid,
    selectors: Vec<Vec<(usize, F)>>,
    constant: F,
    term: T,
}

impl<T: FnMut(usize, usize, F)> Scatter<'_, T> {
    #[inline]
    fn add(&mut self, bit: Bit, value: F) {
        match bit.raw() {
            0 => (),
            1 => self.constant ^= value,
            j if j >= XOR => self.alias((j - XOR) as usize, value),
            j => (self.term)(
                self.grid.row_ids[j as usize / WIDTH],
                j as usize % WIDTH,
                value,
            ),
        }
    }
    fn alias(&mut self, index: usize, v: F) {
        let k = self
            .grid
            .selectors
            .partition_point(|range| range.end <= index);
        if let Some(range) = self.grid.selectors.get(k)
            && index >= range.start
        {
            self.selectors[k].push((index - range.start, v));
            return;
        }
        let [x, y] = self.grid.xors[index];
        self.add(x, v);
        self.add(y, v);
    }
}

fn visit(g: &Grid, links: &Links, term: impl FnMut(usize, usize, F)) -> F {
    let mut s = Scatter {
        grid: g,
        selectors: vec![vec![]; g.selectors.len()],
        constant: ZERO,
        term,
    };
    for (&[x, y], v) in g.links.iter().zip(links.weights()) {
        s.add(x, v);
        s.add(y, v);
    }
    let mut values = Vec::new();
    for (k, range) in g.selectors.iter().enumerate() {
        values.clear();
        values.resize(range.len(), ZERO);
        for (i, v) in s.selectors[k].drain(..) {
            values[i] ^= v;
        }
        for (j, pair) in g.xors[range.clone()].iter().enumerate().rev() {
            let v = values[j];
            for &b in pair {
                if b.raw() >= XOR {
                    values[(b.raw() - XOR) as usize - range.start] ^= v;
                } else {
                    s.add(b, v);
                }
            }
        }
    }
    s.constant
}

impl Octets {
    pub fn new(g: &Grid, links: &Links, rows: &[Row]) -> Self {
        let mut columns = vec![vec![]; HEIGHT / LANES];
        for b in &g.groups {
            let width = b.net.external();
            for i in b.start / LANES..(b.start + b.height()) / LANES {
                let cell = &mut columns[i];
                let tile = &rows[i * LANES..][..LANES];
                cell.reserve(width);
                for j in 0..width {
                    let mut mask = 0;
                    for (k, r) in tile.iter().enumerate() {
                        mask |= (((r[j / 64] >> (j % 64)) & 1) as u8) << k;
                    }
                    cell.push(mask);
                }
            }
        }
        let mut sums = vec![[ZERO; 256]; LANES];
        let constant = visit(g, links, |r, j, v| {
            sums[r % LANES][columns[r / LANES][j] as usize] ^= v;
        });
        let mut matrix = [[ZERO; LANES]; LANES];
        for (row, bins) in matrix.iter_mut().zip(sums) {
            for (mask, v) in bins.into_iter().enumerate() {
                for (j, x) in row.iter_mut().enumerate() {
                    if mask >> j & 1 != 0 {
                        *x ^= v;
                    }
                }
            }
        }
        Self {
            columns,
            matrix,
            constant,
        }
    }

    pub fn round(&self, w: &[F]) -> Poly {
        let n = w.len();
        let mut p = [ZERO; 6];
        p[0] = self.constant * w[0];
        p[1] = p[0];
        for start in (0..LANES).step_by(2 * n) {
            for i in 0..2 * n {
                for j in 0..2 * n {
                    let v = self.matrix[start + i][start + j] * w[i % n] * w[j % n];
                    if i < n && j < n {
                        p[0] ^= v;
                    }
                    if (i < n) != (j < n) {
                        p[1] ^= v;
                    }
                    p[2] ^= v;
                }
            }
        }
        p
    }

    pub fn project(&self, g: &mut Grid, links: &Links, w: &[F]) -> Linear {
        let scales: Vec<_> = w.iter().copied().map(Scale::new).collect();
        let mut weights = vec![vec![]; self.columns.len()];
        for b in &g.groups {
            for r in (b.start..b.start + b.height()).step_by(LANES) {
                weights[r / LANES] = vec![ZERO; b.linked_columns(r)];
            }
        }
        visit(g, links, |r, j, v| {
            weights[r / LANES][j] ^= scales[r % LANES].apply(v);
        });
        g.links = Vec::new();
        g.xors = Vec::new();
        Linear {
            weights,
            constant: self.constant * w[0],
        }
    }

    pub fn packed_round(&self, linear: &Linear, w: &[F]) -> Poly {
        let tables: Vec<_> = w.as_chunks::<LANES>().0.iter().map(|t| table(t)).collect();
        linear.round(|r, j| {
            let base = r * tables.len();
            let mut value = ZERO;
            for (k, t) in tables.iter().enumerate() {
                value ^= t[self.columns[base + k][j] as usize];
            }
            value
        })
    }
}

pub(super) struct Linear {
    pub weights: Vec<Vec<F>>,
    pub constant: F,
}
impl Linear {
    pub fn round(&self, wire: impl Fn(usize, usize) -> F) -> Poly {
        let mut p = [ZERO; 6];
        p[0] = self.constant;
        p[1] = self.constant;
        for (i, [a, b]) in self.weights.as_chunks::<2>().0.iter().enumerate() {
            for j in 0..a.len().max(b.len()) {
                let u = a.get(j).copied().unwrap_or(ZERO);
                let v = b.get(j).copied().unwrap_or(ZERO);
                let x = wire(2 * i, j);
                let y = wire(2 * i + 1, j);
                let xu = x * u;
                p[0] ^= xu;
                p[1] ^= xu ^ (y * v);
                p[2] ^= (x ^ y) * (u ^ v);
            }
        }
        p[1] ^= p[2];
        p
    }

    pub fn fold(&mut self, x: F) {
        let factor = Scale::new(x);
        self.constant ^= factor.apply(self.constant);
        for i in 0..self.weights.len() / 2 {
            let mut a = core::mem::take(&mut self.weights[2 * i]);
            let b = core::mem::take(&mut self.weights[2 * i + 1]);
            a.resize(a.len().max(b.len()), ZERO);
            for (k, v) in a.iter_mut().enumerate() {
                *v ^= factor.apply(*v ^ b.get(k).copied().unwrap_or(ZERO))
            }
            self.weights[i] = a;
        }
        self.weights.truncate(self.weights.len() / 2);
    }
}
