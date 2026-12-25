use std::ops::Range;
use std::sync::OnceLock;

use crate::hyphen::trie::{Model, Unpacker};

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

/// The ranges of characters of the tables of `data/char_classes.tsv` and
/// `data/scripts.tsv`, and the ranges of the font packs.
const CLASSES: [&[u8]; 2] = [
    include_bytes!(concat!(env!("OUT_DIR"), "/classes.bin")),
    include_bytes!(concat!(env!("OUT_DIR"), "/packs.bin")),
];

pub(crate) fn class(table: u32, c: char) -> Option<u8> {
    static RUNS: [OnceLock<Vec<(u32, u32, u8)>>; 2] = [const { OnceLock::new() }; 2];
    let set = usize::from(table >= FIRST_PACK);
    let runs = RUNS[set].get_or_init(|| {
        let mut model = Model::new(Unpacker::new(CLASSES[set]), CLASS_MODEL_SIZE);
        let mut runs = Vec::new();
        let mut end = 0;
        loop {
            let distance = model.number(0, 0);
            if distance == 0 {
                return runs;
            }
            let start = end + distance;
            end = start + model.number(1, 0);
            runs.push((start, end, model.number(2, 0) as u8));
        }
    });
    let key = table | u32::from(c);
    let &(start, _, class) = runs.get(runs.partition_point(|&(_, end, _)| end < key))?;
    (start <= key).then_some(class)
}

/// A text of the table with one of `parts` in place of each `{}`.
#[cold]
#[inline(never)]
pub(crate) fn message(range: Range<usize>, parts: &[&str]) -> String {
    let mut pieces = text(range).split("{}");
    let mut message = pieces.next().unwrap_or_default().to_owned();
    for (part, piece) in parts.iter().zip(pieces) {
        message.push_str(part);
        message.push_str(piece);
    }
    message
}
