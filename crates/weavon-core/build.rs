//! Compresses the cold tables of `weavon_core::shared`.
//!
//! The NFC, emoji, HTML entity, and ASCII-folding tables are cold on common
//! inputs. The crate keeps them compressed and inflates each blob on its first
//! use.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use name_filter::Key;

/// The packed spans of the generated tables.
mod packed {
    /// The start and end byte offsets of a string in the text of its table.
    pub(crate) type Span = (u16, u16);

    /// Returns the string of `span` in `text`.
    pub(crate) fn text(text: &str, (start, end): Span) -> Option<&str> {
        text.get(usize::from(start)..usize::from(end))
    }
}

#[rustfmt::skip]
#[path = "data/nfc_tables.rs"]
mod nfc_tables;

#[rustfmt::skip]
#[path = "data/emoji_tables.rs"]
mod emoji_tables;

#[rustfmt::skip]
#[path = "data/entity_tables.rs"]
mod entity_tables;

#[rustfmt::skip]
#[path = "data/schemes_table.rs"]
mod schemes_table;

#[rustfmt::skip]
#[path = "src/shared/tables.rs"]
mod tables;

#[path = "src/shared/name_filter.rs"]
mod name_filter;

fn varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn count(out: &mut Vec<u8>, len: usize) -> io::Result<()> {
    let len = u32::try_from(len).map_err(io::Error::other)?;
    out.extend(len.to_le_bytes());
    Ok(())
}

fn invalid(what: &str) -> io::Error {
    io::Error::other(format!("cannot pack {what}"))
}

/// Set in the length byte of a decomposition that is also a canonical composition.
const COMPOSES: u8 = 0x80;

/// Packs the NFC tables in columnar streams: combining gaps, lengths, and
/// classes, followed by decomposition gaps, length/composition flags, first
/// decomposition code points, and remaining decomposition/composition code points.
fn pack_nfc() -> io::Result<Vec<u8>> {
    use nfc_tables::{COMBINING_CLASSES, COMPOSITIONS, DECOMPOSITIONS, DECOMPOSITIONS_TEXT};
    let mut c_gaps = Vec::new();
    let mut c_lens = Vec::new();
    let mut c_cls = Vec::with_capacity(COMBINING_CLASSES.len());
    let mut prev = 0;
    for &(low, high, class) in &COMBINING_CLASSES {
        let gap = low
            .checked_sub(prev)
            .ok_or_else(|| invalid("COMBINING_CLASSES"))?;
        varint(&mut c_gaps, gap);
        varint(&mut c_lens, high - low);
        c_cls.push(class);
        prev = high;
    }
    let mut compositions: HashMap<char, (char, char)> = COMPOSITIONS
        .iter()
        .map(|&(first, second, composite)| (composite, (first, second)))
        .collect();
    if compositions.len() != COMPOSITIONS.len() {
        return Err(invalid("COMPOSITIONS"));
    }
    let mut d_gaps = Vec::new();
    let mut d_flags = Vec::with_capacity(DECOMPOSITIONS.len());
    let mut d_p0 = Vec::new();
    let mut d_rest = Vec::new();
    let mut prev = 0;
    for &(c, span) in &DECOMPOSITIONS {
        let code = u32::from(c);
        let gap = code
            .checked_sub(prev)
            .ok_or_else(|| invalid("DECOMPOSITIONS"))?;
        varint(&mut d_gaps, gap);
        prev = code;
        let parts: Vec<char> = packed::text(DECOMPOSITIONS_TEXT, span)
            .ok_or_else(|| invalid("DECOMPOSITIONS"))?
            .chars()
            .collect();
        if parts.is_empty() {
            return Err(invalid("DECOMPOSITIONS"));
        }
        let composition = compositions.remove(&c);
        let flag = if composition.is_some() { COMPOSES } else { 0 };
        d_flags.push(u8::try_from(parts.len()).map_err(io::Error::other)? | flag);
        varint(&mut d_p0, u32::from(parts[0]));
        for &part in &parts[1..] {
            varint(&mut d_rest, u32::from(part));
        }
        match (composition, parts.as_slice()) {
            (None, _) => {}
            (Some((first, second)), &[one, two]) if (first, second) == (one, two) => {}
            (Some((first, second)), &[_, _, .., last]) if second == last => {
                varint(&mut d_rest, u32::from(first));
            }
            _ => return Err(invalid("COMPOSITIONS")),
        }
    }
    if !compositions.is_empty() {
        return Err(invalid("COMPOSITIONS"));
    }
    let mut out = Vec::new();
    count(&mut out, COMBINING_CLASSES.len())?;
    count(&mut out, DECOMPOSITIONS.len())?;
    out.extend_from_slice(&c_gaps);
    out.extend_from_slice(&c_lens);
    out.extend_from_slice(&c_cls);
    out.extend_from_slice(&d_gaps);
    out.extend_from_slice(&d_flags);
    out.extend_from_slice(&d_p0);
    out.extend_from_slice(&d_rest);
    Ok(out)
}

