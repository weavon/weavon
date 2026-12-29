use crate::{
    Format, Inventory, Limit, Result, Tree, Unsafe,
    privacy::Audit,
    tree::{Output, Piece::*},
};
use core::fmt::Write;
use weavon_base::{BoundedVec, Fuel, hash::Sha256};
use weavon_opc_kernel::xml_ns::{Kind, XmlDoc};

mod json;
mod latex;

pub(crate) trait Payload {
    fn payload(&mut self, data: &[u8], f: &mut Fuel) -> Result<()>;
    fn field(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.payload(data, f)
    }
    fn preamble(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.payload(data, f)
    }
    fn syntax(&mut self, _s: &str) -> Result<()> {
        Ok(())
    }
}

impl Payload for Inventory {
    fn payload(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.payload(data, f)
    }
}

impl Payload for Audit<'_> {
    fn payload(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.text(core::str::from_utf8(data).map_err(|_| Unsafe)?, f)
    }
    fn field(&mut self, data: &[u8], f: &mut Fuel) -> Result<()> {
        self.field(core::str::from_utf8(data).map_err(|_| Unsafe)?, f)
    }
    fn preamble(&mut self, data: &[u8], _: &mut Fuel) -> Result<()> {
        self.syntax(core::str::from_utf8(data).map_err(|_| Unsafe)?)
    }
    fn syntax(&mut self, s: &str) -> Result<()> {
        self.syntax(s)
    }
}

pub(super) struct NameTable {
    pub(super) hashes: BoundedVec<[u8; 32]>,
}

impl NameTable {
    pub(super) fn new() -> Self {
        Self {
            hashes: BoundedVec::new(),
        }
    }

    pub(super) fn intern(&mut self, raw: &[u8], f: &mut Fuel) -> Result<u16> {
        f.step(raw.len() + 1)?;
        let hash = Sha256::digest(raw).into_bytes();
        if let Some(pos) = self.hashes.iter().position(|h| *h == hash) {
            return u16::try_from(pos).map_err(|_| Limit);
        }
        let idx = u16::try_from(self.hashes.len()).map_err(|_| Limit)?;
        self.hashes.push(hash, f)?;
        Ok(idx)
    }
}

pub(crate) fn build(bytes: &[u8], t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    let s = core::str::from_utf8(bytes).map_err(|_| Unsafe)?;
    f.step(s.len())?;
    match t.format {
        Format::Json => json::build(s, t, inv, f),
        Format::Html => html(&mut s.trim(), None, t, inv, f),
        Format::Latex => latex::build(s, t, inv, f),
        Format::Csv => csv(s, t, inv, f),
        Format::Markdown | Format::Plain => blocks(s, t, inv, f),
        _ => Err(Unsafe),
    }
}

fn csv(mut s: &str, t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    while !s.is_empty() {
        f.step(1)?;
        let row = t.start(Row, false, f)?;
        loop {
            f.step(1)?;
            if s.starts_with('"') {
                let mut j = 1usize;
                let mut closed = false;
                while j < s.len() {
                    if let Some(rel) = s[j..].find('"') {
                        j += rel + 1;
                        if s[j..].starts_with('"') {
                            j += 1;
                            continue;
                        }
                        closed = true;
                        break;
                    }
                    j = s.len();
                    break;
                }
                if !closed {
                    inv.payload(&s.as_bytes()[1..], f)?;
                    t.leaf("\"w", f)?;
                    s = "";
                    break;
                }
                inv.payload(&s.as_bytes()[1..j - 1], f)?;
                let after = &s[j..];
                let tail_end = after.find([',', '\r', '\n']).unwrap_or(after.len());
                let trailing = &after[..tail_end];
                if trailing.trim_matches([' ', '\t']).is_empty() {
                    t.leaf("\"w\"", f)?;
                } else {
                    inv.payload(trailing.as_bytes(), f)?;
                    t.leaf(
                        if trailing.starts_with([' ', '\t']) {
                            "\"w\" w"
                        } else {
                            "\"w\"w"
                        },
                        f,
                    )?;
                }
                s = &after[tail_end..];
            } else {
                let end = s.find([',', '\r', '\n']).unwrap_or(s.len());
                let cell = &s[..end];
                if let Some((left, right)) = cell.split_once('"') {
                    if !left.is_empty() {
                        inv.payload(left.as_bytes(), f)?;
                    }
                    if !right.is_empty() {
                        inv.payload(right.as_bytes(), f)?;
                    }
                    t.leaf(if right.is_empty() { "w\"" } else { "w\"w" }, f)?;
                } else {
                    if !cell.is_empty() {
                        inv.payload(cell.as_bytes(), f)?;
                    }
                    t.leaf("w", f)?;
                }
                s = &s[end..];
            }
            if let Some(rest) = s.strip_prefix(',') {
                s = rest;
                continue;
            }
            if !s.is_empty() {
                s = s
                    .strip_prefix("\r\n")
                    .or_else(|| s.strip_prefix(['\n', '\r']))
                    .unwrap_or("");
            }
            break;
        }
        t.end(row, f)?;
    }
    Ok(())
}

