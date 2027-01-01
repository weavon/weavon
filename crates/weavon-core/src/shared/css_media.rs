//! Print-medium evaluation for HTML `media` attributes and CSS `@media` rules.

use crate::FormatId;
use crate::context::HtmlStyleEntry;
use crate::shared::{str_to, text_from};
use weavon_ast::{Block, Caption, Format, Inline, MathType, QuoteType, Row, Table, Text};

/// Source-order metadata stored in [`HtmlStyleEntry`] so `html+raw_html`
/// preserves HTML source order for reordered figures, `tfoot`-before-`tbody`
/// tables, and surviving endnotes without changing the Pandoc AST.
#[doc(hidden)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Copy, Default)]
pub struct HtmlStyleOrder {
    pub exact_hash: u64,
    pub shape_hash: u64,
    pub refs: u32,
    pub kind: u8,
}

impl HtmlStyleOrder {
    pub const CSS: u8 = 0;
    pub const FIGURE: u8 = 1;
    pub const TABLE: u8 = 2;
    pub const TABLE_FOOT_FIRST: u8 = 3;
    pub const ENDNOTE: u8 = 4;
    pub const ENDNOTE_INERT: u8 = 5;

    pub const fn is_css(self) -> bool {
        self.kind == Self::CSS
    }

    pub const fn is_stream(self) -> bool {
        matches!(self.kind, Self::CSS | Self::ENDNOTE | Self::ENDNOTE_INERT)
    }
}

impl HtmlStyleEntry {
    #[doc(hidden)]
    pub fn order(before_block: usize, order: HtmlStyleOrder, runs: Text) -> Self {
        Self {
            before_block,
            media: None,
            css: runs,
            bytes: 0,
            order,
        }
    }
}

/// Encodes non-zero signed figure child runs into a compact comma-separated
/// ASCII string stored in [`HtmlStyleEntry::css`].
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn encode_figure_runs(runs: &[i32]) -> Text {
    let mut out = String::new();
    for (i, &run) in runs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if run < 0 {
            out.push('-');
        }
        let mut n = run.unsigned_abs();
        let mut buf = [0u8; 10];
        let mut pos = buf.len();
        loop {
            pos -= 1;
            buf[pos] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        if let Ok(s) = std::str::from_utf8(&buf[pos..]) {
            out.push_str(s);
        }
    }
    Text::new(out)
}

#[cold]
#[inline(never)]
fn parse_run_i32(text: &str) -> i32 {
    let bytes = text.as_bytes();
    let (neg, rest) = match bytes.first() {
        Some(b'-') => (true, &bytes[1..]),
        _ => (false, bytes),
    };
    let mut acc = 0i32;
    for &b in rest {
        if b.is_ascii_digit() {
            acc = acc.saturating_mul(10).saturating_add(i32::from(b - b'0'));
        }
    }
    if neg { acc.saturating_neg() } else { acc }
}

/// Content hashes and style/template presence for one AST container or note.
#[doc(hidden)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Copy)]
pub struct HtmlStyleFingerprint {
    pub exact_hash: u64,
    pub shape_hash: u64,
    pub has_style_or_template: bool,
}

/// Stack entry for iterative AST walks shared across HTML style collection and
/// container fingerprinting.
#[doc(hidden)]
pub enum AstVisit<'a> {
    Block(&'a Block),
    Inline(&'a Inline),
}

#[doc(hidden)]
#[inline(never)]
pub fn push_blocks<'a>(stack: &mut Vec<AstVisit<'a>>, blocks: &'a [Block]) {
    for block in blocks.iter().rev() {
        stack.push(AstVisit::Block(block));
    }
}

#[doc(hidden)]
#[inline(never)]
pub fn push_inlines<'a>(stack: &mut Vec<AstVisit<'a>>, inlines: &'a [Inline]) {
    for inline in inlines.iter().rev() {
        stack.push(AstVisit::Inline(inline));
    }
}

#[doc(hidden)]
#[inline(never)]
pub fn push_rows<'a>(stack: &mut Vec<AstVisit<'a>>, rows: &'a [Row]) {
    for row in rows.iter().rev() {
        for cell in row.cells.iter().rev() {
            push_blocks(stack, &cell.content);
        }
    }
}

