//! Packs the string tables of `weavon::shield` into zlib blobs.
//!
//! The pattern terms, the named colors and the text of the rules are many
//! short strings. As static `&str` tables, each string costs a pointer and a
//! relocation in the program. `src/shield/tables.rs` reads the blobs.

use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

#[allow(dead_code, reason = "the patterns use only some kinds")]
#[path = "src/shield/intent/kind.rs"]
mod kind;

#[path = "data/shield/patterns.rs"]
mod patterns;

#[path = "data/shield/colors.rs"]
mod colors;

macro_rules! rules {
    ($($name:ident = $id:literal, $code:ident, $channel:ident, $subject:literal, $fix:literal;)*) => {
        const RULES: &[(&str, &str)] = &[$(($subject, $fix)),*];
    };
}

include!("data/shield/rules.rs");

/// Separates the patterns of the pattern blob.
const PATTERN_END: char = '\u{1E}';
/// Separates the head of a pattern and its steps.
const STEP_END: char = '\u{1F}';

fn invalid(what: &str) -> io::Error {
    io::Error::other(format!("cannot pack {what}"))
}

/// Joins pairs as `a\0b\0a\0b`.
fn pairs(rows: &[(&str, &str)]) -> io::Result<String> {
    let mut fields = Vec::with_capacity(rows.len() * 2);
    for &(first, second) in rows {
        if first.contains('\0') || second.contains('\0') {
            return Err(invalid(first));
        }
        fields.extend([first, second]);
    }
    Ok(fields.join("\0"))
}

/// Packs the colors in the order of their names, which the reader searches.
fn pack_colors() -> io::Result<String> {
    let mut rows = colors::COLORS.to_vec();
    rows.sort_unstable();
    if rows.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(invalid("COLORS: a name is twice in the table"));
    }
    pairs(&rows)
}

/// Packs each pattern as the index of its kind, a space and its gap, and then
/// each step after a `STEP_END`, with the terms of a step separated by `\0`.
/// A `PATTERN_END` ends each pattern.
fn pack_patterns() -> io::Result<String> {
    let mut out = String::new();
    for pattern in patterns::all() {
        out.push_str(&format!("{} {}", pattern.kind as usize, pattern.gap));
        for step in pattern.steps {
            if step.is_empty()
                || step
                    .iter()
                    .any(|term| term.is_empty() || term.contains(['\0', STEP_END, PATTERN_END]))
            {
                return Err(invalid(
                    "PATTERNS: a step or a term is empty or has a separator",
                ));
            }
            out.push(STEP_END);
            out.push_str(&step.join("\0"));
        }
        out.push(PATTERN_END);
    }
    Ok(out)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/shield");
    println!("cargo:rerun-if-changed=src/shield/intent/kind.rs");
    let out_dir = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    for (name, text) in [
        ("shield_rules.zlib", pairs(RULES)?),
        ("shield_colors.zlib", pack_colors()?),
        ("shield_patterns.zlib", pack_patterns()?),
    ] {
        fs::write(out_dir.join(name), weavon_buildutil::zlib(text.as_bytes())?)?;
    }
    Ok(())
}
