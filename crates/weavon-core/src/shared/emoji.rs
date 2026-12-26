//! Emoji and their aliases, from the `emojis` package 0.1.5 (BSD-3-Clause),
//! with data from GitHub `gemoji` (MIT).

use crate::shared::text_from;
use std::sync::OnceLock;
use weavon_ast::SortCold as _;

use weavon_ast::Text;

use super::entities::{BloomFilter, has_bit};
use super::packed;

#[rustfmt::skip]
#[path = "../../data/emoji_tables.rs"]
#[allow(dead_code, reason = "`build.rs` reads the other tables of this file")]
mod emoji_tables;

/// The largest number of characters of an emoji.
const MAX_EMOJI_CHARS: usize = 8;

static ALIASES: BloomFilter<2560> =
    BloomFilter::new(emoji_tables::EMOJI_TEXT, &emoji_tables::EMOJI_BY_ALIAS);

static STARTS: Starts = Starts::new();

/// One bit for each character that starts an emoji without U+FE0F after it.
///
/// U+FE0F is the second character of each other emoji, for example `#`
/// U+FE0F U+20E3.
struct Starts([u8; 640]);

impl Starts {
    const fn new() -> Self {
        use emoji_tables::{EMOJI_BY_ALIAS, EMOJI_TEXT};
        let mut bits = [0; 640];
        let mut row = 0;
        while row < EMOJI_BY_ALIAS.len() {
            let (_, (start, end)) = EMOJI_BY_ALIAS[row];
            let (head, _) = EMOJI_TEXT.as_bytes().split_at(end as usize);
            let (first, rest) = split_char(head.split_at(start as usize).1);
            if !matches!(rest, [0xEF, 0xB8, 0x8F, ..]) {
                let position = Self::position(first);
                bits[position / 8] |= 1 << (position % 8);
            }
            row += 1;
        }
        Self(bits)
    }

    fn contains(&self, c: char) -> bool {
        has_bit(&self.0, Self::position(u32::from(c)))
    }

    /// A character outside the two blocks has a position after the last bit,
    /// so that [`Starts::new`] does not compile when it needs one.
    const fn position(c: u32) -> usize {
        match c {
            0x2300..=0x2BFF => (c - 0x2300) as usize,
            0x1F000..=0x1FAFF => (c - 0x1F000 + 0x900) as usize,
            _ => usize::MAX,
        }
    }
}

const fn split_char(text: &[u8]) -> (u32, &[u8]) {
    let length = text[0].leading_ones() as usize;
    let mut c = text[0] as u32 & (0x7F >> length);
    let mut i = 1;
    while i < length {
        c = c << 6 | (text[i] & 0x3F) as u32;
        i += 1;
    }
    (c, text.split_at(i).1)
}

/// A string of [`Tables::text`]: its start and end byte offsets.
type Span = (u32, u32);

/// The emoji tables. `build.rs` packs and compresses them, and [`tables`]
/// inflates them on the first use.
#[derive(Default)]
struct Tables {
    /// Decoded emoji and alias strings.
    text: String,
    /// The aliases of `emojis` 0.1.5 and their emoji, sorted by alias.
    by_alias: Vec<(Span, Span)>,
    /// Each emoji and its first alias, sorted by emoji.
    alias_by_emoji: Vec<(Span, Span)>,
}

