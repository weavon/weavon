//! Packs the string tables of `weavon::shield` into an LZMA blob.

use std::env;
use std::fmt::Write as _;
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

#[path = "src/shield/tables/format.rs"]
mod format;

use format::{PATTERN_END, STEP_END};

macro_rules! rules {
    ($($name:ident = $id:literal, $code:ident, $channel:ident, $subject:literal, $fix:literal;)*) => {
        const RULES: &[&str] = &[$($id, $subject, $fix),*];
    };
}

include!("data/shield/rules.rs");

macro_rules! messages {
    ($($name:ident = $text:literal;)*) => {
        const MESSAGES: &[&str] = &[$($text),*];
    };
}

include!("data/shield/messages.rs");

fn invalid(what: &str) -> io::Error {
    io::Error::other(format!("cannot pack {what}"))
}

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

fn pack_colors() -> io::Result<String> {
    let mut rows = colors::COLORS.to_vec();
    rows.sort_unstable();
    if rows.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(invalid("COLORS: a name is twice in the table"));
    }
    pairs(&rows)
}

fn pack_patterns() -> io::Result<String> {
    let mut out = String::new();
    for (pattern, language) in patterns::all() {
        if matches!(language, patterns::Language::English) {
            out.push('E');
        }
        if pattern.steps.is_empty() {
            return Err(invalid("PATTERNS: a pattern has no step"));
        }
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
    let fields = [RULES, MESSAGES].concat();
    if fields.iter().any(|field| field.contains('\0')) {
        return Err(invalid("shield text with a null byte"));
    }
    let mut raw = String::new();
    let mut ranges = String::new();
    for (name, text) in [
        ("RULES", fields.join("\0")),
        ("COLORS", pack_colors()?),
        ("PATTERNS", pack_patterns()?),
    ] {
        let start = raw.len();
        raw.push_str(&text);
        writeln!(
            ranges,
            "const {name}: std::ops::Range<usize> = {start}..{};",
            raw.len()
        )
        .map_err(io::Error::other)?;
    }
    fs::write(
        out_dir.join("shield.lzma"),
        weavon_buildutil::lzma_compress(raw.as_bytes())?,
    )?;
    fs::write(out_dir.join("shield_tables.rs"), ranges)?;
    Ok(())
}
