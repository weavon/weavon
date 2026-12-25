//! Compresses the cold tables of `weavon_core::shared` with zlib.
//!
//! The NFC tables and the emoji tables are large, and a conversion uses them
//! only for some inputs. The crate keeps them compressed and inflates each
//! blob on its first use: `src/shared/nfc.rs` and `src/shared/emoji.rs` read the blobs.

use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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

/// Packs the NFC tables in two sections. Each section has a little-endian `u32`
/// row count and then varint rows with deltas from the row before.
///
/// The compositions are not a section, because the decompositions hold them.
/// The second character of a composition is the last character of its
/// decomposition. In a decomposition of two characters, the other character is
/// the first character of the composition. A longer decomposition does not
/// hold the first character, so its row ends with that character.
fn pack_nfc() -> io::Result<Vec<u8>> {
    use nfc_tables::{COMBINING_CLASSES, COMPOSITIONS, DECOMPOSITIONS, DECOMPOSITIONS_TEXT};
    let mut out = Vec::new();
    count(&mut out, COMBINING_CLASSES.len())?;
    let mut prev = 0;
    for &(low, high, class) in &COMBINING_CLASSES {
        let gap = low
            .checked_sub(prev)
            .ok_or_else(|| invalid("COMBINING_CLASSES"))?;
        varint(&mut out, gap);
        varint(&mut out, high - low);
        out.push(class);
        prev = high;
    }
    let mut compositions: HashMap<char, (char, char)> = COMPOSITIONS
        .iter()
        .map(|&(first, second, composite)| (composite, (first, second)))
        .collect();
    if compositions.len() != COMPOSITIONS.len() {
        return Err(invalid("COMPOSITIONS"));
    }
    count(&mut out, DECOMPOSITIONS.len())?;
    let mut prev = 0;
    for &(c, span) in &DECOMPOSITIONS {
        let code = u32::from(c);
        let gap = code
            .checked_sub(prev)
            .ok_or_else(|| invalid("DECOMPOSITIONS"))?;
        varint(&mut out, gap);
        prev = code;
        let parts: Vec<char> = packed::text(DECOMPOSITIONS_TEXT, span)
            .ok_or_else(|| invalid("DECOMPOSITIONS"))?
            .chars()
            .collect();
        let composition = compositions.remove(&c);
        let flag = if composition.is_some() { COMPOSES } else { 0 };
        out.push(u8::try_from(parts.len()).map_err(io::Error::other)? | flag);
        for &part in &parts {
            varint(&mut out, u32::from(part));
        }
        match (composition, parts.as_slice()) {
            (None, _) => {}
            (Some((first, second)), &[one, two]) if (first, second) == (one, two) => {}
            (Some((first, second)), &[_, _, .., last]) if second == last => {
                varint(&mut out, u32::from(first));
            }
            _ => return Err(invalid("COMPOSITIONS")),
        }
    }
    if compositions.is_empty() {
        Ok(out)
    } else {
        Err(invalid("COMPOSITIONS"))
    }
}

/// Packs the emoji tables as UTF-8 text: one line `{flag}{alias}\t{emoji}\n`
/// for each row of `EMOJI_BY_ALIAS`, in order. The flag is `+` when the row
/// is in `ALIAS_BY_EMOJI` and `-` when it is not. The loader sorts the `+`
/// rows by emoji to make `ALIAS_BY_EMOJI`; this function checks that the order
/// comes out equal.
fn pack_emoji() -> io::Result<Vec<u8>> {
    use emoji_tables::{ALIAS_BY_EMOJI, EMOJI_BY_ALIAS, EMOJI_TEXT};
    let mut rows = Vec::with_capacity(EMOJI_BY_ALIAS.len());
    for &(alias, emoji) in &EMOJI_BY_ALIAS {
        let alias = packed::text(EMOJI_TEXT, alias).ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?;
        let emoji = packed::text(EMOJI_TEXT, emoji).ok_or_else(|| invalid("EMOJI_BY_ALIAS"))?;
        if alias.is_empty() || alias.contains(['\t', '\n']) || emoji.contains(['\t', '\n']) {
            return Err(invalid("EMOJI_BY_ALIAS"));
        }
        rows.push((alias, emoji));
    }
    let mut first = vec![false; rows.len()];
    for &index in &ALIAS_BY_EMOJI {
        let slot = first
            .get_mut(usize::from(index))
            .ok_or_else(|| invalid("ALIAS_BY_EMOJI"))?;
        *slot = true;
    }
    let mut order: Vec<u16> = (0..rows.len())
        .filter(|&index| first.get(index) == Some(&true))
        .map(|index| u16::try_from(index).map_err(io::Error::other))
        .collect::<io::Result<_>>()?;
    order.sort_by_key(|&index| rows.get(usize::from(index)).map(|row| row.1));
    if order != ALIAS_BY_EMOJI {
        return Err(invalid("ALIAS_BY_EMOJI: the order of the loader differs"));
    }
    let mut out = String::new();
    for (index, (alias, emoji)) in rows.iter().enumerate() {
        let flag = if first.get(index) == Some(&true) {
            '+'
        } else {
            '-'
        };
        out.push(flag);
        out.push_str(alias);
        out.push('\t');
        out.push_str(emoji);
        out.push('\n');
    }
    Ok(out.into_bytes())
}

