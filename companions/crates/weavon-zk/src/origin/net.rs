use super::{
    Result,
    field::{F, ZERO},
};
use alloc::{vec, vec::Vec};
use core::ops::BitXor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bit(pub u32);
pub(super) const O: Bit = Bit(0);
pub(super) const I: Bit = Bit(1);
pub(super) type Bits = Vec<Bit>;

pub(super) fn literal(bytes: &[u8]) -> Bits {
    bytes
        .iter()
        .flat_map(|&a| (0..8).map(move |i| Bit(u32::from(a >> i & 1))))
        .collect()
}
pub(super) fn number(x: u64, n: usize) -> Bits {
    (0..n).map(|i| Bit(((x >> i) & 1) as u32)).collect()
}

pub(super) trait Logic {
    fn xor(&mut self, x: Bit, y: Bit) -> Bit;
    fn and(&mut self, x: Bit, y: Bit) -> Bit;
    fn zero(&mut self, x: Bit);
    fn not(&mut self, x: Bit) -> Bit {
        self.xor(x, I)
    }
    fn equal(&mut self, a: &[Bit], b: &[Bit]) {
        assert_eq!(a.len(), b.len());
        for (&x, &y) in a.iter().zip(b) {
            let d = self.xor(x, y);
            self.zero(d);
        }
    }
    fn mux(&mut self, s: Bit, x: Bit, y: Bit) -> Bit {
        let d = self.xor(x, y);
        let m = self.and(s, d);
        self.xor(y, m)
    }
    fn choose(&mut self, s: Bit, x: &[Bit], y: &[Bit]) -> Bits {
        assert_eq!(x.len(), y.len());
        x.iter().zip(y).map(|(&a, &b)| self.mux(s, a, b)).collect()
    }
    fn add(&mut self, x: &[Bit], y: &[Bit], mut carry: Bit) -> (Bits, Bit) {
        let mut out = Vec::with_capacity(x.len());
        for (i, &a) in x.iter().enumerate() {
            let b = y.get(i).copied().unwrap_or(O);
            let ac = self.xor(a, carry);
            let bc = self.xor(b, carry);
            out.push(self.xor(ac, b));
            let majority = self.and(ac, bc);
            carry = self.xor(carry, majority);
        }
        (out, carry)
    }
    fn minus(&mut self, x: &[Bit], y: &[Bit]) -> (Bits, Bit) {
        let mut inv: Bits = y.iter().map(|&a| self.not(a)).collect();
        inv.resize(x.len(), I);
        let (v, c) = self.add(x, &inv, I);
        (v, self.not(c))
    }
    fn product(&mut self, a: &[Bit], b: &[Bit]) -> Bits {
        self.split_product(a, b)
    }
    fn split_product(&mut self, a: &[Bit], b: &[Bit]) -> Bits {
        let n = a.len();
        if n <= 18 {
            let mut result = vec![O; 2 * n];
            for (i, &s) in a.iter().enumerate() {
                let p: Bits = b.iter().map(|&v| self.and(v, s)).collect();
                let (sum, c) = self.add(&result[i..i + n], &p, O);
                result[i..i + n].copy_from_slice(&sum);
                result[i + n] = c;
            }
            return result;
        }
        let k = n / 2;
        let lo = self.product(&a[..k], &b[..k]);
        let hi = self.product(&a[k..], &b[k..]);
        let (mut x, c) = self.add(&a[k..], &a[..k], O);
        x.push(c);
        let (mut y, c) = self.add(&b[k..], &b[..k], O);
        y.push(c);
        let mid = self.product(&x, &y);
        let mid = self.minus(&mid, &lo).0;
        let mid = self.minus(&mid, &hi).0;
        let mut result = lo;
        result.extend(hi);
        let (upper, _) = self.add(&result[k..], &mid, O);
        result[k..].copy_from_slice(&upper);
        result
    }
    fn less(&mut self, x: &[Bit], y: &[Bit]) -> Bit {
        self.minus(x, y).1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Product,
    Field,
    FieldSum,
    Sha256,
    Sha512,
    Add,
    And,
    Input,
    Switch,
    Distinct,
}
pub(super) const WIDTH: usize = 65536;
pub(super) type Row = [u64; WIDTH / 64];

#[derive(Clone, Copy)]
enum Op {
    Xor(u32, u32),
    And(u32, u32),
}
#[derive(Default)]
pub(super) struct Net {
    pub inputs: usize,
    pub outputs: Bits,
    ops: Vec<Op>,
    checks: Bits,
    products: usize,
}
impl Logic for Net {
    fn xor(&mut self, x: Bit, y: Bit) -> Bit {
        if x == O {
            return y;
        }
        if y == O {
            return x;
        }
        if x == y {
            return O;
        }
        self.push(Op::Xor(x.0, y.0))
    }
    fn and(&mut self, x: Bit, y: Bit) -> Bit {
        if x == O || y == O {
            return O;
        }
        if x == I || x == y {
            return y;
        }
        if y == I {
            return x;
        }
        self.products += 1;
        self.push(Op::And(x.0, y.0))
    }
    fn zero(&mut self, x: Bit) {
        if x != O {
            self.checks.push(x)
        }
    }
}
impl Net {
    fn push(&mut self, op: Op) -> Bit {
        let r = Bit((2 + self.inputs + self.ops.len()) as u32);
        self.ops.push(op);
        r
    }
    pub fn new(kind: Kind) -> Self {
        let mut net = Self::default();
        let n = match kind {
            Kind::Product => 518,
            Kind::Field | Kind::FieldSum => 510,
            Kind::Sha256 => 768,
            Kind::Sha512 => 1536,
            Kind::Add => 129,
            Kind::And => 2,
            Kind::Input => 1,
            Kind::Switch => 513,
            Kind::Distinct => 2049,
        };
        net.inputs = n;
        let input: Bits = (2..2 + n as u32).map(Bit).collect();
        net.outputs = match kind {
            Kind::Product => net.product(&input[..259], &input[259..]),
            Kind::Field => net.curve_product(&input),
            Kind::FieldSum => {
                let (mut r, c) = net.add(&input[..255], &input[255..], O);
                r.push(c);
                let (a, _) = net.add(&r, &number(19, 5), O);
                net.choose(a[255], &a[..255], &r[..255])
            }
            Kind::Sha256 | Kind::Sha512 => net.compress(&input),
            Kind::Add => {
                let (mut sum, c) = net.add(&input[..64], &input[64..128], input[128]);
                sum.push(c);
                sum
            }
            Kind::And => vec![net.and(input[0], input[1])],
            Kind::Input => vec![],
            Kind::Switch => {
                let mut out = input[1..].to_vec();
                for i in 0..256 {
                    let d = net.xor(out[i], out[i + 256]);
                    let flip = net.and(input[0], d);
                    out[i] = net.xor(out[i], flip);
                    out[i + 256] = net.xor(out[i + 256], flip);
                }
                out
            }
            Kind::Distinct => {
                let mut valid = I;
                for (i, a) in input[1..1025].as_chunks::<32>().0.iter().enumerate() {
                    for (j, b) in input[1025..].as_chunks::<32>().0.iter().enumerate() {
                        let mut same = if i < j { I } else { input[0] };
                        for (&x, &y) in a.iter().zip(b) {
                            let diff = net.xor(x, y);
                            let matches = net.not(diff);
                            same = net.and(same, matches);
                        }
                        let different = net.not(same);
                        valid = net.and(valid, different);
                    }
                }
                vec![valid]
            }
        };
        assert!(net.size() <= WIDTH, "{kind:?} {}", net.size());
        net
    }
    pub fn ports(&self) -> usize {
        self.inputs + self.outputs.len()
    }
    pub fn size(&self) -> usize {
        self.ports() + self.products
    }
    pub fn copies(&self) -> usize {
        WIDTH / self.size()
    }
    pub fn gates(&self) -> usize {
        (self.products + self.checks.len() + self.outputs.len()) * self.copies()
    }
    pub fn external(&self) -> usize {
        self.ports() * self.copies()
    }
    pub fn witness(&self, inputs: &[u8], values: &mut Vec<u8>, result: &mut Vec<u8>) {
        values.clear();
        values.extend([0, 1]);
        values.extend_from_slice(inputs);
        result.clear();
        result.extend_from_slice(inputs);
        result.resize(self.ports(), 0);
        for &op in &self.ops {
            let x = match op {
                Op::Xor(a, b) => values[a as usize] ^ values[b as usize],
                Op::And(a, b) => {
                    let p = values[a as usize] & values[b as usize];
                    result.push(p);
                    p
                }
            };
            values.push(x);
        }
        for (z, i) in result[self.inputs..].iter_mut().zip(&self.outputs) {
            *z = values[i.0 as usize]
        }
    }
    pub fn visit<T: Copy + BitXor<Output = T>>(
        &self,
        w: &[T],
        zero: T,
        one: T,
        mut gate: impl FnMut(T, T, T) -> Result<()>,
    ) -> Result<()> {
        let mut v = Vec::with_capacity(2 + self.inputs + self.ops.len());
        let mut k = self.external();
        for ports in w[..k].chunks_exact(self.ports()) {
            v.clear();
            v.extend([zero, one]);
            v.extend_from_slice(&ports[..self.inputs]);
            for &op in &self.ops {
                let z = match op {
                    Op::Xor(a, b) => v[a as usize] ^ v[b as usize],
                    Op::And(a, b) => {
                        let z = w[k];
                        k += 1;
                        gate(v[a as usize], v[b as usize], z)?;
                        z
                    }
                };
                v.push(z)
            }
            for i in &self.checks {
                gate(zero, zero, v[i.0 as usize])?
            }
            for (p, i) in ports[self.inputs..].iter().zip(&self.outputs) {
                gate(zero, zero, *p ^ v[i.0 as usize])?
            }
        }
        Ok(())
    }
    pub fn adjoint(&self, output: &mut [F], g: &mut impl Iterator<Item = [F; 3]>) -> Result<F> {
        let mut v = vec![ZERO; 2 + self.inputs + self.ops.len()];
        let mut k = self.external();
        let mut constant = ZERO;
        for j in 0..self.copies() {
            let start = self.ports() * j;
            v.fill(ZERO);
            let ids = 2 + self.inputs;
            for &op in &self.ops {
                if let Op::And(a, b) = op {
                    let [x, y, z] = g.next().ok_or("short adjoint")?;
                    v[a as usize] ^= x;
                    v[b as usize] ^= y;
                    output[k] ^= z;
                    k += 1;
                }
            }
            for i in &self.checks {
                v[i.0 as usize] ^= g.next().ok_or("short adjoint")?[2]
            }
            for (i, id) in self.outputs.iter().enumerate() {
                let r = g.next().ok_or("short adjoint")?[2];
                output[start + self.inputs + i] ^= r;
                v[id.0 as usize] ^= r;
            }
            let mut m = k;
            for (i, &op) in self.ops.iter().enumerate().rev() {
                let t = v[ids + i];
                match op {
                    Op::Xor(a, b) => {
                        v[a as usize] ^= t;
                        v[b as usize] ^= t;
                    }
                    Op::And(..) => {
                        m -= 1;
                        output[m] ^= t
                    }
                }
            }
            for i in 0..self.inputs {
                output[start + i] ^= v[2 + i]
            }
            constant ^= v[1];
        }
        Ok(constant)
    }
    fn curve_product(&mut self, x: &[Bit]) -> Bits {
        let p = self.product(&x[..255], &x[255..]);
        let mut acc = p[..255].to_vec();
        acc.resize(260, O);
        for shift in [0, 1, 4] {
            let (y, _) = self.add(&acc[shift..], &p[255..], O);
            acc[shift..].copy_from_slice(&y);
        }
        let mut low = acc[..255].to_vec();
        low.push(O);
        for shift in [0, 1, 4] {
            let (y, _) = self.add(&low[shift..], &acc[255..], O);
            low[shift..].copy_from_slice(&y);
        }
        let (adjusted, _) = self.add(&low, &number(19, 5), O);
        self.choose(adjusted[255], &adjusted[..255], &low[..255])
    }
}