/// Packs the emoji tables sorted by emoji code point sequence in two streams:
/// delta-coded code points followed by comma-separated alias lines (primary
/// alias first).
fn pack_emoji() -> io::Result<Vec<u8>> {
    use emoji_tables::{ALIAS_BY_EMOJI, EMOJI_BY_ALIAS, EMOJI_TEXT};
    let mut rows = Vec::with_capacity(EMOJI_BY_ALIAS.len());
    for &(alias, emoji) in &EMOJI_BY_ALIAS {
        let alias = packed::text(EMOJI_TEXT, alias).ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?;
        let emoji = packed::text(EMOJI_TEXT, emoji).ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?;
        if alias.is_empty() || alias.contains([',', '\n']) || emoji.is_empty() {
            return Err(invalid("EMOJI_BY_ALIAS"));
        }
        rows.push((alias, emoji));
    }
    let mut primary = vec![false; rows.len()];
    for &index in &ALIAS_BY_EMOJI {
        let slot = primary
            .get_mut(usize::from(index))
            .ok_or_else(|| invalid("ALIAS_BY_EMOJI"))?;
        *slot = true;
    }
    let mut by_emoji: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (index, &(alias, emoji)) in rows.iter().enumerate() {
        let entry = by_emoji.entry(emoji).or_default();
        if primary[index] {
            entry.insert(0, alias);
        } else {
            entry.push(alias);
        }
    }
    let mut expected_primary: Vec<(&str, &str)> = ALIAS_BY_EMOJI
        .iter()
        .map(|&index| {
            let (alias, emoji) = rows[usize::from(index)];
            (emoji, alias)
        })
        .collect();
    let actual_primary: Vec<(&str, &str)> = by_emoji
        .iter()
        .map(|(&emoji, aliases)| (emoji, aliases[0]))
        .collect();
    if actual_primary != expected_primary {
        expected_primary.clear();
        return Err(invalid("ALIAS_BY_EMOJI: primary alias order differs"));
    }

    let mut out = Vec::new();
    count(&mut out, by_emoji.len())?;
    let mut aliases_out = String::new();
    let mut prev_first = 0u32;
    for (&emoji, aliases) in &by_emoji {
        let mut chars = emoji.chars();
        let first = u32::from(chars.next().ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?);
        let tail: Vec<u32> = chars.map(u32::from).collect();
        if tail.len() >= 8 {
            return Err(invalid("EMOJI_BY_ALIAS"));
        }
        let delta = first
            .checked_sub(prev_first)
            .ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?;
        prev_first = first;
        varint(&mut out, (delta << 3) | (tail.len() as u32));
        for cp in tail {
            varint(&mut out, cp);
        }
        for (i, alias) in aliases.iter().enumerate() {
            if i > 0 {
                aliases_out.push(',');
            }
            aliases_out.push_str(alias);
        }
        aliases_out.push('\n');
    }
    out.extend_from_slice(aliases_out.as_bytes());
    Ok(out)
}

/// Packs the characters that start an emoji without U+FE0F after it as runs:
/// the low 16 bits of the first character, and the number of characters after it.
fn pack_emoji_starts() -> io::Result<Vec<u8>> {
    use emoji_tables::{EMOJI_BY_ALIAS, EMOJI_TEXT};
    let mut starts = BTreeSet::new();
    for &(_, emoji) in &EMOJI_BY_ALIAS {
        let mut chars = packed::text(EMOJI_TEXT, emoji)
            .ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?
            .chars();
        let first = chars.next().ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?;
        if chars.next() == Some('\u{FE0F}') {
            continue;
        }
        if !matches!(first, '\u{2300}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}') {
            return Err(invalid("the starts of emoji"));
        }
        starts.insert(first as u16);
    }
    let mut runs: Vec<(u16, u8)> = Vec::new();
    for start in starts {
        match runs.last_mut() {
            Some((first, more)) if *more < u8::MAX && start - *first == u16::from(*more) + 1 => {
                *more += 1;
            }
            _ => runs.push((start, 0)),
        }
    }
    Ok(runs
        .iter()
        .flat_map(|&(first, more)| {
            let [low, high] = first.to_le_bytes();
            [low, high, more]
        })
        .collect())
}

