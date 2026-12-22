//! The text of a distribution document. Hangul writes such a document so
//! that a reader needs no password. The data of the first record of each
//! stream holds the key.

use super::record;
use crate::bytes::{slice, u32_at};

const BLOCK: usize = 16;
const ROUNDS: usize = 10;
const DATA: usize = 256;

pub(crate) fn decrypt(stream: &[u8]) -> Option<Vec<u8>> {
    let mut rest = stream;
    let first = record::take(&mut rest)?;
    if first.tag != record::DISTRIBUTE_DOC_DATA {
        return None;
    }
    let cipher = Cipher::new(&key(first.data)?);
    let (blocks, _) = rest.as_chunks::<BLOCK>();
    let mut out = Vec::with_capacity(blocks.len() * BLOCK);
    for block in blocks {
        out.extend_from_slice(&cipher.decrypt(*block));
    }
    Some(out)
}

/// The random numbers of the C library of Visual C++.
struct Numbers(u32);

impl Numbers {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        self.0 >> 16 & 0x7FFF
    }
}

fn key(data: &[u8]) -> Option<[u8; BLOCK]> {
    let seed = u32_at(data, 0)?;
    let mut data: [u8; DATA] = slice(data, 0, DATA)?.try_into().ok()?;
    let mut numbers = Numbers(seed);
    let (mut value, mut count) = (0, 0);
    for byte in &mut data {
        if count == 0 {
            value = (numbers.next() & 0xFF) as u8;
            count = (numbers.next() & 0xF) + 1;
        }
        *byte ^= value;
        count -= 1;
    }
    let start = 4 + (seed & 0xF) as usize;
    slice(&data, start, BLOCK)?.try_into().ok()
}

/// AES-128 (FIPS 197) that decrypts each block on its own.
struct Cipher {
    keys: [[u8; BLOCK]; ROUNDS + 1],
    inverse: [u8; 256],
    /// The product of each byte with the first column of `InvMixColumns`.
    columns: [u32; 256],
}

const fn double(value: u8) -> u8 {
    value << 1 ^ if value & 0x80 == 0 { 0 } else { 0x1B }
}

const fn forward_table() -> [u8; 256] {
    let mut table = [0; 256];
    let (mut power, mut inverse) = (1_u8, 1_u8);
    loop {
        power ^= double(power);
        inverse ^= inverse << 1;
        inverse ^= inverse << 2;
        inverse ^= inverse << 4;
        if inverse & 0x80 != 0 {
            inverse ^= 0x09;
        }
        let bits = inverse
            ^ inverse.rotate_left(1)
            ^ inverse.rotate_left(2)
            ^ inverse.rotate_left(3)
            ^ inverse.rotate_left(4);
        table[power as usize] = bits ^ 0x63;
        if power == 1 {
            break;
        }
    }
    table[0] = 0x63;
    table
}

const FORWARD: [u8; 256] = forward_table();

fn substitute(value: u8) -> u8 {
    FORWARD.get(usize::from(value)).copied().unwrap_or_default()
}

impl Cipher {
    fn new(key: &[u8; BLOCK]) -> Self {
        let mut keys = [*key; ROUNDS + 1];
        let mut constant = 1;
        let mut last = *key;
        for key in keys.iter_mut().skip(1) {
            let [.., a, b, c, d] = last;
            let mut word = [
                substitute(b) ^ constant,
                substitute(c),
                substitute(d),
                substitute(a),
            ];
            constant = double(constant);
            for column in last.as_chunks_mut::<4>().0 {
                for (byte, change) in column.iter_mut().zip(&mut word) {
                    *byte ^= *change;
                    *change = *byte;
                }
            }
            *key = last;
        }
        let mut inverse = [0; 256];
        let mut columns = [0; 256];
        for (byte, value) in (0..=u8::MAX).zip(FORWARD) {
            if let Some(place) = inverse.get_mut(usize::from(value)) {
                *place = byte;
            }
        }
        for (byte, column) in (0..=u8::MAX).zip(&mut columns) {
            let two = double(byte);
            let four = double(two);
            let eight = double(four);
            *column = u32::from_be_bytes([
                eight ^ four ^ two,
                eight ^ byte,
                eight ^ four ^ byte,
                eight ^ two ^ byte,
            ]);
        }
        Cipher {
            keys,
            inverse,
            columns,
        }
    }

    fn decrypt(&self, mut block: [u8; BLOCK]) -> [u8; BLOCK] {
        for (round, key) in self.keys.iter().enumerate().rev() {
            for (byte, key) in block.iter_mut().zip(key) {
                *byte ^= key;
            }
            if round == 0 {
                break;
            }
            if round < ROUNDS {
                for column in block.as_chunks_mut::<4>().0 {
                    let mut mixed = 0_u32;
                    for byte in column.iter().rev() {
                        let product = self.columns.get(usize::from(*byte));
                        mixed = mixed.rotate_right(8) ^ product.copied().unwrap_or_default();
                    }
                    *column = mixed.to_be_bytes();
                }
            }
            let [
                a0,
                a1,
                a2,
                a3,
                b0,
                b1,
                b2,
                b3,
                c0,
                c1,
                c2,
                c3,
                d0,
                d1,
                d2,
                d3,
            ] = block;
            block = [
                a0, d1, c2, b3, b0, a1, d2, c3, c0, b1, a2, d3, d0, c1, b2, a3,
            ];
            for byte in &mut block {
                *byte = self
                    .inverse
                    .get(usize::from(*byte))
                    .copied()
                    .unwrap_or_default();
            }
        }
        block
    }
}

#[cfg(test)]
mod tests {
    use super::Cipher;

    #[test]
    fn cipher_decrypts_the_example_of_fips_197() {
        let key = std::array::from_fn(|at| at as u8);
        let plain = std::array::from_fn(|at| at as u8 * 0x11);
        let cipher = [
            0x69, 0xC4, 0xE0, 0xD8, 0x6A, 0x7B, 0x04, 0x30, 0xD8, 0xCD, 0xB7, 0x80, 0x70, 0xB4,
            0xC5, 0x5A,
        ];
        assert_eq!(Cipher::new(&key).decrypt(cipher), plain);
    }
}
