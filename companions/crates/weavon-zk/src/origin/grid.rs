use super::net::{Bit, Bits, I, Kind, Logic, Net, O, Row, WIDTH, literal};
use crate::{
    Error, Result, Statement,
    cms::{Algorithm, Policy},
};
use alloc::{vec, vec::Vec};
pub(super) const XOR: u32 = 1 << 30;
const VALUE: u32 = 1 << 31;

/// Largest link and XOR counts of a grid. The signature circuit sets both.
#[derive(Clone, Copy)]
pub(super) struct Wiring {
    links: usize,
    xors: usize,
}
impl Wiring {
    pub const ED: Self = Self {
        links: 5 << 20,
        xors: 5 << 20,
    };
    pub const RSA: Self = Self {
        links: 12 << 20,
        xors: 4 << 20,
    };
    pub fn of(s: &Statement<'_>) -> Result<Self> {
        Ok(match Policy::parse(s.policy)?.alg {
            Algorithm::Ed => Self::ED,
            Algorithm::Pkcs1 | Algorithm::Pss => Self::RSA,
        })
    }
    pub const fn bytes(self) -> usize {
        (self.links + self.xors) * size_of::<[Bit; 2]>()
    }
}

pub(super) const TILE: usize = 64;

impl Bit {
    pub(super) fn raw(self) -> u32 {
        self.0 & !VALUE
    }
    pub fn value(self) -> u8 {
        if self.raw() == 1 {
            1
        } else {
            (self.0 >> 31) as u8
        }
    }
}
pub(super) fn bytes(v: &[Bit]) -> Vec<u8> {
    v.as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| chunk.iter().rev().fold(0, |a, b| (a << 1) | b.value()))
        .collect()
}