/// Solves the equations of `names` by elimination and returns the columns one
/// after the other. See `src/shared/name_filter.rs`.
fn pack_names<'a>(
    names: impl ExactSizeIterator<Item = Option<&'a str>>,
    columns: usize,
) -> io::Result<Vec<u8>> {
    // Random equations with no spare rows have no solution in most cases.
    let size = (names.len() * 21 / 20).div_ceil(8);
    let mut rows = vec![(0_u64, 0_u64); size * 8];
    for name in names {
        let key = Key::new(name.ok_or_else(|| invalid("names"))?, size);
        let (mut mask, mut tag) = (key.mask, key.tag & ((1 << columns) - 1));
        let mut row = key.start * 8;
        while mask != 0 {
            row += mask.trailing_zeros() as usize;
            mask >>= mask.trailing_zeros();
            if rows[row].0 == 0 {
                rows[row] = (mask, tag);
                tag = 0;
                break;
            }
            mask ^= rows[row].0;
            tag ^= rows[row].1;
        }
        if tag != 0 {
            return Err(invalid("names: the equations have no solution"));
        }
    }
    let mut out = Vec::with_capacity(size * columns);
    for column in 0..columns {
        let mut bits = vec![false; rows.len() + 64];
        for (row, &(mask, tag)) in rows.iter().enumerate().rev() {
            let others = (1..64).filter(|bit| mask >> bit & 1 != 0 && bits[row + bit]);
            bits[row] = (others.count() as u64 ^ tag >> column) & 1 != 0;
        }
        out.extend(bits[..rows.len()].chunks(8).map(|byte| {
            byte.iter()
                .rev()
                .fold(0, |value, &bit| value << 1 | u8::from(bit))
        }));
    }
    Ok(out)
}

/// Packs the HTML named entity table sorted by Unicode value in two streams:
/// delta-coded 1-or-2 code point values followed by comma-separated entity
/// stems (trailing `;` implied, leading `+` means a legacy entry without `;`
/// also exists).
fn pack_entities() -> io::Result<Vec<u8>> {
    use entity_tables::{ENTITIES, ENTITIES_TEXT};
    let mut semi_values: HashMap<&str, &str> = HashMap::new();
    let mut legacy_pairs: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut raw_rows = Vec::with_capacity(ENTITIES.len());
    for &(name, value) in &ENTITIES {
        let name = packed::text(ENTITIES_TEXT, name).ok_or_else(|| invalid("ENTITIES"))?;
        let value = packed::text(ENTITIES_TEXT, value).ok_or_else(|| invalid("ENTITIES"))?;
        if name.is_empty() || name.contains([',', '\n', '+']) || value.is_empty() {
            return Err(invalid("ENTITIES"));
        }
        if let Some(stem) = name.strip_suffix(';') {
            semi_values.insert(stem, value);
        } else {
            legacy_pairs.insert((name, value));
        }
        raw_rows.push((name, value));
    }

    let mut by_value: BTreeMap<&str, Vec<(&str, bool)>> = BTreeMap::new();
    for (name, value) in raw_rows {
        let Some(stem) = name.strip_suffix(';') else {
            if semi_values.get(name) == Some(&value) {
                continue;
            }
            return Err(invalid("ENTITIES: legacy name without semicolon twin"));
        };
        let has_legacy = legacy_pairs.contains(&(stem, value));
        by_value.entry(value).or_default().push((stem, has_legacy));
    }

    let mut out = Vec::new();
    count(&mut out, by_value.len())?;
    let mut names_out = String::new();
    let mut prev_first = 0u32;
    for (&value, names) in &by_value {
        let mut chars = value.chars();
        let first = u32::from(chars.next().ok_or_else(|| invalid("ENTITIES"))?);
        let second = chars.next().map(u32::from);
        if chars.next().is_some() {
            return Err(invalid("ENTITIES"));
        }
        let delta = first
            .checked_sub(prev_first)
            .ok_or_else(|| invalid("ENTITIES"))?;
        prev_first = first;
        varint(&mut out, (delta << 1) | u32::from(second.is_some()));
        if let Some(cp) = second {
            varint(&mut out, cp);
        }
        for (i, &(stem, has_legacy)) in names.iter().enumerate() {
            if i > 0 {
                names_out.push(',');
            }
            if has_legacy {
                names_out.push('+');
            }
            names_out.push_str(stem);
        }
        names_out.push('\n');
    }
    out.extend_from_slice(names_out.as_bytes());
    Ok(out)
}

