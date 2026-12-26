//! HTML character references: named entities and numeric references.
//!
//! The name table is the table of `commonmark` 0.3.1 (`Commonmark.Entity`,
//! BSD-3-Clause, from TagSoup). The Markdown and CommonMark readers of Pandoc
//! 3.14 decode references with this table.

use std::sync::OnceLock;

use super::packed;

#[rustfmt::skip]
#[path = "../../data/entity_tables.rs"]
mod entity_tables;

type Span = (u32, u32);

static NAMES: BloomFilter<2048> =
    BloomFilter::new(entity_tables::ENTITIES_TEXT, &entity_tables::ENTITIES);

pub(super) fn has_bit(bits: &[u8], position: usize) -> bool {
    bits.get(position / 8)
        .is_some_and(|byte| byte & (1 << (position % 8)) != 0)
}

pub(super) struct BloomFilter<const BYTES: usize>([u8; BYTES]);

impl<const BYTES: usize> BloomFilter<BYTES> {
    pub(super) const fn new(text: &str, rows: &[(packed::Span, packed::Span)]) -> Self {
        let mut bits = [0; BYTES];
        let mut row = 0;
        while row < rows.len() {
            let ((start, end), _) = rows[row];
            let (head, _) = text.as_bytes().split_at(end as usize);
            let (_, name) = head.split_at(start as usize);
            let positions = Self::positions(name);
            let mut i = 0;
            while i < positions.len() {
                bits[positions[i] / 8] |= 1 << (positions[i] % 8);
                i += 1;
            }
            row += 1;
        }
        Self(bits)
    }

    pub(super) fn may_have(&self, name: &str) -> bool {
        Self::positions(name.as_bytes())
            .iter()
            .all(|&position| has_bit(&self.0, position))
    }

