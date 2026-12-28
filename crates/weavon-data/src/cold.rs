//! Lazily inflated zlib-compressed cold static texts and lookup tables
//! shared across Weavon crates.

#![allow(
    missing_docs,
    reason = "the table ids that `build.rs` writes to `cold-tables.rs` and the accessors that take them have no docs"
)]

use crate::blob;

include!(concat!(env!("OUT_DIR"), "/cold-tables.rs"));

#[inline(never)]
pub fn get(id: usize) -> &'static str {
    blob::text(blob::COLD.saturating_add(id))
}

/// Returns `true` when this process has decompressed a group of cold tables.
#[doc(hidden)]
pub fn is_inflated() -> bool {
    blob::is_loaded_after(blob::COLD)
}

/// Looks up `key` in a `key\tvalue\n` cold table `id`, returning the value.
#[inline(never)]
pub fn lookup(id: usize, key: &str) -> Option<&'static str> {
    for line in get(id).lines() {
        if let Some((k, v)) = line.split_once('\t')
            && k == key
        {
            return Some(v);
        }
    }
    None
}

/// Looks up `key` in a `key\tbyte\n` cold table `id`, returning the first byte of the value.
#[inline(never)]
pub fn lookup_byte(id: usize, key: &str) -> Option<u8> {
    lookup(id, key).and_then(|v| v.as_bytes().first().copied())
}

/// Returns `true` if `key` appears as a full line in cold table `id`.
#[inline(never)]
pub fn contains_line(id: usize, key: &str) -> bool {
    get(id).lines().any(|line| line == key)
}
