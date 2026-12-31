//! AST and text-format structural scanning for source inventory verification.

use weavon_core::{Context, FormatId, ReaderOptions};

#[derive(Default)]
pub(super) struct TextScan {
    pub(super) body_text: String,
    pub(super) meta_text: String,
    pub(super) links: Vec<String>,
    pub(super) image_count: usize,
    pub(super) math_count: usize,
    pub(super) math_text: String,
    pub(super) table_count: usize,
    pub(super) tracked_change_markers: usize,
    pub(super) comment_markers: usize,
    pub(super) attr_values: Vec<String>,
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

#[cold]
#[inline(never)]
fn push_math_operands(tex: &str, out: &mut String) {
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
                if matches!(&tex[start..i], "begin" | "end") && b.get(i) == Some(&b'{') {
                    while i < b.len() && b[i] != b'}' {
                        i += 1;
                    }
                    if i < b.len() {
                        i += 1;
                    }
                }
                out.push(' ');
            } else {
                out.push(b[i] as char);
                i += 1;
            }
        } else {
            let ch = tex[i..].chars().next().unwrap_or(' ');
            out.push(if matches!(ch, '{' | '}' | '^' | '_' | '&') {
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

#[cold]
#[inline(never)]
pub(super) fn scan_plain_output(s: &str) -> TextScan {
    TextScan {
        body_text: s.to_owned(),
        image_count: count_any(
            s,
            "![\0<img\0\\includegraphics\0.. image::\0.. figure::\0#image(\0image:",
        ),
        table_count: count_any(s, "<table\0\\begin{tabular}\0\\begin{longtable}\0#table("),
        math_count: count_any(s, "\\(\0\\[\0\\begin{equation\0.. math::\0:math:"),
        tracked_change_markers: count_any(s, ".insertion\0.deletion"),
        comment_markers: count_any(s, ".comment-start"),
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
fn scan_ast_attr(attr: &weavon_ast::Attr, scan: &mut TextScan) {
    let class_list: &[weavon_ast::Text] = &attr.classes;
    for cls in class_list {
        match cls.as_str() {
            "insertion" | "deletion" => scan.tracked_change_markers += 1,
            "comment-start" => scan.comment_markers += 1,
            "math" => scan.math_count += 1,
            _ => {}
        }
    }
    let pairs: &[(weavon_ast::Text, weavon_ast::Text)] = &attr.attributes;
    for (k, v) in pairs {
        if matches!(k.as_str(), "author" | "date" | "data-author" | "data-date")
            && !v.trim().is_empty()
        {
            scan.attr_values.push(v.to_string());
        }
    }
}

#[cold]
#[inline(never)]
fn scan_ast_inlines(inlines: &[weavon_ast::Inline], scan: &mut TextScan) {
    use weavon_ast::Inline;
    for inline in inlines {
        match inline {
            Inline::Str(s) => {
                scan.body_text.push_str(s);
                scan.body_text.push(' ');
            }
            Inline::Code(c) => {
                scan_ast_attr(&c.0, scan);
                scan.body_text.push_str(&c.1);
                scan.body_text.push(' ');
            }
            Inline::Math(_, tex) => {
                scan.math_count += 1;
                push_math_operands(tex, &mut scan.math_text);
            }
            Inline::Link(b) => {
                scan_ast_inlines(&b.1, scan);
                if !b.2.url.is_empty() {
                    scan.links.push(b.2.url.to_string());
                }
            }
            Inline::Image(b) => {
                scan.image_count += 1;
                scan_ast_inlines(&b.1, scan);
            }
            Inline::Span(b) => {
                scan_ast_attr(&b.0, scan);
                scan_ast_inlines(&b.1, scan);
            }
            Inline::Emph(xs)
            | Inline::Underline(xs)
            | Inline::Strong(xs)
            | Inline::Strikeout(xs)
            | Inline::Superscript(xs)
            | Inline::Subscript(xs)
            | Inline::SmallCaps(xs)
            | Inline::Quoted(_, xs) => scan_ast_inlines(xs, scan),
            Inline::Cite(b) => scan_ast_inlines(&b.1, scan),
            Inline::Note(bs) => scan_ast_blocks(bs, scan),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak | Inline::RawInline(..) => {}
        }
    }
}

#[cold]
#[inline(never)]
fn scan_ast_rows(rows: &[weavon_ast::Row], scan: &mut TextScan) {
    for row in rows {
        for cell in &row.cells {
            scan_ast_blocks(&cell.content, scan);
        }
    }
}

#[cold]
#[inline(never)]
fn scan_ast_blocks(blocks: &[weavon_ast::Block], scan: &mut TextScan) {
    use weavon_ast::Block;
    for block in blocks {
        match block {
            Block::Plain(xs) | Block::Para(xs) => scan_ast_inlines(xs, scan),
            Block::Header(b) => {
                scan_ast_attr(&b.1, scan);
                scan_ast_inlines(&b.2, scan);
            }
            Block::LineBlock(lines) => {
                for l in lines {
                    scan_ast_inlines(l, scan);
                }
            }
            Block::CodeBlock(cb) => {
                scan_ast_attr(&cb.0, scan);
                scan.body_text.push_str(&cb.1);
                scan.body_text.push(' ');
            }
            Block::BlockQuote(bs) => scan_ast_blocks(bs, scan),
            Block::Div(b) => {
                scan_ast_attr(&b.0, scan);
                scan_ast_blocks(&b.1, scan);
            }
            Block::BulletList(items) => {
                for item in items {
                    scan_ast_blocks(item, scan);
                }
            }
            Block::OrderedList(b) => {
                for item in &b.1 {
                    scan_ast_blocks(item, scan);
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    scan_ast_inlines(term, scan);
                    for def in defs {
                        scan_ast_blocks(def, scan);
                    }
                }
            }
            Block::Figure(b) => {
                scan_ast_attr(&b.0, scan);
                scan_ast_blocks(&b.1.long, scan);
                scan_ast_blocks(&b.2, scan);
            }
            Block::Table(t) => {
                scan.table_count += 1;
                scan_ast_blocks(&t.caption.long, scan);
                scan_ast_rows(&t.head.rows, scan);
                for body in &t.bodies {
                    scan_ast_rows(&body.head, scan);
                    scan_ast_rows(&body.body, scan);
                }
                scan_ast_rows(&t.foot.rows, scan);
            }
            Block::RawBlock(..) | Block::HorizontalRule => {}
        }
        scan.body_text.push(' ');
    }
}

#[cold]
#[inline(never)]
pub(super) fn scan_pandoc_doc(doc: &weavon_ast::Pandoc, include_meta: bool) -> TextScan {
    let mut scan = TextScan::default();
    if include_meta {
        for key in ["title", "subtitle", "author", "date", "abstract"] {
            if let Some(v) = doc.meta.0.get(key) {
                scan.meta_text
                    .push_str(&weavon_core::shared::stringify_meta(v));
                scan.meta_text.push(' ');
            }
        }
    }
    scan_ast_blocks(&doc.blocks, &mut scan);
    scan
}

#[cold]
#[inline(never)]
pub(super) fn scan_combined_text(mut body: String, meta: &str, math: &str) -> String {
    if !meta.is_empty() {
        body.push(' ');
        body.push_str(meta);
    }
    if !math.is_empty() {
        body.push(' ');
        body.push_str(math);
    }
    body
}
