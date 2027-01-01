//! AST and text-format structural scanning for source inventory verification.

use weavon_core::{Context, FormatId, ReaderOptions};

use super::math::{
    canonicalize_tex, normalize_script_order, push_canonical_as_flat, push_flat_math_tokens,
    push_math_tex, push_tok,
};
use super::tokens::{BAG_TEXT, TokenBag, norm_text_key, punct_key};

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

#[cold]
#[inline(never)]
pub(super) fn encode_annotation(
    role: u8,
    author: &str,
    date: &str,
    text: &str,
    anchor: &str,
) -> String {
    let norm_t = norm_text_key(text);
    let norm_a = norm_text_key(anchor);
    let mut s = String::with_capacity(author.len() + date.len() + norm_t.len() + norm_a.len() + 5);
    s.push(role as char);
    s.push('\x1f');
    s.push_str(author);
    s.push('\x1f');
    s.push_str(date);
    s.push('\x1f');
    s.push_str(&norm_t);
    s.push('\x1f');
    s.push_str(&norm_a);
    s
}

#[cold]
#[inline(never)]
pub(super) fn set_annotation_anchor(encoded: &mut String, anchor: &str) {
    let norm_a = norm_text_key(anchor);
    if norm_a.is_empty() {
        return;
    }
    if let Some(pos) = encoded.rfind('\x1f') {
        encoded.truncate(pos + 1);
        encoded.push_str(&norm_a);
    }
}

#[cfg(feature = "format-office")]
pub(super) fn decode_annotation(encoded: &str) -> (u8, &str, &str, &str, &str) {
    let mut parts = encoded.split('\x1f');
    let role = parts
        .next()
        .and_then(|s| s.as_bytes().first().copied())
        .unwrap_or(0);
    let author = parts.next().unwrap_or("");
    let date = parts.next().unwrap_or("");
    let text = parts.next().unwrap_or("");
    let anchor = parts.next().unwrap_or("");
    (role, author, date, text, anchor)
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
    pub(super) punct_blocks: Vec<String>,
    pub(super) meta: MetaSlots,
    pub(super) links: Vec<String>,
    pub(super) image_count: usize,
    pub(super) math_count: usize,
    pub(super) math_exprs: Vec<String>,
    pub(super) flat_math: Vec<String>,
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
        let open_delim = if i > 0 && b[i - 1] == b'<' {
            b'>'
        } else if i > 0 && matches!(b[i - 1], b'"' | b'\'') {
            b[i - 1]
        } else if i >= 2 && b[i - 2] == b']' && b[i - 1] == b'(' {
            b')'
        } else {
            0
        };
        let mut end = i + prefix_len;
        let mut parens = 0usize;
        let mut closed_delim = false;
        while end < b.len() {
            let c = b[end];
            if open_delim != 0 && open_delim != b')' {
                if c == open_delim {
                    closed_delim = true;
                    break;
                }
                if c.is_ascii_whitespace() || c == b'<' || c == b'>' {
                    break;
                }
                end += 1;
                continue;
            }
            if c.is_ascii_whitespace()
                || matches!(c, b'<' | b'>' | b'"' | b'[' | b']' | b'{' | b'}' | b'`')
            {
                break;
            }
            if c == b'(' {
                parens += 1;
            } else if c == b')' {
                if parens == 0 {
                    closed_delim = open_delim == b')';
                    break;
                }
                parens -= 1;
            }
            end += 1;
        }
        if !closed_delim {
            while end > i + prefix_len
                && matches!(b[end - 1], b'.' | b',' | b';' | b':' | b'!' | b'?')
            {
                end -= 1;
            }
        }
        if end > i + prefix_len {
            out.push(s[i..end].to_owned());
        }
        i = (end + usize::from(closed_delim)).max(i + 1);
    }
}

#[cold]
#[inline(never)]
pub(super) fn push_punct_block(text: &str, out: &mut Vec<String>) {
    let trimmed = text.trim();
    if !trimmed.is_empty() && TokenBag::build(trimmed, BAG_TEXT).is_empty() {
        let key = punct_key(trimmed);
        if !key.is_empty() {
            out.push(key);
        }
    }
}

#[cold]
#[inline(never)]
pub(super) fn extract_plain_punct_blocks(s: &str, out: &mut Vec<String>) {
    let mut block = String::new();
    for line in s.lines() {
        if line.trim().is_empty() {
            push_punct_block(&block, out);
            block.clear();
        } else {
            if !block.is_empty() {
                block.push(' ');
            }
            block.push_str(line);
        }
    }
    push_punct_block(&block, out);
}

