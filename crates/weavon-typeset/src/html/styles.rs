use std::cmp::Ordering;

use weavon_ast::{Block, Inline, Pandoc, Row, SortCold as _};
use weavon_core::shared::css_media::HtmlStyleCollector;
use weavon_core::{HtmlRawStyleAnchor, HtmlStyleEntry};
use weavon_tagsoup::{TokenKind, tokenize};

use super::attribute;
use crate::inline_html;

const INERT_ANCHOR_BIT: usize = 1usize << (usize::BITS - 1);

struct Collector {
    styles: HtmlStyleCollector,
    template_depth: usize,
}

enum Visit<'a> {
    Block(&'a Block),
    Inline(&'a Inline),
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
    fn scan_html(&mut self, text: &str, check_template: bool) {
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
                    let is_css = (!check_template || self.template_depth == 0)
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
fn push_blocks<'a>(stack: &mut Vec<Visit<'a>>, blocks: &'a [Block]) {
    for block in blocks.iter().rev() {
        stack.push(Visit::Block(block));
    }
}

#[inline(never)]
fn push_inlines<'a>(stack: &mut Vec<Visit<'a>>, inlines: &'a [Inline]) {
    for inline in inlines.iter().rev() {
        stack.push(Visit::Inline(inline));
    }
}

#[inline(never)]
fn push_rows<'a>(stack: &mut Vec<Visit<'a>>, rows: &'a [Row]) {
    for row in rows.iter().rev() {
        for cell in row.cells.iter().rev() {
            push_blocks(stack, &cell.content);
        }
    }
}

fn visit_raw_html<'a>(
    format: &str,
    text: &'a str,
    block_idx: usize,
    collector: &mut Collector,
    capture: &mut Option<(&mut Vec<usize>, &mut Vec<&'a str>)>,
) {
    if inline_html::is_html(format) && has_style_or_template(text) {
        if let Some((blocks, texts)) = capture.as_mut() {
            blocks.push(block_idx);
            texts.push(text);
        } else {
            collector.scan_html(text, true);
        }
    }
}

#[inline(never)]
fn walk_top_block<'a>(
    top_block: &'a Block,
    block_idx: usize,
    collector: &mut Collector,
    mut capture: Option<(&mut Vec<usize>, &mut Vec<&'a str>)>,
) {
    let mut stack: Vec<Visit<'a>> = Vec::new();
    stack.push(Visit::Block(top_block));
    while let Some(node) = stack.pop() {
        match node {
            Visit::Block(block) => match block {
                Block::RawBlock(raw) => visit_raw_html(
                    raw.0.0.as_str(),
                    raw.1.as_str(),
                    block_idx,
                    collector,
                    &mut capture,
                ),
                Block::Plain(xs) | Block::Para(xs) => push_inlines(&mut stack, xs),
                Block::LineBlock(lines) => {
                    for line in lines.iter().rev() {
                        push_inlines(&mut stack, line);
                    }
                }
                Block::Header(h) => push_inlines(&mut stack, &h.2),
                Block::BlockQuote(children) => push_blocks(&mut stack, children),
                Block::Div(d) => push_blocks(&mut stack, &d.1),
                Block::BulletList(items) => {
                    for item in items.iter().rev() {
                        push_blocks(&mut stack, item);
                    }
                }
                Block::OrderedList(o) => {
                    for item in o.1.iter().rev() {
                        push_blocks(&mut stack, item);
                    }
                }
                Block::DefinitionList(items) => {
                    for (term, defs) in items.iter().rev() {
                        for def in defs.iter().rev() {
                            push_blocks(&mut stack, def);
                        }
                        push_inlines(&mut stack, term);
                    }
                }
                Block::Figure(f) => {
                    push_blocks(&mut stack, &f.2);
                    push_blocks(&mut stack, &f.1.long);
                    if let Some(short) = &f.1.short {
                        push_inlines(&mut stack, short);
                    }
                }
                Block::Table(t) => {
                    push_rows(&mut stack, &t.foot.rows);
                    for body in t.bodies.iter().rev() {
                        push_rows(&mut stack, &body.body);
                        push_rows(&mut stack, &body.head);
                    }
                    push_rows(&mut stack, &t.head.rows);
                    push_blocks(&mut stack, &t.caption.long);
                    if let Some(short) = &t.caption.short {
                        push_inlines(&mut stack, short);
                    }
                }
                Block::CodeBlock(_) | Block::HorizontalRule => {}
            },
            Visit::Inline(inline) => match inline {
                Inline::RawInline(raw) => visit_raw_html(
                    raw.0.0.as_str(),
                    raw.1.as_str(),
                    block_idx,
                    collector,
                    &mut capture,
                ),
                Inline::Emph(xs)
                | Inline::Underline(xs)
                | Inline::Strong(xs)
                | Inline::Strikeout(xs)
                | Inline::Superscript(xs)
                | Inline::Subscript(xs)
                | Inline::SmallCaps(xs)
                | Inline::Quoted(_, xs) => push_inlines(&mut stack, xs),
                Inline::Cite(c) => push_inlines(&mut stack, &c.1),
                Inline::Link(l) | Inline::Image(l) => push_inlines(&mut stack, &l.1),
                Inline::Span(s) => push_inlines(&mut stack, &s.1),
                Inline::Note(note_blocks) => push_blocks(&mut stack, note_blocks),
                Inline::Str(_)
                | Inline::Space
                | Inline::SoftBreak
                | Inline::LineBreak
                | Inline::Code(_)
                | Inline::Math(..) => {}
            },
        }
    }
}

