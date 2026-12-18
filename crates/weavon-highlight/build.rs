//! Packs the bundled syntax definitions and their lookup index.

use std::collections::{BTreeMap, HashMap, HashSet};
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
mod xml_encode;

/// Frequently used languages placed at the front of the solid LZMA stream so
/// early-stop prefix decompression decodes them in <1 ms.
const HOT_LANGUAGES: &[&str] = &[
    "Alerts",
    "Comments",
    "Modelines",
    "Python",
    "Rust",
    "JSON",
    "YAML",
    "Bash",
    "SPDX-Comments",
    "Markdown",
    "HTML",
    "CSS",
    "JavaScript",
    "TypeScript",
    "C",
    "C++",
    "Go",
    "Java",
    "SQL",
    "XML",
    "Diff",
    "TOML",
    "Ruby",
    "PHP",
    "LaTeX",
    "Haskell",
    "Lua",
    "Doxygen",
];

/// Number of leading `HOT_LANGUAGES` entries kept decoded alongside the
/// syntax index so common highlight workloads decode the LZMA prefix only once.
const HOT_CACHE_COUNT: usize = 9;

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

#[derive(Default)]
struct StringPool(String);

impl StringPool {
    fn intern(&mut self, text: &str) -> io::Result<(u16, u16)> {
        let start = self.0.find(text).unwrap_or_else(|| {
            let start = self.0.len();
            self.0.push_str(text);
            start
        });
        let end = start + text.len();
        Ok((
            u16::try_from(start).map_err(io::Error::other)?,
            u16::try_from(end).map_err(io::Error::other)?,
        ))
    }
}

struct OwnedDefinition {
    name: String,
    short_name: String,
    extensions: String,
    path: String,
    compact: Vec<u8>,
}

/// The indexes of `keys` sorted by the lower case of the key, then by index.
fn lower_case_order(keys: &[&str]) -> Vec<usize> {
    let mut order: Vec<(String, usize)> = keys
        .iter()
        .enumerate()
        .map(|(i, key)| (key.to_lowercase(), i))
        .collect();
    order.sort();
    order.into_iter().map(|(_, i)| i).collect()
}

// ---------------------------------------------------------------------------
// Lossless per-syntax re-encoder:
//   - local context IDs and local keyword-list IDs (0 = external NUL string)
//   - NUL-terminated strings (zero length-varint overhead)
//   - front-coded simple keyword lists (preserving exact keyword order)
// ---------------------------------------------------------------------------

struct RawReader<'a>(&'a [u8]);

impl<'a> RawReader<'a> {
    fn u8(&mut self) -> io::Result<u8> {
        let (&first, rest) = self
            .0
            .split_first()
            .ok_or_else(|| io::Error::other("unexpected EOF in syntax"))?;
        self.0 = rest;
        Ok(first)
    }