const YAML_KEYS: &str = "<< title subtitle author date lang abstract keywords toc number-sections bibliography references csl pdf-css pdf-preset pdf-notes pdf-standard documentclass header-includes css link-citations id type issued date-parts family given literal container-title volume issue page DOI URL";
const YAML_TAGS: &str = "!!str !!int !!bool !!null !!seq !!map !!float";
const SPACES: &str = "                                ";

fn yaml_block_end(lines: &[&str], start: usize) -> Option<usize> {
    if lines.get(start)?.trim_end_matches([' ', '\t', '\r']) != "---" {
        return None;
    }
    if lines
        .get(start + 1)
        .is_none_or(|l| l.trim_matches([' ', '\t', '\r']).is_empty())
    {
        return None;
    }
    let mut j = start + 1;
    while j < lines.len() {
        let t = lines[j].trim_end_matches([' ', '\t', '\r']);
        if t == "---" || t == "..." {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn is_yaml_key_boundary(rest: &str) -> bool {
    let trimmed = rest.trim_start_matches([' ', '\t']);
    let Some(after) = trimmed.strip_prefix(':') else {
        return false;
    };
    after.is_empty() || after.starts_with([' ', '\t', ',', ']', '}', '#'])
}

fn emit_yaml_key(
    raw: &str,
    quoted: Option<&'static str>,
    keys: &mut NameTable,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    if let Some(q) = quoted {
        inv.field(raw.as_bytes(), f)?;
        let idx = keys.intern(raw.as_bytes(), f)?;
        let wrap = t.start(Pair(q, q), true, f)?;
        t.leaf_piece(YamlKey(idx), true, f)?;
        t.end(wrap, f)
    } else if let Some(std_key) = known_exact(raw, YAML_KEYS) {
        inv.syntax(std_key)?;
        t.fixed(std_key, f)
    } else {
        inv.field(raw.as_bytes(), f)?;
        let idx = keys.intern(raw.as_bytes(), f)?;
        t.leaf_piece(YamlKey(idx), true, f)
    }
}

fn yaml_single_quoted(
    line: &str,
    pos: &mut usize,
    can_be_key: bool,
    keys: &mut NameTable,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    let bytes = line.as_bytes();
    *pos += 1;
    let start = *pos;
    let mut closed = false;
    while *pos < bytes.len() {
        if bytes[*pos] == b'\'' {
            if bytes.get(*pos + 1) == Some(&b'\'') {
                *pos += 2;
                continue;
            }
            closed = true;
            break;
        }
        *pos += 1;
    }
    let inner = &line[start..*pos];
    if closed {
        *pos += 1;
        if can_be_key && is_yaml_key_boundary(&line[*pos..]) {
            emit_yaml_key(inner, Some("'"), keys, t, inv, f)
        } else {
            inv.payload(inner.as_bytes(), f)?;
            t.fixed("'w'", f)
        }
    } else {
        inv.payload(inner.as_bytes(), f)?;
        t.fixed("'w", f)
    }
}

fn yaml_double_quoted(
    line: &str,
    pos: &mut usize,
    can_be_key: bool,
    keys: &mut NameTable,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    let bytes = line.as_bytes();
    *pos += 1;
    let start = *pos;
    let mut closed = false;
    let mut bad_escape: Option<&'static str> = None;
    while *pos < bytes.len() {
        if bytes[*pos] == b'\\' {
            *pos += 1;
            if *pos >= bytes.len() {
                break;
            }
            let esc = bytes[*pos];
            if matches!(esc, b'x' | b'u' | b'U') {
                let (need_hex, sample) = match esc {
                    b'x' => (2, "\"\\xZZ\""),
                    b'u' => (4, "\"\\u123\""),
                    _ => (8, "\"\\U123\""),
                };
                let ok_hex = bytes
                    .get(*pos + 1..*pos + 1 + need_hex)
                    .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit));
                if !ok_hex {
                    bad_escape = Some(sample);
                }
            } else if !matches!(
                esc,
                b'0' | b'a'
                    | b'b'
                    | b't'
                    | b'n'
                    | b'v'
                    | b'f'
                    | b'r'
                    | b'e'
                    | b' '
                    | b'"'
                    | b'/'
                    | b'\\'
                    | b'N'
                    | b'_'
                    | b'L'
                    | b'P'
                    | b'\t'
            ) {
                bad_escape = Some("\"\\q\"");
            }
            *pos += 1;
            continue;
        }
        if bytes[*pos] == b'"' {
            closed = true;
            break;
        }
        *pos += 1;
    }
    let inner = &line[start..*pos];
    if closed {
        *pos += 1;
        if let Some(sample) = bad_escape {
            inv.payload(inner.as_bytes(), f)?;
            t.fixed(sample, f)
        } else if can_be_key && is_yaml_key_boundary(&line[*pos..]) {
            emit_yaml_key(inner, Some("\""), keys, t, inv, f)
        } else {
            inv.payload(inner.as_bytes(), f)?;
            t.fixed("\"w\"", f)
        }
    } else {
        inv.payload(inner.as_bytes(), f)?;
        t.fixed("\"w", f)
    }
}

fn yaml_block_scalar(bytes: &[u8], pos: &mut usize) -> &'static str {
    let b = bytes[*pos];
    match (b, bytes.get(*pos + 1).copied()) {
        (b'|', Some(b'-')) => {
            *pos += 2;
            "|-"
        }
        (b'|', Some(b'+')) => {
            *pos += 2;
            "|+"
        }
        (b'|', Some(b'0')) => {
            *pos += 2;
            "|0"
        }
        (b'|', _) => {
            *pos += 1;
            "|"
        }
        (b'>', Some(b'-')) => {
            *pos += 2;
            ">-"
        }
        (b'>', Some(b'+')) => {
            *pos += 2;
            ">+"
        }
        (b'>', Some(b'0')) => {
            *pos += 2;
            ">0"
        }
        _ => {
            *pos += 1;
            ">"
        }
    }
}

