//! AST and text-format structural scanning for source inventory verification.

use weavon_core::{Context, FormatId, ReaderOptions};

use super::super::xml_ns::lookup_packed_char;
use super::tokens::{BAG_TEXT, TokenBag};

pub(super) const META_TITLE: u8 = 0;
pub(super) const META_SUBTITLE: u8 = 1;
pub(super) const META_AUTHOR: u8 = 2;
pub(super) const META_DATE: u8 = 3;
pub(super) const META_ABSTRACT: u8 = 4;
pub(super) const META_KEYWORDS: u8 = 5;
pub(super) const META_COUNT: u8 = 6;
pub(super) const META_ALL: u8 = (1 << META_COUNT) - 1;
pub(super) const META_ALT_BIT: u8 = 0x80;

pub(super) const ANN_INS: u8 = b'0';
pub(super) const ANN_DEL: u8 = b'1';
pub(super) const ANN_COMMENT: u8 = b'2';

/// Encodes `(role, author, date)` into a compact `String` so annotation lists
/// reuse `Vec<String>` without a separate monomorphization.
#[cold]
#[inline(never)]
pub(super) fn encode_annotation(role: u8, author: &str, date: &str) -> String {
    let mut s = String::with_capacity(author.len() + date.len() + 3);
    s.push(role as char);
    s.push('\x1f');
    s.push_str(author);
    s.push('\x1f');
    s.push_str(date);
    s
}

#[cfg(feature = "format-office")]
pub(super) fn decode_annotation(encoded: &str) -> (u8, &str, &str) {
    let mut parts = encoded.split('\x1f');
    let role = parts
        .next()
        .and_then(|s| s.as_bytes().first().copied())
        .unwrap_or(0);
    let author = parts.next().unwrap_or("");
    let date = parts.next().unwrap_or("");
    (role, author, date)
}

fn slot_tag(slot: u8) -> u8 {
    if slot & META_ALT_BIT != 0 {
        b'A' + (slot & 0x7f)
    } else {
        b'0' + slot
    }
}

/// Tagged metadata slots stored in `Vec<String>` (1-byte tag prefix + text)
/// to avoid per-struct fixed arrays and extra `Vec` monomorphizations.
#[derive(Default)]
pub(super) struct MetaSlots(Vec<String>);

