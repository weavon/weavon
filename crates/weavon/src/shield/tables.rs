//! The string tables of the scan, which `build.rs` packs into zlib blobs.
//!
//! A static table of `&str` costs a pointer and a relocation for each
//! string. The blobs hold the strings as text, and each reader inflates its
//! blob on its first use. The scan reads only blobs that the build wrote, so
//! a blob that does not inflate gives an empty table.

use std::sync::OnceLock;

use super::intent::{Kind, Pattern};

static RULES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shield_rules.zlib"));
static COLORS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shield_colors.zlib"));
static PATTERNS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shield_patterns.zlib"));

/// Separates the patterns of the pattern blob.
const PATTERN_END: char = '\u{1E}';
/// Separates the head of a pattern and its steps.
const STEP_END: char = '\u{1F}';

fn inflate(cell: &'static OnceLock<String>, blob: &[u8]) -> &'static str {
    cell.get_or_init(|| {
        weavon_data::inflate_zlib(blob)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    })
}

/// Returns the pairs of a text of the form `a\0b\0a\0b`.
fn pairs(text: &'static str) -> Vec<(&'static str, &'static str)> {
    let mut fields = text.split('\0');
    let mut pairs = Vec::new();
    while let (Some(first), Some(second)) = (fields.next(), fields.next()) {
        pairs.push((first, second));
    }
    pairs
}

/// Returns the subject and the fix of the rule with the index `index`.
pub(crate) fn rule_text(index: usize) -> (&'static str, &'static str) {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    TABLE
        .get_or_init(|| pairs(inflate(&TEXT, RULES)))
        .get(index)
        .copied()
        .unwrap_or_default()
}

/// Returns the six hexadecimal digits of the named color `name`.
pub(crate) fn color(name: &str) -> Option<&'static str> {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| pairs(inflate(&TEXT, COLORS)));
    let index = table.binary_search_by(|&(key, _)| key.cmp(name)).ok()?;
    table.get(index).map(|&(_, hex)| hex)
}

/// Returns the patterns of the intent check, in the order of the scan.
pub(crate) fn patterns() -> &'static [Pattern] {
    static TEXT: OnceLock<String> = OnceLock::new();
    static TABLE: OnceLock<Vec<Pattern>> = OnceLock::new();
    TABLE.get_or_init(|| {
        inflate(&TEXT, PATTERNS)
            .split_terminator(PATTERN_END)
            .map_while(pattern)
            .collect()
    })
}

/// Reads one pattern: the index of its kind, a space, its gap, and then each
/// step after a [`STEP_END`], with the terms of a step separated by `\0`.
fn pattern(text: &'static str) -> Option<Pattern> {
    let mut fields = text.split(STEP_END);
    let (kind, gap) = fields.next()?.split_once(' ')?;
    Some(Pattern {
        kind: *Kind::ALL.get(kind.parse::<usize>().ok()?)?,
        gap: gap.parse().ok()?,
        steps: fields.map(|step| step.split('\0').collect()).collect(),
    })
}
