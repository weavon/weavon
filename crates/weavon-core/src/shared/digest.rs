//! SHA-256 (FIPS 180-4) with the engine of `weavon-base`.

use std::fmt;

use weavon_base::hash::Sha256;

/// Returns the SHA-256 digest of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    sha256_parts(&[data])
}

/// Returns the SHA-256 digest of the concatenation of `parts`. The parts
/// are not copied into one buffer.
///
/// ```
/// use weavon_core::shared::{sha256, sha256_parts};
/// assert_eq!(sha256_parts(&[b"ab", b"c"]), sha256(b"abc"));
/// ```
pub fn sha256_parts(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256Hasher::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finish()
}

/// A SHA-256 digest that takes its input in pieces, for input that does
/// not fit in memory at one time.
///
/// ```
/// use weavon_core::shared::{Sha256Hasher, sha256};
/// let mut hasher = Sha256Hasher::new();
/// hasher.update(b"ab");
/// hasher.update(b"c");
/// assert_eq!(hasher.finish(), sha256(b"abc"));
/// ```
#[derive(Clone, Default)]
pub struct Sha256Hasher {
    engine: Sha256,
}

impl fmt::Debug for Sha256Hasher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sha256Hasher").finish_non_exhaustive()
    }
}

impl Sha256Hasher {
    /// Returns the hasher of the empty input.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `data` to the end of the input.
    pub fn update(&mut self, data: &[u8]) {
        self.engine.update(data);
    }

    /// Returns the digest of the input.
    pub fn finish(self) -> [u8; 32] {
        self.engine.finalize().into_bytes()
    }
}

/// Returns the SHA-256 digest of `data` as 64 lowercase hexadecimal digits.
///
/// ```
/// assert_eq!(
///     weavon_core::shared::sha256_hex(b"abc"),
///     "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
/// );
/// ```
pub fn sha256_hex(data: &[u8]) -> String {
    crate::revision::Sha256Digest::of(data).to_string()
}

#[cfg(test)]
mod tests {
    use super::{sha256, sha256_hex, sha256_parts};

    #[test]
    fn sha256_gives_the_standard_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // 1,000,000 times `a` crosses many blocks.
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn sha256_parts_matches_one_buffer_at_each_split() {
        let data: Vec<u8> = (0..300u32).map(|n| (n * 7 % 251) as u8).collect();
        for len in [0, 1, 55, 56, 63, 64, 65, 119, 128, 300] {
            let whole = sha256(&data[..len]);
            for split in 0..=len {
                let (left, right) = data[..len].split_at(split);
                assert_eq!(
                    sha256_parts(&[left, right]),
                    whole,
                    "len {len} split {split}"
                );
            }
            assert_eq!(sha256_parts(&[&data[..len], b"", b""]), whole);
        }
    }
}
