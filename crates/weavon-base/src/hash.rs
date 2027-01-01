//! SHA-256, SHA-384, and SHA-512 (FIPS 180-4) with typed digests.
//!
//! ```
//! use weavon_base::hash::Sha256;
//!
//! let mut hash = Sha256::new();
//! hash.update(b"ab");
//! hash.update(b"c");
//! assert_eq!(hash.finalize(), Sha256::digest(b"abc"));
//! ```

use core::{fmt, str::FromStr};

/// A fault of the hexadecimal form of a digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexError {
    /// The text does not have two digits for each byte.
    Length,
    /// A character is not one of `0` to `9` and `a` to `f`.
    Digit,
}

macro_rules! digest_type {
    ($name:ident,$size:literal) => {
        #[doc = concat!("A digest of ", $size, " bytes. Its text form is lowercase hexadecimal.")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name([u8; $size]);

        impl $name {
            /// Returns the digest that has these bytes.
            pub const fn from_bytes(bytes: [u8; $size]) -> Self {
                Self(bytes)
            }

            /// Returns the bytes.
            pub const fn as_bytes(&self) -> &[u8; $size] {
                &self.0
            }

            /// Returns the bytes.
            pub const fn into_bytes(self) -> [u8; $size] {
                self.0
            }

            /// Compares each byte, also after a difference. Rust gives no promise
            /// about the time of the machine instructions.
            pub fn ct_eq(&self, other: &Self) -> bool {
                let mut diff = 0;
                for (x, y) in self.0.iter().zip(&other.0) {
                    diff |= core::hint::black_box(x ^ y);
                }
                diff == 0
            }

            /// Parses the full lowercase hexadecimal form.
            pub fn from_hex(s: &str) -> Result<Self, HexError> {
                fn digit(d: u8) -> Result<u8, HexError> {
                    match d {
                        b'0'..=b'9' => Ok(d - b'0'),
                        b'a'..=b'f' => Ok(d - b'a' + 10),
                        _ => Err(HexError::Digit),
                    }
                }
                if s.len() != 2 * $size {
                    return Err(HexError::Length);
                }
                let mut bytes = [0; $size];
                for (byte, pair) in bytes.iter_mut().zip(s.as_bytes().chunks_exact(2)) {
                    *byte = digit(pair[0])? << 4 | digit(pair[1])?;
                }
                Ok(Self(bytes))
            }
        }

        impl FromStr for $name {
            type Err = HexError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::from_hex(s)
            }
        }

        impl fmt::LowerHex for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                for byte in self.0 {
                    write!(f, "{byte:02x}")?;
                }
                Ok(())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::LowerHex::fmt(self, f)
            }
        }
    };
}

digest_type!(Digest32, 32);
digest_type!(Digest48, 48);
digest_type!(Digest64, 64);

