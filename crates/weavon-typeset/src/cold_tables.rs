//! The tables that few documents need, in one compressed block.

use std::ops::Range;
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/cold_tables.rs"));

pub(crate) struct FontList(Range<usize>);

impl FontList {
    pub(crate) fn names(self) -> &'static [&'static str] {
        static NAMES: OnceLock<Vec<&str>> = OnceLock::new();
        NAMES
            .get_or_init(|| text(FONT_NAMES).split_terminator('\0').collect())
            .get(self.0)
            .unwrap_or_default()
    }
}

#[cfg(test)]
#[test]
fn font_names_retain_the_order_of_each_list() {
    mod source {
        include!("../data/font_names.rs");
    }
    let mut start = 0;
    for &(key, names) in source::LISTS {
        let end = start + names.len();
        assert_eq!(FontList(start..end).names(), names, "{key}");
        start = end;
    }
}

const BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cold_tables.zlib"));

#[inline(never)]
pub(crate) fn bytes(range: Range<usize>) -> &'static [u8] {
    static RAW: OnceLock<Vec<u8>> = OnceLock::new();
    let raw = RAW.get_or_init(|| weavon_data::inflate_zlib(BLOB).unwrap_or_default());
    raw.get(range).unwrap_or_default()
}

#[inline(never)]
pub(crate) fn text(range: Range<usize>) -> &'static str {
    std::str::from_utf8(bytes(range)).unwrap_or_default()
}