#[doc(hidden)]
#[inline(never)]
pub fn push_common_block<'a>(
    stack: &mut Vec<AstVisit<'a>>,
    block: &'a Block,
    include_inlines: bool,
) {
    match block {
        Block::Plain(xs) | Block::Para(xs) => {
            if include_inlines {
                push_inlines(stack, xs);
            }
        }
        Block::LineBlock(lines) => {
            if include_inlines {
                for line in lines.iter().rev() {
                    push_inlines(stack, line);
                }
            }
        }
        Block::Header(h) => {
            if include_inlines {
                push_inlines(stack, &h.2);
            }
        }
        Block::BlockQuote(children) => push_blocks(stack, children),
        Block::Div(d) => push_blocks(stack, &d.1),
        Block::BulletList(items) => {
            for item in items.iter().rev() {
                push_blocks(stack, item);
            }
        }
        Block::OrderedList(o) => {
            for item in o.1.iter().rev() {
                push_blocks(stack, item);
            }
        }
        Block::DefinitionList(items) => {
            for (term, defs) in items.iter().rev() {
                for def in defs.iter().rev() {
                    push_blocks(stack, def);
                }
                if include_inlines {
                    push_inlines(stack, term);
                }
            }
        }
        Block::Figure(_)
        | Block::Table(_)
        | Block::RawBlock(_)
        | Block::CodeBlock(_)
        | Block::HorizontalRule => {}
    }
}

#[doc(hidden)]
#[inline(never)]
pub fn push_common_inline<'a>(stack: &mut Vec<AstVisit<'a>>, inline: &'a Inline) {
    match inline {
        Inline::Emph(xs)
        | Inline::Underline(xs)
        | Inline::Strong(xs)
        | Inline::Strikeout(xs)
        | Inline::Superscript(xs)
        | Inline::Subscript(xs)
        | Inline::SmallCaps(xs)
        | Inline::Quoted(_, xs) => push_inlines(stack, xs),
        Inline::Cite(c) => push_inlines(stack, &c.1),
        Inline::Link(l) | Inline::Image(l) => push_inlines(stack, &l.1),
        Inline::Span(s) => push_inlines(stack, &s.1),
        Inline::Note(_)
        | Inline::RawInline(_)
        | Inline::Str(_)
        | Inline::Space
        | Inline::SoftBreak
        | Inline::LineBreak
        | Inline::Code(_)
        | Inline::Math(..) => {}
    }
}

#[doc(hidden)]
#[inline(never)]
pub fn push_table_children<'a>(
    stack: &mut Vec<AstVisit<'a>>,
    table: &'a Table,
    foot_first: bool,
    include_short: bool,
) {
    if foot_first {
        for body in table.bodies.iter().rev() {
            push_rows(stack, &body.body);
            push_rows(stack, &body.head);
        }
        push_rows(stack, &table.foot.rows);
    } else {
        push_rows(stack, &table.foot.rows);
        for body in table.bodies.iter().rev() {
            push_rows(stack, &body.body);
            push_rows(stack, &body.head);
        }
    }
    push_rows(stack, &table.head.rows);
    push_blocks(stack, &table.caption.long);
    if include_short && let Some(short) = &table.caption.short {
        push_inlines(stack, short);
    }
}

#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn push_figure_runs<'a>(
    stack: &mut Vec<AstVisit<'a>>,
    caption: &'a Caption,
    content: &'a [Block],
    runs_text: &str,
    include_short: bool,
) {
    let mut body_pos = 0usize;
    let mut cap_pos = 0usize;
    let mut spans: Vec<(bool, usize, usize)> = Vec::new();
    for part in runs_text.split(',') {
        let run = parse_run_i32(part);
        if run > 0 {
            let end = body_pos.saturating_add(run as usize).min(content.len());
            spans.push((false, body_pos, end));
            body_pos = end;
        } else if run < 0 {
            let end = cap_pos
                .saturating_add(run.unsigned_abs() as usize)
                .min(caption.long.len());
            spans.push((true, cap_pos, end));
            cap_pos = end;
        }
    }
    if let Some(last) = spans.iter_mut().rfind(|s| !s.0) {
        last.2 = content.len();
    } else if body_pos < content.len() {
        spans.push((false, body_pos, content.len()));
    }
    if let Some(last) = spans.iter_mut().rfind(|s| s.0) {
        last.2 = caption.long.len();
    } else if cap_pos < caption.long.len() {
        spans.push((true, cap_pos, caption.long.len()));
    }
    let first_cap = spans.iter().position(|&(is_cap, _, _)| is_cap);
    for (idx, (is_cap, start, end)) in spans.into_iter().enumerate().rev() {
        if is_cap {
            push_blocks(stack, &caption.long[start..end]);
            if include_short
                && Some(idx) == first_cap
                && let Some(short) = &caption.short
            {
                push_inlines(stack, short);
            }
        } else {
            push_blocks(stack, &content[start..end]);
        }
    }
}