    const fn positions(name: &[u8]) -> [usize; 4] {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut i = 0;
        while i < name.len() {
            hash = (hash ^ name[i] as u64).wrapping_mul(0x0100_0000_01b3);
            i += 1;
        }
        // The high parts of the hash of a short name differ too little.
        hash = (hash ^ (hash >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        hash ^= hash >> 29;
        let mut positions = [0; 4];
        let mut part = 0;
        while part < positions.len() {
            let value = (hash >> (16 * part)) as u16 as usize;
            positions[part] = (value * BYTES * 8) >> 16;
            part += 1;
        }
        positions
    }
}

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/entities.lzma"));

#[derive(Default)]
struct EntityTable {
    text: String,
    rows: Vec<(Span, Span)>,
}

impl EntityTable {
    fn load() -> Option<Self> {
        use weavon_ast::SortCold as _;

        let bytes = crate::lzma_decompress_prefix(BLOB, usize::MAX)?;
        let mut reader = packed::Reader(&bytes);
        let count = reader.count()?;
        let mut text = String::new();
        let mut value_spans = Vec::with_capacity(count);
        let mut prev_first = 0u32;
        for _ in 0..count {
            let head = reader.varint()?;
            let has_second = (head & 1) != 0;
            let first = prev_first.checked_add(head >> 1)?;
            prev_first = first;
            let start = u32::try_from(text.len()).ok()?;
            text.push(char::from_u32(first)?);
            if has_second {
                text.push(reader.char()?);
            }
            let end = u32::try_from(text.len()).ok()?;
            value_spans.push((start, end));
        }

        let names_str = std::str::from_utf8(reader.0).ok()?;
        let mut rows = Vec::with_capacity(count);
        let mut lines = names_str.split_terminator('\n');
        for val_span in value_spans {
            let line = lines.next()?;
            for entry in line.split(',') {
                let (stem, has_legacy) = match entry.strip_prefix('+') {
                    Some(stem) => (stem, true),
                    None => (entry, false),
                };
                let start = u32::try_from(text.len()).ok()?;
                text.push_str(stem);
                let bare_end = u32::try_from(text.len()).ok()?;
                text.push(';');
                let full_end = u32::try_from(text.len()).ok()?;
                rows.push(((start, full_end), val_span));
                if has_legacy {
                    rows.push(((start, bare_end), val_span));
                }
            }
        }
        if lines.next().is_some() {
            return None;
        }
        rows.sort_cold_by(|&(a, _), &(b, _)| {
            let sa = text.get(a.0 as usize..a.1 as usize).unwrap_or_default();
            let sb = text.get(b.0 as usize..b.1 as usize).unwrap_or_default();
            sa.cmp(sb)
        });
        Some(Self { text, rows })
    }

    fn text(&self, (start, end): Span) -> &str {
        usize::try_from(start)
            .ok()
            .zip(usize::try_from(end).ok())
            .and_then(|(s, e)| self.text.get(s..e))
            .unwrap_or_default()
    }
}

fn table() -> &'static EntityTable {
    #[cfg(test)]
    TABLE_USES.set(TABLE_USES.get() + 1);
    static TABLE: OnceLock<EntityTable> = OnceLock::new();
    TABLE.get_or_init(|| EntityTable::load().unwrap_or_default())
}

/// Returns the text of a named character reference.
///
/// `name` is the text after `&`, with the final `;` when the reference has
/// one. The table has each name with `;`, and the legacy names (for example
/// `amp` and `copy`) also without `;`. The Markdown and CommonMark readers of
/// Pandoc accept only the names with `;`.
///
/// ```
/// use weavon_core::shared::named_entity;
///
/// assert_eq!(named_entity("amp;"), Some("&"));
/// assert_eq!(named_entity("copy"), Some("\u{A9}"));
/// assert_eq!(named_entity("ngeqq;"), Some("\u{2267}\u{338}"));
/// assert_eq!(named_entity("nosuch;"), None);
/// ```
pub fn named_entity(name: &str) -> Option<&'static str> {
    weavon_ast::match_name! { name,
        "amp;" | "amp" | "AMP;" | "AMP" => return Some("&"),
        "lt;" | "lt" | "LT;" | "LT" => return Some("<"),
        "gt;" | "gt" | "GT;" | "GT" => return Some(">"),
        "quot;" | "quot" | "QUOT;" | "QUOT" => return Some("\""),
        "apos;" => return Some("'"),
        "nbsp;" | "nbsp" => return Some("\u{A0}"),
        "cent;" | "cent" => return Some("\u{A2}"),
        "pound;" | "pound" => return Some("\u{A3}"),
        "yen;" | "yen" => return Some("\u{A5}"),
        "sect;" | "sect" => return Some("\u{A7}"),
        "copy;" | "copy" => return Some("\u{A9}"),
        "laquo;" | "laquo" => return Some("\u{AB}"),
        "shy;" | "shy" => return Some("\u{AD}"),
        "reg;" | "reg" => return Some("\u{AE}"),
        "deg;" | "deg" => return Some("\u{B0}"),
        "plusmn;" | "plusmn" => return Some("\u{B1}"),
        "para;" | "para" => return Some("\u{B6}"),
        "middot;" | "middot" => return Some("\u{B7}"),
        "raquo;" | "raquo" => return Some("\u{BB}"),
        "times;" | "times" => return Some("\u{D7}"),
        "eacute;" | "eacute" => return Some("\u{E9}"),
        "divide;" | "divide" => return Some("\u{F7}"),
        "ndash;" => return Some("\u{2013}"),
        "mdash;" => return Some("\u{2014}"),
        "lsquo;" => return Some("\u{2018}"),
        "rsquo;" => return Some("\u{2019}"),
        "ldquo;" => return Some("\u{201C}"),
        "rdquo;" => return Some("\u{201D}"),
        "bull;" => return Some("\u{2022}"),
        "hellip;" => return Some("\u{2026}"),
        "euro;" => return Some("\u{20AC}"),
        "trade;" => return Some("\u{2122}"),
        "larr;" => return Some("\u{2190}"),
        "uarr;" => return Some("\u{2191}"),
        "rarr;" => return Some("\u{2192}"),
        "darr;" => return Some("\u{2193}"),
        "harr;" => return Some("\u{2194}"),
        "minus;" => return Some("\u{2212}"),
        _ => {}
    }
    if !NAMES.may_have(name) {
        return None;
    }
    let table = table();
    let index = table
        .rows
        .binary_search_by(|&(key, _)| table.text(key).cmp(name))
        .ok()?;
    table.rows.get(index).map(|&(_, value)| table.text(value))
}