/// Packs the HTML named entity table as NUL-delimited UTF-8 pairs `{name}\0{value}\0`.
fn pack_entities() -> io::Result<Vec<u8>> {
    use entity_tables::{ENTITIES, ENTITIES_TEXT};
    let mut out = String::new();
    for &(name, value) in &ENTITIES {
        let name = packed::text(ENTITIES_TEXT, name).ok_or_else(|| invalid("ENTITIES"))?;
        let value = packed::text(ENTITIES_TEXT, value).ok_or_else(|| invalid("ENTITIES"))?;
        if name.is_empty() || name.contains('\0') || value.contains('\0') {
            return Err(invalid("ENTITIES"));
        }
        out.push_str(name);
        out.push('\0');
        out.push_str(value);
        out.push('\0');
    }
    Ok(out.into_bytes())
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
                    texts.insert(string_value(literal).ok_or_else(|| {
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
                    texts.insert(string_value(literal).ok_or_else(|| {
                        io::Error::other(format!("{}: bad text after {name}", path.display()))
                    })?);
                }
            }
        }
    }
    Ok(())
}

fn string_value(literal: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = literal.chars();
    loop {
        match rest.next()? {
            '"' => return Some(value),
            '\\' => match rest.next()? {
                'n' => value.push('\n'),
                't' => value.push('\t'),
                'x' => {
                    let digits = [rest.next()?, rest.next()?].iter().collect::<String>();
                    value.push(char::from(u8::from_str_radix(&digits, 16).ok()?));
                }
                '\n' => rest = rest.as_str().trim_start().chars(),
                same @ ('"' | '\\' | '\'') => value.push(same),
                _ => return None,
            },
            same => value.push(same),
        }
    }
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

fn pack_front_coded<'a>(
    name: &str,
    entries: impl IntoIterator<Item = &'a str>,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut prev: Option<&str> = None;
    for entry in entries {
        if entry.is_empty() || entry.len() > 64 || !entry.is_ascii() {
            return Err(invalid(name));
        }
        let prefix = match prev {
            Some(before) => {
                if before >= entry {
                    return Err(invalid(name));
                }
                before
                    .bytes()
                    .zip(entry.bytes())
                    .take_while(|(a, b)| a == b)
                    .count()
            }
            None => 0,
        };
        out.push(0x80 | u8::try_from(prefix).map_err(io::Error::other)?);
        out.extend_from_slice(&entry.as_bytes()[prefix..]);
        prev = Some(entry);
    }
    Ok(out)
}

fn pack_schemes() -> io::Result<Vec<u8>> {
    let mut entries = Vec::with_capacity(schemes_table::SCHEMES.len());
    for &span in &schemes_table::SCHEMES {
        entries.push(
            packed::text(schemes_table::SCHEME_TEXT, span).ok_or_else(|| invalid("SCHEMES"))?,
        );
    }
    pack_front_coded("SCHEMES", entries)
}

fn pack_html_attributes(manifest: &Path) -> io::Result<Vec<u8>> {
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
    pack_front_coded("HTML5_ATTRIBUTES", entries)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/nfc_tables.rs");
    println!("cargo:rerun-if-changed=data/emoji_tables.rs");
    println!("cargo:rerun-if-changed=data/entity_tables.rs");
    println!("cargo:rerun-if-changed=data/schemes_table.rs");
    println!("cargo:rerun-if-changed=src/shared/html_attributes.rs");
    let manifest = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?,
    );
    let out_dir = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    fs::write(
        out_dir.join("nfc.zlib"),
        weavon_buildutil::zlib(&pack_nfc()?)?,
    )?;
    fs::write(
        out_dir.join("emoji.bwt"),
        weavon_buildutil::bwt_compress(&pack_emoji()?)?,
    )?;
    fs::write(
        out_dir.join("entities.bwt"),
        weavon_buildutil::bwt_compress(&pack_entities()?)?,
    )?;
    fs::write(out_dir.join("schemes.fc"), pack_schemes()?)?;
    fs::write(
        out_dir.join("html_attrs.fc"),
        pack_html_attributes(&manifest)?,
    )?;
    pack_messages(&manifest, &out_dir)?;
    Ok(())
}
