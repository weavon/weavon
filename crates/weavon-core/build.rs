//! Compresses the cold tables of `weavon_core::shared`.
//!
//! The NFC, emoji, HTML entity, and ASCII-folding tables are cold on common
//! inputs. The crate keeps them compressed and inflates each blob on its first
//! use.

use std::collections::{BTreeSet, HashMap};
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

/// One row holds hexadecimal code points and their comma-separated names.
/// The first alias is primary. A leading + also admits the bare HTML name.
fn write_lookup(out_dir: &Path, source: &str, emoji: bool) -> io::Result<()> {
    let (name, bits, columns) = if emoji {
        ("emoji", 3, 7)
    } else {
        ("entities", 1, 5)
    };
    let mut out = Vec::new();
    count(&mut out, source.lines().count())?;
    let mut aliases = BTreeSet::new();
    let mut starts = BTreeSet::new();
    let mut names = String::new();
    let mut previous = 0;
    for row in source.lines() {
        let (codes, text) = row.split_once('\t').ok_or_else(|| invalid(name))?;
        let points = codes
            .split(' ')
            .map(|code| {
                u32::from_str_radix(code, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| invalid(name))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let (&head, tail) = points.split_first().ok_or_else(|| invalid(name))?;
        if tail.len() >= 1 << bits {
            return Err(invalid(name));
        }
        let first = u32::from(head);
        let delta = first.checked_sub(previous).ok_or_else(|| invalid(name))?;
        previous = first;
        varint(&mut out, (delta << bits) | tail.len() as u32);
        for &cp in tail {
            varint(&mut out, u32::from(cp));
        }
        if emoji && tail.first() != Some(&'\u{FE0F}') {
            if !matches!(head, '\u{2300}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}') {
                return Err(invalid("the starts of emoji"));
            }
            starts.insert(first as u16);
        }
        for alias in text.split(',') {
            let key = if emoji {
                alias.to_owned()
            } else if let Some(stem) = alias.strip_prefix('+') {
                if !aliases.insert(stem.to_owned()) {
                    return Err(invalid(name));
                }
                format!("{stem};")
            } else {
                format!("{alias};")
            };
            if alias.is_empty() || !aliases.insert(key) {
                return Err(invalid(name));
            }
        }
        names.push_str(text);
        names.push('\n');
    }
    out.extend_from_slice(names.as_bytes());
    fs::write(
        out_dir.join(format!("{name}.lzma")),
        weavon_buildutil::lzma_compress(&out)?,
    )?;
    fs::write(
        out_dir.join(format!("{name}.filter")),
        pack_names(&aliases, columns)?,
    )?;
    if emoji {
        fs::write(out_dir.join("emoji.starts"), pack_emoji_starts(starts))?;
    }
    Ok(())
}

/// Packs the characters that start an emoji without U+FE0F after it as runs:
/// the low 16 bits of the first character, and the number of characters after it.
fn pack_emoji_starts(starts: BTreeSet<u16>) -> Vec<u8> {
    let mut runs: Vec<(u16, u8)> = Vec::new();
    for start in starts {
        match runs.last_mut() {
            Some((first, more)) if *more < u8::MAX && start - *first == u16::from(*more) + 1 => {
                *more += 1;
            }
            _ => runs.push((start, 0)),
        }
    }
    runs.iter()
        .flat_map(|&(first, more)| {
            let [low, high] = first.to_le_bytes();
            [low, high, more]
        })
        .collect()
}

/// Solves the equations of `names` by elimination and returns the columns one
/// after the other. See `src/shared/name_filter.rs`.
fn pack_names(names: &BTreeSet<String>, columns: usize) -> io::Result<Vec<u8>> {
    // Random equations with no spare rows have no solution in most cases.
    let size = (names.len() * 21 / 20).div_ceil(8);
    let mut rows = vec![(0_u64, 0_u64); size * 8];
    for name in names {
        let key = Key::new(name, size);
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
    println!("cargo:rerun-if-changed=data/emoji.txt");
    println!("cargo:rerun-if-changed=data/entities.txt");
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
    write_lookup(&out_dir, include_str!("data/emoji.txt"), true)?;
    write_lookup(&out_dir, include_str!("data/entities.txt"), false)?;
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