#[cold]
#[inline(never)]
pub(super) fn scan_plain_output(s: &str) -> TextScan {
    let mut links = Vec::new();
    extract_plain_urls(s, &mut links);
    let mut punct_blocks = Vec::new();
    extract_plain_punct_blocks(s, &mut punct_blocks);
    let mut flat_math = Vec::new();
    push_flat_math_tokens(s, &mut flat_math);
    normalize_script_order(&mut flat_math, true);
    TextScan {
        body_text: s.to_owned(),
        punct_blocks,
        links,
        image_count: count_any(
            s,
            "![\0<img\0\\includegraphics\0.. image::\0.. figure::\0#image(\0image:",
        ),
        table_count: count_any(s, "<table\0\\begin{tabular}\0\\begin{longtable}\0#table("),
        math_count: count_any(s, "\\(\0\\[\0\\begin{equation\0.. math::\0:math:"),
        flat_math,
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
pub(super) fn append_range_text(ranges: &mut [String], text: &str) {
    if text.is_empty() {
        return;
    }
    for entry in ranges {
        entry.push_str(text);
        entry.push(' ');
    }
}

#[cold]
#[inline(never)]
pub(super) fn pop_range_entry(ranges: &mut Vec<String>, id: &str) -> Option<String> {
    let pos = ranges.iter().rposition(|entry| {
        entry
            .split_once('\x1e')
            .is_some_and(|(eid, _)| eid == id || id.is_empty())
    })?;
    Some(ranges.remove(pos))
}

struct AstCtx {
    pdf_math: bool,
    record_flat: bool,
    is_output: bool,
    open_comments: Vec<String>,
    in_comment_body: usize,
}

impl AstCtx {
    fn push_anchor_text(&mut self, text: &str) {
        if self.in_comment_body == 0 {
            append_range_text(&mut self.open_comments, text);
        }
    }

    fn close_comment(&mut self, id: &str, annotations: &mut [String]) {
        if let Some(entry) = pop_range_entry(&mut self.open_comments, id)
            && let Some((_, rest)) = entry.split_once('\x1e')
            && let Some((idx_str, anchor)) = rest.split_once('\x1e')
            && let Some(idx) = weavon_data::parse_usize(idx_str)
            && let Some(slot) = annotations.get_mut(idx)
        {
            set_annotation_anchor(slot, anchor);
        }
    }
}

fn attr_meta(attr: &weavon_ast::Attr) -> (Option<u8>, bool, bool, &str, &str, &str) {
    let mut role = None;
    let mut is_math = false;
    let mut is_comment_end = false;
    let class_list: &[weavon_ast::Text] = &attr.classes;
    for cls in class_list {
        match cls.as_str() {
            "insertion" => role = Some(ANN_INS),
            "deletion" => role = Some(ANN_DEL),
            "comment-start" => role = Some(ANN_COMMENT),
            "comment-end" => is_comment_end = true,
            "math" => is_math = true,
            _ => {}
        }
    }
    let mut author = "";
    let mut date = "";
    let mut cid = attr.id.as_str();
    let pairs: &[(weavon_ast::Text, weavon_ast::Text)] = &attr.attributes;
    for (k, v) in pairs {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            continue;
        }
        match k.as_str() {
            "author" | "data-author" if author.is_empty() => author = trimmed,
            "date" | "data-date" if date.is_empty() => date = trimmed,
            "comment-id" | "data-comment-id" => cid = trimmed,
            _ => {}
        }
    }
    (role, is_math, is_comment_end, author, date, cid)
}

#[cold]
#[inline(never)]
fn scan_ast_inlines(inlines: &[weavon_ast::Inline], scan: &mut TextScan, st: &mut AstCtx) {
    use weavon_ast::Inline;
    for (idx, inline) in inlines.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|i| inlines.get(i));
        match inline {
            Inline::Str(s) => {
                scan.body_text.push_str(s);
                scan.body_text.push(' ');
                st.push_anchor_text(s);
                if st.record_flat {
                    push_flat_math_tokens(s, &mut scan.flat_math);
                }
            }
            Inline::Code(c) => {
                scan.body_text.push_str(&c.1);
                scan.body_text.push(' ');
                st.push_anchor_text(&c.1);
                if st.record_flat {
                    push_flat_math_tokens(&c.1, &mut scan.flat_math);
                }
            }
            Inline::Math(_, tex) => {
                let canon = canonicalize_tex(tex);
                if st.pdf_math {
                    push_canonical_as_flat(&canon, &mut scan.flat_math);
                } else {
                    scan.math_count += 1;
                    push_math_tex(st.is_output, canon, &mut scan.math_exprs);
                }
            }
            Inline::Link(b) => {
                let fn_ref = st.record_flat && b.2.url.starts_with("#fn");
                let prev_flat = st.record_flat;
                if fn_ref {
                    st.record_flat = false;
                }
                scan_ast_inlines(&b.1, scan, st);
                st.record_flat = prev_flat;
                if !b.2.url.is_empty() {
                    scan.links.push(b.2.url.to_string());
                }
            }
            Inline::Image(b) => {
                scan.image_count += 1;
                scan_ast_inlines(&b.1, scan, st);
            }
            Inline::Span(b) => {
                let (role, is_math, is_comment_end, author, date, cid) = attr_meta(&b.0);
                if is_comment_end {
                    st.close_comment(cid, &mut scan.annotations);
                }
                let before_text = scan.body_text.len();
                let before_math = scan.math_count;
                if role == Some(ANN_COMMENT) {
                    st.in_comment_body += 1;
                }
                scan_ast_inlines(&b.1, scan, st);
                if role == Some(ANN_COMMENT) {
                    st.in_comment_body -= 1;
                }
                let inner = scan.body_text[before_text..].trim().to_owned();
                if let Some(role) = role {
                    let ann_idx = scan.annotations.len();
                    scan.annotations
                        .push(encode_annotation(role, author, date, &inner, ""));
                    if role == ANN_COMMENT {
                        let mut entry = String::new();
                        entry.push_str(cid);
                        entry.push('\x1e');
                        weavon_data::push_usize(&mut entry, ann_idx);
                        entry.push('\x1e');
                        st.open_comments.push(entry);
                    }
                }
                if is_math && scan.math_count == before_math {
                    scan.math_count += 1;
                    push_math_tex(st.is_output, canonicalize_tex(&inner), &mut scan.math_exprs);
                }
            }
            Inline::Superscript(xs) => {
                if st.record_flat && !is_ordinal_inlines(xs) && prev_allows_math_sup(prev) {
                    push_tok(&mut scan.flat_math, "B#^{");
                    scan_ast_inlines(xs, scan, st);
                    push_tok(&mut scan.flat_math, "B#}");
                } else {
                    let prev_flat = st.record_flat;
                    if st.record_flat {
                        st.record_flat = false;
                    }
                    scan_ast_inlines(xs, scan, st);
                    st.record_flat = prev_flat;
                }
            }
            Inline::Subscript(xs) => {
                if st.record_flat {
                    push_tok(&mut scan.flat_math, "B#_{");
                    scan_ast_inlines(xs, scan, st);
                    push_tok(&mut scan.flat_math, "B#}");
                } else {
                    scan_ast_inlines(xs, scan, st);
                }
            }
            Inline::Emph(xs)
            | Inline::Underline(xs)
            | Inline::Strong(xs)
            | Inline::Strikeout(xs)
            | Inline::SmallCaps(xs)
            | Inline::Quoted(_, xs) => scan_ast_inlines(xs, scan, st),
            Inline::Cite(b) => scan_ast_inlines(&b.1, scan, st),
            Inline::Note(bs) => scan_ast_blocks(bs, scan, st),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak | Inline::RawInline(..) => {}
        }
    }
}