fn yaml_line(
    raw: &str,
    keys: &mut NameTable,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    let line = raw.trim_end_matches('\r');
    let mut pos = 0usize;
    let bytes = line.as_bytes();
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        if bytes[pos] == b'\t' {
            t.fixed("\t", f)?;
            pos += 1;
        } else {
            let start = pos;
            while pos < bytes.len() && bytes[pos] == b' ' {
                pos += 1;
            }
            let n = (pos - start).min(SPACES.len());
            if n > 0 {
                t.fixed(&SPACES[..n], f)?;
            }
        }
    }
    let mut can_be_key = true;
    while pos < bytes.len() {
        f.step(1)?;
        let rest = &line[pos..];
        let b = bytes[pos];
        if b == b' ' || b == b'\t' {
            let has_tab = b == b'\t';
            pos += 1;
            while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                pos += 1;
            }
            if pos < bytes.len() {
                t.fixed(if has_tab { "\t" } else { " " }, f)?;
            }
            continue;
        }
        if b == b'#' {
            inv.payload(rest.as_bytes(), f)?;
            break;
        }
        if b == b'\'' {
            yaml_single_quoted(line, &mut pos, can_be_key, keys, t, inv, f)?;
            can_be_key = false;
            continue;
        }
        if b == b'"' {
            yaml_double_quoted(line, &mut pos, can_be_key, keys, t, inv, f)?;
            can_be_key = false;
            continue;
        }
        if matches!(b, b'&' | b'*') {
            let prefix = if b == b'&' { "&" } else { "*" };
            pos += 1;
            let start = pos;
            while pos < bytes.len()
                && !matches!(
                    bytes[pos],
                    b' ' | b'\t' | b',' | b'[' | b']' | b'{' | b'}' | b':'
                )
            {
                pos += 1;
            }
            t.fixed(prefix, f)?;
            let name = &line[start..pos];
            if !name.is_empty() {
                inv.field(name.as_bytes(), f)?;
                let idx = keys.intern(name.as_bytes(), f)?;
                t.leaf_piece(YamlKey(idx), true, f)?;
            }
            can_be_key = false;
            continue;
        }
        if b == b'!' {
            let start = pos;
            while pos < bytes.len()
                && !matches!(bytes[pos], b' ' | b'\t' | b',' | b'[' | b']' | b'{' | b'}')
            {
                pos += 1;
            }
            let tag = &line[start..pos];
            if let Some(std_tag) = known_exact(tag, YAML_TAGS) {
                inv.syntax(std_tag)?;
                t.fixed(std_tag, f)?;
            } else {
                inv.payload(tag.as_bytes(), f)?;
                t.fixed("!w", f)?;
            }
            continue;
        }
        if matches!(b, b'|' | b'>') && !can_be_key {
            let tok = yaml_block_scalar(bytes, &mut pos);
            t.fixed(tok, f)?;
            continue;
        }
        let punct = match b {
            b':' => Some((":", false)),
            b',' => Some((",", true)),
            b'[' => Some(("[", false)),
            b']' => Some(("]", false)),
            b'{' => Some(("{", true)),
            b'}' => Some(("}", false)),
            b'?' => Some(("?", true)),
            b'@' => Some(("@", false)),
            b'`' => Some(("`", false)),
            b'-' if bytes.get(pos + 1).is_none_or(|c| matches!(c, b' ' | b'\t')) => {
                Some(("-", true))
            }
            _ => None,
        };
        if let Some((tok, next_key)) = punct {
            t.fixed(tok, f)?;
            pos += 1;
            can_be_key = next_key;
            continue;
        }
        let start = pos;
        while pos < bytes.len()
            && !matches!(
                bytes[pos],
                b':' | b',' | b'[' | b']' | b'{' | b'}' | b'#' | b'"' | b'\'' | b' ' | b'\t'
            )
        {
            pos += 1;
        }
        let word = &line[start..pos];
        if can_be_key && is_yaml_key_boundary(&line[pos..]) {
            emit_yaml_key(word, None, keys, t, inv, f)?;
        } else if matches!(word, "true" | "false") {
            inv.syntax("false")?;
            t.fixed("false", f)?;
        } else if matches!(word, "null" | "~") {
            inv.syntax("null")?;
            t.fixed("null", f)?;
        } else {
            inv.payload(word.as_bytes(), f)?;
            t.fixed("w", f)?;
        }
        can_be_key = false;
    }
    Ok(())
}