impl MetaSlots {
    #[cold]
    #[inline(never)]
    pub(super) fn push(&mut self, slot: u8, text: &str, pad: bool) {
        if text.is_empty() {
            return;
        }
        let tag = slot_tag(slot);
        if let Some(existing) = self
            .0
            .iter_mut()
            .find(|s| s.as_bytes().first() == Some(&tag))
        {
            if pad {
                existing.push(' ');
            }
            existing.push_str(text);
        } else {
            let mut entry = String::with_capacity(text.len() + 1);
            entry.push(tag as char);
            entry.push_str(text);
            self.0.push(entry);
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn get(&self, slot: u8) -> &str {
        let tag = slot_tag(slot);
        self.0
            .iter()
            .find(|s| s.as_bytes().first() == Some(&tag))
            .map_or("", |s| &s[1..])
    }

    #[cfg(any(feature = "format-office", feature = "format-html"))]
    #[cold]
    #[inline(never)]
    pub(super) fn extend_from(&mut self, other: &Self) {
        for entry in &other.0 {
            if let Some(&tag) = entry.as_bytes().first() {
                let slot = if tag >= b'A' {
                    (tag - b'A') | META_ALT_BIT
                } else {
                    tag - b'0'
                };
                self.push(slot, &entry[1..], true);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct TextScan {
    pub(super) body_text: String,
    pub(super) fallback_punct: String,
    pub(super) meta: MetaSlots,
    pub(super) links: Vec<String>,
    pub(super) image_count: usize,
    pub(super) math_count: usize,
    pub(super) math_text: String,
    pub(super) table_count: usize,
    pub(super) annotations: Vec<String>,
}

pub(super) fn is_html_format(fmt: Option<FormatId>) -> bool {
    matches!(
        fmt,
        Some(
            FormatId::Html
                | FormatId::Html4
                | FormatId::Html5
                | FormatId::Xml
                | FormatId::Revealjs
                | FormatId::Slidy
                | FormatId::Slideous
                | FormatId::S5
                | FormatId::Dzslides
                | FormatId::Chunkedhtml
                | FormatId::Epub
                | FormatId::Epub2
                | FormatId::Epub3
        )
    )
}

pub(super) fn parsed_meta_roles(fmt: Option<FormatId>) -> u8 {
    match fmt {
        Some(
            FormatId::Markdown
            | FormatId::MarkdownStrict
            | FormatId::MarkdownPhpextra
            | FormatId::MarkdownMmd
            | FormatId::Commonmark
            | FormatId::CommonmarkX
            | FormatId::Gfm
            | FormatId::Json
            | FormatId::Native,
        ) => META_ALL,
        Some(FormatId::Latex | FormatId::Beamer | FormatId::Org) => {
            (1 << META_TITLE) | (1 << META_AUTHOR) | (1 << META_DATE) | (1 << META_ABSTRACT)
        }
        Some(FormatId::Typst) => (1 << META_TITLE) | (1 << META_KEYWORDS),
        _ => 0,
    }
}

#[cold]
#[inline(never)]
pub(super) fn push_math_operands(tex: &str, out: &mut String) {
    let b = tex.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 1;
            if b[i].is_ascii_alphabetic() {
                let start = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let cmd = &tex[start..i];
                if matches!(cmd, "begin" | "end") && b.get(i) == Some(&b'{') {
                    while i < b.len() && b[i] != b'}' {
                        i += 1;
                    }
                    if i < b.len() {
                        i += 1;
                    }
                } else if let Some(sym) = lookup_packed_char(
                    "times×\0div÷\0pm±\0le≤\0leq≤\0ge≥\0geq≥\0ne≠\0neq≠\0approx≈\0infty∞\0minus-",
                    cmd,
                    false,
                ) {
                    out.push(' ');
                    out.push(sym);
                }
                out.push(' ');
            } else {
                let esc = b[i] as char;
                if !matches!(esc, '(' | ')' | '[' | ']' | ',' | ';' | ':' | '!' | ' ') {
                    out.push(esc);
                }
                out.push(' ');
                i += 1;
            }
        } else {
            let ch = tex[i..].chars().next().unwrap_or(' ');
            out.push(if matches!(ch, '{' | '}' | '&') {
                ' '
            } else {
                ch
            });
            i += ch.len_utf8();
        }
    }
    out.push(' ');
}

#[cold]
#[inline(never)]
fn count_any(hay: &str, needles: &str) -> usize {
    let mut count = 0;
    for needle in needles.split('\0') {
        let mut rest = hay;
        while let Some(pos) = rest.find(needle) {
            count += 1;
            rest = &rest[pos + needle.len()..];
        }
    }
    count
}

fn is_url_boundary(b: u8) -> bool {
    !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/'))
}

#[cold]
#[inline(never)]
fn extract_plain_urls(s: &str, out: &mut Vec<String>) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if i > 0 && !is_url_boundary(b[i - 1]) {
            i += 1;
            continue;
        }
        let scheme_len = if b[i].is_ascii_alphabetic() {
            let mut j = i + 1;
            while j < b.len()
                && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'+' | b'-' | b'.'))
            {
                j += 1;
            }
            if b.get(j..j + 3) == Some(b"://") {
                Some(j - i + 3)
            } else if b.get(j) == Some(&b':')
                && (s[i..j].eq_ignore_ascii_case("mailto") || s[i..j].eq_ignore_ascii_case("tel"))
            {
                Some(j - i + 1)
            } else {
                None
            }
        } else {
            None
        };
        let Some(prefix_len) = scheme_len else {
            i += 1;
            continue;
        };
        let mut end = i + prefix_len;
        let mut parens = 0usize;
        while end < b.len() {
            let c = b[end];
            if c.is_ascii_whitespace()
                || matches!(
                    c,
                    b'<' | b'>' | b'"' | b'\'' | b'[' | b']' | b'{' | b'}' | b'`'
                )
            {
                break;
            }
            if c == b'(' {
                parens += 1;
            } else if c == b')' {
                if parens == 0 {
                    break;
                }
                parens -= 1;
            }
            end += 1;
        }
        while end > i + prefix_len && matches!(b[end - 1], b'.' | b',' | b';' | b':' | b'!' | b'?')
        {
            end -= 1;
        }
        if end > i + prefix_len {
            out.push(s[i..end].to_owned());
        }
        i = end.max(i + 1);
    }
}