impl Tables {
    /// Reads the blob of `build.rs`: see `pack_emoji` there.
    fn parse(raw: &[u8]) -> Option<Self> {
        let mut reader = packed::Reader(raw);
        let count = reader.count()?;
        let mut text = String::new();
        let mut emoji_spans = Vec::with_capacity(count);
        let mut prev_first = 0u32;
        for _ in 0..count {
            let head = reader.varint()?;
            let tail_len = (head & 7) as usize;
            let first = prev_first.checked_add(head >> 3)?;
            prev_first = first;
            let start = u32::try_from(text.len()).ok()?;
            text.push(char::from_u32(first)?);
            for _ in 0..tail_len {
                text.push(reader.char()?);
            }
            let end = u32::try_from(text.len()).ok()?;
            emoji_spans.push((start, end));
        }

        let alias_str = std::str::from_utf8(reader.0).ok()?;
        if count > 0 && !alias_str.ends_with('\n') {
            return None;
        }
        let base = text.len();
        text.push_str(alias_str);

        let mut by_alias = Vec::with_capacity(count);
        let mut alias_by_emoji = Vec::with_capacity(count);
        let mut offset = base;
        let mut lines = alias_str.split_terminator('\n');
        for emoji_span in emoji_spans {
            let line = lines.next()?;
            if line.is_empty() {
                return None;
            }
            let mut pos = offset;
            let mut first_alias = true;
            for alias in line.split(',') {
                if alias.is_empty() {
                    return None;
                }
                let start = u32::try_from(pos).ok()?;
                let end = start.checked_add(u32::try_from(alias.len()).ok()?)?;
                let alias_span = (start, end);
                by_alias.push((alias_span, emoji_span));
                if first_alias {
                    alias_by_emoji.push((emoji_span, alias_span));
                    first_alias = false;
                }
                pos = pos.checked_add(alias.len() + 1)?;
            }
            offset = offset.checked_add(line.len() + 1)?;
        }
        if lines.next().is_some() {
            return None;
        }
        by_alias.sort_cold_by(|&(a, _), &(b, _)| {
            let sa = text.get(a.0 as usize..a.1 as usize).unwrap_or_default();
            let sb = text.get(b.0 as usize..b.1 as usize).unwrap_or_default();
            sa.cmp(sb)
        });
        Some(Self {
            text,
            by_alias,
            alias_by_emoji,
        })
    }

    fn str(&self, (start, end): Span) -> &str {
        usize::try_from(start)
            .ok()
            .zip(usize::try_from(end).ok())
            .and_then(|(start, end)| self.text.get(start..end))
            .unwrap_or_default()
    }
}

/// Returns the emoji tables. The first call inflates them.
fn tables() -> &'static Tables {
    #[cfg(test)]
    TABLE_USES.set(TABLE_USES.get() + 1);
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        crate::lzma_decompress_prefix(
            include_bytes!(concat!(env!("OUT_DIR"), "/emoji.lzma")),
            usize::MAX,
        )
        .and_then(|raw| Tables::parse(&raw))
        .unwrap_or_default()
    })
}

/// Returns the emoji of an alias, as the `emoji` extension uses it for `:alias:`.
///
/// ```
/// use weavon_core::shared::emoji_from_alias;
///
/// assert_eq!(emoji_from_alias("smile"), Some("\u{1F604}"));
/// assert_eq!(emoji_from_alias("nosuch"), None);
/// ```
pub fn emoji_from_alias(alias: &str) -> Option<&'static str> {
    if !ALIASES.may_have(alias) {
        return None;
    }
    let tables = tables();
    let index = tables
        .by_alias
        .binary_search_by(|&(key, _)| tables.str(key).cmp(alias))
        .ok()?;
    tables
        .by_alias
        .get(index)
        .map(|&(_, emoji)| tables.str(emoji))
}

/// Returns the first alias of an emoji.
///
/// ```
/// use weavon_core::shared::alias_from_emoji;
///
/// assert_eq!(alias_from_emoji("\u{1F606}"), Some("laughing"));
/// assert_eq!(alias_from_emoji("a"), None);
/// ```
pub fn alias_from_emoji(emoji: &str) -> Option<&'static str> {
    let tables = tables();
    let index = tables
        .alias_by_emoji
        .binary_search_by(|&(key, _)| tables.str(key).cmp(emoji))
        .ok()?;
    tables
        .alias_by_emoji
        .get(index)
        .map(|&(_, alias)| tables.str(alias))
}

/// Replaces each emoji in a text with its first alias.
///
/// At each position the longest emoji wins, so a flag or a sequence with a
/// joiner becomes one alias. Other characters stay.
///
/// ```
/// use weavon_core::shared::replace_emoji_with_aliases;
///
/// assert_eq!(replace_emoji_with_aliases("a \u{1F604}!"), "a smile!");
/// ```
pub fn replace_emoji_with_aliases(text: &str) -> Text {
    if text.is_ascii() {
        // Each emoji has a character that is not ASCII.
        return text_from(text);
    }
    let mut out = Text::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        match longest_emoji(rest) {
            Some((length, alias)) => {
                out.push_str(alias);
                rest = rest.get(length..).unwrap_or_default();
            }
            None => {
                out.push(first);
                rest = rest.get(first.len_utf8()..).unwrap_or_default();
            }
        }
    }
    out
}