#[cold]
#[inline(never)]
fn collect_anchored_styles(
    doc: &Pandoc,
    head_styles: &[HtmlStyleEntry],
    collector: &mut Collector,
) {
    let mut raw_blocks: Vec<usize> = Vec::new();
    let mut raw_texts: Vec<&str> = Vec::new();
    for (block_idx, top_block) in doc.blocks.iter().enumerate() {
        walk_top_block(
            top_block,
            block_idx,
            collector,
            Some((&mut raw_blocks, &mut raw_texts)),
        );
    }
    let mut anchors: Vec<(u64, usize)> = Vec::new();
    for (idx, entry) in head_styles.iter().enumerate() {
        if !entry.raw_anchor.is_none() {
            let key = if entry.raw_anchor.is_active() {
                idx
            } else {
                idx | INERT_ANCHOR_BIT
            };
            anchors.push((entry.raw_anchor.hash(), key));
        }
    }
    let mut ast_hashes: Vec<(u64, usize)> = Vec::with_capacity(raw_texts.len());
    for (idx, &text) in raw_texts.iter().enumerate() {
        ast_hashes.push((HtmlRawStyleAnchor::from_raw(text, false).hash(), idx));
    }
    anchors.sort_cold();
    ast_hashes.sort_cold();

    let mut bound: Vec<usize> = vec![0; head_styles.len()];
    let (mut ai, mut ri) = (0usize, 0usize);
    while let (Some(&(ah, akey)), Some(&(rh, ridx))) = (anchors.get(ai), ast_hashes.get(ri)) {
        match ah.cmp(&rh) {
            Ordering::Less => ai += 1,
            Ordering::Greater => ri += 1,
            Ordering::Equal => {
                let head_idx = akey & !INERT_ANCHOR_BIT;
                if akey == head_idx {
                    bound[head_idx] = ridx + 1;
                }
                raw_blocks[ridx] = usize::MAX;
                ai += 1;
                ri += 1;
            }
        }
    }

    let mut head_idx = 0usize;
    let mut raw_idx = 0usize;
    for block_idx in 0..=doc.blocks.len() {
        let at_end = block_idx == doc.blocks.len();
        while let Some(entry) = head_styles.get(head_idx)
            && (at_end || entry.before_block <= block_idx)
        {
            if entry.raw_anchor.is_none() {
                collector.styles.push_entry(entry, 0);
            } else if bound[head_idx] > 0 {
                collector.scan_html(raw_texts[bound[head_idx] - 1], false);
            }
            head_idx += 1;
        }
        while let Some(&bidx) = raw_blocks.get(raw_idx) {
            if bidx == usize::MAX {
                raw_idx += 1;
            } else if bidx == block_idx {
                collector.scan_html(raw_texts[raw_idx], true);
                raw_idx += 1;
            } else {
                break;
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
    let has_raw_anchors = head_styles.iter().any(|entry| !entry.raw_anchor.is_none());
    if has_raw_anchors {
        collect_anchored_styles(doc, head_styles, &mut collector);
    } else {
        let mut head_idx = 0usize;
        for (block_idx, top_block) in doc.blocks.iter().enumerate() {
            while let Some(entry) = head_styles.get(head_idx)
                && entry.before_block <= block_idx
            {
                collector.styles.push_entry(entry, 0);
                head_idx += 1;
            }
            walk_top_block(top_block, block_idx, &mut collector, None);
        }
        for entry in head_styles.get(head_idx..).unwrap_or(&[]) {
            collector.styles.push_entry(entry, 0);
        }
    }
    let (entries, truncated) = collector.styles.finish();
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        if !entry.css.is_empty() {
            out.push((entry.media.map(String::from), String::from(entry.css)));
        }
    }
    (out, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Attr, Caption, Cell, Format, Table, TableBody, Text};

    fn style_block(css: &str) -> Block {
        Block::RawBlock(Box::new((
            Format(Text::new("html")),
            Text::new(format!("<style>{css}</style>")),
        )))
    }

    fn style_inline(css: &str) -> Inline {
        Inline::RawInline(Box::new((
            Format(Text::new("html")),
            Text::new(format!("<style>{css}</style>")),
        )))
    }

    fn raw_inline(html: &str) -> Inline {
        Inline::RawInline(Box::new((Format(Text::new("html")), Text::new(html))))
    }

    fn joined_css(doc: &Pandoc) -> String {
        extract_style_blocks(doc)
            .0
            .into_iter()
            .map(|(_, css)| css)
            .collect()
    }

    #[test]
    fn definition_list_and_notes_visit_in_document_order() {
        let defs = Pandoc {
            blocks: vec![Block::DefinitionList(vec![
                (vec![style_inline("a")], vec![vec![style_block("b")]]),
                (vec![style_inline("c")], vec![vec![style_block("d")]]),
            ])],
            ..Default::default()
        };
        assert_eq!(joined_css(&defs), "abcd");

        let notes = Pandoc {
            blocks: vec![Block::Para(vec![
                style_inline("a"),
                Inline::Note(vec![style_block("b")]),
                style_inline("c"),
                Inline::Note(vec![style_block("d")]),
                style_inline("e"),
            ])],
            ..Default::default()
        };
        assert_eq!(joined_css(&notes), "abcde");

        let template_after_note = Pandoc {
            blocks: vec![Block::Para(vec![
                Inline::Note(vec![style_block("keep")]),
                raw_inline("<template>"),
                style_inline("skip"),
                raw_inline("</template>"),
            ])],
            ..Default::default()
        };
        assert_eq!(joined_css(&template_after_note), "keep");
    }

    #[test]
    fn figure_and_table_visit_short_caption_before_long_caption() {
        let table = Table {
            caption: Caption {
                short: Some(vec![style_inline("S")]),
                long: vec![style_block("L")],
            },
            bodies: vec![TableBody {
                body: vec![Row {
                    cells: vec![Cell {
                        content: vec![style_block("B")],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let figure = Block::Figure(Box::new((
            Attr::default(),
            Caption {
                short: Some(vec![style_inline("s")]),
                long: vec![style_block("l")],
            },
            vec![style_block("b")],
        )));
        let doc = Pandoc {
            blocks: vec![Block::Table(Box::new(table)), figure],
            ..Default::default()
        };
        assert_eq!(joined_css(&doc), "SLBslb");
    }

    #[test]
    fn deeply_nested_blocks_and_inlines_do_not_overflow_stack() {
        let mut inline = style_inline("deep");
        for _ in 0..20_000 {
            inline = Inline::Emph(vec![inline]);
        }
        let mut block = Block::Para(vec![inline]);
        for _ in 0..20_000 {
            block = Block::BlockQuote(vec![block]);
        }
        let doc = Pandoc {
            blocks: vec![block],
            ..Default::default()
        };
        let got = joined_css(&doc);
        std::mem::forget(doc);
        assert_eq!(got, "deep");
    }
}
