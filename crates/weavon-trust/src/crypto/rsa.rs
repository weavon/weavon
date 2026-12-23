use super::VerifyError;
use super::hash::HashAlgorithm;
use super::modulus::Modulus;
use crate::asn1::writer::{null, octets, oid, sequence};

const MIN_BITS: usize = 2048;
const MAX_BITS: usize = 8192;
const MAX_EXPONENT_LEN: usize = 32;

pub(super) struct Key<'a> {
    modulus: Modulus,
    bits: usize,
    exponent: &'a [u8],
}

impl<'a> Key<'a> {
    pub(super) fn new(modulus: &[u8], exponent: &'a [u8]) -> Result<Self, VerifyError> {
        let modulus = without_zeros_in_front(modulus);
        let exponent = without_zeros_in_front(exponent);
        let bits = modulus.first().map_or(0, |first| {
            modulus.len() * 8 - first.leading_zeros() as usize
        });
        if bits < MIN_BITS {
            return Err(VerifyError::WeakKey);
        }
        let odd = exponent.last().is_some_and(|last| last & 1 == 1);
        if bits > MAX_BITS || exponent.len() > MAX_EXPONENT_LEN || !odd || exponent == [1] {
            return Err(VerifyError::Unsupported);
        }
        Ok(Key {
            modulus: Modulus::new(modulus).ok_or(VerifyError::Unsupported)?,
            bits,
            exponent,
        })
    }

    fn open(&self, signature: &[u8]) -> Result<Vec<u8>, VerifyError> {
        if signature.len() != self.modulus.byte_len() {
            return Err(VerifyError::Invalid);
        }
        let number = self.modulus.number(signature).ok_or(VerifyError::Invalid)?;
        let power = self
            .modulus
            .pow(&self.modulus.to_montgomery(&number), self.exponent);
        Ok(self.modulus.bytes(&self.modulus.montgomery_reduce(&power)))
    }

    /// Compares the opened signature with the whole block that the message
    /// must give (RFC 8017, 8.2.2). A parser of the block could accept
    /// extra bytes in it, so there is none. The block names the hash with a
    /// `NULL` parameter (RFC 8017, 9.2).
    pub(super) fn verify_pkcs1(
        &self,
        hash: HashAlgorithm,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), VerifyError> {
        let opened = self.open(signature)?;
        let digest = octets(&hash.digest(message));
        let algorithm = sequence(&[&oid(hash.oid()), &null()]);
        let block = pkcs1_block(&sequence(&[&algorithm, &digest]), opened.len());
        match opened == block {
            true => Ok(()),
            false => Err(VerifyError::Invalid),
        }
    }

    /// EMSA-PSS-VERIFY of RFC 8017 (9.1.2).
    pub(super) fn verify_pss(
        &self,
        hash: HashAlgorithm,
        salt_len: usize,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), VerifyError> {
        let opened = self.open(signature)?;
        let block_bits = self.bits - 1;
        let (unused, block) = opened.split_at(opened.len() - block_bits.div_ceil(8));
        let digest = hash.digest(message);
        let masked_len = block
            .len()
            .checked_sub(digest.len() + 1)
            .ok_or(VerifyError::Unsupported)?;
        let zeros = masked_len
            .checked_sub(salt_len.saturating_add(1))
            .ok_or(VerifyError::Invalid)?;
        let (masked, rest) = block.split_at(masked_len);
        let (salted_digest, trailer) = rest.split_at(digest.len());
        let spare_bits = block.len() * 8 - block_bits;
        let spare_mask = !(0xFFu8 >> spare_bits);
        if unused.iter().any(|&byte| byte != 0) || trailer != [0xBC] || masked[0] & spare_mask != 0
        {
            return Err(VerifyError::Invalid);
        }
        let mut data: Vec<u8> = masked
            .iter()
            .zip(mask(hash, salted_digest, masked_len))
            .map(|(byte, mask)| byte ^ mask)
            .collect();
        data[0] &= !spare_mask;
        let (padding, salt) = data.split_at(zeros + 1);
        let padding_is_valid =
            padding[..zeros].iter().all(|&byte| byte == 0) && padding[zeros] == 1;
        let expected = hash.digest(&[&[0u8; 8][..], &digest, salt].concat());
        match padding_is_valid && expected == salted_digest {
            true => Ok(()),
            false => Err(VerifyError::Invalid),
        }
    }
}

fn without_zeros_in_front(number: &[u8]) -> &[u8] {
    let zeros = number.iter().take_while(|&&byte| byte == 0).count();
    &number[zeros..]
}

fn pkcs1_block(digest_info: &[u8], len: usize) -> Vec<u8> {
    let filler = len.saturating_sub(digest_info.len() + 3);
    let mut block = vec![0, 1];
    block.resize(2 + filler, 0xFF);
    block.push(0);
    block.extend_from_slice(digest_info);
    block
}

/// MGF1 of RFC 8017 (B.2.1).
fn mask(hash: HashAlgorithm, seed: &[u8], len: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for counter in 0u32.. {
        if out.len() >= len {
            break;
        }
        out.extend(hash.digest(&[seed, &counter.to_be_bytes()].concat()));
    }
    out.truncate(len);
    out
}
