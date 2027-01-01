use weavon_ast::{Block, Inline, Pandoc, Row};
use weavon_core::HtmlStyleEntry;
use weavon_core::shared::css_media::HtmlStyleCollector;
use weavon_tagsoup::{TokenKind, tokenize};

use super::attribute;
use crate::inline_html;

struct Collector {
    styles: HtmlStyleCollector,
    template_depth: usize,
}

#[inline(never)]
fn has_style_or_template(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'<' {
            continue;
        }
        let rest = &bytes[i + 1..];
        let rest = rest.strip_prefix(b"/").unwrap_or(rest);
        if rest
            .get(..5)
            .is_some_and(|w| w.eq_ignore_ascii_case(b"style"))
            || rest
                .get(..8)
                .is_some_and(|w| w.eq_ignore_ascii_case(b"template"))
        {
            return true;
        }
    }
    false
}

impl Collector {
    #[inline(never)]
    fn scan_raw_html(&mut self, format: &str, text: &str) {
        if !inline_html::is_html(format) || !has_style_or_template(text) {
            return;
        }
        let tokens = tokenize(text);
        let mut i = 0usize;
        while let Some(token) = tokens.get(i) {
            match &token.kind {
                TokenKind::Open(name, _) if name.eq_ignore_ascii_case("template") => {
                    self.template_depth += 1;
                }
                TokenKind::Close(name) if name.eq_ignore_ascii_case("template") => {
                    self.template_depth = self.template_depth.saturating_sub(1);
                }
                TokenKind::Open(name, _) if name.eq_ignore_ascii_case("style") => {
                    let start = i + 1;
                    let mut end = start;
                    while let Some(inner) = tokens.get(end) {
                        if matches!(&inner.kind, TokenKind::Close(c) if c.eq_ignore_ascii_case("style"))
                        {
                            break;
                        }
                        end += 1;
                    }
                    let is_css = self.template_depth == 0
                        && attribute(token, "type")
                            .map(str::trim)
                            .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"));
                    if is_css {
                        let media = attribute(token, "media");
                        let mut chunks = tokens[start..end].iter().filter_map(|t| match &t.kind {
                            TokenKind::Text(s) => Some(s.as_str()),
                            _ => None,
                        });
                        self.styles.push_chunks(0, media, 0, &mut chunks);
                    }
                    i = end + 1;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }
}

#[inline(never)]
fn push_rows<'a>(blocks: &mut Vec<&'a Block>, rows: &'a [Row]) {
    for row in rows.iter().rev() {
        for cell in row.cells.iter().rev() {
            blocks.extend(cell.content.iter().rev());
        }
    }
}

#[inline(never)]
fn collect_top_block(collector: &mut Collector, top_block: &Block) {
    let mut blocks: Vec<&Block> = vec![top_block];
    let mut inlines: Vec<&Inline> = Vec::new();
    while let Some(block) = blocks.pop() {
        match block {
            Block::RawBlock(raw) => collector.scan_raw_html(&raw.0.0, &raw.1),
            Block::Plain(xs) | Block::Para(xs) => inlines.extend(xs.iter().rev()),
            Block::LineBlock(lines) => {
                for line in lines.iter().rev() {
                    inlines.extend(line.iter().rev());
                }
            }
            Block::Header(h) => inlines.extend(h.2.iter().rev()),
            Block::BlockQuote(children) => blocks.extend(children.iter().rev()),
            Block::Div(d) => blocks.extend(d.1.iter().rev()),
            Block::BulletList(items) => {
                for item in items.iter().rev() {
                    blocks.extend(item.iter().rev());
                }
            }
            Block::OrderedList(o) => {
                for item in o.1.iter().rev() {
                    blocks.extend(item.iter().rev());
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items.iter().rev() {
                    for def in defs.iter().rev() {
                        blocks.extend(def.iter().rev());
                    }
                    inlines.extend(term.iter().rev());
                }
            }
            Block::Figure(f) => {
                blocks.extend(f.2.iter().rev());
                blocks.extend(f.1.long.iter().rev());
            }
            Block::Table(t) => {
                push_rows(&mut blocks, &t.foot.rows);
                for body in t.bodies.iter().rev() {
                    push_rows(&mut blocks, &body.body);
                    push_rows(&mut blocks, &body.head);
                }
                push_rows(&mut blocks, &t.head.rows);
                blocks.extend(t.caption.long.iter().rev());
            }
            Block::CodeBlock(_) | Block::HorizontalRule => {}
        }
        while let Some(inline) = inlines.pop() {
            match inline {
                Inline::RawInline(raw) => collector.scan_raw_html(&raw.0.0, &raw.1),
                Inline::Emph(xs)
                | Inline::Underline(xs)
                | Inline::Strong(xs)
                | Inline::Strikeout(xs)
                | Inline::Superscript(xs)
                | Inline::Subscript(xs)
                | Inline::SmallCaps(xs)
                | Inline::Quoted(_, xs) => inlines.extend(xs.iter().rev()),
                Inline::Cite(c) => inlines.extend(c.1.iter().rev()),
                Inline::Link(l) | Inline::Image(l) => inlines.extend(l.1.iter().rev()),
                Inline::Span(s) => inlines.extend(s.1.iter().rev()),
                Inline::Note(note_blocks) => blocks.extend(note_blocks.iter().rev()),
                Inline::Str(_)
                | Inline::Space
                | Inline::SoftBreak
                | Inline::LineBreak
                | Inline::Code(_)
                | Inline::Math(..) => {}
            }
        }
    }
}

/// Extracts `<style>` elements from HTML raw blocks and raw inlines anywhere
/// in `doc` in document order, ignoring `<template>` descendants and skipped
/// media queries. Returns `(blocks, truncated)` where `truncated` is `true`
/// when applicable CSS exceeded the collection byte limit.
pub fn extract_style_blocks(doc: &Pandoc) -> (Vec<(Option<String>, String)>, bool) {
    extract_document_style_blocks(doc, &[], false)
}

/// Extracts `<style>` elements from `doc` and interleaves side-channel
/// `head_styles` at their recorded top-level block indices, enforcing one
/// shared collection byte budget in true document order.
#[inline(never)]
pub fn extract_document_style_blocks(
    doc: &Pandoc,
    head_styles: &[HtmlStyleEntry],
    head_truncated: bool,
) -> (Vec<(Option<String>, String)>, bool) {
    let mut collector = Collector {
        styles: HtmlStyleCollector::with_truncated(head_truncated),
        template_depth: 0,
    };
    let mut head_idx = 0usize;
    for (block_idx, top_block) in doc.blocks.iter().enumerate() {
        while let Some(entry) = head_styles.get(head_idx)
            && entry.before_block <= block_idx
        {
            collector.styles.push_entry(entry, 0);
            head_idx += 1;
        }
        collect_top_block(&mut collector, top_block);
    }
    for entry in head_styles.get(head_idx..).unwrap_or(&[]) {
        collector.styles.push_entry(entry, 0);
    }
    let (entries, truncated) = collector.styles.finish();
    let out = entries
        .into_iter()
        .filter(|entry| !entry.css.is_empty())
        .map(|entry| (entry.media.map(String::from), String::from(entry.css)))
        .collect();
    (out, truncated)
}