fn blocks(s: &str, t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    let md = t.format == Format::Markdown;
    let mut section = None;
    let mut para = None;
    let mut yaml_keys = NameTable::new();
    let mut lines: BoundedVec<&str> = BoundedVec::new();
    for line in s.lines() {
        lines.push(line, f)?;
    }
    let mut idx = 0usize;
    while idx < lines.len() {
        f.step(1)?;
        if md
            && para.is_none()
            && let Some(end_idx) = yaml_block_end(&lines, idx)
        {
            let close_line = lines[end_idx].trim_end_matches([' ', '\t', '\r']);
            let close_delim = if close_line == "..." {
                "...\n\n"
            } else {
                "---\n\n"
            };
            let block = t.start(Pair("---\n", close_delim), false, f)?;
            for raw in &lines[idx + 1..end_idx] {
                let row = t.start(Pair("", "\n"), false, f)?;
                yaml_line(raw, &mut yaml_keys, t, inv, f)?;
                t.end(row, f)?;
            }
            t.end(block, f)?;
            idx = end_idx + 1;
            continue;
        }
        let raw = lines[idx];
        idx += 1;
        let line = raw.trim();
        let heading = md && line.starts_with('#') && line.trim_start_matches('#').starts_with(' ');
        if line.is_empty() || heading {
            if let Some(i) = para.take() {
                t.end(i, f)?;
            }
            if line.is_empty() {
                continue;
            }
            if let Some(i) = section.take() {
                t.end(i, f)?;
            }
            section = Some(t.start(Pair("", ""), false, f)?);
        }
        if para.is_none() {
            para = Some(t.start(Pair("", "\n"), false, f)?);
        }
        if md && (line.starts_with("~~~") || line.starts_with("```")) {
            let fence = if line.starts_with('~') { "~~~" } else { "```" };
            inv.payload(&line.as_bytes()[fence.len()..], f)?;
            while idx < lines.len() {
                let body = lines[idx];
                idx += 1;
                if body.trim().starts_with(fence) {
                    break;
                }
                inv.payload(body.as_bytes(), f)?;
            }
            t.leaf(
                if fence == "~~~" {
                    "~~~\nw\n~~~\n"
                } else {
                    "```\nw\n```\n"
                },
                f,
            )?;
            continue;
        }
        let (prefix, body) = if md {
            markdown_prefix(line)
        } else {
            ("", line)
        };
        let i = t.start(Pair(prefix, "\n"), false, f)?;
        if md {
            inline(body, t, inv, f)?;
        } else {
            prose(body, t, inv, f)?;
        }
        t.end(i, f)?;
    }
    if let Some(i) = para {
        t.end(i, f)?;
    }
    if let Some(i) = section {
        t.end(i, f)?;
    }
    Ok(())
}