/// Returns the preferred entity name of one non-ASCII character, without
/// `&` and `;`.
///
/// The name is the shortest name with `;` in the table of
/// [`named_entity`] whose text is the character alone. Of two names of
/// equal length, the first in byte order without case wins, then the first
/// in byte order: `die` for U+00A8, not `Dot`. These are the names of the
/// Markdown writer of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. An ASCII character, and a character
/// without a name, gives `None`.
///
/// ```
/// use weavon_core::shared::entity_name;
///
/// assert_eq!(entity_name('\u{A9}'), Some("COPY"));
/// assert_eq!(entity_name('\u{2192}'), Some("rarr"));
/// assert_eq!(entity_name('\u{A8}'), Some("die"));
/// assert_eq!(entity_name('&'), None);
/// assert_eq!(entity_name('\u{10FFFF}'), None);
/// ```
pub fn entity_name(c: char) -> Option<&'static str> {
    static NAMES: OnceLock<Vec<(char, Span)>> = OnceLock::new();
    let names = NAMES.get_or_init(preferred_names);
    let index = names.binary_search_by_key(&c, |&(key, _)| key).ok()?;
    let table = table();
    names
        .get(index)
        .map(|&(_, (start, end))| table.text((start, end - 1)))
}

/// The preferred name of each non-ASCII character with a name, sorted by
/// character. Each span includes the final `;`.
fn preferred_names() -> Vec<(char, Span)> {
    use weavon_ast::SortCold as _;

    let table = table();
    let mut rows: Vec<(char, Span)> = Vec::new();
    for &(name, value) in &table.rows {
        let name_text = table.text(name);
        let mut chars = table.text(value).chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if c.is_ascii() || !name_text.ends_with(';') {
            continue;
        }
        rows.push((c, name));
    }
    let cmp_name = |a: Span, b: Span| {
        let a = table.text(a);
        let b = table.text(b);
        a.len()
            .cmp(&b.len())
            .then_with(|| {
                a.bytes()
                    .map(|x| x.to_ascii_lowercase())
                    .cmp(b.bytes().map(|x| x.to_ascii_lowercase()))
            })
            .then_with(|| a.cmp(b))
    };
    rows.sort_cold_by(|&(ca, sa), &(cb, sb)| ca.cmp(&cb).then_with(|| cmp_name(sa, sb)));
    rows.dedup_by_key(|&mut (c, _)| c);
    rows
}

/// Returns the character of a numeric character reference.
///
/// `digits` is the text between `&#` (or `&#x` when `hex` is true) and `;`.
/// It must have one or more digits of the radix, and any number of them.
/// Code point 0, a surrogate and a value above U+10FFFF give U+FFFD. A
/// CommonMark parser must also check the CommonMark limit on the number of
/// digits (7 decimal digits, 6 hexadecimal digits) before it calls this
/// function.
///
/// ```
/// use weavon_core::shared::numeric_entity;
///
/// assert_eq!(numeric_entity("65", false), Some('A'));
/// assert_eq!(numeric_entity("4e", true), Some('N'));
/// assert_eq!(numeric_entity("0", false), Some('\u{FFFD}'));
/// assert_eq!(numeric_entity("99999999999", false), Some('\u{FFFD}'));
/// assert_eq!(numeric_entity("", false), None);
/// assert_eq!(numeric_entity("x41", false), None);
/// ```
pub fn numeric_entity(digits: &str, hex: bool) -> Option<char> {
    let radix = if hex { 16 } else { 10 };
    if digits.is_empty() {
        return None;
    }
    let mut value: u32 = 0;
    for c in digits.chars() {
        let digit = c.to_digit(radix)?;
        value = value.saturating_mul(radix).saturating_add(digit);
    }
    Some(
        char::from_u32(value)
            .filter(|&c| c != '\0')
            .unwrap_or(char::REPLACEMENT_CHARACTER),
    )
}