pub const MAX_HTML_STYLE_BYTES: usize = 1 << 20;
pub const MAX_UNSUPPORTED_MEDIA_BLOCKS: usize = 64;
pub const MAX_UNSUPPORTED_PREVIEW_BYTES: usize = 192;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

struct DualHash {
    exact: u64,
    shape: u64,
    has_style: bool,
}

impl DualHash {
    #[cold]
    #[inline(never)]
    fn mix(&mut self, bytes: &[u8], exact_only: bool) {
        for &byte in bytes {
            self.exact = (self.exact ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
            if !exact_only {
                self.shape = (self.shape ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn text(&mut self, text: &str, exact_only: bool) {
        let len = (text.len() as u64).to_le_bytes();
        self.mix(&len, exact_only);
        self.mix(text.as_bytes(), exact_only);
    }

    #[cold]
    #[inline(never)]
    fn raw(&mut self, tag: u8, format: &Format, text: &str) {
        let exact_only = is_html_format(format) && has_style_or_template(text);
        self.has_style |= exact_only;
        self.mix(&[tag], exact_only);
        self.text(&format.0, exact_only);
        self.text(text, exact_only);
    }
}

fn is_html_format(format: &Format) -> bool {
    format == FormatId::Html || format == FormatId::Html4 || format == FormatId::Html5
}

/// Returns `true` when `text` contains a `<style` or `<template` open/close tag.
#[doc(hidden)]
#[inline(never)]
pub fn has_style_or_template(text: &str) -> bool {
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

fn block_tag(block: &Block) -> u8 {
    match block {
        Block::Plain(_) => 1,
        Block::Para(_) => 2,
        Block::LineBlock(_) => 3,
        Block::CodeBlock(_) => 4,
        Block::RawBlock(_) => 5,
        Block::BlockQuote(_) => 6,
        Block::OrderedList(_) => 7,
        Block::BulletList(_) => 8,
        Block::DefinitionList(_) => 9,
        Block::Header(_) => 10,
        Block::HorizontalRule => 11,
        Block::Table(_) => 12,
        Block::Figure(_) => 13,
        Block::Div(_) => 14,
    }
}

fn inline_tag(inline: &Inline) -> u8 {
    match inline {
        Inline::Str(_) => 20,
        Inline::Emph(_) => 21,
        Inline::Underline(_) => 22,
        Inline::Strong(_) => 23,
        Inline::Strikeout(_) => 24,
        Inline::Superscript(_) => 25,
        Inline::Subscript(_) => 26,
        Inline::SmallCaps(_) => 27,
        Inline::Quoted(QuoteType::SingleQuote, _) => 28,
        Inline::Quoted(QuoteType::DoubleQuote, _) => 29,
        Inline::Cite(_) => 30,
        Inline::Code(_) => 31,
        Inline::Space => 32,
        Inline::SoftBreak => 33,
        Inline::LineBreak => 34,
        Inline::Math(MathType::DisplayMath, _) => 35,
        Inline::Math(MathType::InlineMath, _) => 36,
        Inline::RawInline(_) => 37,
        Inline::Link(_) => 38,
        Inline::Image(_) => 39,
        Inline::Note(_) => 40,
        Inline::Span(_) => 41,
    }
}

/// Iteratively computes `(exact_hash, shape_hash, has_style_or_template)` for
/// `block` without recursing on the call stack.
#[doc(hidden)]
pub fn fingerprint_block(block: &Block) -> HtmlStyleFingerprint {
    fingerprint_blocks(std::slice::from_ref(block))
}

/// Iteratively computes `(exact_hash, shape_hash, has_style_or_template)` for
/// `blocks`. `shape_hash` omits HTML `<style>` and `<template>` raw nodes so
/// Lua style mutations still match their source container or endnote.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn fingerprint_blocks(blocks: &[Block]) -> HtmlStyleFingerprint {
    let mut hash = DualHash {
        exact: FNV_OFFSET,
        shape: FNV_OFFSET,
        has_style: false,
    };
    let mut stack: Vec<AstVisit<'_>> = Vec::with_capacity(blocks.len().saturating_mul(2));
    push_blocks(&mut stack, blocks);
    while let Some(node) = stack.pop() {
        match node {
            AstVisit::Block(block) => {
                let tag = block_tag(block);
                match block {
                    Block::RawBlock(r) => hash.raw(tag, &r.0, &r.1),
                    Block::CodeBlock(c) => {
                        hash.mix(&[tag], false);
                        hash.text(&c.1, false);
                    }
                    Block::Table(t) => {
                        hash.mix(
                            &[
                                tag,
                                t.caption.long.len() as u8,
                                t.head.rows.len() as u8,
                                t.bodies.len() as u8,
                                t.foot.rows.len() as u8,
                            ],
                            false,
                        );
                        push_table_children(&mut stack, t, false, true);
                    }
                    Block::Figure(f) => {
                        hash.mix(&[tag, f.1.long.len() as u8, f.2.len() as u8], false);
                        push_blocks(&mut stack, &f.2);
                        push_blocks(&mut stack, &f.1.long);
                        if let Some(short) = &f.1.short {
                            push_inlines(&mut stack, short);
                        }
                    }
                    _ => {
                        if let Block::Header(h) = block {
                            hash.mix(&[tag, h.0.clamp(0, 255) as u8], false);
                        } else {
                            hash.mix(&[tag], false);
                        }
                        push_common_block(&mut stack, block, true);
                    }
                }
            }
            AstVisit::Inline(inline) => {
                let tag = inline_tag(inline);
                match inline {
                    Inline::RawInline(r) => hash.raw(tag, &r.0, &r.1),
                    Inline::Str(text) => {
                        hash.mix(&[tag], false);
                        hash.text(text, false);
                    }
                    Inline::Code(c) => {
                        hash.mix(&[tag], false);
                        hash.text(&c.1, false);
                    }
                    Inline::Math(_, text) => {
                        hash.mix(&[tag], false);
                        hash.text(text, false);
                    }
                    _ => {
                        hash.mix(&[tag], false);
                        push_common_inline(&mut stack, inline);
                    }
                }
            }
        }
    }
    HtmlStyleFingerprint {
        exact_hash: hash.exact,
        shape_hash: hash.shape,
        has_style_or_template: hash.has_style,
    }
}

/// Truncates `text` to at most `max_bytes` UTF-8 bytes on a char boundary.
#[inline(never)]
pub fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    str_to(text, cut)
}

/// Result of evaluating a CSS media query list for print output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintMediaEval {
    Applies,
    Skipped,
    Unsupported,
}

/// Evaluates a comma-separated media query list for the print medium.
#[inline(never)]
pub fn evaluate_print_media_query_list(list: &str) -> PrintMediaEval {
    if list.trim().is_empty() {
        return PrintMediaEval::Applies;
    }
    let mut outcome = PrintMediaEval::Skipped;
    for query in split_top_level_commas(list) {
        match evaluate_media_query(query.trim()) {
            PrintMediaEval::Applies => return PrintMediaEval::Applies,
            PrintMediaEval::Unsupported => outcome = PrintMediaEval::Unsupported,
            PrintMediaEval::Skipped => {}
        }
    }
    outcome
}

#[inline(never)]
fn evaluate_media_query(query: &str) -> PrintMediaEval {
    let mut tokens = query.split_ascii_whitespace();
    let Some(first) = tokens.next() else {
        return PrintMediaEval::Unsupported;
    };
    let negate = first.eq_ignore_ascii_case("not");
    let media_type = if negate || first.eq_ignore_ascii_case("only") {
        tokens.next().unwrap_or_default()
    } else {
        first
    };
    if tokens.next().is_some()
        || !is_css_ident(media_type)
        || ["not", "only", "and", "or"]
            .iter()
            .any(|word| media_type.eq_ignore_ascii_case(word))
    {
        return PrintMediaEval::Unsupported;
    }
    let print = media_type.eq_ignore_ascii_case("all") || media_type.eq_ignore_ascii_case("print");
    if print != negate {
        PrintMediaEval::Applies
    } else {
        PrintMediaEval::Skipped
    }
}

/// Returns `true` when `s` is a plain CSS identifier.
pub fn is_css_ident(s: &str) -> bool {
    let start = s.strip_prefix('-').unwrap_or(s);
    start
        .as_bytes()
        .first()
        .is_some_and(|b| !b.is_ascii() || b.is_ascii_alphabetic() || matches!(b, b'_' | b'-'))
        && s.bytes()
            .all(|b| !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Returns the position after the quoted string that starts at `open`.
pub fn skip_string(bytes: &[u8], open: usize) -> usize {
    let quote = bytes.get(open);
    let mut i = open + 1;
    while let Some(b) = bytes.get(i) {
        i += 1;
        if Some(b) == quote {
            break;
        }
        if *b == b'\\' && i < bytes.len() {
            i += 1;
        }
    }
    i
}

fn find_top_level_comma(bytes: &[u8]) -> usize {
    let mut i = 0;
    let mut depth = 0usize;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i);
                continue;
            }
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    i
}

fn split_top_level_commas(args: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(args);
    std::iter::from_fn(move || {
        let input = rest.take()?;
        let end = find_top_level_comma(input.as_bytes());
        rest = input.get(end + 1..);
        Some(str_to(input, end))
    })
}

/// Snapshot of [`HtmlStyleCollector`] state for parser backtracking.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct HtmlStyleSnapshot {
    len: usize,
    bytes: usize,
    unsupported: usize,
    truncated: bool,
}

/// Collects native HTML `<style>` entries in document order under shared print
/// media filtering and byte/unsupported-block budgets.
#[doc(hidden)]
#[derive(Default)]
pub struct HtmlStyleCollector {
    styles: Vec<HtmlStyleEntry>,
    bytes: usize,
    unsupported: usize,
    truncated: bool,
}

impl HtmlStyleCollector {
    pub fn with_truncated(truncated: bool) -> Self {
        Self {
            truncated,
            ..Self::default()
        }
    }

    pub fn snapshot(&self) -> HtmlStyleSnapshot {
        HtmlStyleSnapshot {
            len: self.styles.len(),
            bytes: self.bytes,
            unsupported: self.unsupported,
            truncated: self.truncated,
        }
    }

    pub fn restore(&mut self, snapshot: HtmlStyleSnapshot) {
        self.styles.truncate(snapshot.len);
        self.bytes = snapshot.bytes;
        self.unsupported = snapshot.unsupported;
        self.truncated = snapshot.truncated;
    }

    #[inline(never)]
    pub fn push_chunks(
        &mut self,
        before_block: usize,
        media: Option<&str>,
        min_bytes: usize,
        chunks: &mut dyn Iterator<Item = &str>,
    ) {
        let media = media.map(str::trim).filter(|value| !value.is_empty());
        let eval = match media {
            Some(query) => evaluate_print_media_query_list(query),
            None => PrintMediaEval::Applies,
        };
        match eval {
            PrintMediaEval::Skipped => {}
            PrintMediaEval::Unsupported => {
                if self.unsupported >= MAX_UNSUPPORTED_MEDIA_BLOCKS {
                    return;
                }
                let mut css = String::new();
                for text in chunks {
                    let remaining = MAX_UNSUPPORTED_PREVIEW_BYTES.saturating_sub(css.len());
                    if remaining == 0 {
                        break;
                    }
                    css.push_str(truncate_utf8(text, remaining));
                }
                if !css.trim().is_empty() {
                    self.unsupported += 1;
                    self.styles.push(HtmlStyleEntry {
                        before_block,
                        media: media.map(text_from),
                        css: Text::new(css),
                        bytes: 0,
                        order: HtmlStyleOrder::default(),
                    });
                }
            }
            PrintMediaEval::Applies => {
                let mut css = String::new();
                let mut consumed = 0usize;
                for text in chunks {
                    let remaining = MAX_HTML_STYLE_BYTES.saturating_sub(self.bytes);
                    let slice = truncate_utf8(text, remaining);
                    let take = text.len().min(remaining);
                    css.push_str(slice);
                    self.bytes += take;
                    consumed += take;
                    if let Some(tail) = text.get(slice.len()..)
                        && !tail.trim().is_empty()
                    {
                        self.truncated = true;
                    }
                }
                let extra = min_bytes.saturating_sub(consumed);
                if extra > 0 {
                    let take = extra.min(MAX_HTML_STYLE_BYTES.saturating_sub(self.bytes));
                    self.bytes += take;
                    consumed += take;
                }
                if consumed > 0 {
                    let css = if css.trim().is_empty() {
                        Text::default()
                    } else {
                        Text::new(css)
                    };
                    self.styles.push(HtmlStyleEntry {
                        before_block,
                        media: media.map(text_from),
                        css,
                        bytes: consumed,
                        order: HtmlStyleOrder::default(),
                    });
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    #[inline(never)]
    pub fn push_entry(&mut self, entry: &HtmlStyleEntry, block_offset: usize) {
        if !entry.order.is_css() {
            self.styles.push(HtmlStyleEntry::order(
                entry.before_block.saturating_add(block_offset),
                entry.order,
                entry.css.clone(),
            ));
            return;
        }
        self.push_chunks(
            entry.before_block.saturating_add(block_offset),
            entry.media.as_deref(),
            entry.bytes,
            &mut std::iter::once(entry.css.as_str()),
        );
    }

    #[inline(never)]
    pub fn push(&mut self, styles: Vec<HtmlStyleEntry>, truncated: bool, block_offset: usize) {
        self.truncated |= truncated;
        for entry in &styles {
            self.push_entry(entry, block_offset);
        }
    }

    pub fn finish(self) -> (Vec<HtmlStyleEntry>, bool) {
        (self.styles, self.truncated)
    }
}