#[cold]
#[inline(never)]
pub(super) fn scan_plain_output(s: &str) -> TextScan {
    let mut links = Vec::new();
    extract_plain_urls(s, &mut links);
    TextScan {
        body_text: s.to_owned(),
        links,
        image_count: count_any(
            s,
            "![\0<img\0\\includegraphics\0.. image::\0.. figure::\0#image(\0image:",
        ),
        table_count: count_any(s, "<table\0\\begin{tabular}\0\\begin{longtable}\0#table("),
        math_count: count_any(s, "\\(\0\\[\0\\begin{equation\0.. math::\0:math:"),
        ..TextScan::default()
    }
}

#[cold]
#[inline(never)]
pub(super) fn parse_text_doc(
    format: &str,
    text: &str,
    context: &Context,
) -> Option<weavon_ast::Pandoc> {
    let spec = crate::formats::format_spec_with_mode(format, weavon_core::CompatMode::Native);
    let reader = crate::formats::text_reader(&spec.name)?;
    let mut opts = ReaderOptions::default();
    opts.extensions = spec
        .extensions_with_mode(weavon_core::CompatMode::Native)
        .ok()?;
    opts.native_features = true;
    let mut scratch = Context::pure();
    scratch.limits = context.limits;
    let sources = weavon_core::Sources(vec![weavon_core::Source {
        name: weavon_ast::Text::default(),
        text: weavon_core::shared::text_from(text),
    }]);
    reader.read(&sources, &opts, &mut scratch).ok()
}

#[cold]
#[inline(never)]
fn scan_ast_attr(attr: &weavon_ast::Attr, scan: &mut TextScan) -> bool {
    let mut role = None;
    let mut is_math = false;
    let class_list: &[weavon_ast::Text] = &attr.classes;
    for cls in class_list {
        match cls.as_str() {
            "insertion" => role = Some(ANN_INS),
            "deletion" => role = Some(ANN_DEL),
            "comment-start" => role = Some(ANN_COMMENT),
            "math" => is_math = true,
            _ => {}
        }
    }
    if let Some(role) = role {
        let mut author = "";
        let mut date = "";
        let pairs: &[(weavon_ast::Text, weavon_ast::Text)] = &attr.attributes;
        for (k, v) in pairs {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                continue;
            }
            match k.as_str() {
                "author" | "data-author" if author.is_empty() => author = trimmed,
                "date" | "data-date" if date.is_empty() => date = trimmed,
                _ => {}
            }
        }
        scan.annotations.push(encode_annotation(role, author, date));
    }
    is_math
}

