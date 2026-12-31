use crate::{Error, Fuel, Result};
use weavon_base::hash::{Sha256, Sha512};
pub(crate) mod ed;
pub(crate) mod fe;
mod modulus;
mod rsa;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Algorithm {
    Ed,
    Pkcs1,
    Pss,
}
pub(crate) struct Policy<'a> {
    pub(crate) alg: Algorithm,
    pub(crate) record: &'a [u8],
    pub(crate) cert: &'a [u8],
}

impl<'a> Policy<'a> {
    pub(crate) fn parse(b: &'a [u8]) -> Result<Self> {
        if b.len() != 58
            || &b[..4] != b"WZP1"
            || !b[5..13].iter().all(u8::is_ascii_alphanumeric)
            || &b[45..] != b"270101000000Z"
        {
            return Err(Error::Statement);
        }
        let alg = match b[4] {
            0 => Algorithm::Ed,
            1 => Algorithm::Pkcs1,
            2 => Algorithm::Pss,
            _ => return Err(Error::Statement),
        };
        Ok(Self {
            alg,
            record: &b[5..13],
            cert: &b[13..45],
        })
    }
}
const ED: &[u8] = b"\x30\x05\x06\x03\x2b\x65\x70";
const RSA: &[u8] = b"\x30\x0d\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x01\x05\x00";
pub(crate) const V1: &[u8] = &[2, 1, 1];
pub(crate) const SUBJECT: &[u8] =
    b"\x30\x16\x31\x14\x30\x12\x06\x03\x55\x04\x03\x0c\x0bForm Signer";
pub(crate) const DATA: &[u8] = b"\x30\x0b\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x01";
pub(crate) const DIGEST: &[u8] = b"\x30\x0b\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02";
impl Algorithm {
    pub(crate) fn identifier(self) -> &'static [u8] {
        match self {
            Self::Ed=>ED,
            Self::Pkcs1=>b"\x30\x0d\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x0b\x05\x00",
            Self::Pss=>b"\x30\x41\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x0a\x30\x34\xa0\x0f\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\xa1\x1c\x30\x1a\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x08\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\xa2\x03\x02\x01\x20",
        }
    }
    fn verify(self, key: &[u8], msg: &[u8], sig: &[u8]) -> Result<()> {
        match self {
            Self::Ed => ed::check(key, msg, sig),
            _ => rsa::check(self, key, msg, sig),
        }
    }
}

struct Der<'a>(&'a [u8]);
impl<'a> Der<'a> {
    fn pop(&mut self, n: usize) -> Result<&'a [u8]> {
        let (v, rest) = self.0.split_at_checked(n).ok_or(Error::Cms)?;
        self.0 = rest;
        Ok(v)
    }
    fn literal(&mut self, s: &[u8]) -> Result<()> {
        self.0 = self.0.strip_prefix(s).ok_or(Error::Cms)?;
        Ok(())
    }
    fn field(&mut self, tag: u8) -> Result<Der<'a>> {
        self.literal(&[tag])?;
        let n = match self.pop(1)?[0] {
            n @ 0..=127 => usize::from(n),
            129 => {
                let n = self.pop(1)?[0];
                if n < 128 {
                    return Err(Error::Cms);
                }
                usize::from(n)
            }
            130 => {
                let b = self.pop(2)?;
                if b[0] == 0 {
                    return Err(Error::Cms);
                }
                usize::from(u16::from_be_bytes([b[0], b[1]]))
            }
            _ => return Err(Error::Cms),
        };
        Ok(Self(self.pop(n)?))
    }
    fn only(mut self, tag: u8) -> Result<Der<'a>> {
        let v = self.field(tag)?;
        self.end()?;
        Ok(v)
    }
    fn end(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Cms)
        }
    }
    fn digest(&mut self, a: Algorithm) -> Result<()> {
        self.literal(DIGEST)?;
        self.literal(&[if a == Algorithm::Ed { 3 } else { 1 }])
    }
}

