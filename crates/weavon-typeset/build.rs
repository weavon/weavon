//! Builds the hyphenation and font coverage data.

use std::fmt::Write as _;
use std::io;
use std::{env, fs, path::PathBuf};

use weavon_buildutil::zlib;

#[path = "data/font_names.rs"]
mod font_names;
#[path = "build/hyphen.rs"]
mod hyphen;

const PATTERNS: &str = "src/hyphen_data/patterns.bin";
const COVERAGE: &str = "data/pack_coverage.tsv";

const COLD_TEXTS: &[(&str, &str)] = &[(
    "SUPPORTED_PACKAGES",
    "amsmath amssymb amsfonts amsthm mathtools hyperref graphicx xcolor color booktabs fontenc inputenc geometry lmodern iftex unicode-math fontspec bookmark xurl url upquote microtype parskip longtable array calc babel polyglossia csquotes textcomp",
)];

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
    println!("cargo:rerun-if-changed=build/hyphen.rs");
    println!("cargo:rerun-if-changed=src/hyphen/trie.rs");
    println!("cargo:rerun-if-changed={COVERAGE}");
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    let (patterns, languages) = hyphen::pack_languages(&fs::read(PATTERNS)?)?;
    fs::write(out.join("patterns.bin"), patterns)?;
    fs::write(out.join("patterns.rs"), languages)?;
    let (data, ranges) = pack_coverage(&fs::read_to_string(COVERAGE)?)?;
    fs::write(out.join("cold_tables.zlib"), data)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