fn pack_pandoc_ascii() -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    count(&mut out, tables::PANDOC_ASCII.len())?;
    let mut prev = 0u32;
    let mut values = Vec::with_capacity(tables::PANDOC_ASCII.len());
    for &[lo, hi, byte] in &tables::PANDOC_ASCII {
        let cp = u32::from(u16::from_le_bytes([lo, hi]));
        let delta = cp
            .checked_sub(prev)
            .ok_or_else(|| invalid("PANDOC_ASCII"))?;
        varint(&mut out, delta);
        prev = cp;
        values.push(byte);
    }
    out.extend_from_slice(&values);
    Ok(out)
}

const DIRECT_MACROS: [&str; 3] = ["cold!(", "say!(", "say_text!("];
const FMT_MACROS: [&str; 2] = ["fmt_cold!(", "fmt_say!("];

fn collect_messages(path: &Path, texts: &mut BTreeSet<String>) -> io::Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            collect_messages(&entry?.path(), texts)?;
        }
    } else if path.extension().is_some_and(|ext| ext == "rs") {
        let source = fs::read_to_string(path)?.replace("\r\n", "\n");
        for name in DIRECT_MACROS {
            for (at, _) in source.match_indices(name) {
                if let Some(literal) = source[at + name.len()..].trim_start().strip_prefix('"') {
                    texts.insert(parse_string_literal(literal).ok_or_else(|| {
                        io::Error::other(format!("{}: bad text after {name}", path.display()))
                    })?);
                }
            }
        }
        for name in FMT_MACROS {
            for (at, _) in source.match_indices(name) {
                let after = &source[at + name.len()..];
                if let Some((_, rest)) = after.split_once(',')
                    && let Some(literal) = rest.trim_start().strip_prefix('"')
                {
                    texts.insert(parse_string_literal(literal).ok_or_else(|| {
                        io::Error::other(format!("{}: bad text after {name}", path.display()))
                    })?);
                }
            }
        }
    }
    Ok(())
}