pub(crate) fn spki(key: &[u8], alg: Algorithm) -> Result<&[u8]> {
    let mut s = Der(key).only(48)?;
    s.literal(if alg == Algorithm::Ed { ED } else { RSA })?;
    let mut bits = s.only(3)?;
    bits.literal(&[0])?;
    if alg == Algorithm::Ed {
        return Ok(bits.0);
    }
    let mut r = bits.only(48)?;
    let mut n = r.field(2)?;
    n.literal(&[0])?;
    r.literal(&[2, 3, 1, 0, 1])?;
    r.end()?;
    Ok(n.0)
}

fn certificate(cert: Der<'_>, p: &Policy<'_>, der: &[u8], key: &[u8]) -> Result<()> {
    if Sha256::digest(cert.0).as_bytes() != p.cert {
        return Err(Error::Cms);
    }
    let mut c = cert.only(48)?;
    let full = c.0;
    let mut t = c.field(48)?;
    let tbs = &full[..full.len() - c.0.len()];
    t.literal(&[160, 3, 2, 1, 2])?;
    t.literal(V1)?;
    t.literal(p.alg.identifier())?;
    t.literal(SUBJECT)?;
    t.literal(b"\x30\x1e\x17\x0d250101000000Z\x17\x0d350101000000Z")?;
    t.literal(SUBJECT)?;
    t.literal(der)?;
    t.literal(b"\xa3\x12\x30\x10\x30\x0e\x06\x03\x55\x1d\x0f\x01\x01\xff\x04\x04\x03\x02\x07\x80")?;
    t.end()?;
    c.literal(p.alg.identifier())?;
    let mut sig = c.only(3)?;
    sig.literal(&[0])?;
    p.alg.verify(key, tbs, sig.0)
}

pub(crate) fn check(
    p: &Policy<'_>,
    der: &[u8],
    contents: &[u8],
    ranges: [&[u8]; 2],
    f: &mut Fuel,
) -> Result<()> {
    f.step(8_000_000)?;
    f.reserve(8_000_000)?;
    let mut raw = Der(contents);
    let mut info = raw.field(48)?;
    if raw.0.iter().any(|&b| b != 0) {
        return Err(Error::Cms);
    }
    info.literal(b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x02")?;
    let mut signed = info.only(160)?.only(48)?;
    signed.literal(V1)?;
    let mut digest = signed.field(49)?;
    digest.digest(p.alg)?;
    digest.end()?;
    signed.literal(DATA)?;
    let key = spki(der, p.alg)?;
    certificate(signed.field(160)?, p, der, key)?;
    let mut signer = signed.only(49)?.only(48)?;
    signer.literal(V1)?;
    let mut sid = signer.field(48)?;
    sid.literal(SUBJECT)?;
    sid.literal(V1)?;
    sid.end()?;
    signer.digest(p.alg)?;
    let bytes = signer.0;
    let mut attrs = signer.field(160)?;
    attrs.literal(b"\x30\x18\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x09\x03\x31\x0b\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x01")?;
    let mut md = attrs.only(48)?;
    md.literal(b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x09\x04")?;
    let value = md.only(49)?.only(4)?.0;
    let valid = if p.alg == Algorithm::Ed {
        let mut h = Sha512::new();
        for part in ranges {
            h.update(part)
        }
        h.finalize().as_bytes() == value
    } else {
        let mut h = Sha256::new();
        for part in ranges {
            h.update(part)
        }
        h.finalize().as_bytes() == value
    };
    if !valid {
        return Err(Error::Cms);
    }
    let len = bytes.len() - signer.0.len();
    let mut set = [0; 128];
    let signed = set.get_mut(..len).ok_or(Error::Cms)?;
    signed.copy_from_slice(&bytes[..len]);
    signed[0] = 49;
    signer.literal(p.alg.identifier())?;
    let sig = signer.only(4)?;
    p.alg.verify(key, signed, sig.0)
}