fn markdown_prefix(line: &str) -> (&'static str, &str) {
    for marker in [
        "###### ", "##### ", "#### ", "### ", "## ", "# ", "> ", "- ", "+ ", "* ", "#. ", "#) ",
        ": ", "::: ", "| ",
    ] {
        if let Some(rest) = line.strip_prefix(marker) {
            return (marker, rest);
        }
    }
    let tail = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if tail.len() != line.len() {
        if let Some(rest) = tail.strip_prefix(". ") {
            return ("1. ", rest);
        }
        if let Some(rest) = tail.strip_prefix(") ") {
            return ("1) ", rest);
        }
    }
    ("", line)
}

pub(super) fn prose(s: &str, t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    if !s.trim().is_empty() {
        inv.payload(s.as_bytes(), f)?;
        if t.format == Format::Latex {
            t.leaf("w", f)?;
        } else {
            t.fixed("w", f)?;
        }
    }
    Ok(())
}

fn inline(mut s: &str, t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    if matches!(s, "---" | "***" | "___") {
        return t.leaf("---", f);
    }
    if s.contains('|') && s.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
        return t.leaf("--- | --- |", f);
    }
    while !s.is_empty() {
        let n = s
            .find(['*', '_', '[', '`', '~', '$', '|', '^', '!', '{'])
            .unwrap_or(s.len());
        prose(&s[..n], t, inv, f)?;
        s = &s[n..];
        if s.is_empty() {
            break;
        }
        if let Some(rest) = s.strip_prefix('|') {
            t.fixed(" | ", f)?;
            s = rest;
            continue;
        }
        let mut matched = false;
        for (left, right) in [
            ("![", "]"),
            ("^[", "]"),
            ("[^", "]"),
            ("[@", "]"),
            ("[", "]"),
            ("{", "}"),
            ("**", "**"),
            ("__", "__"),
            ("~~", "~~"),
            ("$$", "$$"),
            ("*", "*"),
            ("_", "_"),
            ("`", "`"),
            ("$", "$"),
            ("^", "^"),
            ("~", "~"),
        ] {
            let Some(rest) = s.strip_prefix(left) else {
                continue;
            };
            let (body, tail) = balanced(rest, left, right, f)?;
            let Some(mut tail) = tail else { continue };
            let mut closing = right;
            if right == "]" && tail.starts_with('(') {
                let (url, after) = balanced(&tail[1..], "(", ")", f)?;
                inv.payload(url.as_bytes(), f)?;
                tail = after.ok_or(Unsafe)?;
                closing = "](w)";
                if left == "^[" && tail.starts_with('^') {
                    closing = "](w)^";
                    tail = &tail[1..];
                }
            }
            let node = t.start(Pair(left, closing), false, f)?;
            if matches!(left, "`" | "{" | "![" | "$" | "$$") {
                prose(body, t, inv, f)?;
            } else {
                inline(body, t, inv, f)?;
            }
            t.end(node, f)?;
            s = tail;
            matched = true;
            break;
        }
        if !matched {
            if s.starts_with(['[', '{']) {
                return prose(s, t, inv, f);
            }
            s = &s[1..];
        }
    }
    Ok(())
}

