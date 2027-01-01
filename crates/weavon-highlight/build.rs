//! Packs the bundled syntax definitions and their lookup index.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::PathBuf;

#[path = "src/tokenizer/static_prefix.rs"]
mod static_prefix;
#[path = "src/xml.rs"]
mod xml;

use static_prefix::static_regex_prefix_full;
use weavon_highlight_core::token;

mod syntax {
    pub(crate) use super::clean_defs::CleanSyntax as Syntax;
}

mod clean_defs;
mod syntax_pack;
mod xml_encode;

use syntax_pack::{
    Packed, ParsedListItem, ParsedRule, ParsedSyntax, STREAMS, parse_and_pack_syntax, put_number,
    put_text,
};

/// The groups of the common languages. A group has zlib data, so the first use
/// of these languages is fast. Languages with similar data are in one group,
/// in the order that gives the smallest zlib data. The other languages are in
/// LZMA groups, which are smaller and need more time to decode.
/// `tools/first_use.py` measures the effect of a change.
const COMMON_GROUPS: &[&[&str]] = &[
    &["Alerts", "Comments", "Modelines", "SPDX-Comments"],
    &[
        "Doxygen",
        "DoxygenLua",
        "C",
        "C++",
        "ISO C++",
        "GCCExtensions",
    ],
    &[
        "XML", "TOML", "JSON", "Diff", "YAML", "SQL", "Rust", "Go", "Python", "Bash",
    ],
    &["JavaScript", "TypeScript"],
    &["SCSS", "CSS", "HTML"],
    &[
        "Java", "PHP/PHP", "Scala", "Kotlin", "C#", "Swift", "Ruby", "Haskell",
    ],
    &[
        "Lua",
        "R Script",
        "Makefile",
        "Perl",
        "PowerShell",
        "Dockerfile",
        "INI Files",
        "Zsh",
    ],
    &[
        "JavaScript React (JSX)",
        "SQL (PostgreSQL)",
        "SQL (MySQL)",
        "SASS",
        "Markdown",
        "LaTeX",
    ],
];

const LZMA_GROUPS: usize = 3;

const LAZY_CONTEXT_SYNTAXES: &[&str] = &[
    "C",
    "C++",
    "Python",
    "Rust",
    "JavaScript",
    "TypeScript",
    "Bash",
    "JSON",
    "YAML",
    "SQL",
    "Go",
    "Java",
    "HTML",
    "CSS",
    "C#",
    "Kotlin",
    "Swift",
    "Ruby",
    "PHP/PHP",
];

fn is_lazy_context_syntax(name: &str) -> bool {
    LAZY_CONTEXT_SYNTAXES.contains(&name)
}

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
    parsed: ParsedSyntax,
    packed: Packed,
}

const ASCII_DIGITS_MASK: u128 = 0x03ffu128 << b'0';
const ASCII_SPACES_MASK: u128 =
    (1u128 << 9) | (1u128 << 10) | (1u128 << 11) | (1u128 << 12) | (1u128 << 13) | (1u128 << 32);
const ASCII_IDENT_MASK: u128 =
    (0x03ff_ffffu128 << b'A') | (0x03ff_ffffu128 << b'a') | (1u128 << b'_');