#[cold]
#[inline(never)]
fn scan_ast_inlines(inlines: &[weavon_ast::Inline], scan: &mut TextScan, pdf_math: bool) {
    use weavon_ast::Inline;
    for (idx, inline) in inlines.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|i| inlines.get(i));
        match inline {
            Inline::Str(s) => {
                scan.body_text.push_str(s);
                scan.body_text.push(' ');
                if pdf_math {
                    scan.math_text.push_str(s);
                }
            }
            Inline::Code(c) => {
                if scan_ast_attr(&c.0, scan) {
                    scan.math_count += 1;
                }
                scan.body_text.push_str(&c.1);
                scan.body_text.push(' ');
                if pdf_math {
                    scan.math_text.push_str(&c.1);
                }
            }
            Inline::Math(_, tex) => {
                scan.math_count += 1;
                push_math_operands(tex, &mut scan.math_text);
            }
            Inline::Link(b) => {
                let fn_ref = pdf_math && b.2.url.starts_with("#fn");
                scan_ast_inlines(&b.1, scan, pdf_math && !fn_ref);
                if !b.2.url.is_empty() {
                    scan.links.push(b.2.url.to_string());
                }
            }
            Inline::Image(b) => {
                scan.image_count += 1;
                scan_ast_inlines(&b.1, scan, pdf_math);
            }
            Inline::Span(b) => {
                let is_math = scan_ast_attr(&b.0, scan);
                let before = scan.math_count;
                scan_ast_inlines(&b.1, scan, pdf_math);
                if is_math && scan.math_count == before {
                    scan.math_count += 1;
                }
            }
            Inline::Superscript(xs) => {
                if pdf_math {
                    let start = scan.math_text.len();
                    scan_ast_inlines(xs, scan, true);
                    let sep = if !is_ordinal_script(&scan.math_text[start..])
                        && prev_allows_math_sup(prev)
                    {
                        " ^ "
                    } else {
                        " "
                    };
                    scan.math_text.insert_str(start, sep);
                    scan.math_text.push(' ');
                } else {
                    scan_ast_inlines(xs, scan, false);
                }
            }
            Inline::Subscript(xs) => {
                if pdf_math {
                    scan.math_text.push_str(" _ ");
                    scan_ast_inlines(xs, scan, true);
                    scan.math_text.push(' ');
                } else {
                    scan_ast_inlines(xs, scan, false);
                }
            }
            Inline::Emph(xs)
            | Inline::Underline(xs)
            | Inline::Strong(xs)
            | Inline::Strikeout(xs)
            | Inline::SmallCaps(xs)
            | Inline::Quoted(_, xs) => scan_ast_inlines(xs, scan, pdf_math),
            Inline::Cite(b) => scan_ast_inlines(&b.1, scan, pdf_math),
            Inline::Note(bs) => scan_ast_blocks(bs, scan, pdf_math),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                if pdf_math {
                    scan.math_text.push(' ');
                }
            }
            Inline::RawInline(..) => {}
        }
    }
}

#[cold]
#[inline(never)]
fn scan_ast_rows(rows: &[weavon_ast::Row], scan: &mut TextScan, pdf_math: bool) {
    for row in rows {
        for cell in &row.cells {
            scan_ast_blocks(&cell.content, scan, pdf_math);
        }
    }
}

#[cold]
#[inline(never)]
fn record_punct_only_block(scan: &mut TextScan, start: usize) {
    let slice = scan.body_text[start..].trim();
    if !slice.is_empty() && TokenBag::build(slice, BAG_TEXT).is_empty() {
        scan.fallback_punct.push_str(slice);
        scan.fallback_punct.push(' ');
    }
}

