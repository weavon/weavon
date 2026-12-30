use super::{Algorithm, modulus::Modulus};
use crate::{Error, Result};
use weavon_base::hash::Sha256;

fn pss(mut encoded: [u8; 256], digest: &[u8]) -> bool {
    if encoded[255] != 0xbc || encoded[0] & 0x80 != 0 {
        return false;
    }
    let (db, rest) = encoded.split_at_mut(223);
    let h = &rest[..32];
    for (i, chunk) in db.chunks_mut(32).enumerate() {
        let mut mask = Sha256::new();
        mask.update(h);
        mask.update(&(i as u32).to_be_bytes());
        for (byte, k) in chunk.iter_mut().zip(mask.finalize().as_bytes()) {
            *byte ^= k;
        }
    }
    db[0] &= 0x7f;
    let mut check = Sha256::new();
    check.update(&[0; 8]);
    check.update(digest);
    check.update(&db[191..]);
    db[..190].iter().all(|v| *v == 0) && db[190] == 1 && h == check.finalize().as_bytes()
}

pub(super) fn check(alg: Algorithm, modulus: &[u8], message: &[u8], sig: &[u8]) -> Result<()> {
    if modulus.len() != 256 || modulus[0] < 128 || sig.len() != 256 {
        return Err(Error::Signature);
    }
    let n = Modulus::new(modulus).ok_or(Error::Signature)?;
    let s = n.number(sig).ok_or(Error::Signature)?;
    let pow = n.pow(&n.to_montgomery(&s), &[1, 0, 1]);
    let em: [u8; 256] = n
        .bytes(&n.montgomery_reduce(&pow))
        .try_into()
        .map_err(|_| Error::Signature)?;
    let digest = Sha256::digest(message);
    let ok = match alg {
        Algorithm::Pkcs1 => {
            let mut expected = [255; 256];
            expected[..2].copy_from_slice(&[0, 1]);
            expected[204..224].copy_from_slice(
                b"\x00\x30\x31\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\x04\x20",
            );
            expected[224..].copy_from_slice(digest.as_bytes());
            em == expected
        }
        Algorithm::Pss => pss(em, digest.as_bytes()),
        Algorithm::Ed => false,
    };
    if !ok {
        return Err(Error::Signature);
    }
    Ok(())
}
