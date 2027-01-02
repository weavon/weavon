//! HTML character references: named entities and numeric references.
//!
//! The name table is the table of `commonmark` 0.3.1 (`Commonmark.Entity`,
//! BSD-3-Clause, from TagSoup). The Markdown and CommonMark readers of Pandoc
//! 3.14 decode references with this table.

use std::sync::OnceLock;

use super::packed::{self, NameFilter};
use super::words::{Span, Words};

static NAMES: NameFilter = NameFilter::new(
    include_bytes!(concat!(env!("OUT_DIR"), "/entities.filter")),
    5,
);

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/entities.lzma"));

#[derive(Default)]
struct EntityTable {
    text: Words,
    rows: Vec<(Span, Span)>,
}

impl EntityTable {
    fn load() -> Option<Self> {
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
        let text = Words(text);
        text.sort(&mut rows);
        Some(Self { text, rows })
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
    if let Some(value) = weavon_ast::map_name! { name,
        "amp;" | "amp" | "AMP;" | "AMP" => "&",
        "lt;" | "lt" | "LT;" | "LT" => "<",
        "gt;" | "gt" | "GT;" | "GT" => ">",
        "quot;" | "quot" | "QUOT;" | "QUOT" => "\"",
        "apos;" => "'",
        "nbsp;" | "nbsp" => "\u{A0}",
        "cent;" | "cent" => "\u{A2}",
        "pound;" | "pound" => "\u{A3}",
        "yen;" | "yen" => "\u{A5}",
        "sect;" | "sect" => "\u{A7}",
        "copy;" | "copy" => "\u{A9}",
        "laquo;" | "laquo" => "\u{AB}",
        "shy;" | "shy" => "\u{AD}",
        "reg;" | "reg" => "\u{AE}",
        "deg;" | "deg" => "\u{B0}",
        "plusmn;" | "plusmn" => "\u{B1}",
        "para;" | "para" => "\u{B6}",
        "middot;" | "middot" => "\u{B7}",
        "raquo;" | "raquo" => "\u{BB}",
        "times;" | "times" => "\u{D7}",
        "eacute;" | "eacute" => "\u{E9}",
        "divide;" | "divide" => "\u{F7}",
        "ndash;" => "\u{2013}",
        "mdash;" => "\u{2014}",
        "lsquo;" => "\u{2018}",
        "rsquo;" => "\u{2019}",
        "ldquo;" => "\u{201C}",
        "rdquo;" => "\u{201D}",
        "bull;" => "\u{2022}",
        "hellip;" => "\u{2026}",
        "euro;" => "\u{20AC}",
        "trade;" => "\u{2122}",
        "larr;" => "\u{2190}",
        "uarr;" => "\u{2191}",
        "rarr;" => "\u{2192}",
        "darr;" => "\u{2193}",
        "harr;" => "\u{2194}",
        "minus;" => "\u{2212}",
    } {
        return Some(value);
    }
    if !NAMES.may_have(name) {
        return None;
    }
    let table = table();
    table.text.find(&table.rows, name)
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
        .map(|&(_, (start, end))| table.text.get((start, end - 1)))
}

/// The preferred name of each non-ASCII character with a name, sorted by
/// character. Each span includes the final `;`.
fn preferred_names() -> Vec<(char, Span)> {
    use weavon_ast::SortCold as _;

    let table = table();
    let mut rows: Vec<(char, Span)> = Vec::new();
    for &(name, value) in &table.rows {
        let name_text = table.text.get(name);
        let mut chars = table.text.get(value).chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if c.is_ascii() || !name_text.ends_with(';') {
            continue;
        }
        rows.push((c, name));
    }
    let cmp_name = |a: Span, b: Span| {
        let a = table.text.get(a);
        let b = table.text.get(b);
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

/// Replaces each code that starts with `mark` and ends with `;` by its
/// character. A code that `decode` does not know stays in the text. A code has
/// at most `longest` bytes, so a long run of `mark` takes linear time.
///
/// ```
/// use weavon_core::shared::replace_codes;
///
/// let decode = |name: &str| (name == "lt").then_some('<');
/// assert_eq!(replace_codes("&lt; &gt; &&lt", '&', 2, decode), "< &gt; &&lt");
/// ```
pub fn replace_codes(
    text: &str,
    mark: char,
    longest: usize,
    decode: fn(&str) -> Option<char>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(mark) {
        out.push_str(before);
        let end = after.bytes().take(longest + 1).position(|b| b == b';');
        let code = end.and_then(|end| Some((decode(after.get(..end)?)?, after.get(end + 1..)?)));
        let (c, tail) = code.unwrap_or((mark, after));
        out.push(c);
        rest = tail;
    }
    out.push_str(rest);
    out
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
            .map(move |&(name, value)| (table.text.get(name), table.text.get(value)))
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