fn parse_string_literal(literal: &str) -> Option<String> {
    let bytes = literal.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => {
                i += 1;
                let esc = *bytes.get(i)?;
                i += 1;
                match esc {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'"' | b'\\' | b'\'' => out.push(esc),
                    b'x' => {
                        let hex = std::str::from_utf8(bytes.get(i..i + 2)?).ok()?;
                        out.push(u8::from_str_radix(hex, 16).ok()?);
                        i += 2;
                    }
                    b'\n' => {
                        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                            i += 1;
                        }
                    }
                    _ => return None,
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    None
}

fn pack_messages(manifest: &Path, out_dir: &Path) -> io::Result<()> {
    println!("cargo:rerun-if-changed=src");
    let mut texts = BTreeSet::new();
    collect_messages(&manifest.join("src"), &mut texts)?;
    let texts: Vec<String> = texts.into_iter().collect();
    fs::write(out_dir.join("messages.rs"), format!("&{texts:?}"))?;
    fs::write(
        out_dir.join("messages.bwt"),
        weavon_buildutil::bwt_compress(texts.join("\u{c}").as_bytes())?,
    )
}

/// Joins sorted names to lines.
fn name_lines(what: &str, names: &[&str]) -> io::Result<String> {
    let sorted = names.windows(2).all(|pair| pair[0] < pair[1]);
    if !sorted
        || names
            .iter()
            .any(|name| name.is_empty() || name.contains(['\0', '\n']))
    {
        return Err(invalid(what));
    }
    Ok(names.join("\n"))
}

fn pack_schemes() -> io::Result<String> {
    let names: Option<Vec<&str>> = schemes_table::SCHEMES
        .iter()
        .map(|&span| packed::text(schemes_table::SCHEME_TEXT, span))
        .collect();
    name_lines("SCHEMES", &names.ok_or_else(|| invalid("SCHEMES"))?)
}

fn pack_html_attributes(manifest: &Path) -> io::Result<String> {
    let source = fs::read_to_string(manifest.join("src/shared/html_attributes.rs"))?;
    let text_section = source
        .split_once("const ATTRIBUTE_TEXT: &str = concat!(")
        .and_then(|(_, rest)| rest.split_once(");"))
        .ok_or_else(|| invalid("ATTRIBUTE_TEXT"))?
        .0;
    let mut text = String::new();
    let mut rest = text_section;
    while let Some((_, after_open)) = rest.split_once('"') {
        let Some((chunk, after_close)) = after_open.split_once('"') else {
            return Err(invalid("ATTRIBUTE_TEXT"));
        };
        text.push_str(chunk);
        rest = after_close;
    }
    let span_section = source
        .split_once("static HTML5_ATTRIBUTES:")
        .and_then(|(_, rest)| rest.split_once("];"))
        .ok_or_else(|| invalid("HTML5_ATTRIBUTES"))?
        .0;
    let mut entries = Vec::new();
    let mut rest = span_section;
    while let Some((_, after)) = rest.split_once("Span::new(") {
        let Some((pair, tail)) = after.split_once(')') else {
            return Err(invalid("HTML5_ATTRIBUTES"));
        };
        let Some((start, end)) = pair.split_once(',') else {
            return Err(invalid("HTML5_ATTRIBUTES"));
        };
        let start: usize = start
            .trim()
            .parse()
            .map_err(|_| invalid("HTML5_ATTRIBUTES"))?;
        let end: usize = end
            .trim()
            .parse()
            .map_err(|_| invalid("HTML5_ATTRIBUTES"))?;
        entries.push(
            text.get(start..end)
                .ok_or_else(|| invalid("HTML5_ATTRIBUTES"))?,
        );
        rest = tail;
    }
    if entries.is_empty() {
        return Err(invalid("HTML5_ATTRIBUTES"));
    }
    name_lines("HTML5_ATTRIBUTES", &entries)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/nfc_tables.rs");
    println!("cargo:rerun-if-changed=data/emoji_tables.rs");
    println!("cargo:rerun-if-changed=data/entity_tables.rs");
    println!("cargo:rerun-if-changed=data/schemes_table.rs");
    println!("cargo:rerun-if-changed=src/shared/name_filter.rs");
    println!("cargo:rerun-if-changed=src/shared/tables.rs");
    println!("cargo:rerun-if-changed=src/shared/html_attributes.rs");
    let manifest = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?,
    );
    let out_dir = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    fs::write(
        out_dir.join("nfc.lzma"),
        weavon_buildutil::lzma_compress(&pack_nfc()?)?,
    )?;
    fs::write(
        out_dir.join("emoji.lzma"),
        weavon_buildutil::lzma_compress(&pack_emoji()?)?,
    )?;
    fs::write(out_dir.join("emoji.starts"), pack_emoji_starts()?)?;
    let aliases = emoji_tables::EMOJI_BY_ALIAS.iter();
    fs::write(
        out_dir.join("emoji.filter"),
        pack_names(
            aliases.map(|&(alias, _)| packed::text(emoji_tables::EMOJI_TEXT, alias)),
            7,
        )?,
    )?;
    let entities = entity_tables::ENTITIES.iter();
    fs::write(
        out_dir.join("entities.filter"),
        pack_names(
            entities.map(|&(name, _)| packed::text(entity_tables::ENTITIES_TEXT, name)),
            5,
        )?,
    )?;
    fs::write(
        out_dir.join("entities.lzma"),
        weavon_buildutil::lzma_compress(&pack_entities()?)?,
    )?;
    fs::write(
        out_dir.join("pandoc_ascii.lzma"),
        weavon_buildutil::lzma_compress(&pack_pandoc_ascii()?)?,
    )?;
    // The order of the constants in `src/shared/name_lists.rs`.
    let names = [pack_html_attributes(&manifest)?, pack_schemes()?].join("\0");
    fs::write(
        out_dir.join("names.zlib"),
        weavon_buildutil::zlib(names.as_bytes())?,
    )?;
    fs::write(out_dir.join("names.len"), names.len().to_string())?;
    pack_messages(&manifest, &out_dir)?;
    Ok(())
}