#[cold]
#[inline(never)]
fn scan_ast_rows(rows: &[weavon_ast::Row], scan: &mut TextScan, st: &mut AstCtx) {
    for row in rows {
        for cell in &row.cells {
            scan_ast_blocks(&cell.content, scan, st);
        }
    }
}

#[cold]
#[inline(never)]
fn scan_ast_blocks(blocks: &[weavon_ast::Block], scan: &mut TextScan, st: &mut AstCtx) {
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
            Block::Plain(xs) | Block::Para(xs) => scan_ast_inlines(xs, scan, st),
            Block::Header(b) => scan_ast_inlines(&b.2, scan, st),
            Block::LineBlock(lines) => {
                for l in lines {
                    scan_ast_inlines(l, scan, st);
                }
            }
            Block::CodeBlock(cb) => {
                scan.body_text.push_str(&cb.1);
                scan.body_text.push(' ');
                st.push_anchor_text(&cb.1);
                if st.record_flat {
                    push_flat_math_tokens(&cb.1, &mut scan.flat_math);
                }
            }
            Block::BlockQuote(bs) => scan_ast_blocks(bs, scan, st),
            Block::Div(b) => {
                let (role, is_math, _, author, date, _) = attr_meta(&b.0);
                let before_text = scan.body_text.len();
                let before_math = scan.math_count;
                scan_ast_blocks(&b.1, scan, st);
                let inner = scan.body_text[before_text..].trim().to_owned();
                if let Some(role) = role {
                    scan.annotations
                        .push(encode_annotation(role, author, date, &inner, ""));
                }
                if is_math && scan.math_count == before_math {
                    scan.math_count += 1;
                    push_math_tex(st.is_output, canonicalize_tex(&inner), &mut scan.math_exprs);
                }
            }
            Block::BulletList(items) => {
                for item in items {
                    scan_ast_blocks(item, scan, st);
                }
            }
            Block::OrderedList(b) => {
                for item in &b.1 {
                    scan_ast_blocks(item, scan, st);
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    scan_ast_inlines(term, scan, st);
                    for def in defs {
                        scan_ast_blocks(def, scan, st);
                    }
                }
            }
            Block::Figure(b) => {
                scan_ast_blocks(&b.1.long, scan, st);
                scan_ast_blocks(&b.2, scan, st);
            }
            Block::Table(t) => {
                scan.table_count += 1;
                scan_ast_blocks(&t.caption.long, scan, st);
                scan_ast_rows(&t.head.rows, scan, st);
                for body in &t.bodies {
                    scan_ast_rows(&body.head, scan, st);
                    scan_ast_rows(&body.body, scan, st);
                }
                scan_ast_rows(&t.foot.rows, scan, st);
            }
            Block::RawBlock(..) | Block::HorizontalRule => {}
        }
        if leaf {
            push_punct_block(&scan.body_text[start..], &mut scan.punct_blocks);
        }
        scan.body_text.push(' ');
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
            let mut st = AstCtx {
                pdf_math: false,
                record_flat: false,
                is_output: false,
                open_comments: Vec::new(),
                in_comment_body: 0,
            };
            scan_ast_blocks(bs, &mut tmp, &mut st);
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
    record_flat: bool,
    is_output: bool,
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
    let mut st = AstCtx {
        pdf_math,
        record_flat: pdf_math || record_flat,
        is_output,
        open_comments: Vec::new(),
        in_comment_body: 0,
    };
    scan_ast_blocks(&doc.blocks, &mut scan, &mut st);
    if st.record_flat {
        normalize_script_order(&mut scan.flat_math, true);
    }
    scan
}