    fn varint(&mut self) -> io::Result<u64> {
        let mut value = 0u64;
        let mut shift = 0u32;
        loop {
            let byte = self.u8()?;
            if shift >= 64 {
                return Err(io::Error::other("varint overflow"));
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
        }
    }

    fn usize(&mut self) -> io::Result<usize> {
        usize::try_from(self.varint()?).map_err(io::Error::other)
    }

    fn str(&mut self) -> io::Result<&'a str> {
        let len = self.usize()?;
        let (head, tail) = self
            .0
            .split_at_checked(len)
            .ok_or_else(|| io::Error::other("truncated string"))?;
        self.0 = tail;
        std::str::from_utf8(head).map_err(io::Error::other)
    }
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn put_nul(out: &mut Vec<u8>, s: &str) -> io::Result<()> {
    if s.as_bytes().contains(&0) {
        return Err(io::Error::other("embedded NUL byte in syntax string"));
    }
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    Ok(())
}

fn skip_switch(r: &mut RawReader<'_>) -> io::Result<()> {
    match r.u8()? {
        0 => {}
        1 => {
            let _ = r.u8()?;
        }
        2 => {
            let _ = r.str()?;
        }
        3 => {
            let _ = r.u8()?;
            let _ = r.str()?;
        }
        4 => {
            let count = r.usize()?;
            for _ in 0..count {
                match r.u8()? {
                    0 => {}
                    1 => {
                        let _ = r.str()?;
                    }
                    2 => {
                        let _ = r.str()?;
                        let _ = r.str()?;
                    }
                    _ => return Err(io::Error::other("invalid switch entry")),
                }
            }
        }
        _ => return Err(io::Error::other("invalid switch tag")),
    }
    Ok(())
}

fn skip_rule(r: &mut RawReader<'_>) -> io::Result<()> {
    let tag = r.u8()?;
    if tag == 13 {
        let _ = r.str()?;
        return Ok(());
    }
    match tag {
        0 | 8 => {
            let _ = r.varint()?;
        }
        1 | 14 => {
            let _ = r.varint()?;
            let _ = r.varint()?;
        }
        2..=7 | 19 => {
            let _ = r.str()?;
        }
        9..=12 | 15..=18 => {}
        20 => {
            let _ = r.str()?;
            let _ = r.str()?;
        }
        _ => return Err(io::Error::other("invalid rule tag")),
    }
    let _attr = r.u8()?;
    let flags = r.u8()?;
    if flags & 16 != 0 {
        let _ = r.varint()?;
    }
    if flags & 128 != 0 {
        let _ = r.str()?;
        let _ = r.str()?;
    }
    skip_switch(r)?;
    if flags & 64 != 0 {
        let count = r.usize()?;
        for _ in 0..count {
            skip_rule(r)?;
        }
    }
    Ok(())
}

fn put_ref(out: &mut Vec<u8>, map: &HashMap<&str, usize>, s: &str) -> io::Result<()> {
    if let Some(&idx) = map.get(s) {
        put_varint(out, (idx + 1) as u64);
    } else {
        out.push(0);
        put_nul(out, s)?;
    }
    Ok(())
}

fn recode_switch(
    r: &mut RawReader<'_>,
    out: &mut Vec<u8>,
    ctx_idx: &HashMap<&str, usize>,
) -> io::Result<()> {
    let tag = r.u8()?;
    out.push(tag);
    match tag {
        0 => {}
        1 => out.push(r.u8()?),
        2 => put_ref(out, ctx_idx, r.str()?)?,
        3 => {
            out.push(r.u8()?);
            put_ref(out, ctx_idx, r.str()?)?;
        }
        4 => {
            let count = r.usize()?;
            put_varint(out, count as u64);
            for _ in 0..count {
                let st = r.u8()?;
                out.push(st);
                match st {
                    0 => {}
                    1 => put_ref(out, ctx_idx, r.str()?)?,
                    2 => {
                        put_nul(out, r.str()?)?;
                        put_nul(out, r.str()?)?;
                    }
                    _ => return Err(io::Error::other("invalid switch entry")),
                }
            }
        }
        _ => return Err(io::Error::other("invalid switch tag")),
    }
    Ok(())
}

fn recode_rule(
    r: &mut RawReader<'_>,
    out: &mut Vec<u8>,
    ctx_idx: &HashMap<&str, usize>,
    list_idx: &HashMap<&str, usize>,
) -> io::Result<()> {
    let tag = r.u8()?;
    out.push(tag);
    if tag == 13 {
        put_ref(out, ctx_idx, r.str()?)?;
        return Ok(());
    }
    match tag {
        0 | 8 => put_varint(out, r.varint()?),
        1 | 14 => {
            put_varint(out, r.varint()?);
            put_varint(out, r.varint()?);
        }
        2..=5 | 19 => put_nul(out, r.str()?)?,
        6 | 7 => put_ref(out, list_idx, r.str()?)?,
        9..=12 | 15..=18 => {}
        20 => {
            let syn = r.str()?;
            let ctx = r.str()?;
            put_nul(out, syn)?;
            if syn.is_empty() {
                put_ref(out, ctx_idx, ctx)?;
            } else {
                put_nul(out, ctx)?;
            }
        }
        _ => return Err(io::Error::other("invalid rule tag")),
    }
    out.push(r.u8()?); // attribute
    let flags = r.u8()?;
    out.push(flags);
    if flags & 16 != 0 {
        put_varint(out, r.varint()?);
    }
    if flags & 128 != 0 {
        put_nul(out, r.str()?)?;
        put_nul(out, r.str()?)?;
    }
    recode_switch(r, out, ctx_idx)?;
    if flags & 64 != 0 {
        let count = r.usize()?;
        put_varint(out, count as u64);
        for _ in 0..count {
            recode_rule(r, out, ctx_idx, list_idx)?;
        }
    }
    Ok(())
}

fn compact_syntax(raw: &[u8]) -> io::Result<Vec<u8>> {
    let mut r = RawReader(raw);
    let mut out = Vec::with_capacity(raw.len());

    let hf = r.u8()?;
    out.push(hf);
    if hf & 1 != 0 {
        for _ in 0..3 {
            put_nul(&mut out, r.str()?)?;
        }
    }
    put_nul(&mut out, r.str()?)?; // added delims
    put_nul(&mut out, r.str()?)?; // removed delims

    let list_count = r.usize()?;
    put_varint(&mut out, list_count as u64);
    let mut list_idx = HashMap::with_capacity(list_count);
    for i in 0..list_count {
        let name = r.str()?;
        list_idx.insert(name, i);
        put_nul(&mut out, name)?;
        let kind = r.u8()?;
        out.push(kind);
        match kind {
            0 => {
                let joined = r.str()?;
                if joined.is_empty() {
                    put_varint(&mut out, 0);
                } else {
                    let words: Vec<&str> = joined.split('\0').collect();
                    put_varint(&mut out, words.len() as u64);
                    let mut prev: &[u8] = b"";
                    for word in words {
                        let wb = word.as_bytes();
                        let mut lcp = 0usize;
                        let lim = prev.len().min(wb.len()).min(255);
                        while lcp < lim && prev[lcp] == wb[lcp] {
                            lcp += 1;
                        }
                        out.push(lcp as u8);
                        out.extend_from_slice(&wb[lcp..]);
                        out.push(0);
                        prev = wb;
                    }
                }
            }
            1 => {
                let item_count = r.usize()?;
                put_varint(&mut out, item_count as u64);
                for _ in 0..item_count {
                    let it = r.u8()?;
                    out.push(it);
                    match it {
                        0 => put_nul(&mut out, r.str()?)?,
                        1 => {
                            put_nul(&mut out, r.str()?)?;
                            put_nul(&mut out, r.str()?)?;
                        }
                        _ => return Err(io::Error::other("invalid list item tag")),
                    }
                }
            }
            _ => return Err(io::Error::other("invalid list kind")),
        }
    }

    let ctx_count = r.usize()?;
    put_varint(&mut out, ctx_count as u64);
    let ctx_slice = r.0;

    // Pass 1: collect context names so all local switches and IncludeRules can
    // reference contexts by compact 1-based index.
    let mut ctx_idx = HashMap::with_capacity(ctx_count);
    for i in 0..ctx_count {
        let name = r.str()?;
        ctx_idx.insert(name, i);
        put_nul(&mut out, name)?;
        let _attr = r.u8()?;
        let cf = r.u8()?;
        skip_switch(&mut r)?;
        if cf & 4 != 0 {
            skip_switch(&mut r)?;
        }
        if cf & 8 != 0 {
            skip_switch(&mut r)?;
        }
        let rule_count = r.usize()?;
        for _ in 0..rule_count {
            skip_rule(&mut r)?;
        }
    }
    if !r.0.is_empty() {
        return Err(io::Error::other("trailing bytes in syntax"));
    }

    // Pass 2: recode context bodies with local context/list IDs.
    let mut r2 = RawReader(ctx_slice);
    for _ in 0..ctx_count {
        let _name = r2.str()?;
        out.push(r2.u8()?); // attribute
        let cf = r2.u8()?;
        out.push(cf);
        recode_switch(&mut r2, &mut out, &ctx_idx)?;
        if cf & 4 != 0 {
            recode_switch(&mut r2, &mut out, &ctx_idx)?;
        }
        if cf & 8 != 0 {
            recode_switch(&mut r2, &mut out, &ctx_idx)?;
        }
        let rule_count = r2.usize()?;
        put_varint(&mut out, rule_count as u64);
        for _ in 0..rule_count {
            recode_rule(&mut r2, &mut out, &ctx_idx, &list_idx)?;
        }
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// Deterministic hot-first + greedy similarity ordering for LZMA1 windowing.
// ---------------------------------------------------------------------------

fn order_definitions(defs: &[OwnedDefinition]) -> Vec<usize> {
    let hot_rank: HashMap<&str, usize> = HOT_LANGUAGES
        .iter()
        .enumerate()
        .map(|(i, &name)| (name, i))
        .collect();

    let mut hot: Vec<(usize, usize)> = Vec::new();
    let mut cold: Vec<usize> = Vec::new();
    for (i, d) in defs.iter().enumerate() {
        if let Some(&rank) = hot_rank.get(d.name.as_str()) {
            hot.push((rank, i));
        } else {
            cold.push(i);
        }
    }
    hot.sort_unstable();

    let mut order: Vec<usize> = hot.into_iter().map(|(_, i)| i).collect();
    if cold.is_empty() {
        return order;
    }

    let grams: Vec<HashSet<u64>> = cold
        .iter()
        .map(|&idx| {
            let b = &defs[idx].compact;
            let mut set = HashSet::new();
            let mut pos = 0;
            while pos + 6 <= b.len() {
                let mut h = 0u64;
                for &x in &b[pos..pos + 6] {
                    h = (h << 8) | u64::from(x);
                }
                set.insert(h);
                pos += 2;
            }
            set
        })
        .collect();

    let mut used = vec![false; cold.len()];
    // Start with the largest cold definition for deterministic seeding.
    let mut cur = (0..cold.len())
        .max_by_key(|&j| (defs[cold[j]].compact.len(), usize::MAX - j))
        .unwrap_or(0);
    used[cur] = true;
    order.push(cold[cur]);
    for _ in 1..cold.len() {
        let cg = &grams[cur];
        let mut best_j = 0;
        let mut best_score = 0usize;
        let mut found = false;
        for j in 0..cold.len() {
            if used[j] {
                continue;
            }
            let score = cg.intersection(&grams[j]).count();
            if !found || score > best_score {
                found = true;
                best_score = score;
                best_j = j;
            }
        }
        used[best_j] = true;
        order.push(cold[best_j]);
        cur = best_j;
    }
    order
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/syntax-definitions.txt");
    println!("cargo:rerun-if-changed=clean_defs/java_classes.txt");
    println!("cargo:rerun-if-changed=src/xml.rs");
    println!("cargo:rerun-if-changed=../weavon-highlight-core/src/token.rs");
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
            .join("\0");
        let encoded = xml_encode::encode_xml_language(&root)
            .map_err(|error| io::Error::other(format!("{path}: {error}")))?;
        defs.push(OwnedDefinition {
            name: root.attr("name").to_owned(),
            short_name: short_name(path),
            extensions,
            path: path.to_owned(),
            compact: compact_syntax(&encoded)?,
        });
    }

    for &(language, build) in clean_defs::DEFINITIONS {
        let encoded = build().encode();
        defs.push(OwnedDefinition {
            name: language.name.to_owned(),
            short_name: language.short_name.to_owned(),
            extensions: language.extensions.join("\0"),
            path: String::new(),
            compact: compact_syntax(&encoded)?,
        });
    }

    let order = order_definitions(&defs);
    let mut syntax_stream = Vec::new();
    let mut spans: Vec<(u32, u16)> = vec![(0, 0); defs.len()];
    let mut hot_syntax_len = 0usize;
    for (pos, idx) in order.into_iter().enumerate() {
        let start = u32::try_from(syntax_stream.len()).map_err(io::Error::other)?;
        let len = u16::try_from(defs[idx].compact.len()).map_err(io::Error::other)?;
        syntax_stream.extend_from_slice(&defs[idx].compact);
        spans[idx] = (start, len);
        if pos < HOT_CACHE_COUNT {
            hot_syntax_len = syntax_stream.len();
        }
    }

    let mut strings = StringPool::default();
    let mut builtins = BTreeMap::new();
    for (def, &(start, len)) in defs.iter().zip(&spans) {
        let name = strings.intern(&def.name)?;
        let short_name = strings.intern(&def.short_name)?;
        let extensions = strings.intern(&def.extensions)?;
        let path = strings.intern(&def.path)?;
        builtins.insert(
            def.name.clone(),
            (
                name,
                short_name,
                extensions,
                path,
                start,
                len,
                def.short_name.clone(),
            ),
        );
    }

    let names: Vec<&str> = builtins.keys().map(String::as_str).collect();
    let short_names: Vec<&str> = builtins
        .values()
        .map(|(_, _, _, _, _, _, short)| short.as_str())
        .collect();
    let by_name = lower_case_order(&names);
    let by_short_name = lower_case_order(&short_names);

    let mut index_bytes = Vec::new();
    put_varint(&mut index_bytes, strings.0.len() as u64);
    index_bytes.extend_from_slice(strings.0.as_bytes());
    for &(name, short, ext, path, start, len, _) in builtins.values() {
        for (s, e) in [name, short, ext, path] {
            put_varint(&mut index_bytes, u64::from(s));
            put_varint(&mut index_bytes, u64::from(e - s));
        }
        put_varint(&mut index_bytes, u64::from(start));
        put_varint(&mut index_bytes, u64::from(len));
    }
    for &i in &by_name {
        index_bytes.push(u8::try_from(i).map_err(io::Error::other)?);
    }
    for &i in &by_short_name {
        index_bytes.push(u8::try_from(i).map_err(io::Error::other)?);
    }

    let index_raw_len = index_bytes.len();
    let mut raw_stream = index_bytes;
    raw_stream.extend_from_slice(&syntax_stream);

    let compressed = weavon_buildutil::lzma_compress(&raw_stream)?;
    fs::write(out_dir.join("syntaxes.lzma"), compressed)?;

    let hot_prefix_len = index_raw_len + hot_syntax_len;
    let mut index = String::new();
    writeln!(index, "const BUILTIN_COUNT: usize = {};", builtins.len())
        .map_err(io::Error::other)?;
    writeln!(index, "const INDEX_RAW_LEN: usize = {index_raw_len};").map_err(io::Error::other)?;
    writeln!(index, "const HOT_PREFIX_LEN: usize = {hot_prefix_len};").map_err(io::Error::other)?;
    fs::write(out_dir.join("syntax-index.rs"), index)
}
