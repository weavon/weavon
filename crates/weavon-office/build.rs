//! Packs the message texts and the XML texts with LZSS (12-bit distance, 4-bit length).
//!
//! `src/texts.rs` unpacks the blob once on first use.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

const MACROS: &[&str] = &[
    "edit_err!(",
    "chart_err!(",
    "say!(",
    "xml!(",
    "fill!(",
    "filled!(",
];

fn collect(path: &Path, texts: &mut BTreeSet<String>) -> io::Result<()> {
    if path.is_dir() {
        for entry in std::fs::read_dir(path)? {
            collect(&entry?.path(), texts)?;
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        let source = std::fs::read_to_string(path)?.replace("\r\n", "\n");
        for name in MACROS {
            for (at, _) in source.match_indices(name) {
                let call = source[at + name.len()..].split_once('"');
                if let Some((before, literal)) = call
                    && !before.contains([')', ';', '$'])
                {
                    let raw = before.ends_with("r#");
                    let end = literal.find("\"#").filter(|_| raw);
                    let value = end.map(|end| literal[..end].to_owned());
                    texts.insert(value.or_else(|| string_value(literal)).ok_or_else(|| {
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
                '\n' => rest = rest.as_str().trim_start().chars(),
                'n' => value.push('\n'),
                same @ ('"' | '\\') => value.push(same),
                _ => return None,
            },
            same if (' '..='~').contains(&same) => value.push(same),
            _ => return None,
        }
    }
}

fn pack(texts: &[String]) -> Vec<u8> {
    let mut raw = Vec::new();
    for (idx, text) in texts.iter().enumerate() {
        if idx > 0 {
            raw.push(0);
        }
        raw.extend_from_slice(
            text.replace("{}", "\u{1}")
                .replace("{0}", "\u{2}")
                .as_bytes(),
        );
    }
    let mut out = Vec::with_capacity(raw.len() / 2);
    let mut i = 0usize;
    while i < raw.len() {
        let flag_at = out.len();
        out.push(0);
        let mut flags = 0u8;
        for bit in 0..8 {
            if i >= raw.len() {
                break;
            }
            let win_start = i.saturating_sub(4096);
            let max_len = (raw.len() - i).min(18 + 255);
            let mut best_len = 0usize;
            let mut best_dist = 0usize;
            if max_len >= 3 {
                let mut pos = win_start;
                while pos < i {
                    if raw[pos] == raw[i]
                        && raw[pos + 1] == raw[i + 1]
                        && raw[pos + 2] == raw[i + 2]
                    {
                        let mut len = 3;
                        while len < max_len && raw[pos + len] == raw[i + len] {
                            len += 1;
                        }
                        if len > best_len {
                            best_len = len;
                            best_dist = i - pos;
                            if len == max_len {
                                break;
                            }
                        }
                    }
                    pos += 1;
                }
            }
            if best_len >= 3 {
                flags |= 1 << bit;
                let short = best_len.min(18);
                let code = (((best_dist - 1) as u16) << 4) | ((short - 3) as u16);
                out.extend_from_slice(&code.to_le_bytes());
                if best_len >= 18 {
                    out.push((best_len - 18) as u8);
                }
                i += best_len;
            } else {
                out.push(raw[i]);
                i += 1;
            }
        }
        out[flag_at] = flags;
    }
    out
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src");
    let folder = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other(format!("{name} is missing")))
    };
    let sources = folder("CARGO_MANIFEST_DIR")?.join("src");
    let out = folder("OUT_DIR")?;
    let mut texts = BTreeSet::new();
    collect(&sources, &mut texts)?;
    let texts: Vec<String> = texts.into_iter().collect();
    std::fs::write(out.join("texts.rs"), format!("&{texts:?}"))?;
    std::fs::write(out.join("texts.bin"), pack(&texts))?;
    Ok(())
}