macro_rules! sha2 {
    ($name:ident,$about:literal,$digest:ident,$word:ty,$count:ty,$block:literal,$rounds:literal,
     $initial:ident,$k:ident,[$s0:literal,$s1:literal,$s2:literal],[$t0:literal,$t1:literal,$t2:literal],
     [$a0:literal,$a1:literal,$a2:literal],[$e0:literal,$e1:literal,$e2:literal]) => {
        #[doc = $about]
        #[derive(Clone)]
        pub struct $name {
            state: [$word; 8],
            buffer: [u8; $block],
            bytes: $count,
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl $name {
            /// Returns the state of the empty input.
            pub const fn new() -> Self {
                Self {
                    state: $initial,
                    buffer: [0; $block],
                    bytes: 0,
                }
            }

            /// Returns the digest of `data`.
            pub fn digest(data: &[u8]) -> $digest {
                let mut hash = Self::new();
                hash.update(data);
                hash.finalize()
            }

            /// Adds `data` to the end of the input.
            pub fn update(&mut self, mut data: &[u8]) {
                let used = self.bytes as usize % $block;
                self.bytes = self.bytes.wrapping_add(data.len() as $count);
                if used != 0 {
                    let take = data.len().min($block - used);
                    self.buffer[used..used + take].copy_from_slice(&data[..take]);
                    if used + take != $block {
                        return;
                    }
                    Self::compress(&mut self.state, &self.buffer);
                    data = &data[take..];
                }
                let (blocks, tail) = data.as_chunks::<$block>();
                for block in blocks {
                    Self::compress(&mut self.state, block);
                }
                self.buffer[..tail.len()].copy_from_slice(tail);
            }

            /// Returns the digest of the input.
            pub fn finalize(mut self) -> $digest {
                let used = self.bytes as usize % $block;
                let bits = self.bytes.wrapping_mul(8).to_be_bytes();
                let end = $block - bits.len();
                self.buffer[used] = 0x80;
                self.buffer[used + 1..].fill(0);
                if used >= end {
                    Self::compress(&mut self.state, &self.buffer);
                    self.buffer.fill(0);
                }
                self.buffer[end..].copy_from_slice(&bits);
                Self::compress(&mut self.state, &self.buffer);
                let mut out = [0; $block / 2];
                for (word, dest) in self
                    .state
                    .iter()
                    .zip(out.chunks_exact_mut(size_of::<$word>()))
                {
                    dest.copy_from_slice(&word.to_be_bytes());
                }
                self.buffer.fill(0);
                self.state.fill(0);
                core::hint::black_box((&self.buffer, &self.state));
                $digest(out)
            }

            fn compress(state: &mut [$word; 8], block: &[u8; $block]) {
                let mut w = [0 as $word; $rounds];
                for (dest, bytes) in w
                    .iter_mut()
                    .zip(block.as_chunks::<{ size_of::<$word>() }>().0)
                {
                    *dest = <$word>::from_be_bytes(*bytes);
                }
                for i in 16..$rounds {
                    let x = w[i - 15];
                    let y = w[i - 2];
                    let s = x.rotate_right($s0) ^ x.rotate_right($s1) ^ (x >> $s2);
                    let t = y.rotate_right($t0) ^ y.rotate_right($t1) ^ (y >> $t2);
                    w[i] = w[i - 16]
                        .wrapping_add(s)
                        .wrapping_add(w[i - 7])
                        .wrapping_add(t);
                }
                let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
                for (&word, &k) in w.iter().zip(&$k) {
                    let choose = (e & f) ^ (!e & g);
                    let majority = (a & b) ^ (a & c) ^ (b & c);
                    let sum1 = e.rotate_right($e0) ^ e.rotate_right($e1) ^ e.rotate_right($e2);
                    let sum0 = a.rotate_right($a0) ^ a.rotate_right($a1) ^ a.rotate_right($a2);
                    let t1 = h
                        .wrapping_add(sum1)
                        .wrapping_add(choose)
                        .wrapping_add(k)
                        .wrapping_add(word);
                    let t2 = sum0.wrapping_add(majority);
                    [a, b, c, d, e, f, g, h] =
                        [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
                }
                for (v, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
                    *v = v.wrapping_add(add);
                }
            }
        }
    };
}

sha2!(
    Sha256,
    "The SHA-256 state of an input that arrives in pieces.",
    Digest32,
    u32,
    u64,
    64,
    64,
    IV256,
    K256,
    [7, 18, 3],
    [17, 19, 10],
    [2, 13, 22],
    [6, 11, 25]
);

sha2!(
    Sha512,
    "The SHA-512 state of an input that arrives in pieces.",
    Digest64,
    u64,
    u128,
    128,
    80,
    IV512,
    K512,
    [1, 8, 7],
    [19, 61, 6],
    [28, 34, 39],
    [14, 18, 41]
);

/// The SHA-384 state of an input that arrives in pieces.
#[derive(Clone)]
pub struct Sha384(Sha512);

impl Default for Sha384 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha384 {
    /// Returns the state of the empty input.
    pub const fn new() -> Self {
        Self(Sha512 {
            state: IV384,
            buffer: [0; 128],
            bytes: 0,
        })
    }

    /// Returns the digest of `data`.
    pub fn digest(data: &[u8]) -> Digest48 {
        let mut hash = Self::new();
        hash.update(data);
        hash.finalize()
    }

    /// Adds `data` to the end of the input.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// Returns the digest of the input.
    pub fn finalize(self) -> Digest48 {
        let full = self.0.finalize().into_bytes();
        let mut out = [0u8; 48];
        out.copy_from_slice(&full[..48]);
        Digest48(out)
    }
}

const IV256: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];
const IV384: [u64; 8] = [
    0xcbbb9d5dc1059ed8,
    0x629a292a367cd507,
    0x9159015a3070dd17,
    0x152fecd8f70e5939,
    0x67332667ffc00b31,
    0x8eb44a8768581511,
    0xdb0c2e0d64f98fa7,
    0x47b5481dbefa4fa4,
];
const IV512: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];
const K512: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];
