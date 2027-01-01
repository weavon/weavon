//! Print-medium evaluation for HTML `media` attributes and CSS `@media` rules.

use crate::context::HtmlStyleEntry;
use crate::shared::{str_to, text_from};
use weavon_ast::Text;

/// Source-order anchor for a `RawBlock` or `RawInline` `<style>` emitted by
/// the HTML reader when `raw_html` is enabled.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct HtmlRawStyleAnchor(u64);

impl HtmlRawStyleAnchor {
    pub const NONE: Self = Self(0);

    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    pub const fn is_active(self) -> bool {
        self.0 & 1 != 0
    }

    pub const fn hash(self) -> u64 {
        self.0 >> 1
    }

    pub const fn inert(self) -> Self {
        Self(self.0 & !1)
    }

    pub fn from_raw(raw: &str, inert: bool) -> Self {
        let bits = html_raw_style_hash(raw) | 2;
        Self(if inert { bits & !1 } else { bits | 1 })
    }
}

pub const MAX_HTML_STYLE_BYTES: usize = 1 << 20;
pub const MAX_UNSUPPORTED_MEDIA_BLOCKS: usize = 64;
pub const MAX_UNSUPPORTED_PREVIEW_BYTES: usize = 192;

#[doc(hidden)]
#[inline(never)]
pub fn html_raw_style_hash(raw: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in raw.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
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
                        raw_anchor: HtmlRawStyleAnchor::NONE,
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
                        raw_anchor: HtmlRawStyleAnchor::NONE,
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

    fn push_anchor(&mut self, before_block: usize, raw_anchor: HtmlRawStyleAnchor) {
        self.styles.push(HtmlStyleEntry {
            before_block,
            media: None,
            css: Text::default(),
            bytes: 0,
            raw_anchor,
        });
    }

    #[inline(never)]
    pub fn push_raw_anchor(&mut self, before_block: usize, raw: &str, inert: bool) {
        self.push_anchor(before_block, HtmlRawStyleAnchor::from_raw(raw, inert));
    }

    #[cold]
    #[inline(never)]
    pub fn suppress_raw_anchors_in(&mut self, range: std::ops::Range<usize>) {
        for idx in range {
            if let Some(anchor) = self.styles.get(idx).map(|entry| entry.raw_anchor)
                && anchor.is_active()
            {
                self.push_anchor(0, anchor.inert());
            }
        }
    }

    #[inline(never)]
    pub fn push_entry(&mut self, entry: &HtmlStyleEntry, block_offset: usize) {
        if !entry.raw_anchor.is_none() {
            self.push_anchor(
                entry.before_block.saturating_add(block_offset),
                entry.raw_anchor,
            );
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
