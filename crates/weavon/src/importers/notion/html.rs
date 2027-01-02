//! Reads the HTML of a Notion export.

use weavon_ast::callout::CalloutKind;
use weavon_ast::{Attr, Block, Cell, Meta, Pandoc, Text};
use weavon_core::shared::stringify;
use weavon_core::{Context, ReaderOptions, Result};
use weavon_tagsoup::{BorrowedTokenKind, escape_into, render_close, render_open};

use crate::importers::{
    escape_html_attr, is_html_void as is_void_tag, meta_inlines, read_html_fragment,
};

use super::markdown::{apply_properties_to_meta, match_callout_emoji};

pub(super) fn parse_notion_html(
    html: &str,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let rewritten = rewrite_notion_html(html);
    let mut doc = read_html_fragment(&rewritten.html, options, context)?;
    if let Some(title) = rewritten.title
        && doc.meta.get("title").is_none()
    {
        doc.meta.insert("title", meta_inlines(&title));
    }
    // Promote any remaining `<aside>` / callout blocks and clean property metadata.
    extract_notion_html_table_meta(&doc.blocks, &mut doc.meta);
    cleanup_notion_html_blocks(&mut doc.blocks, false);
    Ok(doc)
}

fn cleanup_notion_html_blocks(blocks: &mut Vec<Block>, inside_callout: bool) {
    let mut cleaned = Vec::with_capacity(blocks.len());
    for mut block in std::mem::take(blocks) {
        match &mut block {
            Block::Div(b) => {
                let is_callout = inside_callout || b.0.has_class("callout");
                cleanup_notion_html_blocks(&mut b.1, is_callout);
                let is_plain = b.0 == Attr::default();
                if is_plain && (b.1.is_empty() || inside_callout) {
                    cleaned.extend(std::mem::take(&mut b.1));
                    continue;
                }
            }
            Block::BlockQuote(inner) => cleanup_notion_html_blocks(inner, inside_callout),
            Block::BulletList(items) => {
                for item in items {
                    cleanup_notion_html_blocks(item, inside_callout);
                }
            }
            Block::OrderedList(b) => {
                for item in &mut b.1 {
                    cleanup_notion_html_blocks(item, inside_callout);
                }
            }
            Block::DefinitionList(defs) => {
                for (_, def_blocks) in defs {
                    for item in def_blocks {
                        cleanup_notion_html_blocks(item, inside_callout);
                    }
                }
            }
            Block::Figure(b) => cleanup_notion_html_blocks(&mut b.2, inside_callout),
            Block::Table(table) => {
                for row in &mut table.head.rows {
                    for cell in &mut row.cells {
                        cleanup_notion_html_blocks(&mut cell.content, inside_callout);
                    }
                }
                for body in &mut table.bodies {
                    for row in body.head.iter_mut().chain(body.body.iter_mut()) {
                        for cell in &mut row.cells {
                            cleanup_notion_html_blocks(&mut cell.content, inside_callout);
                        }
                    }
                }
                for row in &mut table.foot.rows {
                    for cell in &mut row.cells {
                        cleanup_notion_html_blocks(&mut cell.content, inside_callout);
                    }
                }
            }
            _ => {}
        }
        cleaned.push(block);
    }
    *blocks = cleaned;
}

struct RewrittenNotionHtml {
    html: String,
    title: Option<String>,
}