pub(super) fn balanced<'a>(
    s: &'a str,
    left: &str,
    right: &str,
    f: &mut Fuel,
) -> Result<(&'a str, Option<&'a str>)> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        f.step(1)?;
        if s[i..].starts_with(right) {
            if depth == 0 {
                return Ok((&s[..i], Some(&s[i + right.len()..])));
            }
            depth -= 1;
        } else if left != right
            && (if right == "]" {
                c == '['
            } else {
                left.ends_with(c)
            })
        {
            depth += 1;
        }
    }
    Ok((s, None))
}

pub(super) fn known(name: &str, names: &'static str) -> Option<&'static str> {
    names
        .split_ascii_whitespace()
        .find(|n| n.eq_ignore_ascii_case(name))
}

fn known_exact(name: &str, names: &'static str) -> Option<&'static str> {
    names.split_ascii_whitespace().find(|n| *n == name)
}

const TAGS: &str = "html head body main article section aside header footer nav div span h1 h2 h3 h4 h5 h6 p a em i b strong s sub sup del ins mark small q cite tt samp var kbd pre code blockquote ol ul li dl dt dd figure figcaption details summary table caption colgroup thead tbody tfoot tr td th math mrow mstack mlongdiv mi mo mn mfrac msup svg";
const VOID: &str = "br hr img col wbr area embed param track";

fn tag_end(s: &str) -> Result<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
        } else if c == '>' {
            return Ok(i);
        }
    }
    Err(Unsafe)
}

fn attributes(mut s: &str, inv: &mut dyn Payload, f: &mut Fuel) -> Result<(bool, bool)> {
    let (mut rows, mut cols) = (false, false);
    loop {
        s = s.trim_start();
        if s.is_empty() || s == "/" {
            return Ok((rows, cols));
        }
        let n = s
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(s.len());
        if n == 0 {
            return Err(Unsafe);
        }
        let key = &s[..n];
        s = s[n..].trim_start();
        let Some(rest) = s.strip_prefix('=') else {
            continue;
        };
        s = rest.trim_start();
        let value;
        if let Some(q @ ('\'' | '"')) = s.chars().next() {
            (value, s) = s[1..].split_once(q).ok_or(Unsafe)?;
        } else {
            let n = s.find(char::is_whitespace).unwrap_or(s.len());
            (value, s) = s.split_at(n);
        }
        inv.payload(value.as_bytes(), f)?;
        rows |= key.eq_ignore_ascii_case("rowspan");
        cols |= key.eq_ignore_ascii_case("colspan");
    }
}

