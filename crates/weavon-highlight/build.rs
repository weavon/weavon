//! Packs the bundled syntax definitions and their lookup index.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::PathBuf;

#[path = "src/xml.rs"]
mod xml;

use weavon_highlight_core::token;

mod syntax {
    pub(crate) use super::clean_defs::CleanSyntax as Syntax;
}

mod clean_defs;
mod syntax_pack;
mod xml_encode;

use syntax_pack::{Packed, STREAMS, pack_syntax, put_number, put_text};

/// The groups of the common languages. A group has zlib data, so the first use
/// of these languages is fast. Languages with similar data are in one group.
/// The other languages are in LZMA groups, which are smaller and need more
/// time to decode.
/// `tools/first_use.py` measures the effect of a change.
const COMMON_GROUPS: &[&[&str]] = &[
    // The comment definitions that many languages include.
    &["Alerts", "Comments", "Modelines", "SPDX-Comments"],
    &[
        "C",
        "C++",
        "ISO C++",
        "GCCExtensions",
        "Doxygen",
        "DoxygenLua",
    ],
    &[
        "Python",
        "Rust",
        "JSON",
        "YAML",
        "Bash",
        "Go",
        "SQL",
        "TOML",
        "XML",
        "Diff",
        "SQL (PostgreSQL)",
        "SQL (MySQL)",
    ],
    &[
        "JavaScript",
        "TypeScript",
        "JavaScript React (JSX)",
        "CSS",
        "HTML",
        "SCSS",
        "SASS",
    ],
    &[
        "Java", "C#", "Kotlin", "Swift", "Scala", "PHP/PHP", "Ruby", "Haskell",
    ],
    &[
        "Makefile",
        "Dockerfile",
        "INI Files",
        "Zsh",
        "Perl",
        "Lua",
        "R Script",
        "PowerShell",
        "Markdown",
        "LaTeX",
    ],
];

const LZMA_GROUPS: usize = 3;

fn short_name(path: &str) -> String {
    let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    let chars: Vec<char> = stem.chars().collect();
    let mut camel = String::new();
    let mut i = 0;
    while let Some(&d) = chars.get(i) {
        match chars.get(i + 1) {
            Some(&c) if !d.is_alphanumeric() => {
                camel.extend(c.to_uppercase());
                i += 2;
            }
            _ => {
                camel.push(d);
                i += 1;
            }
        }
    }
    let mut it = camel.chars();
    match it.next() {
        Some(first) => first.to_uppercase().chain(it).collect(),
        None => String::new(),
    }
}

struct OwnedDefinition {
    name: String,
    short_name: String,
    extensions: String,
    path: String,
    packed: Packed,
}

/// The indexes of `keys` sorted by the lower case of the key, then by index.
fn lower_case_order(keys: impl Iterator<Item = String>) -> Vec<usize> {
    let mut order: Vec<(String, usize)> = keys
        .enumerate()
        .map(|(i, key)| (key.to_lowercase(), i))
        .collect();
    order.sort();
    order.into_iter().map(|(_, i)| i).collect()
}

fn group_definitions(defs: &[OwnedDefinition]) -> io::Result<Vec<Vec<usize>>> {
    let mut groups = Vec::new();
    for names in COMMON_GROUPS {
        let members = names.iter().map(|&name| {
            defs.iter()
                .position(|def| def.name == name)
                .ok_or_else(|| io::Error::other(format!("no definition of {name}")))
        });
        groups.push(members.collect::<io::Result<Vec<usize>>>()?);
    }
    let others = similar_order(
        defs,
        (0..defs.len())
            .filter(|def| !groups.iter().flatten().any(|common| common == def))
            .collect(),
    );
    let size = others
        .iter()
        .map(|&def| defs[def].packed.len())
        .sum::<usize>()
        / LZMA_GROUPS;
    let mut used = 0;
    let first = groups.len();
    groups.resize(first + LZMA_GROUPS, Vec::new());
    for def in others {
        groups[first + (used / size).min(LZMA_GROUPS - 1)].push(def);
        used += defs[def].packed.len();
    }
    Ok(groups)
}

/// Puts similar definitions side by side, so that LZMA can reuse more text.
fn similar_order(defs: &[OwnedDefinition], mut rest: Vec<usize>) -> Vec<usize> {
    let sequences: Vec<Vec<[u8; 6]>> = defs
        .iter()
        .map(|def| {
            let text = def.packed.streams().concat();
            let mut all: Vec<[u8; 6]> = text
                .as_bytes()
                .windows(6)
                .filter_map(|sequence| sequence.try_into().ok())
                .collect();
            all.sort_unstable();
            all.dedup();
            all
        })
        .collect();
    let common = |a: usize, b: usize| {
        let mut other = sequences[b].iter().peekable();
        sequences[a]
            .iter()
            .filter(|&item| {
                while other.next_if(|&next| next < item).is_some() {}
                other.peek() == Some(&item)
            })
            .count()
    };
    let mut order: Vec<usize> = Vec::new();
    while !rest.is_empty() {
        let best = (0..rest.len()).max_by_key(|&i| match order.last() {
            Some(&last) => (common(last, rest[i]), usize::MAX - rest[i]),
            None => (defs[rest[i]].packed.len(), usize::MAX - rest[i]),
        });
        order.push(rest.remove(best.unwrap_or(0)));
    }
    order
}

