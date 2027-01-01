//! Packs `src/tables.rs` width ranges and emoji flags into compact delta-varint blobs.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::{env, fs, io};

#[derive(Clone, Copy)]
#[repr(u8)]
enum Class {
    Narrow = 0,
    Wide = 1,
    Combining = 2,
    Control = 3,
    Zwj = 4,
    EmojiPresentationMod = 5,
    EmojiSkinToneMod = 6,
}

macro_rules! ranges {
    ($(($start:literal, $class:ident)),* $(,)?) => {
        const RANGE_ROWS: &[(u32, Class)] = &[$(($start, Class::$class)),*];
    };
}

macro_rules! emojis {
    ($(($start:literal, $variation:literal, $skin:literal)),* $(,)?) => {
        const EMOJI_ROWS: &[(u32, bool, bool)] = &[$(($start, $variation, $skin)),*];
    };
}

include!("src/tables.rs");

fn push_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7F) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn pack_ranges() -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    push_varint(
        &mut out,
        u32::try_from(RANGE_ROWS.len()).map_err(io::Error::other)?,
    );
    let mut prev = 0u32;
    for &(start, class) in RANGE_ROWS {
        let delta = start
            .checked_sub(prev)
            .ok_or_else(|| io::Error::other("RANGE_ROWS out of order"))?;
        prev = start;
        push_varint(&mut out, (delta << 3) | u32::from(class as u8));
    }
    Ok(out)
}

fn pack_emoji() -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    push_varint(
        &mut out,
        u32::try_from(EMOJI_ROWS.len()).map_err(io::Error::other)?,
    );
    let mut i = 0;
    let mut prev_end = 0u32;
    while i < EMOJI_ROWS.len() {
        let (start, var, skin) = EMOJI_ROWS[i];
        let flags = (u32::from(var) << 1) | u32::from(skin);
        let mut extra = 0u32;
        while i + 1 < EMOJI_ROWS.len() {
            let (next_cp, next_var, next_skin) = EMOJI_ROWS[i + 1];
            if next_cp == start + extra + 1 && next_var == var && next_skin == skin {
                extra += 1;
                i += 1;
            } else {
                break;
            }
        }
        let gap = start
            .checked_sub(prev_end)
            .ok_or_else(|| io::Error::other("EMOJI_ROWS out of order"))?;
        if extra == 0 {
            push_varint(&mut out, (gap << 3) | flags);
        } else {
            push_varint(&mut out, (gap << 3) | 4 | flags);
            push_varint(&mut out, extra);
        }
        prev_end = start + extra;
        i += 1;
    }
    Ok(out)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/tables.rs");
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    fs::write(out.join("ranges.bin"), pack_ranges()?)?;
    fs::write(out.join("emoji.bin"), pack_emoji()?)?;
    Ok(())
}