#[cold]
#[inline(never)]
fn scan_ast_blocks(blocks: &[weavon_ast::Block], scan: &mut TextScan, pdf_math: bool) {
    use weavon_ast::Block;
    for block in blocks {
        let start = scan.body_text.len();
        let leaf = matches!(
            block,
            Block::Plain(_)
                | Block::Para(_)
                | Block::Header(_)
                | Block::LineBlock(_)
                | Block::CodeBlock(_)
        );
        match block {
            Block::Plain(xs) | Block::Para(xs) => scan_ast_inlines(xs, scan, pdf_math),
            Block::Header(b) => {
                let is_math = scan_ast_attr(&b.1, scan);
                let before = scan.math_count;
                scan_ast_inlines(&b.2, scan, pdf_math);
                if is_math && scan.math_count == before {
                    scan.math_count += 1;
                }
            }
            Block::LineBlock(lines) => {
                for l in lines {
                    scan_ast_inlines(l, scan, pdf_math);
                    if pdf_math {
                        scan.math_text.push(' ');
                    }
                }
            }
            Block::CodeBlock(cb) => {
                if scan_ast_attr(&cb.0, scan) {
                    scan.math_count += 1;
                }
                scan.body_text.push_str(&cb.1);
                scan.body_text.push(' ');
                if pdf_math {
                    scan.math_text.push_str(&cb.1);
                }
            }
            Block::BlockQuote(bs) => scan_ast_blocks(bs, scan, pdf_math),
            Block::Div(b) => {
                let is_math = scan_ast_attr(&b.0, scan);
                let before = scan.math_count;
                scan_ast_blocks(&b.1, scan, pdf_math);
                if is_math && scan.math_count == before {
                    scan.math_count += 1;
                }
            }
            Block::BulletList(items) => {
                for item in items {
                    scan_ast_blocks(item, scan, pdf_math);
                }
            }
            Block::OrderedList(b) => {
                for item in &b.1 {
                    scan_ast_blocks(item, scan, pdf_math);
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    scan_ast_inlines(term, scan, pdf_math);
                    if pdf_math {
                        scan.math_text.push(' ');
                    }
                    for def in defs {
                        scan_ast_blocks(def, scan, pdf_math);
                    }
                }
            }
            Block::Figure(b) => {
                let is_math = scan_ast_attr(&b.0, scan);
                let before = scan.math_count;
                scan_ast_blocks(&b.1.long, scan, pdf_math);
                scan_ast_blocks(&b.2, scan, pdf_math);
                if is_math && scan.math_count == before {
                    scan.math_count += 1;
                }
            }
            Block::Table(t) => {
                scan.table_count += 1;
                scan_ast_blocks(&t.caption.long, scan, pdf_math);
                scan_ast_rows(&t.head.rows, scan, pdf_math);
                for body in &t.bodies {
                    scan_ast_rows(&body.head, scan, pdf_math);
                    scan_ast_rows(&body.body, scan, pdf_math);
                }
                scan_ast_rows(&t.foot.rows, scan, pdf_math);
            }
            Block::RawBlock(..) | Block::HorizontalRule => {}
        }
        if leaf {
            record_punct_only_block(scan, start);
        }
        scan.body_text.push(' ');
        if pdf_math {
            scan.math_text.push(' ');
        }
    }
}

#[cold]
#[inline(never)]
fn push_meta_text(v: &weavon_ast::MetaValue, out: &mut String) {
    use weavon_ast::MetaValue;
    match v {
        MetaValue::MetaList(xs) => {
            for x in xs {
                push_meta_text(x, out);
                out.push(' ');
            }
        }
        MetaValue::MetaMap(m) => {
            for x in m.values() {
                push_meta_text(x, out);
                out.push(' ');
            }
        }
        MetaValue::MetaBlocks(bs) => {
            let mut tmp = TextScan::default();
            scan_ast_blocks(bs, &mut tmp, false);
            out.push_str(&tmp.body_text);
            out.push(' ');
        }
        _ => {
            out.push_str(&weavon_core::shared::stringify_meta(v));
            out.push(' ');
        }
    }
}

#[cold]
#[inline(never)]
pub(super) fn scan_pandoc_doc(
    doc: &weavon_ast::Pandoc,
    include_meta: bool,
    pdf_math: bool,
) -> TextScan {
    let mut scan = TextScan::default();
    if include_meta {
        for (idx, key) in "title\0subtitle\0author\0date\0abstract\0keywords"
            .split('\0')
            .enumerate()
        {
            if let Some(v) = doc.meta.0.get(key) {
                let mut buf = String::new();
                push_meta_text(v, &mut buf);
                scan.meta.push(idx as u8, &buf, true);
            }
        }
    }
    scan_ast_blocks(&doc.blocks, &mut scan, pdf_math);
    scan
}

fn is_ordinal_script(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "st" | "nd" | "rd" | "th"
    )
}

fn prev_allows_math_sup(prev: Option<&weavon_ast::Inline>) -> bool {
    use weavon_ast::Inline;
    match prev {
        Some(Inline::Emph(_) | Inline::Math(..)) => true,
        Some(Inline::Str(s)) => {
            let t = s.trim_end();
            let Some(last) = t.chars().next_back() else {
                return false;
            };
            if matches!(last, ')' | '|' | '}') || last.is_ascii_digit() {
                return true;
            }
            last.is_alphabetic() && t.chars().rev().take_while(|c| c.is_alphabetic()).count() <= 4
        }
        _ => false,
    }
}