fn keyword_list_mask(
    defs: &[OwnedDefinition],
    syn_idx_by_name: &HashMap<&str, usize>,
    syn_idx: usize,
    list_name: &str,
    case_sensitive: bool,
) -> Option<(u128, bool)> {
    let list_exists = defs[syn_idx]
        .parsed
        .lists
        .iter()
        .any(|l| l.name == list_name);
    if !list_exists {
        return None;
    }
    let mut ascii = 0u128;
    let mut non_ascii = false;
    let mut expanded: HashSet<(usize, &str)> = HashSet::new();
    let mut stack: Vec<(usize, &str)> = vec![(syn_idx, list_name)];
    while let Some((cur_syn, cur_list)) = stack.pop() {
        if !expanded.insert((cur_syn, cur_list)) {
            continue;
        }
        let Some(list) = defs[cur_syn]
            .parsed
            .lists
            .iter()
            .find(|l| l.name == cur_list)
        else {
            continue;
        };
        for item in &list.items {
            match item {
                ParsedListItem::Word(word) => {
                    let Some(&b0) = word.as_bytes().first() else {
                        return Some((u128::MAX, true));
                    };
                    if b0 >= 128 {
                        non_ascii = true;
                        if !case_sensitive {
                            ascii |= (1u128 << b'i')
                                | (1u128 << b'I')
                                | (1u128 << b'k')
                                | (1u128 << b'K')
                                | (1u128 << b's')
                                | (1u128 << b'S');
                        }
                    } else if case_sensitive {
                        ascii |= 1u128 << b0;
                    } else {
                        let lo = b0.to_ascii_lowercase();
                        let hi = b0.to_ascii_uppercase();
                        ascii |= (1u128 << lo) | (1u128 << hi);
                        if matches!(lo, b'i' | b'k' | b's') {
                            non_ascii = true;
                        }
                    }
                }
                ParsedListItem::Include { syntax, list } => {
                    let target_syn = if syntax.is_empty() {
                        cur_syn
                    } else if let Some(&idx) = syn_idx_by_name.get(syntax.as_str()) {
                        idx
                    } else {
                        continue;
                    };
                    stack.push((target_syn, list.as_str()));
                }
            }
        }
    }
    Some((ascii, non_ascii))
}

fn direct_rule_mask(
    defs: &[OwnedDefinition],
    syn_idx_by_name: &HashMap<&str, usize>,
    syn_idx: usize,
    rule: &ParsedRule,
) -> Option<(u128, bool)> {
    let dynamic = rule.flags & 2 != 0;
    let case_sensitive = rule.flags & 4 == 0;
    let res = match rule.tag {
        0 | 1 => {
            let c = rule.chars[0]
                .and_then(|v| u32::try_from(v).ok())
                .and_then(char::from_u32)?;
            if dynamic && c.is_ascii_digit() {
                (u128::MAX, true)
            } else if c.is_ascii() {
                (1u128 << (c as u8), false)
            } else {
                (0, true)
            }
        }
        2 => {
            let s = rule.string.as_deref().unwrap_or("");
            let mut ascii = 0u128;
            let mut non_ascii = false;
            for c in s.chars() {
                if c.is_ascii() {
                    ascii |= 1u128 << (c as u8);
                } else {
                    non_ascii = true;
                }
            }
            (ascii, non_ascii)
        }
        3 => {
            let s = rule.string.as_deref().unwrap_or("");
            if dynamic || !case_sensitive || s.is_empty() {
                (u128::MAX, true)
            } else {
                let b0 = s.as_bytes()[0];
                if b0 < 128 {
                    (1u128 << b0, false)
                } else {
                    (0, true)
                }
            }
        }
        4 => {
            let s = rule.string.as_deref().unwrap_or("");
            if !case_sensitive || s.is_empty() {
                (u128::MAX, true)
            } else {
                let b0 = s.as_bytes()[0];
                if b0 < 128 {
                    (1u128 << b0, false)
                } else {
                    (0, true)
                }
            }
        }
        5 | 19 => {
            let s = rule.string.as_deref().unwrap_or("");
            if dynamic {
                (u128::MAX, true)
            } else if let Some((ascii, non_ascii, _)) = static_regex_prefix_full(s, case_sensitive)
            {
                (ascii, non_ascii)
            } else {
                (u128::MAX, true)
            }
        }
        6 | 7 => {
            let list = rule.list.as_deref().unwrap_or("");
            return keyword_list_mask(defs, syn_idx_by_name, syn_idx, list, rule.tag == 6);
        }
        8 | 14 => {
            let c = rule.chars[0]
                .and_then(|v| u32::try_from(v).ok())
                .and_then(char::from_u32)?;
            if c.is_ascii() {
                (1u128 << (c as u8), false)
            } else {
                (0, true)
            }
        }
        9 => (ASCII_SPACES_MASK, false),
        10 => (ASCII_IDENT_MASK, false),
        11 => (ASCII_DIGITS_MASK, false),
        12 => (ASCII_DIGITS_MASK | (1u128 << b'.'), false),
        15 | 16 => (1u128 << b'0', false),
        17 => (1u128 << b'\\', false),
        18 => (1u128 << b'\'', false),
        _ => return None,
    };
    Some(res)
}