fn rewrite_notion_html(input: &str) -> RewrittenNotionHtml {
    let tokens = weavon_tagsoup::tokenize_borrowed(input);
    let mut out = String::with_capacity(input.len());
    let mut title: Option<String> = None;

    enum Frame {
        Normal(String),
        CloseWith { source: String, close: &'static str },
        Unwrap(String),
        Skip(String),
    }

    let mut stack: Vec<Frame> = Vec::new();
    let mut skip_depth = 0usize;
    let mut i = 0usize;

    while let Some(token) = tokens.tokens.get(i) {
        match &token.kind {
            BorrowedTokenKind::Text(t) => {
                if skip_depth == 0 {
                    escape_into(t, &mut out);
                }
            }
            BorrowedTokenKind::Comment(_) => {}
            BorrowedTokenKind::Open(name, attr_range) => {
                let lower = name.to_ascii_lowercase();
                let attrs = tokens.attrs.get(attr_range.as_range()).unwrap_or(&[]);
                let class_attr = attrs
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("class"))
                    .map(|(_, v)| v.as_ref())
                    .unwrap_or("");

                if skip_depth > 0 {
                    if !is_html_void(&lower) && stack.len() < 512 {
                        stack.push(Frame::Skip(lower));
                        skip_depth += 1;
                    }
                    i += 1;
                    continue;
                }

                // Skip Notion chrome: style, script, page-header-icon, page-cover-image.
                if matches!(lower.as_str(), "style" | "script")
                    || has_class(class_attr, "page-header-icon")
                    || has_class(class_attr, "page-cover-image")
                    || has_class(class_attr, "icon")
                {
                    if !is_html_void(&lower) && stack.len() < 512 {
                        stack.push(Frame::Skip(lower));
                        skip_depth = 1;
                    }
                    i += 1;
                    continue;
                }

                // Capture `<h1 class="page-title">` text as document title.
                if lower == "h1" && has_class(class_attr, "page-title") && title.is_none() {
                    let captured = peek_element_text(&tokens, i, "h1");
                    if !captured.is_empty() {
                        title = Some(captured);
                    }
                }

                // Notion checkbox div: `<div class="checkbox checkbox-on"></div>`.
                if lower == "div" && has_class(class_attr, "checkbox") {
                    if has_class(class_attr, "checkbox-on") {
                        out.push_str("☒ ");
                    } else {
                        out.push_str("☐ ");
                    }
                    if stack.len() < 512 {
                        stack.push(Frame::Skip(lower));
                        skip_depth = 1;
                    }
                    i += 1;
                    continue;
                }

                // Notion callout: `<figure class="callout">` or `<aside>`.
                if (lower == "figure" && has_class(class_attr, "callout")) || lower == "aside" {
                    let kind = peek_callout_kind(&tokens, i, &lower);
                    push_callout_open(&mut out, kind.as_str());
                    if stack.len() < 512 {
                        stack.push(Frame::CloseWith {
                            source: lower,
                            close: "div",
                        });
                    }
                    i += 1;
                    continue;
                }

                // Notion `<details><summary>Title</summary>...</details>`.
                if lower == "details" {
                    let summary = peek_details_summary(&tokens, i);
                    push_details_open(&mut out, summary.as_deref());
                    if stack.len() < 512 {
                        stack.push(Frame::CloseWith {
                            source: lower,
                            close: "div",
                        });
                    }
                    i += 1;
                    continue;
                }

                // Skip `<summary>...</summary>` inside rewritten `<details>`.
                if lower == "summary" {
                    if stack.len() < 512 {
                        stack.push(Frame::Skip(lower));
                        skip_depth = 1;
                    }
                    i += 1;
                    continue;
                }

                // Unwrap structural Notion wrappers (`<article class="page">`, `<div class="page-body">`,
                // `<header>`, and `.to-do-children-checked`/`.to-do-children-unchecked` wrappers).
                if (lower == "article" && has_class(class_attr, "page"))
                    || (lower == "div" && has_class(class_attr, "page-body"))
                    || ((lower == "span" || lower == "div")
                        && (has_class(class_attr, "to-do-children-checked")
                            || has_class(class_attr, "to-do-children-unchecked")))
                    || lower == "header"
                {
                    if stack.len() < 512 {
                        stack.push(Frame::Unwrap(lower));
                    }
                    i += 1;
                    continue;
                }

                // Pass through element with cleaned attributes.
                let cleaned: Vec<(Text, Text)> = attrs
                    .iter()
                    .filter(|(k, _)| !k.eq_ignore_ascii_case("style"))
                    .map(|(k, v)| {
                        (
                            weavon_core::shared::text_from(k.as_ref()),
                            weavon_core::shared::text_from(v.as_ref()),
                        )
                    })
                    .collect();
                render_open(name, &cleaned, &mut out);
                if !is_html_void(&lower) && stack.len() < 512 {
                    stack.push(Frame::Normal(lower));
                }
            }
            BorrowedTokenKind::Close(name) => {
                let lower = name.to_ascii_lowercase();
                if let Some(pos) = stack.iter().rposition(|f| match f {
                    Frame::Normal(t)
                    | Frame::CloseWith { source: t, .. }
                    | Frame::Unwrap(t)
                    | Frame::Skip(t) => t == &lower,
                }) {
                    while stack.len() > pos {
                        if let Some(frame) = stack.pop() {
                            match frame {
                                Frame::Skip(_) => {
                                    skip_depth = skip_depth.saturating_sub(1);
                                }
                                Frame::Unwrap(_) => {}
                                Frame::CloseWith { close, .. } if skip_depth == 0 => {
                                    render_close(close, &mut out);
                                }
                                Frame::Normal(tag) if skip_depth == 0 => {
                                    render_close(&tag, &mut out);
                                }
                                _ => {}
                            }
                        }
                    }
                } else if skip_depth == 0 && !is_html_void(&lower) {
                    render_close(name, &mut out);
                }
            }
        }
        i += 1;
    }

    RewrittenNotionHtml { html: out, title }
}

