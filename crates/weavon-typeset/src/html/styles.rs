use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::HtmlStyleEntry;
use weavon_core::shared::css_media::{
    PrintMediaEval, evaluate_print_media_query_list, truncate_utf8,
};
use weavon_tagsoup::{TokenKind, tokenize};

use super::attribute;
use crate::inline_html;

const MAX_STYLE_BYTES: usize = 1 << 20;
const MAX_UNSUPPORTED_PREVIEW_BYTES: usize = 192;
const MAX_UNSUPPORTED_MEDIA_BLOCKS: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    Ignore,
    Applies,
    Unsupported,
}

#[derive(Default)]
struct Collector {
    out: Vec<(Option<String>, String)>,
    bytes: usize,
    truncated: bool,
    unsupported_count: usize,
    template_depth: usize,
}

fn has_style_or_template(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes
        .windows(6)
        .any(|w| w[0] == b'<' && w[1..6].eq_ignore_ascii_case(b"style"))
        || bytes
            .windows(9)
            .any(|w| w[0] == b'<' && w[1..9].eq_ignore_ascii_case(b"template"))
        || bytes
            .windows(10)
            .any(|w| w[0] == b'<' && w[1] == b'/' && w[2..10].eq_ignore_ascii_case(b"template"))
}

impl Collector {
    fn scan_raw_html(&mut self, format: &str, text: &str) {
        if !inline_html::is_html(format) || !has_style_or_template(text) {
            return;
        }
        let tokens = tokenize(text);
        let mut in_style = false;
        let mut mode = CaptureMode::Ignore;
        let mut media: Option<String> = None;
        let mut css = String::new();
        for token in &tokens {
            match &token.kind {
                TokenKind::Open(name, _) if !in_style && name.eq_ignore_ascii_case("template") => {
                    self.template_depth += 1;
                }
                TokenKind::Close(name) if !in_style && name.eq_ignore_ascii_case("template") => {
                    self.template_depth = self.template_depth.saturating_sub(1);
                }
                TokenKind::Open(name, _) if name.eq_ignore_ascii_case("style") && !in_style => {
                    in_style = true;
                    css.clear();
                    let is_css = self.template_depth == 0
                        && attribute(token, "type")
                            .map(str::trim)
                            .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"));
                    if !is_css {
                        mode = CaptureMode::Ignore;
                        media = None;
                        continue;
                    }
                    media = attribute(token, "media")
                        .map(str::trim)
                        .filter(|m| !m.is_empty())
                        .map(str::to_owned);
                    mode = match media.as_deref() {
                        Some(query) => match evaluate_print_media_query_list(query) {
                            PrintMediaEval::Applies => CaptureMode::Applies,
                            PrintMediaEval::Skipped => CaptureMode::Ignore,
                            PrintMediaEval::Unsupported => {
                                if self.unsupported_count < MAX_UNSUPPORTED_MEDIA_BLOCKS {
                                    CaptureMode::Unsupported
                                } else {
                                    CaptureMode::Ignore
                                }
                            }
                        },
                        None => CaptureMode::Applies,
                    };
                }
                TokenKind::Close(name) if name.eq_ignore_ascii_case("style") && in_style => {
                    in_style = false;
                    self.finish_style(mode, &mut media, &mut css);
                    mode = CaptureMode::Ignore;
                }
                TokenKind::Text(text) if in_style && mode == CaptureMode::Applies => {
                    let remaining = MAX_STYLE_BYTES.saturating_sub(self.bytes);
                    let slice = truncate_utf8(text, remaining);
                    css.push_str(slice);
                    self.bytes = self.bytes.saturating_add(text.len()).min(MAX_STYLE_BYTES);
                    if let Some(tail) = text.get(slice.len()..)
                        && !tail.trim().is_empty()
                    {
                        self.truncated = true;
                    }
                }
                TokenKind::Text(text) if in_style && mode == CaptureMode::Unsupported => {
                    let remaining = MAX_UNSUPPORTED_PREVIEW_BYTES.saturating_sub(css.len());
                    css.push_str(truncate_utf8(text, remaining));
                }
                _ => {}
            }
        }
        if in_style {
            self.finish_style(mode, &mut media, &mut css);
        }
    }

    fn push_captured(&mut self, entry: &HtmlStyleEntry) {
        let media = entry
            .media
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty());
        let eval = match media {
            Some(query) => evaluate_print_media_query_list(query),
            None => PrintMediaEval::Applies,
        };
        let css = entry.css.as_str();
        match eval {
            PrintMediaEval::Skipped => {}
            PrintMediaEval::Unsupported => {
                if self.unsupported_count < MAX_UNSUPPORTED_MEDIA_BLOCKS {
                    let preview = truncate_utf8(css, MAX_UNSUPPORTED_PREVIEW_BYTES);
                    if !preview.trim().is_empty() {
                        self.unsupported_count += 1;
                        self.out
                            .push((media.map(str::to_owned), preview.to_owned()));
                    }
                }
            }
            PrintMediaEval::Applies => {
                let entry_bytes = entry.bytes.max(css.len());
                let remaining = MAX_STYLE_BYTES.saturating_sub(self.bytes);
                let slice = truncate_utf8(css, remaining);
                self.bytes = self.bytes.saturating_add(entry_bytes).min(MAX_STYLE_BYTES);
                if !slice.trim().is_empty() {
                    self.out.push((media.map(str::to_owned), slice.to_owned()));
                }
                if let Some(tail) = css.get(slice.len()..)
                    && !tail.trim().is_empty()
                {
                    self.truncated = true;
                }
            }
        }
    }

    fn finish_style(&mut self, mode: CaptureMode, media: &mut Option<String>, css: &mut String) {
        if mode != CaptureMode::Ignore && !css.trim().is_empty() {
            if mode == CaptureMode::Unsupported {
                self.unsupported_count += 1;
            }
            self.out.push((media.take(), std::mem::take(css)));
        } else {
            *media = None;
            css.clear();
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
pub fn extract_document_style_blocks(
    doc: &Pandoc,
    head_styles: &[HtmlStyleEntry],
    head_truncated: bool,
) -> (Vec<(Option<String>, String)>, bool) {
    let mut collector = Collector {
        truncated: head_truncated,
        ..Collector::default()
    };
    let mut blocks: Vec<&Block> = Vec::new();
    let mut inlines: Vec<&Inline> = Vec::new();
    let mut head_idx = 0usize;
    for (block_idx, top_block) in doc.blocks.iter().enumerate() {
        while let Some(entry) = head_styles.get(head_idx)
            && entry.before_block <= block_idx
        {
            collector.push_captured(entry);
            head_idx += 1;
        }
        blocks.push(top_block);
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
                    for row in t.foot.rows.iter().rev() {
                        for cell in row.cells.iter().rev() {
                            blocks.extend(cell.content.iter().rev());
                        }
                    }
                    for body in t.bodies.iter().rev() {
                        for row in body.body.iter().rev().chain(body.head.iter().rev()) {
                            for cell in row.cells.iter().rev() {
                                blocks.extend(cell.content.iter().rev());
                            }
                        }
                    }
                    for row in t.head.rows.iter().rev() {
                        for cell in row.cells.iter().rev() {
                            blocks.extend(cell.content.iter().rev());
                        }
                    }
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
                    | Inline::SmallCaps(xs) => inlines.extend(xs.iter().rev()),
                    Inline::Quoted(_, xs) => inlines.extend(xs.iter().rev()),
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
    for entry in head_styles.get(head_idx..).unwrap_or(&[]) {
        collector.push_captured(entry);
    }
    (collector.out, collector.truncated)
}