fn compute_cross_start_masks(defs: &[OwnedDefinition]) -> Vec<(usize, String, u128, bool)> {
    let syn_idx_by_name: HashMap<&str, usize> = defs
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name.as_str(), i))
        .collect();
    let ctx_idx_by_name: Vec<HashMap<&str, usize>> = defs
        .iter()
        .map(|d| {
            d.parsed
                .contexts
                .iter()
                .enumerate()
                .map(|(ci, c)| (c.name.as_str(), ci))
                .collect()
        })
        .collect();

    let mut valid: Vec<Vec<bool>> = defs
        .iter()
        .map(|d| vec![true; d.parsed.contexts.len()])
        .collect();
    let mut masks: Vec<Vec<(u128, bool)>> = defs
        .iter()
        .map(|d| vec![(0u128, false); d.parsed.contexts.len()])
        .collect();
    let mut edges: Vec<Vec<Vec<(usize, usize)>>> = defs
        .iter()
        .map(|d| vec![Vec::new(); d.parsed.contexts.len()])
        .collect();

    let mut cross_refs: BTreeSet<(&str, &str)> = BTreeSet::new();

    for (si, def) in defs.iter().enumerate() {
        for (ci, ctx) in def.parsed.contexts.iter().enumerate() {
            for rule in &ctx.rules {
                if let Some((other, target_ctx)) = &rule.included {
                    let target_si = if other.is_empty() {
                        si
                    } else if let Some(&ti) = syn_idx_by_name.get(other.as_str()) {
                        cross_refs.insert((other.as_str(), target_ctx.as_str()));
                        ti
                    } else {
                        valid[si][ci] = false;
                        continue;
                    };
                    let target_ci = if target_ctx.is_empty() {
                        if defs[target_si].parsed.contexts.is_empty() {
                            valid[si][ci] = false;
                            continue;
                        }
                        0
                    } else if let Some(&tci) = ctx_idx_by_name[target_si].get(target_ctx.as_str()) {
                        tci
                    } else {
                        valid[si][ci] = false;
                        continue;
                    };
                    edges[si][ci].push((target_si, target_ci));
                } else if let Some((a, na)) = direct_rule_mask(defs, &syn_idx_by_name, si, rule) {
                    masks[si][ci].0 |= a;
                    masks[si][ci].1 |= na;
                } else {
                    valid[si][ci] = false;
                }
            }
        }
    }

    loop {
        let mut changed = false;
        for si in 0..defs.len() {
            for ci in 0..defs[si].parsed.contexts.len() {
                if !valid[si][ci] {
                    continue;
                }
                let mut cur = masks[si][ci];
                let mut ok = true;
                for &(tsi, tci) in &edges[si][ci] {
                    if !valid[tsi][tci] {
                        ok = false;
                        break;
                    }
                    cur.0 |= masks[tsi][tci].0;
                    cur.1 |= masks[tsi][tci].1;
                }
                if !ok {
                    valid[si][ci] = false;
                    changed = true;
                } else if cur != masks[si][ci] {
                    masks[si][ci] = cur;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    let mut out = Vec::new();
    for (syn, ctx_name) in cross_refs {
        let Some(&si) = syn_idx_by_name.get(syn) else {
            continue;
        };
        let ci = if ctx_name.is_empty() {
            0
        } else if let Some(&ci) = ctx_idx_by_name[si].get(ctx_name) {
            ci
        } else {
            continue;
        };
        if !valid[si][ci] {
            continue;
        }
        let (ascii, non_ascii) = masks[si][ci];
        let keep = (!non_ascii && ascii.count_ones() <= 48) || ascii.count_ones() <= 32;
        if !keep {
            continue;
        }
        out.push((si, ctx_name.to_owned(), ascii, non_ascii));
    }
    out.sort_by(|a, b| (a.0, a.1.as_str()).cmp(&(b.0, b.1.as_str())));
    out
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
    let bytes: usize = others.iter().map(|&def| defs[def].packed.len()).sum();
    let size = (bytes / LZMA_GROUPS).max(1);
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
    for (syntax, context, ascii, non_ascii) in compute_cross_start_masks(defs) {
        put_number(&mut text, syntax as u64)?;
        put_text(&mut text, &context)?;
        let mut starts: String = (0..128u8)
            .filter(|bit| ascii >> bit & 1 != 0)
            .map(char::from)
            .collect();
        if non_ascii {
            starts.push('\u{80}');
        }
        put_text(&mut text, &starts)?;
    }
    Ok(text)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/syntax-definitions.txt");
    println!("cargo:rerun-if-changed=clean_defs/java_classes.txt");
    println!("cargo:rerun-if-changed=src/xml.rs");
    println!("cargo:rerun-if-changed=src/tokenizer/static_prefix.rs");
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
        let name = root.attr("name").to_owned();
        let encoded = xml_encode::encode_xml_language(&root)
            .map_err(|error| io::Error::other(format!("{path}: {error}")))?;
        let lazy_contexts = is_lazy_context_syntax(&name);
        let (parsed, packed) = parse_and_pack_syntax(&name, &encoded, lazy_contexts)?;
        defs.push(OwnedDefinition {
            name,
            short_name: short_name(path),
            extensions,
            path: path.to_owned(),
            parsed,
            packed,
        });
    }

    for &(language, build) in clean_defs::DEFINITIONS {
        let encoded = build().encode();
        let lazy_contexts = is_lazy_context_syntax(language.name);
        let (parsed, packed) = parse_and_pack_syntax(language.name, &encoded, lazy_contexts)?;
        defs.push(OwnedDefinition {
            name: language.name.to_owned(),
            short_name: language.short_name.to_owned(),
            extensions: language.extensions.join(";"),
            path: String::new(),
            parsed,
            packed,
        });
    }

    defs.sort_by(|a, b| a.name.cmp(&b.name));

    let groups = group_definitions(&defs)?;
    let mut texts = vec![pack_index(&defs, &groups)?];
    for members in &groups {
        texts.push(pack_group(&defs, members)?);
    }
    let zlib_groups = 1 + COMMON_GROUPS.len();
    let css_group = texts.len();
    texts.push(concat!(
        "html { -webkit-text-size-adjust: 100%; }\n",
        "pre > code.sourceCode { white-space: pre; position: relative; }\n",
        "pre > code.sourceCode > span { display: inline-block; line-height: 1.25; }\n",
        "pre > code.sourceCode > span:empty { height: 1.2em; }\n",
        ".sourceCode { overflow: visible; }\n",
        "code.sourceCode > span { color: inherit; text-decoration: inherit; }\n",
        "div.sourceCode { margin: 1em 0; }\n",
        "pre.sourceCode { margin: 0; }\n",
        "@media screen {\n",
        "div.sourceCode { overflow: auto; }\n",
        "}\n",
        "@media print {\n",
        "pre > code.sourceCode { white-space: pre-wrap; }\n",
        "pre > code.sourceCode > span { text-indent: -5em; padding-left: 5em; }\n",
        "}\n",
        "pre.numberSource code\n",
        "  { counter-reset: source-line 0; }\n",
        "pre.numberSource code > span\n",
        "  { position: relative; left: -4em; counter-increment: source-line; }\n",
        "pre.numberSource code > span > a:first-child::before\n",
        "  { content: counter(source-line);\n",
        "    position: relative; left: -1em; text-align: right; vertical-align: baseline;\n",
        "    border: none; display: inline-block;\n",
        "    -webkit-touch-callout: none; -webkit-user-select: none;\n",
        "    -khtml-user-select: none; -moz-user-select: none;\n",
        "    -ms-user-select: none; user-select: none;\n",
        "    padding: 0 4px; width: 4em;\n",
        "\0",
        " }\n@media screen {\n",
        "pre > code.sourceCode > span > a:first-child::before { text-decoration: underline; }\n}",
    ).to_owned());
    let mut syntaxes = Vec::new();
    let mut table = String::new();
    for (i, text) in texts.iter().enumerate() {
        let raw = text.as_bytes();
        syntaxes.extend(if i < zlib_groups || i == css_group {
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
/// The packed HTML style CSS boilerplate group.
const CSS_GROUP: usize = {css_group};
/// The end of each group in `syntaxes.bin` and the length of its text.
const GROUPS: [(u32, u32); {}] = [{table}];
",
            defs.len(),
            texts.len(),
        ),
    )
}