#[cfg(test)]
thread_local! {
    static TABLE_USES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> impl Iterator<Item = (&'static str, &'static str)> {
        let table = table();
        table
            .rows
            .iter()
            .map(move |&(name, value)| (table.text(name), table.text(value)))
    }

    #[test]
    fn preferred_names_match_the_table_of_the_markdown_writer() {
        // The FNV-1a fingerprint of the table of `weavon-markdown-writer`
        // (`entities.rs`): each character as 4 little-endian bytes and each
        // name, with 0xFF after each field.
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        let names = preferred_names();
        assert_eq!(names.len(), 1414);
        for &(c, _) in &names {
            let name = entity_name(c).unwrap_or_default();
            for byte in u32::from(c).to_le_bytes().into_iter().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
            for byte in name.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(fp, 0x350a_e4ac_7b78_40cf);
        for miss in ['\0', 'a', 'Z', '\u{9F}', '\u{10FFFF}'] {
            assert_eq!(entity_name(miss), None);
        }
    }

    #[test]
    fn table_is_sorted_for_binary_search() {
        let table = table();
        assert!(entries().zip(entries().skip(1)).all(|(a, b)| a.0 < b.0));
        assert_eq!(table.rows.len(), 2231);
    }

    // The fingerprint of the `[(&str, &str)]` table before it was packed.
    #[test]
    fn each_name_gives_its_text() {
        let fields = entries().flat_map(|(name, value)| [name, value]);
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for field in fields {
            for byte in field.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(fp, 0x8139_41D2_107E_9B8F);
        for (name, value) in entries() {
            assert_eq!(named_entity(name), Some(value));
            assert_eq!(named_entity(&format!("{name}\0")), None);
        }
        assert_eq!(named_entity(""), None);
        assert_eq!(named_entity("AMP"), Some("&"));
        assert_eq!(named_entity("zwnj;"), Some("\u{200C}"));
        assert_eq!(named_entity("zwnj;;"), None);
    }

    fn table_uses(run: impl FnOnce()) -> usize {
        TABLE_USES.set(0);
        run();
        TABLE_USES.get()
    }

    #[test]
    fn common_names_do_not_inflate_the_table() {
        for name in [
            "middot", "nbsp", "mdash", "ndash", "hellip", "copy", "reg", "trade", "times",
            "divide", "plusmn", "deg", "laquo", "raquo", "lsquo", "rsquo", "ldquo", "rdquo",
            "bull", "sect", "para", "euro", "pound", "yen", "cent", "rarr", "larr", "uarr", "darr",
            "harr", "minus", "shy", "eacute",
        ] {
            let name = format!("{name};");
            let uses = table_uses(|| assert!(named_entity(&name).is_some(), "{name}"));
            assert_eq!(uses, 0, "{name}");
        }
    }

    #[test]
    fn unknown_names_do_not_inflate_the_table() {
        for name in ["foo;", "x;", "p;", "b", "id", "utm;", "convert;", "", ";"] {
            let uses = table_uses(|| assert_eq!(named_entity(name), None, "{name}"));
            assert_eq!(uses, 0, "{name}");
        }
        assert_ne!(table_uses(|| assert!(named_entity("ngeqq;").is_some())), 0);
    }

    #[test]
    fn each_name_near_an_entity_gives_the_row_of_the_table() {
        let rows: std::collections::HashMap<_, _> = entries().collect();
        for (name, _) in entries() {
            let bare = name.trim_end_matches(';');
            let mut names = Vec::new();
            for bare in [
                bare.to_owned(),
                bare.to_lowercase(),
                bare.to_uppercase(),
                format!("{bare}x"),
                bare[1..].to_owned(),
                bare[..bare.len() - 1].to_owned(),
            ] {
                names.push(format!("{bare};"));
                names.push(format!("&{bare};"));
                names.push(bare);
            }
            for name in &names {
                assert_eq!(
                    named_entity(name),
                    rows.get(name.as_str()).copied(),
                    "{name}"
                );
            }
        }
    }

    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, `-f markdown`: `&#xD800;` and `&#1114112;` give U+FFFD.
    #[test]
    fn invalid_code_points_give_the_replacement_character() {
        assert_eq!(numeric_entity("D800", true), Some('\u{FFFD}'));
        assert_eq!(numeric_entity("1114112", false), Some('\u{FFFD}'));
        assert_eq!(numeric_entity("10FFFF", true), Some('\u{10FFFF}'));
        assert_eq!(numeric_entity("FG", true), None);
    }
}