fn pack_group(defs: &[OwnedDefinition], members: &[usize]) -> io::Result<String> {
    let mut text = String::new();
    put_number(&mut text, members.len() as u64)?;
    let streams = members.iter().map(|&def| defs[def].packed.streams());
    for stream in streams.clone().flatten() {
        put_number(&mut text, stream.len() as u64)?;
    }
    for kind in 0..STREAMS {
        text.extend(streams.clone().map(|streams| streams[kind]));
    }
    Ok(text)
}

fn pack_index(defs: &[OwnedDefinition], groups: &[Vec<usize>]) -> io::Result<String> {
    let mut text = String::new();
    for (i, def) in defs.iter().enumerate() {
        for field in [&def.name, &def.short_name, &def.extensions, &def.path] {
            put_text(&mut text, field)?;
        }
        let place = groups.iter().zip(1..).find_map(|(members, group)| {
            let position = members.iter().position(|&member| member == i)?;
            Some([group, position as u64])
        });
        for number in place.ok_or_else(|| io::Error::other("a definition has no group"))? {
            put_number(&mut text, number)?;
        }
    }
    for order in [
        lower_case_order(defs.iter().map(|def| def.name.clone())),
        lower_case_order(defs.iter().map(|def| def.short_name.clone())),
    ] {
        for i in order {
            put_number(&mut text, i as u64)?;
        }
    }
    Ok(text)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/syntax-definitions.txt");
    println!("cargo:rerun-if-changed=clean_defs/java_classes.txt");
    println!("cargo:rerun-if-changed=src/xml.rs");
    println!("cargo:rerun-if-changed=../weavon-highlight-core/src/token.rs");
    println!("cargo:rerun-if-changed=syntax_pack.rs");
    println!("cargo:rerun-if-changed=xml_encode.rs");
    let manifest = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?,
    );
    let out_dir = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );

    let mut defs: Vec<OwnedDefinition> = Vec::new();
    let source =
        fs::read_to_string(manifest.join("data/syntax-definitions.txt"))?.replace("\r\n", "\n");
    for part in source.split('\u{c}') {
        let Some((path, text)) = part.split_once('\n') else {
            continue;
        };
        let root = xml::parse_definition(text)
            .map_err(|error| io::Error::other(format!("{path}: {error}")))?;
        if root.name != "language" {
            return Err(io::Error::other(format!(
                "{path}: expected a language element"
            )));
        }
        let extensions = root
            .attr("extensions")
            .split(|c: char| c == ';' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(";");
        let encoded = xml_encode::encode_xml_language(&root)
            .map_err(|error| io::Error::other(format!("{path}: {error}")))?;
        defs.push(OwnedDefinition {
            name: root.attr("name").to_owned(),
            short_name: short_name(path),
            extensions,
            path: path.to_owned(),
            packed: pack_syntax(&encoded)?,
        });
    }

    for &(language, build) in clean_defs::DEFINITIONS {
        let encoded = build().encode();
        defs.push(OwnedDefinition {
            name: language.name.to_owned(),
            short_name: language.short_name.to_owned(),
            extensions: language.extensions.join(";"),
            path: String::new(),
            packed: pack_syntax(&encoded)?,
        });
    }

    defs.sort_by(|a, b| a.name.cmp(&b.name));

    let groups = group_definitions(&defs)?;
    let mut texts = vec![pack_index(&defs, &groups)?];
    for members in &groups {
        texts.push(pack_group(&defs, members)?);
    }
    let zlib_groups = 1 + COMMON_GROUPS.len();
    let mut syntaxes = Vec::new();
    let mut table = String::new();
    for (i, text) in texts.iter().enumerate() {
        let raw = text.as_bytes();
        syntaxes.extend(if i < zlib_groups {
            weavon_buildutil::zlib(raw)?
        } else {
            weavon_buildutil::lzma_compress(raw)?
        });
        write!(table, "({}, {}), ", syntaxes.len(), raw.len()).map_err(io::Error::other)?;
    }
    fs::write(out_dir.join("syntaxes.bin"), syntaxes)?;
    fs::write(
        out_dir.join("syntax-index.rs"),
        format!(
            "const BUILTIN_COUNT: usize = {};
/// The first groups have zlib data. The others have LZMA data.
const ZLIB_GROUPS: usize = {zlib_groups};
/// The end of each group in `syntaxes.bin` and the length of its text.
const GROUPS: [(u32, u32); {}] = [{table}];
",
            defs.len(),
            texts.len(),
        ),
    )
}
