//! Lazily inflated zlib-compressed cold static texts and lookup tables
//! shared across Weavon crates.

#![allow(
    missing_docs,
    reason = "the table ids that `build.rs` writes to `cold-tables.rs` and the accessors that take them have no docs"
)]

use std::sync::OnceLock;

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cold-tables.zlib"));
include!(concat!(env!("OUT_DIR"), "/cold-tables.rs"));

static CACHE: OnceLock<String> = OnceLock::new();

#[inline(never)]
pub fn get(id: usize) -> &'static str {
    let text = CACHE.get_or_init(|| crate::inflate_text(BLOB, UNCOMPRESSED_LEN));
    let Some(&[start, end]) = SLOTS.get(id..id + 2) else {
        return "";
    };
    text.get(start as usize..end as usize).unwrap_or_default()
}

/// Returns `true` when this process has decompressed the cold tables.
#[doc(hidden)]
pub fn is_inflated() -> bool {
    CACHE.get().is_some()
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