fn html(
    s: &mut &str,
    close: Option<&str>,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    while !s.is_empty() {
        let n = s.find('<').unwrap_or(s.len());
        prose(&s[..n], t, inv, f)?;
        *s = &s[n..];
        if s.is_empty() {
            break;
        }
        if s.starts_with("<!--") {
            let (comment, rest) = s.split_once("-->").ok_or(Unsafe)?;
            inv.payload(comment.as_bytes(), f)?;
            *s = rest;
            continue;
        }
        if let Some(content) = s.strip_prefix("<![CDATA[") {
            let (data, rest) = content.split_once("]]>").ok_or(Unsafe)?;
            prose(data, t, inv, f)?;
            *s = rest;
            continue;
        }
        let end = tag_end(s)?;
        let tag = s[1..end].trim();
        *s = &s[end + 1..];
        if tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            return if close.is_some_and(|c| c.eq_ignore_ascii_case(name)) {
                Ok(())
            } else {
                Err(Unsafe)
            };
        }
        let name = tag
            .split([' ', '\n', '\r', '\t', '/'])
            .next()
            .ok_or(Unsafe)?;
        let (rowspan, colspan) = attributes(&tag[name.len()..], inv, f)?;
        if ["script", "style", "title", "template"]
            .iter()
            .any(|x| name.eq_ignore_ascii_case(x))
        {
            if !tag.ends_with('/') {
                let needle = if name.eq_ignore_ascii_case("script") {
                    "</script>"
                } else if name.eq_ignore_ascii_case("style") {
                    "</style>"
                } else if name.eq_ignore_ascii_case("title") {
                    "</title>"
                } else {
                    "</template>"
                };
                let n = s
                    .as_bytes()
                    .windows(needle.len())
                    .position(|b| b.eq_ignore_ascii_case(needle.as_bytes()))
                    .ok_or(Unsafe)?;
                inv.payload(&s.as_bytes()[..n], f)?;
                *s = &s[n + needle.len()..];
            }
            continue;
        }
        if known(name, "meta link base input source").is_some() {
            continue;
        }
        if let Some(v) = known(name, VOID) {
            let token = match v {
                "br" => "<br/>",
                "hr" => "<hr/>",
                "col" => "<col/>",
                "img" => "<img/>",
                "area" => "<area/>",
                "embed" => "<embed/>",
                "param" => "<param/>",
                "track" => "<track/>",
                _ => "<wbr/>",
            };
            t.leaf(token, f)?;
            continue;
        }
        let tag_name = known(name, TAGS).unwrap_or("span");
        let attr = if rowspan && colspan {
            r#" rowspan="2" colspan="2""#
        } else if rowspan {
            " rowspan=\"2\""
        } else if colspan {
            " colspan=\"2\""
        } else if tag_name == "a" {
            " href=\"#w\""
        } else {
            ""
        };
        let i = t.start(Tag("", tag_name, attr), false, f)?;
        if !tag.ends_with('/') {
            html(s, Some(name), t, inv, f)?;
        }
        t.end(i, f)?;
    }
    if close.is_some() { Err(Unsafe) } else { Ok(()) }
}

pub(crate) fn xml_text(
    bytes: &[u8],
    format: Format,
    audit: &mut Audit<'_>,
    f: &mut Fuel,
) -> Result<()> {
    let doc = XmlDoc::parse(bytes, f)?;
    for node in doc.nodes() {
        match &node.kind {
            Kind::Element(e) => {
                for a in &e.attributes {
                    if format != Format::Html && crate::opc::syntax::attribute(format, e, a) {
                        audit.syntax(&a.value)?;
                    } else {
                        audit.field(&a.value, f)?;
                    }
                }
            }
            Kind::Text(v)
                if format == Format::Xlsx && crate::opc::syntax::formula_text(&doc, node, v) =>
            {
                audit.syntax(v)?
            }
            Kind::Text(v) | Kind::Cdata(v) => audit.text(v, f)?,
            _ => return Err(Unsafe),
        }
    }
    Ok(())
}

pub(crate) fn verify(
    bytes: &[u8],
    format: Format,
    audit: &mut Audit<'_>,
    f: &mut Fuel,
) -> Result<()> {
    let s = core::str::from_utf8(bytes).map_err(|_| Unsafe)?;
    match format {
        Format::Html => {
            let mut out = Output::new(f);
            write!(out, "<root>{s}</root>")?;
            xml_text(&out.finish(), format, audit, f)?;
        }
        Format::Json | Format::Markdown | Format::Latex | Format::Csv => {
            let mut check = Tree::new(format);
            build(bytes, &mut check, audit, f)?;
        }
        _ => {}
    }
    if format == Format::Plain {
        audit.field(s, f)
    } else {
        audit.syntax(s)
    }
}