pub(super) struct Batch {
    pub kind: Kind,
    pub net: Net,
    used: usize,
    id: u32,
    rows: Vec<Row>,
    pub start: usize,
}
impl Batch {
    fn store(&mut self, row: usize, col: usize, data: &[u8]) {
        let ports = self.net.ports();
        let start = self.net.external() + col * (self.net.size() - ports);
        let target = &mut self.rows[row];
        for (i, &b) in data.iter().enumerate() {
            let pos = if i < ports {
                col * ports + i
            } else {
                start + i - ports
            };
            target[pos / 64] |= u64::from(b) << (pos % 64);
        }
    }
    pub fn linked_columns(&self, row: usize) -> usize {
        let width = self.net.external();
        self.linked_ports()
            .saturating_sub((row - self.start) * width)
            .min(width)
    }
    pub fn linked_ports(&self) -> usize {
        self.used * self.net.ports()
    }
    pub fn height(&self) -> usize {
        self.used.div_ceil(self.net.copies()).next_multiple_of(TILE)
    }
}
pub(super) struct Grid {
    pub groups: Vec<Batch>,
    pub xors: Vec<[Bit; 2]>,
    pub links: Vec<[Bit; 2]>,
    pub row_ids: Vec<usize>,
    pub selectors: Vec<core::ops::Range<usize>>,
    pub proving: bool,
    wiring: Wiring,
    temp: Vec<u8>,
    result: Vec<u8>,
}
impl Logic for Grid {
    fn xor(&mut self, a: Bit, b: Bit) -> Bit {
        if a == O {
            return b;
        }
        if b == O {
            return a;
        }
        if a.raw() == b.raw() {
            return O;
        }
        let i = self.xors.len();
        self.xors.push([a, b]);
        Bit(XOR | i as u32 | ((a.value() ^ b.value()) as u32) << 31)
    }
    fn and(&mut self, a: Bit, b: Bit) -> Bit {
        if a == O || b == O {
            return O;
        }
        if a == I || a.raw() == b.raw() {
            return b;
        }
        if b == I {
            return a;
        }
        let (id, _) = self.place(Kind::And, &[a, b]);
        self.output(id, 2)
    }
    fn zero(&mut self, x: Bit) {
        if x != O {
            self.links.push([x, O]);
        }
    }
    fn equal(&mut self, a: &[Bit], b: &[Bit]) {
        assert_eq!(a.len(), b.len());
        self.links.extend(
            a.iter()
                .zip(b)
                .filter(|(x, y)| x.raw() != y.raw())
                .map(|(&x, &y)| [x, y]),
        );
    }
    fn product(&mut self, a: &[Bit], b: &[Bit]) -> Bits {
        if a.len() > 259 {
            return self.split_product(a, b);
        }
        let mut input = [O; 518];
        input[..a.len()].copy_from_slice(a);
        input[259..259 + b.len()].copy_from_slice(b);
        let mut r = self.apply(Kind::Product, &input);
        r.truncate(2 * a.len());
        r
    }
    fn add(&mut self, a: &[Bit], b: &[Bit], mut c: Bit) -> (Bits, Bit) {
        let mut sum = Vec::with_capacity(a.len());
        for (i, x) in a.chunks(64).enumerate() {
            let mut args = [O; 129];
            args[..x.len()].copy_from_slice(x);
            let end = b.len().min(i * 64 + x.len());
            let y = &b[(i * 64).min(end)..end];
            args[64..64 + y.len()].copy_from_slice(y);
            args[128] = c;
            let out = self.apply(Kind::Add, &args);
            sum.extend_from_slice(&out[..x.len()]);
            c = out[x.len()];
        }
        (sum, c)
    }
}
impl Grid {
    pub fn new(proving: bool, wiring: Wiring) -> Self {
        Self {
            groups: vec![],
            row_ids: vec![0],
            selectors: vec![],
            xors: Vec::with_capacity(wiring.xors),
            links: Vec::with_capacity(wiring.links),
            proving,
            wiring,
            temp: vec![],
            result: vec![],
        }
    }
    pub fn input(&mut self, b: &[u8]) -> Bits {
        let mut bits = literal(b);
        for bit in &mut bits {
            let (id, _) = self.place(Kind::Input, &[*bit]);
            *bit = self.output(id, 0);
        }
        bits
    }
    pub fn apply(&mut self, kind: Kind, input: &[Bit]) -> Bits {
        let (id, ports) = self.place(kind, input);
        (input.len()..ports).map(|i| self.output(id, i)).collect()
    }
    fn output(&self, id: u32, i: usize) -> Bit {
        let value = if self.proving { self.result[i] } else { 0 };
        Bit((id + i as u32) | (u32::from(value) << 31))
    }
    fn place(&mut self, kind: Kind, input: &[Bit]) -> (u32, usize) {
        let idx = match self.groups.iter().position(|g| g.kind == kind) {
            Some(n) => n,
            None => {
                self.groups.push(Batch {
                    kind,
                    net: Net::new(kind),
                    used: 0,
                    id: 0,
                    rows: vec![],
                    start: 0,
                });
                self.groups.len() - 1
            }
        };
        let g = &mut self.groups[idx];
        let net = &g.net;
        assert_eq!(net.inputs, input.len());
        let row = g.used / net.copies();
        let col = g.used % net.copies();

        if col == 0 {
            g.id = (self.row_ids.len() as u32) << 16;
            self.row_ids.push(idx * super::HEIGHT + row);
        }
        let id = g.id + (col * net.ports()) as u32;
        g.used += 1;
        if self.proving {
            if col == 0 {
                g.rows.push([0; WIDTH / 64]);
            }
            let v: Vec<_> = input.iter().map(|b| b.value()).collect();
            net.witness(&v, &mut self.temp, &mut self.result);
            g.store(row, col, &self.result);
        }
        if kind != Kind::Input {
            self.links.extend(input.iter().enumerate().map(|(i, &x)| {
                let value = if self.proving { self.result[i] } else { 0 };
                [Bit((id + i as u32) | (u32::from(value) << 31)), x]
            }));
        }
        (id, g.net.ports())
    }
    pub fn finish(&mut self, h: usize) -> Result<Vec<Row>> {
        if self.links.len() > self.wiring.links || self.xors.len() > self.wiring.xors {
            return Err(Error::Parameters);
        }
        if self.groups.iter().map(|g| g.net.gates()).sum::<usize>() >= 1 << super::sum::GATE {
            return Err(Error::Parameters);
        }
        let mut rows = Vec::with_capacity(if self.proving { h } else { 0 });
        let mut start = 0;
        for g in &mut self.groups {
            g.start = start;
            start += g.height();
            if start > h {
                return Err(Error::Parameters);
            }
            if self.proving {
                let n = g.net.copies();
                if !matches!(g.kind, Kind::Input | Kind::And | Kind::Add) {
                    g.net
                        .witness(&vec![0; g.net.inputs], &mut self.temp, &mut self.result);
                    for i in g.used..g.height() * n {
                        if i % n == 0 {
                            g.rows.push([0; WIDTH / 64]);
                        }
                        g.store(i / n, i % n, &self.result);
                    }
                }
                rows.append(&mut g.rows);
                g.rows = Vec::new();
                rows.resize(start, [0; WIDTH / 64]);
            }
        }
        if self.proving {
            rows.resize(h, [0; WIDTH / 64]);
        }
        for n in &mut self.row_ids[1..] {
            *n = self.groups[*n / super::HEIGHT].start + *n % super::HEIGHT;
        }
        Ok(rows)
    }
    #[cfg(test)]
    pub fn linear(&self, links: &super::links::Links, h: usize) -> (Vec<Vec<super::F>>, super::F) {
        use super::field::{F, ZERO};
        let mut coef: Vec<Vec<F>> = (0..h).map(|_| vec![]).collect();
        for g in &self.groups {
            for (i, c) in coef[g.start..g.start + g.height()].iter_mut().enumerate() {
                *c = vec![ZERO; g.linked_columns(g.start + i)];
            }
        }
        let mut xor = vec![ZERO; self.xors.len()];
        let mut constant = ZERO;
        let mut set = |v: Bit, f: F, xor: &mut [F]| match v.raw() {
            0 => (),
            1 => constant ^= f,
            j if j >= XOR => xor[(j - XOR) as usize] ^= f,
            j => coef[self.row_ids[j as usize >> 16]][j as u16 as usize] ^= f,
        };
        for (&[x, y], v) in self.links.iter().zip(links.weights()) {
            set(x, v, &mut xor);
            set(y, v, &mut xor);
        }
        for (j, &[x, y]) in self.xors.iter().enumerate().rev() {
            let v = xor[j];
            set(x, v, &mut xor);
            set(y, v, &mut xor);
        }
        (coef, constant)
    }
    pub fn linked_ports(&self) -> usize {
        self.groups.iter().map(Batch::linked_ports).sum()
    }
    pub fn selected(&self) -> usize {
        self.selectors.iter().map(ExactSizeIterator::len).sum()
    }
    pub fn direct(&self) -> usize {
        self.links
            .iter()
            .filter(|[a, b]| a.value() != b.value())
            .count()
    }
}

#[cfg(test)]
impl Grid {
    pub fn change_root(&mut self) -> Result<()> {
        let g = self
            .groups
            .iter_mut()
            .find(|g| g.kind == Kind::Sha256)
            .ok_or(Error::Constraint)?;
        let index = g.used.checked_sub(1).ok_or(Error::Constraint)?;
        let bit = index % g.net.copies() * g.net.ports() + g.net.inputs;
        g.rows[index / g.net.copies()][bit / 64] ^= 1 << (bit % 64);
        Ok(())
    }
}
