//! The text of a distribution document. Hangul writes such a document so
//! that a reader needs no password. The data of the first record of each
//! stream holds the key.

use weavon_plugin_sdk::has_room;

use super::record;
use crate::bytes::{slice, u32_at};

pub(super) const UNITS_PER_BYTE: u64 = 200;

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
    let mut out = Vec::new();
    if !has_room(out.try_reserve_exact(blocks.len() * BLOCK)) {
        return None;
    }
    for block in blocks {
        for column in cipher.decrypt(block) {
            out.extend_from_slice(&column.to_be_bytes());
        }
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

type Columns = [u32; 4];

fn columns(block: &[u8; BLOCK]) -> Columns {
    let mut columns = block.as_chunks::<4>().0.iter().copied();
    std::array::from_fn(|_| columns.next().map_or(0, u32::from_be_bytes))
}

/// AES-128 that decrypts each block on its own, with the equivalent inverse
/// cipher (FIPS 197, section 5.3.5).
struct Cipher {
    first_key: Columns,
    /// The keys of the other rounds in the order of the cipher, after
    /// `InvMixColumns`.
    keys: [Columns; ROUNDS - 1],
    last_key: Columns,
    inverse: [u8; 256],
    /// The product of `InvSubBytes` of each byte with the first column of
    /// `InvMixColumns`.
    products: [u32; 256],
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
        let mut products = [0; 256];
        for (byte, value) in (0..=u8::MAX).zip(FORWARD) {
            let two = double(byte);
            let four = double(two);
            let eight = double(four);
            let product = u32::from_be_bytes([
                eight ^ four ^ two,
                eight ^ byte,
                eight ^ four ^ byte,
                eight ^ two ^ byte,
            ]);
            let place = usize::from(value);
            if let (Some(inverse), Some(place)) = (inverse.get_mut(place), products.get_mut(place))
            {
                (*inverse, *place) = (byte, product);
            }
        }
        let [last_key, middle @ .., first_key] = keys.map(|key| columns(&key));
        let mut cipher = Cipher {
            first_key,
            keys: middle,
            last_key,
            inverse,
            products,
        };
        cipher.keys = middle.map(|key| {
            key.map(|column| {
                let substituted = column.to_be_bytes().map(substitute);
                cipher.inv_mix(substituted)
            })
        });
        cipher.keys.reverse();
        cipher
    }

    fn inv_mix(&self, [a, b, c, d]: [u8; 4]) -> u32 {
        let product = |byte: u8| {
            let product = self.products.get(usize::from(byte));
            product.copied().unwrap_or_default()
        };
        product(a)
            ^ product(b).rotate_right(8)
            ^ product(c).rotate_right(16)
            ^ product(d).rotate_right(24)
    }

    fn decrypt(&self, block: &[u8; BLOCK]) -> Columns {
        let add = |[a, b, c, d]: Columns, [e, f, g, h]: Columns| [a ^ e, b ^ f, c ^ g, d ^ h];
        let mut state = add(columns(block), self.first_key);
        for key in self.keys {
            state = add(
                inv_shift_rows(state).map(|column| self.inv_mix(column)),
                key,
            );
        }
        let substitute = |byte: u8| {
            let byte = self.inverse.get(usize::from(byte));
            byte.copied().unwrap_or_default()
        };
        let last = inv_shift_rows(state).map(|column| u32::from_be_bytes(column.map(substitute)));
        add(last, self.last_key)
    }
}

fn inv_shift_rows(state: Columns) -> [[u8; 4]; 4] {
    let [a, b, c, d] = state.map(u32::to_be_bytes);
    [
        [a[0], d[1], c[2], b[3]],
        [b[0], a[1], d[2], c[3]],
        [c[0], b[1], a[2], d[3]],
        [d[0], c[1], b[2], a[3]],
    ]
}

#[cfg(test)]
mod tests {
    use super::Cipher;

    #[test]
    fn cipher_decrypts_the_example_of_fips_197() {
        let key = std::array::from_fn(|at| at as u8);
        let plain = [0x0011_2233, 0x4455_6677, 0x8899_AABB, 0xCCDD_EEFF];
        let cipher = [
            0x69, 0xC4, 0xE0, 0xD8, 0x6A, 0x7B, 0x04, 0x30, 0xD8, 0xCD, 0xB7, 0x80, 0x70, 0xB4,
            0xC5, 0x5A,
        ];
        assert_eq!(Cipher::new(&key).decrypt(&cipher), plain);
    }
}