fn is_ordinal_inlines(xs: &[weavon_ast::Inline]) -> bool {
    let [weavon_ast::Inline::Str(s)] = xs else {
        return false;
    };
    let t = s.trim();
    t.len() == 2
        && (t.eq_ignore_ascii_case("st")
            || t.eq_ignore_ascii_case("nd")
            || t.eq_ignore_ascii_case("rd")
            || t.eq_ignore_ascii_case("th"))
}

fn prev_allows_math_sup(prev: Option<&weavon_ast::Inline>) -> bool {
    use weavon_ast::Inline;
    match prev {
        Some(Inline::Emph(_) | Inline::Math(..) | Inline::Subscript(_)) => true,
        Some(Inline::Str(s)) => {
            let t = s.trim_end();
            let Some(last) = t.chars().next_back() else {
                return false;
            };
            last.is_alphanumeric()
                || matches!(
                    last,
                    ')' | ']' | '|' | '}' | '∑' | '∏' | '∫' | '∮' | '⋃' | '⋂'
                )
        }
        _ => false,
    }
}

#[cold]
#[inline(never)]
pub(super) fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cold]
#[inline(never)]
pub(super) fn count_bytes(mut hay: &[u8], needle: &[u8]) -> usize {
    let mut count = 0;
    while let Some(pos) = find_bytes(hay, needle) {
        count += 1;
        hay = &hay[pos + needle.len()..];
    }
    count
}

#[cold]
#[inline(never)]
pub(super) fn extract_pdf_uris(bytes: &[u8], out: &mut Vec<String>) {
    let mut i = 0;
    while let Some(rel) = find_bytes(&bytes[i..], b"/URI") {
        let mut p = i + rel + 4;
        while p < bytes.len() && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        if bytes.get(p) == Some(&b'(') {
            p += 1;
            let mut uri = Vec::new();
            let mut depth = 1usize;
            while p < bytes.len() && depth > 0 {
                let c = bytes[p];
                if c == b'\\' && p + 1 < bytes.len() {
                    uri.push(bytes[p + 1]);
                    p += 2;
                    continue;
                }
                depth = match c {
                    b'(' => depth + 1,
                    b')' => depth - 1,
                    _ => depth,
                };
                if depth > 0 {
                    uri.push(c);
                }
                p += 1;
            }
            if let Ok(s) = String::from_utf8(uri)
                && !s.is_empty()
            {
                out.push(s);
            }
        }
        i = p.max(i + rel + 4);
    }
}
