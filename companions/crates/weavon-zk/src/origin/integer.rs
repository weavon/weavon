use super::{
    grid::Grid,
    net::{Bit, Bits, I, Logic, O, literal},
};
use alloc::{vec, vec::Vec};

pub(super) fn reverse_bytes(bits: &[Bit]) -> Bits {
    bits.as_chunks::<8>()
        .0
        .iter()
        .rev()
        .flatten()
        .copied()
        .collect()
}
fn divide(bits: &[Bit], modulus: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut q = vec![0; bits.len() / 8];
    let mut r = vec![0; modulus.len()];
    let mut temp = vec![0; modulus.len()];
    for (i, v) in bits.iter().enumerate().rev() {
        let mut c = v.value();
        let mut borrow = false;
        for ((x, t), &y) in r.iter_mut().zip(&mut temp).zip(modulus) {
            let b = (*x << 1) | c;
            c = *x >> 7;
            *x = b;
            let d = i16::from(b) - i16::from(y) - i16::from(borrow);
            *t = d as u8;
            borrow = d < 0;
        }
        if c != 0 || !borrow {
            core::mem::swap(&mut r, &mut temp);
            q[i / 8] |= 1 << (i % 8);
        }
    }
    (q, r)
}
impl Grid {
    pub fn modulo(&mut self, x: &[Bit], modulus: &[u8]) -> Bits {
        let n = modulus.len() * 8;
        let m = literal(modulus);
        let (mut q, r) = if self.proving {
            divide(x, modulus)
        } else {
            (vec![0; x.len() / 8], vec![0; modulus.len()])
        };
        let width = if modulus[modulus.len() - 1] >= 128 {
            n
        } else {
            n + 8
        };
        q.resize(width / 8, 0);
        let q = self.input(&q);
        let r = self.input(&r);
        let lt = self.less(&r, &m);
        self.equal(&[lt], &[I]);
        let mut padded = m;
        padded.resize(width, O);
        let t = self.product(&q, &padded);
        let (sum, c) = self.add(&t, &r, O);
        self.zero(c);
        self.equal(&sum[..x.len()], x);
        for &b in &sum[x.len()..] {
            self.zero(b)
        }
        r
    }
    pub fn rsa(&mut self, n: &[u8], msg: &[Bit], signature: &[Bit], pss: bool) {
        let modulus: Vec<_> = n.iter().rev().copied().collect();
        let sig = reverse_bytes(signature);
        let less = self.less(&sig, &literal(&modulus));
        self.equal(&[less], &[I]);
        let mut m = sig.clone();
        for _ in 0..16 {
            let v = self.product(&m, &m);
            m = self.modulo(&v, &modulus);
        }
        let v = self.product(&m, &sig);
        let encoded = reverse_bytes(&self.modulo(&v, &modulus));
        let digest = self.sha(msg, false);
        if pss {
            self.pss(&encoded, &digest);
        } else {
            let mut prefix = [255; 224];
            prefix[..2].copy_from_slice(&[0, 1]);
            prefix[204..].copy_from_slice(
                b"\x00\x30\x31\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\x04\x20",
            );
            self.equal(&encoded[..1792], &literal(&prefix));
            self.equal(&encoded[1792..], &digest);
        }
    }
    fn pss(&mut self, em: &[Bit], digest: &[Bit]) {
        self.zero(em[7]);
        self.equal(&em[2040..], &literal(&[0xbc]));
        let h = &em[1784..2040];
        let mut db = Vec::new();
        for (i, part) in em[..1784].chunks(256).enumerate() {
            let mut msg = h.to_vec();
            msg.extend(literal(&(i as u32).to_be_bytes()));
            let mask = self.sha(&msg, false);
            db.extend(part.iter().zip(mask).map(|(&x, y)| self.xor(x, y)));
        }
        db[7] = O;
        self.equal(&db[..1520], &[O; 1520]);
        self.equal(&db[1520..1528], &literal(&[1]));
        let probe = self.sha(&[&[O; 64], digest, &db[1528..]].concat(), false);
        self.equal(&probe, h)
    }
}
