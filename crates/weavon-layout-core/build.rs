//! Packs the width ranges and the emoji flags of `data` into varints.

#![forbid(unsafe_code)]

use std::path::Path;
use std::{env, fs, io};

/// The width classes in the order of `width::Class`.
const CLASSES: [&str; 7] = [
    "Narrow",
    "Wide",
    "Combining",
    "Control",
    "Zwj",
    "EmojiPresentationMod",
    "EmojiSkinToneMod",
];

fn bad(path: &str, line: &str) -> io::Error {
    io::Error::other(format!("{path}: {line:?}"))
}

/// Reads rows that start with a code point and increase. `value` reads the
/// columns after it.
fn rows(path: &str, value: impl Fn(&str) -> Option<u32>) -> io::Result<Vec<(u32, u32)>> {
    println!("cargo:rerun-if-changed={path}");
    let text = fs::read_to_string(path)?;
    let mut rows: Vec<(u32, u32)> = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let row = line.split_once('\t').and_then(|(code_point, rest)| {
            Some((u32::from_str_radix(code_point, 16).ok()?, value(rest)?))
        });
        let row = row.ok_or_else(|| bad(path, line))?;
        if rows.last().is_some_and(|last| last.0 >= row.0) {
            return Err(bad(path, line));
        }
        rows.push(row);
    }
    Ok(rows)
}

fn push_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Packs each row as its distance from the row before it and its class.
fn pack_ranges(rows: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    push_varint(&mut out, rows.len() as u32);
    let mut previous = 0;
    for &(start, class) in rows {
        push_varint(&mut out, ((start - previous) << 3) | class);
        previous = start;
    }
    out
}

/// Packs each run of code points with the same flags. Bit 2 announces the
/// number of code points after the first one.
fn pack_emoji(rows: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    push_varint(&mut out, rows.len() as u32);
    let mut previous = 0;
    for run in rows.chunk_by(|a, b| a.0 + 1 == b.0 && a.1 == b.1) {
        let ((start, flags), extra) = (run[0], run.len() as u32 - 1);
        let head = ((start - previous) << 3) | flags;
        if extra == 0 {
            push_varint(&mut out, head);
        } else {
            push_varint(&mut out, head | 4);
            push_varint(&mut out, extra);
        }
        previous = start + extra;
    }
    out
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    let class = |name: &str| CLASSES.iter().position(|class| *class == name);
    let ranges = rows("data/ranges.tsv", |name| class(name)?.try_into().ok())?;
    let emoji = rows("data/emoji.tsv", |flags| {
        let (variation, skin) = flags.split_once('\t')?;
        Some(variation.parse::<u32>().ok()? << 1 | skin.parse::<u32>().ok()?)
    })?;
    let out = env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?;
    fs::write(Path::new(&out).join("ranges.bin"), pack_ranges(&ranges))?;
    fs::write(Path::new(&out).join("emoji.bin"), pack_emoji(&emoji))
}
