//! Packs the message texts and the XML texts.
//!
//! The pack replaces the most frequent pair of codes by a new code until each
//! byte value is in use. `src/texts.rs` reads it.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

const TABLES: [(&str, &[&str]); 2] = [
    ("messages", &["edit_err!(", "chart_err!(", "say!("]),
    ("xml", &["xml!(", "fill!(", "filled!("]),
];

fn collect(path: &Path, macros: &[&str], texts: &mut BTreeSet<String>) -> io::Result<()> {
    if path.is_dir() {
        for entry in std::fs::read_dir(path)? {
            collect(&entry?.path(), macros, texts)?;
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        let source = std::fs::read_to_string(path)?.replace("\r\n", "\n");
        for name in macros {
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
                same @ ('"' | '\\') => value.push(same),
                _ => return None,
            },
            same if (' '..='~').contains(&same) => value.push(same),
            _ => return None,
        }
    }
}

fn pack(texts: &[String]) -> Vec<u8> {
    let raw: Vec<char> = texts
        .iter()
        .flat_map(|text| {
            text.replace("{}", "\u{1}")
                .replace("{0}", "\u{2}")
                .chars()
                .chain(['\0'])
                .collect::<Vec<_>>()
        })
        .collect();
    let literals: Vec<char> = BTreeSet::from_iter(raw.iter().copied())
        .into_iter()
        .collect();
    let mut codes: Vec<usize> = raw
        .iter()
        .filter_map(|c| literals.binary_search(c).ok())
        .collect();
    let mut packed = vec![literals.len() as u8];
    packed.extend(literals.iter().map(|&c| c as u8));
    for new in literals.len()..256 {
        let mut counts: BTreeMap<[usize; 2], usize> = BTreeMap::new();
        for pair in codes.windows(2) {
            if let &[a, b] = pair
                && a != 0
                && b != 0
            {
                *counts.entry([a, b]).or_default() += 1;
            }
        }
        let best = counts.into_iter().max_by_key(|&(_, count)| count);
        let pair = best.map_or([1, 1], |(pair, _)| pair);
        packed.extend(pair.map(|code| code as u8));
        let mut merged = Vec::with_capacity(codes.len());
        let mut rest = codes.as_slice();
        while let [first, tail @ ..] = rest {
            if rest.starts_with(&pair) {
                merged.push(new);
                rest = &rest[2..];
            } else {
                merged.push(*first);
                rest = tail;
            }
        }
        codes = merged;
    }
    packed.extend(codes.into_iter().map(|code| code as u8));
    packed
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
    for (table, macros) in TABLES {
        let mut texts = BTreeSet::new();
        collect(&sources, macros, &mut texts)?;
        let texts: Vec<String> = texts.into_iter().collect();
        std::fs::write(out.join(format!("{table}.rs")), format!("&{texts:?}"))?;
        std::fs::write(out.join(format!("{table}.bin")), pack(&texts))?;
    }
    Ok(())
}
