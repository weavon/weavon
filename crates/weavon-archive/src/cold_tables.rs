//! Lazily inflated compressed lookup tables for `weavon-archive`.

use std::sync::OnceLock;

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cold-tables.zlib"));
include!(concat!(env!("OUT_DIR"), "/cold-tables.rs"));

static CACHE: OnceLock<String> = OnceLock::new();

#[inline(never)]
pub(crate) fn get(id: usize) -> &'static str {
    let text = CACHE.get_or_init(|| weavon_core::inflate_text(BLOB, UNCOMPRESSED_LEN));
    let (start, end) = SLOTS.get(id).copied().unwrap_or((0, 0));
    text.get(start as usize..end as usize).unwrap_or_default()
}
