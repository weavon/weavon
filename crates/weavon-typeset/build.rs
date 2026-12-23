//! Builds the hyphenation and font coverage data.

use std::fmt::Write as _;
use std::io::{self, Read};
use std::{env, fs, path::PathBuf};

use flate2::read::ZlibDecoder;
use weavon_buildutil::{bwt_compress, zlib};

#[path = "data/font_names.rs"]
mod font_names;

const PATTERNS: &str = "src/hyphen_data/patterns.bin";
const COVERAGE: &str = "data/pack_coverage.tsv";

const COLD_TEXTS: &[(&str, &str)] = &[(
    "SUPPORTED_PACKAGES",
    "amsmath amssymb amsfonts amsthm mathtools hyperref graphicx xcolor color booktabs fontenc inputenc geometry lmodern iftex unicode-math fontspec bookmark xurl url upquote microtype parskip longtable array calc babel polyglossia csquotes textcomp",
)];

/// The number of bytes to remove from the previous pattern also marks the
/// end of its suffix. Only the exception list retains its zero terminators.
fn pack_language(mut input: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
    let invalid = || io::Error::other("Invalid hyphenation pattern");
    let mut previous = 0usize;
    loop {
        let (&prefix, rest) = input.split_first().ok_or_else(invalid)?;
        if prefix == 255 {
            out.extend_from_slice(input);
            return Ok(());
        }
        let prefix = usize::from(prefix);
        let remove = previous
            .checked_sub(prefix)
            .filter(|&n| n < 32)
            .ok_or_else(invalid)?;
        let end = rest.iter().position(|&b| b == 0).ok_or_else(invalid)?;
        let suffix = &rest[..end];
        if suffix.iter().any(|&b| !(32..255).contains(&b)) {
            return Err(invalid());
        }
        out.push(remove as u8);
        out.extend_from_slice(suffix);
        previous = prefix + suffix.len();
        input = &rest[end + 1..];
    }
}

fn pack_patterns(input: &[u8]) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::other("Invalid hyphenation data");
    let [b'W', b'V', b'H', b'Y', 1, count, _, _, ..] = input else {
        return Err(invalid());
    };
    let header_len = 8 + usize::from(*count) * 20;
    let header = input.get(..header_len).ok_or_else(invalid)?;

    let mut out = header.to_vec();
    out[4] = 5;
    let (entries, _) = header[8..].as_chunks::<20>();
    for (index, entry) in entries.iter().enumerate() {
        let offset =
            u32::from_le_bytes(entry[12..16].try_into().map_err(io::Error::other)?) as usize;
        let len = u32::from_le_bytes(entry[16..20].try_into().map_err(io::Error::other)?) as usize;
        let end = offset.checked_add(len).ok_or_else(invalid)?;
        let stream = input.get(offset..end).ok_or_else(invalid)?;
        let mut raw = Vec::new();
        ZlibDecoder::new(stream).read_to_end(&mut raw)?;
        let mut packed = Vec::new();
        pack_language(&raw, &mut packed)?;
        let packed = bwt_compress(&packed)?;
        let span = [out.len(), packed.len()];
        out.extend_from_slice(&packed);
        let span_at = 8 + index * 20 + 12;
        let (slots, _) = out[span_at..span_at + 8].as_chunks_mut::<4>();
        for (slot, value) in slots.iter_mut().zip(span) {
            *slot = u32::try_from(value)
                .map_err(io::Error::other)?
                .to_le_bytes();
        }
    }
    Ok(out)
}

fn write_varint(bytes: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        bytes.push((value as u8) | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

fn pack_coverage(input: &str) -> io::Result<(Vec<u8>, String)> {
    let mut groups = [Vec::new(), Vec::new(), Vec::new()];
    let mut previous_end = [0; 3];
    for line in input.lines().filter(|line| !line.starts_with('#')) {
        let invalid = || io::Error::other(format!("Invalid font coverage row {line}"));
        let mut columns = line.split('\t');
        let (Some(pack), Some(start), Some(end), None) = (
            columns.next(),
            columns.next(),
            columns.next(),
            columns.next(),
        ) else {
            return Err(invalid());
        };
        let index = match pack {
            "cjk" => 0,
            "arabic" => 1,
            "math" => 2,
            _ => return Err(invalid()),
        };
        let start = u32::from_str_radix(start, 16).map_err(io::Error::other)?;
        let end = u32::from_str_radix(end, 16).map_err(io::Error::other)?;
        let gap = start.checked_sub(previous_end[index]).ok_or_else(invalid)?;
        let span = end.checked_sub(start).ok_or_else(invalid)?;
        write_varint(&mut groups[index], gap);
        write_varint(&mut groups[index], span);
        previous_end[index] = end;
    }
    let mut raw = Vec::new();
    let mut ranges = String::new();
    let mut push_slice = |name: &str, bytes: &[u8]| -> io::Result<()> {
        let start = raw.len();
        raw.extend_from_slice(bytes);
        writeln!(
            ranges,
            "pub(crate) const {name}: std::ops::Range<usize> = {start}..{};",
            raw.len()
        )
        .map_err(io::Error::other)
    };
    for (name, group) in ["CJK", "ARABIC", "MATH"].into_iter().zip(groups) {
        push_slice(name, &group)?;
    }
    for &(name, text) in COLD_TEXTS {
        push_slice(name, text.as_bytes())?;
    }
    let mut names = Vec::new();
    for &(_, group) in font_names::LISTS {
        for name in group {
            names.extend_from_slice(name.as_bytes());
            names.push(0);
        }
    }
    push_slice("FONT_NAMES", &names)?;
    let mut start = 0;
    for &(key, group) in font_names::LISTS {
        let end = start + group.len();
        writeln!(
            ranges,
            "pub(crate) const FONT_{key}: FontList = FontList({start}..{end});"
        )
        .map_err(io::Error::other)?;
        start = end;
    }
    Ok((zlib(&raw)?, ranges))
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=data/font_names.rs");
    println!("cargo:rerun-if-changed={PATTERNS}");
    println!("cargo:rerun-if-changed={COVERAGE}");
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    fs::write(
        out.join("patterns.bin"),
        pack_patterns(&fs::read(PATTERNS)?)?,
    )?;
    let (data, ranges) = pack_coverage(&fs::read_to_string(COVERAGE)?)?;
    fs::write(out.join("cold_tables.zlib"), data)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