/// Returns the byte length and the alias of the longest emoji at the start of `text`.
fn longest_emoji(text: &str) -> Option<(usize, &'static str)> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if !STARTS.contains(first) && chars.next() != Some('\u{FE0F}') {
        return None;
    }
    let mut ends = [0; MAX_EMOJI_CHARS];
    let mut count = 0;
    for (slot, (index, c)) in ends.iter_mut().zip(text.char_indices()) {
        *slot = index + c.len_utf8();
        count += 1;
    }
    ends.get(..count)?.iter().rev().find_map(|&end| {
        let candidate = text.get(..end)?;
        alias_from_emoji(candidate).map(|alias| (end, alias))
    })
}

#[cfg(test)]
thread_local! {
    static TABLE_USES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::packed;

    fn by_alias() -> impl Iterator<Item = (&'static str, &'static str)> {
        let tables = tables();
        tables
            .by_alias
            .iter()
            .map(|&(alias, emoji)| (tables.str(alias), tables.str(emoji)))
    }

    /// The emoji and the first alias of each row of `alias_by_emoji`.
    fn by_emoji() -> impl Iterator<Item = (&'static str, &'static str)> {
        let tables = tables();
        tables
            .alias_by_emoji
            .iter()
            .map(|&(emoji, alias)| (tables.str(emoji), tables.str(alias)))
    }

    #[test]
    fn tables_are_sorted_and_the_length_limit_holds() {
        let tables = tables();
        assert_eq!(tables.by_alias.len(), 1913);
        assert!(by_alias().zip(by_alias().skip(1)).all(|(a, b)| a.0 < b.0));
        assert!(by_emoji().zip(by_emoji().skip(1)).all(|(a, b)| a.0 < b.0));
        let longest = by_emoji().map(|(emoji, _)| emoji.chars().count()).max();
        assert_eq!(longest, Some(MAX_EMOJI_CHARS));
    }

    #[test]
    fn a_damaged_blob_gives_no_tables() {
        let mut valid = Vec::new();
        valid.extend_from_slice(&1u32.to_le_bytes());
        valid.push(0x80 | ((b'b' << 3) & 0x7F));
        valid.push((b'b' as u32 >> 4) as u8);
        valid.extend_from_slice(b"a\n");
        assert!(Tables::parse(&valid).is_some());
        assert!(Tables::parse(&valid[..valid.len() - 1]).is_none());
        assert!(Tables::parse(&[1, 0, 0, 0]).is_none());
        assert!(Tables::parse(&[1, 0, 0, 0, 0, b'\n']).is_none());
    }

    // The fingerprints of the two `[(&str, &str)]` tables before they were packed.
    #[test]
    fn each_alias_and_each_emoji_round_trip() {
        let fields = by_alias().flat_map(|(alias, emoji)| [alias, emoji]);
        assert_eq!(packed::fingerprint(fields), 0x4E02_6639_3D33_522F);
        let fields = by_emoji().flat_map(|(emoji, alias)| [emoji, alias]);
        assert_eq!(packed::fingerprint(fields), 0xBD36_AD21_256B_93A9);
        assert_eq!(tables().alias_by_emoji.len(), 1870);
        for (alias, emoji) in by_alias() {
            assert_eq!(emoji_from_alias(alias), Some(emoji));
            assert_eq!(emoji_from_alias(&format!("{alias}\0")), None);
        }
        for (emoji, alias) in by_emoji() {
            assert_eq!(alias_from_emoji(emoji), Some(alias));
            assert_eq!(emoji_from_alias(alias), Some(emoji));
            assert_eq!(alias_from_emoji(&format!("{emoji}\0")), None);
        }
        assert_eq!(emoji_from_alias(""), None);
        assert_eq!(alias_from_emoji(""), None);
    }

    fn table_uses(run: impl FnOnce()) -> usize {
        TABLE_USES.set(0);
        run();
        TABLE_USES.get()
    }

    #[test]
    fn names_that_are_no_alias_do_not_inflate_the_tables() {
        for name in [
            "foo", "name", "io", "fs", "core", "https", "url", "std", "fmt", "ref", "fig", "",
        ] {
            let uses = table_uses(|| assert_eq!(emoji_from_alias(name), None));
            assert_eq!(uses, 0, "{name}");
        }
        assert_ne!(
            table_uses(|| assert!(emoji_from_alias("smile").is_some())),
            0
        );
    }

    #[test]
    fn text_without_an_emoji_does_not_inflate_the_tables() {
        let text = "It\u{2019}s \u{201C}a\u{201D} \u{2013} b \u{2014} caf\u{E9} \u{A9} \u{2122} \u{2192} \u{2713} \u{26A0} \u{4E2D}\u{6587} \u{420}\u{443}";
        let uses = table_uses(|| assert_eq!(replace_emoji_with_aliases(text), text));
        assert_eq!(uses, 0);
        let uses = table_uses(|| {
            assert_eq!(replace_emoji_with_aliases("\u{26A0}\u{FE0F}"), "warning");
        });
        assert_ne!(uses, 0);
    }

    #[test]
    fn each_name_near_an_alias_gives_the_row_of_the_table() {
        let rows: std::collections::HashMap<_, _> = by_alias().collect();
        for (alias, _) in by_alias() {
            let mut names = vec![
                alias.to_uppercase(),
                format!("{alias}s"),
                format!(":{alias}"),
            ];
            names.extend((0..alias.len()).map(|at| [&alias[..at], &alias[at + 1..]].concat()));
            for name in &names {
                assert_eq!(emoji_from_alias(name), rows.get(name.as_str()).copied());
            }
        }
    }

    #[test]
    fn each_character_starts_the_same_emoji_as_in_the_table() {
        let mut alone = std::collections::HashMap::new();
        let mut with_selector = std::collections::HashMap::new();
        for (emoji, alias) in by_emoji() {
            let mut chars = emoji.chars();
            match (chars.next(), chars.next(), chars.next()) {
                (Some(first), None, None) => alone.insert(first, alias),
                (Some(first), Some('\u{FE0F}'), None) => with_selector.insert(first, alias),
                _ => None,
            };
        }
        for c in '\0'..=char::MAX {
            let single = c.to_string();
            let expected = alone.get(&c).map_or(single.as_str(), |alias| alias);
            assert_eq!(replace_emoji_with_aliases(&single), expected, "{c:?}");
            let expected = with_selector.get(&c).map_or_else(
                || format!("{expected}\u{FE0F}"),
                |alias| (*alias).to_owned(),
            );
            let pair = format!("{c}\u{FE0F}");
            assert_eq!(replace_emoji_with_aliases(&pair), expected, "{c:?}");
        }
    }

    #[test]
    fn each_emoji_between_other_characters_becomes_its_alias() {
        for (emoji, alias) in by_emoji() {
            assert_eq!(
                replace_emoji_with_aliases(&format!("a{emoji}\u{2019}{emoji}")),
                format!("a{alias}\u{2019}{alias}")
            );
        }
    }

    #[test]
    fn replacement_is_linear_in_the_length_of_the_text() {
        let size = 20000;
        let text = "a\u{301}\u{1F604}".repeat(size);
        let uses = table_uses(|| {
            assert_eq!(
                replace_emoji_with_aliases(&text),
                "a\u{301}smile".repeat(size)
            );
        });
        assert!(uses <= MAX_EMOJI_CHARS * size, "{uses} uses");
    }

    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, `-f gfm`: `# 🇫🇷 x` gives `fr-x`, and `# 👍🏽` keeps no alias for the skin tone.
    #[test]
    fn longest_emoji_wins() {
        assert_eq!(replace_emoji_with_aliases("\u{1F1EB}\u{1F1F7} x"), "fr x");
        assert_eq!(
            replace_emoji_with_aliases("\u{1F44D}\u{1F3FD}"),
            "+1\u{1F3FD}"
        );
        assert_eq!(replace_emoji_with_aliases(""), "");
    }
}
