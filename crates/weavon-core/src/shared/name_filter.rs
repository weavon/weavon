//! A check that most names are not in a compressed table, without the table.
//!
//! The answer "no" is always right. A name that is not in the table gets a
//! wrong "yes" with a chance of one in `2^columns`. The data is a ribbon filter
//! (Dillinger and Walzer, "Ribbon filter: practically smaller than Bloom and
//! Xor", 2021). In each column, the bits that the mask of a name selects have
//! the parity of one bit of its tag. `build.rs` solves these equations.

/// The equations of a name.
pub(crate) struct Key {
    /// The byte offset of the mask in each column.
    pub(crate) start: usize,
    pub(crate) mask: u64,
    /// The parity in column `n` is bit `n`.
    pub(crate) tag: u64,
}

impl Key {
    /// Returns the equations for columns of `size` bytes, at least 8.
    pub(crate) fn new(name: &str, size: usize) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in name.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        // The high parts of the hash of a short name differ too little.
        hash = (hash ^ (hash >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        hash ^= hash >> 29;
        let mask = hash.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        Self {
            start: (((hash >> 32) * (size as u64 - 7)) >> 32) as usize,
            mask: mask ^ (mask >> 32),
            tag: hash,
        }
    }
}