fn has_class(class_attr: &str, needle: &str) -> bool {
    class_attr
        .split_whitespace()
        .any(|c| c.eq_ignore_ascii_case(needle))
}

fn is_html_void(lower: &str) -> bool {
    lower.starts_with(['!', '?']) || is_void_tag(lower)
}

fn peek_element_text(
    tokens: &weavon_tagsoup::BorrowedTokens<'_>,
    start: usize,
    tag_lower: &str,
) -> String {
    super::super::element_text(tokens, start, tag_lower)
        .trim()
        .to_owned()
}

fn peek_callout_kind(
    tokens: &weavon_tagsoup::BorrowedTokens<'_>,
    start: usize,
    tag_lower: &str,
) -> CalloutKind {
    let text = peek_element_text(tokens, start, tag_lower);
    let trimmed = text.trim_start();
    match_callout_emoji(trimmed).map_or(CalloutKind::Note, |(k, _)| k)
}

fn peek_details_summary(
    tokens: &weavon_tagsoup::BorrowedTokens<'_>,
    start: usize,
) -> Option<String> {
    let mut depth = 1usize;
    let mut i = start + 1;
    while depth > 0
        && let Some(tok) = tokens.tokens.get(i)
    {
        match &tok.kind {
            BorrowedTokenKind::Open(n, _) if n.eq_ignore_ascii_case("details") => depth += 1,
            BorrowedTokenKind::Close(n) if n.eq_ignore_ascii_case("details") => depth -= 1,
            BorrowedTokenKind::Open(n, _) if depth == 1 && n.eq_ignore_ascii_case("summary") => {
                let text = peek_element_text(tokens, i, "summary");
                return (!text.is_empty()).then_some(text);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_notion_html_table_meta(blocks: &[Block], meta: &mut Meta) {
    for block in blocks {
        if let Block::Table(table) = block
            && table.attr.has_class("properties")
        {
            let mut props = Vec::new();
            for row in table
                .head
                .rows
                .iter()
                .chain(table.bodies.iter().flat_map(|b| b.body.iter()))
            {
                if let [c0, c1, ..] = row.cells.as_slice() {
                    let k = cell_text(c0);
                    let v = cell_text(c1);
                    if !k.is_empty() && !v.is_empty() {
                        props.push((k, v));
                    }
                }
            }
            apply_properties_to_meta(&props, meta);
        }
    }
}

pub(super) fn cell_text(cell: &Cell) -> String {
    let mut out = String::new();
    for block in &cell.content {
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&stringify(inlines));
            }
            _ => {}
        }
    }
    out.trim().to_owned()
}

fn push_callout_open(out: &mut String, kind: &str) {
    weavon_data::push_slices(
        out,
        &[
            r#"<div class="callout callout-"#,
            kind,
            r#"" kind=""#,
            kind,
            r#"">"#,
        ],
    );
}

fn push_details_open(out: &mut String, summary: Option<&str>) {
    out.push_str(r#"<div class="callout callout-note toggle" kind="note""#);
    if let Some(s) = summary {
        weavon_data::push_slices(out, &[r#" title=""#, &escape_html_attr(s), r#"""#]);
    }
    out.push_str(r#" collapse="closed">"#);
}
