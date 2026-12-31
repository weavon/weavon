use super::{
    grid::Grid,
    net::{Bit, Bits, I, Logic, O, literal},
};
use crate::{
    Error, Result,
    cms::{Algorithm, DATA, DIGEST, Policy, SUBJECT, V1, spki},
};
use alloc::vec::Vec;

fn der(tag: u8, fields: &[&[Bit]]) -> Bits {
    let n = fields.iter().map(|f| f.len()).sum::<usize>() / 8;
    let mut v = literal(&[tag]);
    v.extend(if n < 128 {
        literal(&[n as u8])
    } else if n < 256 {
        literal(&[129, n as u8])
    } else {
        literal(&[130, (n >> 8) as u8, n as u8])
    });
    v.extend(fields.iter().flat_map(|f| f.iter().copied()));
    v
}
fn seq(fields: &[&[Bit]]) -> Bits {
    der(48, fields)
}

struct Envelope {
    cert: Bits,
    attrs: Bits,
    data: Bits,
}
fn envelope(alg: Algorithm, tbs: &[Bit], cert_sig: &[Bit], md: &[Bit], sig: &[Bit]) -> Envelope {
    let digest = literal(&[DIGEST, &[if alg == Algorithm::Ed { 3 } else { 1 }]].concat());
    let id = literal(alg.identifier());
    let one = literal(V1);
    let cert = seq(&[tbs, &id, &der(3, &[&literal(&[0]), cert_sig])]);
    let attrs=der(49,&[
        &literal(b"\x30\x18\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x09\x03\x31\x0b\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x01"),
        &seq(&[&literal(b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x09\x04"),&der(49,&[&der(4,&[md])])])
    ]);
    let signer = seq(&[
        &one,
        &seq(&[&literal(SUBJECT), &one]),
        &digest,
        &literal(&[160]),
        &attrs[8..],
        &id,
        &der(4, &[sig]),
    ]);
    let signed = seq(&[
        &one,
        &der(49, &[&digest]),
        &literal(DATA),
        &der(160, &[&cert]),
        &der(49, &[&signer]),
    ]);
    let data = seq(&[
        &literal(b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x02"),
        &der(160, &[&signed]),
    ]);
    Envelope { cert, attrs, data }
}
impl Grid {
    fn hex_digit(&mut self, x: &[Bit]) -> Bits {
        let xy = self.and(x[1], x[2]);
        let t = self.xor(x[1], x[2]);
        let at_least_two = self.xor(t, xy);
        let alpha = self.and(x[3], at_least_two);
        let b0 = self.xor(x[0], alpha);
        let mut borrow = self.not(x[0]);
        borrow = self.and(alpha, borrow);
        let b1 = self.xor(x[1], borrow);
        let n = self.not(x[1]);
        borrow = self.and(borrow, n);
        let b2 = self.xor(x[2], borrow);
        let b3 = self.xor(x[3], alpha);
        let digit = self.not(alpha);
        alloc::vec![b0, b1, b2, b3, digit, I, alpha, O]
    }
    pub fn cms(
        &mut self,
        p: &Policy<'_>,
        key_der: &[u8],
        raw: &[u8],
        detached: &[Bit],
    ) -> Result<Bits> {
        let key = spki(key_der, p.alg)?;
        let ed = p.alg == Algorithm::Ed;
        if if ed {
            key.len() != 32
        } else {
            key.len() != 256 || key[0] < 128 || key[255] & 1 == 0
        } {
            return Err(Error::Statement);
        }
        let tbs = seq(&[
            &literal(&[160, 3, 2, 1, 2]),
            &literal(V1),
            &literal(p.alg.identifier()),
            &literal(SUBJECT),
            &literal(b"\x30\x1e\x17\x0d250101000000Z\x17\x0d350101000000Z"),
            &literal(SUBJECT),
            &literal(key_der),
            &literal(
                b"\xa3\x12\x30\x10\x30\x0e\x06\x03\x55\x1d\x0f\x01\x01\xff\x04\x04\x03\x02\x07\x80",
            ),
        ]);
        let n = if ed { 64 } else { 256 };
        let md = if ed { 64 } else { 32 };
        let placeholders = |value| alloc::vec![Bit(value);n*8];
        let layout = envelope(
            p.alg,
            &tbs,
            &placeholders(2),
            &alloc::vec![Bit(3);md*8],
            &placeholders(4),
        );
        let offset = |id| {
            layout
                .data
                .iter()
                .position(|v| v.0 == id)
                .map(|p| p / 8)
                .ok_or(Error::Cms)
        };
        let cert_sig = self.input(&raw[offset(2)?..][..n]);
        let digest = self.input(&raw[offset(3)?..][..md]);
        let sig = self.input(&raw[offset(4)?..][..n]);
        let env = envelope(p.alg, &tbs, &cert_sig, &digest, &sig);
        self.equal(detached, &digest);
        let pin = self.sha(&env.cert, false);
        self.equal(&pin, &literal(p.cert));
        for (msg, signature) in [(&tbs, &cert_sig), (&env.attrs, &sig)] {
            if ed {
                self.ed25519(key, msg, signature)?
            } else {
                self.rsa(key, msg, signature, p.alg == Algorithm::Pss)
            }
        }
        let mut hex = Vec::with_capacity(32768);
        for b in env.data.as_chunks::<8>().0 {
            hex.extend(self.hex_digit(&b[4..]));
            hex.extend(self.hex_digit(&b[..4]));
        }
        hex.extend(literal(&alloc::vec![b'0';2048*2-hex.len()/8]));
        Ok(hex)
    }
}
