//! Hot HTML writer inner loops: plain inline fast path, tag/text emission,
//! and streaming syntax-highlighted code emission.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

use std::borrow::Cow;

use weavon_ast::{Alignment, Block, ColSpec, ColWidth, Inline, Row, Table};
use weavon_highlight::{HtmlVersion, Registry, SliceSession, Syntax, TokenType};
use weavon_layout::{FastLine, Sink};

/// Per-byte classification table for HTML text emission:
/// - bit 0 (1): `&`, `<`, `>` (needs HTML text escaping)
/// - bit 1 (2): `0xE2` (first byte of the arrows that need a text presentation selector)
/// - bit 2 (4): ` ` (breakable space when `--wrap=auto`)
/// - bit 3 (8): `< 0x20` or `>= 0x7F` (non-printable ASCII or non-ASCII)
/// - bit 4 (16): `"`, `'` (needs HTML attribute/code escaping)
pub const TEXT_FLAGS: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut b = 0usize;
    while b < 256 {
        let mut flags = 0u8;
        if b == b'&' as usize || b == b'<' as usize || b == b'>' as usize {
            flags |= 1;
        }
        if b == 0xE2 {
            flags |= 2;
        }
        if b == b' ' as usize {
            flags |= 4;
        }
        if b < 0x20 || b >= 0x7F {
            flags |= 8;
        }
        if b == b'"' as usize || b == b'\'' as usize {
            flags |= 16;
        }
        table[b] = flags;
        b += 1;
    }
    table
};

/// Mask for plain HTML text checks (bits 0..=3; quotes do not need text escaping).
const TEXT_ONLY_MASK: u8 = 0x0F;
/// Mask for plain HTML attribute/code checks (bits 0, 3, 4; spaces allowed).
const CODE_ESCAPE_MASK: u8 = 1 | 8 | 16;
/// Mask for plain unbreakable attribute values (no escapes, spaces, or non-ASCII).
const ATTR_VAL_MASK: u8 = 1 | 4 | 8 | 16;

/// Returns the OR of [`TEXT_FLAGS`] across all bytes in `text`.
#[inline]
pub fn text_flags(text: &str) -> u8 {
    let mut flags = 0u8;
    for &b in text.as_bytes() {
        flags |= TEXT_FLAGS[usize::from(b)];
    }
    flags
}

/// Configuration flags for [`fast_plain_inlines_loop`].
#[derive(Clone, Copy)]
pub struct FastInlineConfig {
    /// Whether `--wrap=auto` is active.
    pub wraps: bool,
    /// Whether nesting depth allows inline children (`depth + 2 < max_depth`).
    pub can_nest: bool,
    /// Whether HTML5 rules apply.
    pub html5: bool,
    /// Whether we are already inside an `<a>` element.
    pub in_link: bool,
    /// Whether we are inside a citation span.
    pub in_cite: bool,
    /// Whether `#fragment` URLs need no rewriting (`!revealjs && identifier_prefix.is_empty()`).
    pub plain_fragment_ok: bool,
}

#[inline]
fn is_plain_attr_val(s: &str) -> bool {
    (text_flags(s) & ATTR_VAL_MASK) == 0
}

/// Returns `true` when `inlines` is a flat run of plain printable-ASCII `Str`,
/// `Space`, and (when `wraps`) `SoftBreak` that needs no HTML escaping or
/// nested dispatch.
#[inline]
fn is_plain_ascii_slice(inlines: &[Inline], wraps: bool) -> bool {
    let mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };
    for inline in inlines {
        match inline {
            Inline::Str(text) => {
                if (text_flags(text) & mask) != 0 {
                    return false;
                }
            }
            Inline::Space => {}
            Inline::SoftBreak if wraps => {}
            _ => return false,
        }
    }
    true
}

/// Writes a flat run of plain printable-ASCII `Str`, `Space`, and (when `wraps`)
/// `SoftBreak` onto `fast` in a single pass, returning `false` if any inline is
/// non-plain or overflows the line (caller rolls back to checkpoint).
#[inline]
fn write_plain_slice_checked(fast: &mut FastLine<'_>, inlines: &[Inline], wraps: bool) -> bool {
    let mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };
    let len = inlines.len();
    let mut j = 0;
    while j < len {
        match &inlines[j] {
            Inline::Str(text) => {
                if !text.is_empty() {
                    if (text_flags(text) & mask) != 0 {
                        return false;
                    }
                    let followed = wraps
                        && matches!(inlines.get(j + 1), Some(Inline::Space | Inline::SoftBreak));
                    let ok = if followed {
                        fast.write_word_space(text)
                    } else {
                        fast.write_word_no_space(text)
                    };
                    if !ok {
                        return false;
                    }
                    j += 1 + usize::from(followed);
                    continue;
                }
                j += 1;
            }
            Inline::Space => {
                if wraps {
                    fast.push_space();
                } else if !fast.write_word_no_space(" ") {
                    return false;
                }
                j += 1;
            }
            Inline::SoftBreak if wraps => {
                fast.push_space();
                j += 1;
            }
            _ => return false,
        }
    }
    true
}

/// Writes text with single spaces as breakable spaces into `out`.
pub fn write_words(out: &mut Sink, text: &str) {
    for (line_index, line) in text.split('\n').enumerate() {
        if line_index > 0 {
            out.newline();
        }
        let mut rest = line;
        while !rest.is_empty() {
            let run = rest.len() - rest.trim_start_matches(' ').len();
            let end = match run {
                0 => rest.find(' ').unwrap_or(rest.len()),
                1 => 0,
                _ => run,
            };
            if end == 0 {
                out.space();
                rest = &rest[1..];
            } else {
                out.text(&rest[..end]);
                rest = &rest[end..];
            }
        }
    }
}

/// Escapes `text`, starting the markup scan at byte index `first` (all bytes
/// before `first` contain no markup characters).
#[doc(hidden)]
pub fn escape_from(text: &str, first: usize, ascii: bool, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut start = 0;
    for (offset, &byte) in text.as_bytes()[first..].iter().enumerate() {
        let reference = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' if attribute => "&quot;",
            b'\'' if attribute => "&#39;",
            _ => continue,
        };
        let index = first + offset;
        push_text(&mut out, &text[start..index], ascii);
        out.push_str(reference);
        start = index + 1;
    }
    push_text(&mut out, &text[start..], ascii);
    out
}

/// Appends text that has no markup characters. With `ascii`, each
/// character outside ASCII becomes a character reference.
fn push_text(out: &mut String, text: &str, ascii: bool) {
    if !ascii || text.is_ascii() {
        out.push_str(text);
        return;
    }
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] < 0x80 {
            i += 1;
        } else {
            out.push_str(&text[start..i]);
            let ch = text[i..].chars().next().unwrap_or('\0');
            push_char_reference(out, ch);
            i += ch.len_utf8();
            start = i;
        }
    }
    out.push_str(&text[start..]);
}

fn push_char_reference(out: &mut String, c: char) {
    use std::fmt::Write;
    let _ = write!(out, "&#x{:X};", u32::from(c));
}

/// Escapes `&`, `<`, `>`, `"` and `'` for an HTML attribute value. Text
/// without a character to escape needs no copy.
#[doc(hidden)]
pub fn escape_attribute_borrowed(text: &str) -> Cow<'_, str> {
    match text
        .bytes()
        .position(|byte| matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        Some(first) => Cow::Owned(escape_from(text, first, false, true)),
        None => Cow::Borrowed(text),
    }
}

const TEXT_PRESENTATION_ARROWS: [char; 2] = ['↔', '↩'];

/// Adds the text presentation selector after each arrow that requires it.
pub fn with_text_presentation(text: Cow<'_, str>) -> Cow<'_, str> {
    if !text.contains(TEXT_PRESENTATION_ARROWS) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 3);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if TEXT_PRESENTATION_ARROWS.contains(&c) && chars.peek() != Some(&'\u{fe0e}') {
            out.push('\u{fe0e}');
        }
    }
    Cow::Owned(out)
}

/// Writes text when the caller can omit the presentation selector check.
#[inline]
pub fn write_text_fast(out: &mut Sink, text: &str, wraps: bool) -> bool {
    if text.is_empty() {
        return true;
    }
    let flags = text_flags(text) & TEXT_ONLY_MASK;
    if flags == 0 || (flags == 4 && !wraps) {
        out.text_sized(text, text.len());
        return true;
    }
    if flags & 2 != 0 && text.contains(TEXT_PRESENTATION_ARROWS) {
        return false;
    }
    let escaped = if flags & 1 != 0 {
        let first = text
            .bytes()
            .position(|b| matches!(b, b'&' | b'<' | b'>'))
            .unwrap_or(0);
        Cow::Owned(escape_from(text, first, false, false))
    } else {
        Cow::Borrowed(text)
    };
    if flags & 4 != 0 && wraps {
        write_words(out, &escaped);
    } else if flags & 8 == 0 {
        out.text_sized(&escaped, escaped.len());
    } else {
        out.text(&escaped);
    }
    true
}

#[inline]
fn emit_plain_str(out: &mut Sink, text: &str, followed_by_space: bool, wraps: bool) -> usize {
    if wraps && followed_by_space {
        out.text_sized_space(text, text.len());
        2
    } else {
        out.text_sized(text, text.len());
        1
    }
}

enum InlineStep<'a> {
    Done,
    Escape(&'a str),
    Plain(&'a str, bool),
    SpaceOverflow,
    WrapOverflow(&'static str, &'static str, &'a [Inline]),
    CodeOverflow(&'a str),
    LinkOverflow(&'a str, Option<&'a str>, Option<&'a str>, &'a [Inline]),
    CiteOverflow(&'a str, &'a [Inline]),
}

#[cold]
#[inline(never)]
fn step_without_fast_line<'a>(
    inlines: &'a [Inline],
    i: &mut usize,
    cfg: FastInlineConfig,
) -> InlineStep<'a> {
    let wraps = cfg.wraps;
    let can_nest = cfg.can_nest;
    while *i < inlines.len() {
        return match &inlines[*i] {
            Inline::Str(text) => {
                if text.is_empty() {
                    *i += 1;
                    continue;
                }
                let flags = text_flags(text) & TEXT_ONLY_MASK;
                if flags != 0 && !(flags == 4 && !wraps) {
                    InlineStep::Escape(text.as_str())
                } else {
                    let followed_by_space = wraps
                        && matches!(inlines.get(*i + 1), Some(Inline::Space | Inline::SoftBreak));
                    InlineStep::Plain(text.as_str(), followed_by_space)
                }
            }
            Inline::Space => InlineStep::SpaceOverflow,
            Inline::SoftBreak if wraps => InlineStep::SpaceOverflow,
            Inline::Emph(inner)
            | Inline::Strong(inner)
            | Inline::Underline(inner)
            | Inline::Strikeout(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner)
                if can_nest && is_plain_ascii_slice(inner, wraps) =>
            {
                let (open, close) = match &inlines[*i] {
                    Inline::Emph(_) => ("<em>", "</em>"),
                    Inline::Strong(_) => ("<strong>", "</strong>"),
                    Inline::Underline(_) => ("<u>", "</u>"),
                    Inline::Strikeout(_) => ("<del>", "</del>"),
                    Inline::Superscript(_) => ("<sup>", "</sup>"),
                    _ => ("<sub>", "</sub>"),
                };
                InlineStep::WrapOverflow(open, close, inner)
            }
            Inline::Code(b)
                if can_nest
                    && b.0.is_empty()
                    && !b.1.is_empty()
                    && (text_flags(&b.1) & (TEXT_ONLY_MASK & !4)) == 0 =>
            {
                InlineStep::CodeOverflow(b.1.as_str())
            }
            Inline::Link(b)
                if can_nest
                    && !cfg.in_link
                    && cfg.html5
                    && b.0.id.is_empty()
                    && b.0.attributes.is_empty()
                    && b.0.classes.len() <= 1
                    && !b.2.url.starts_with("mailto:")
                    && (!cfg.in_cite || !b.2.url.starts_with("#ref-"))
                    && (!b.2.url.starts_with('#') || cfg.plain_fragment_ok)
                    && is_plain_attr_val(&b.2.url)
                    && is_plain_attr_val(&b.2.title)
                    && b.0.classes.first().is_none_or(|c| is_plain_attr_val(c))
                    && is_plain_ascii_slice(&b.1, wraps) =>
            {
                let class =
                    b.0.classes
                        .first()
                        .map(weavon_ast::Text::as_str)
                        .filter(|c| !c.is_empty());
                let title = (!b.2.title.is_empty()).then_some(b.2.title.as_str());
                InlineStep::LinkOverflow(b.2.url.as_str(), class, title, &b.1)
            }
            Inline::Cite(b)
                if can_nest
                    && cfg.html5
                    && b.0.len() == 1
                    && is_plain_attr_val(&b.0[0].id)
                    && is_plain_ascii_slice(&b.1, wraps) =>
            {
                InlineStep::CiteOverflow(b.0[0].id.as_str(), &b.1)
            }
            _ => InlineStep::Done,
        };
    }
    InlineStep::Done
}

/// Runs the hot inline fast loop over `inlines[*i..]`, advancing `*i` across
/// plain text, escaped text, spaces, soft breaks, line-wrap boundaries, and
/// simple `Emph`/`Strong`/`Underline`/`Strikeout`/`Superscript`/`Subscript`/
/// `Code`/`Link`/`Cite` nodes.
///
/// Returns `Some(text)` only if a `Str` contains an arrow that requires the
/// caller's version-specific hook (with `*i` still pointing at that `Str`).
pub fn fast_plain_inlines_loop<'a>(
    out: &mut Sink,
    inlines: &'a [Inline],
    i: &mut usize,
    cfg: FastInlineConfig,
) -> Option<&'a str> {
    fast_plain_inlines_loop_with_close(out, inlines, i, cfg, None).0
}

/// Runs the hot inline fast loop over `inlines[*i..]`, optionally emitting
/// `close_tag` directly on the active `FastLine` when all inlines finish.
/// Returns `(arrow_text, closed_in_fast_line)`.
fn fast_plain_inlines_loop_with_close<'a>(
    out: &mut Sink,
    inlines: &'a [Inline],
    i: &mut usize,
    cfg: FastInlineConfig,
    close_tag: Option<&str>,
) -> (Option<&'a str>, bool) {
    let len = inlines.len();
    let wraps = cfg.wraps;
    let can_nest = cfg.can_nest;
    let html5 = cfg.html5;
    let in_link = cfg.in_link;
    let in_cite = cfg.in_cite;
    let plain_fragment_ok = cfg.plain_fragment_ok;
    let text_mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };
    let mut closed = false;

    while *i < len {
        let step = if let Some(mut fast) = out.try_fast_line() {
            loop {
                if *i >= len {
                    if let Some(tag) = close_tag
                        && fast.write_word_no_space(tag)
                    {
                        closed = true;
                    }
                    break InlineStep::Done;
                }
                match &inlines[*i] {
                    Inline::Str(text) => {
                        if text.is_empty() {
                            *i += 1;
                            continue;
                        }
                        if (text_flags(text) & text_mask) != 0 {
                            break InlineStep::Escape(text.as_str());
                        }
                        let followed_by_space = wraps
                            && matches!(
                                inlines.get(*i + 1),
                                Some(Inline::Space | Inline::SoftBreak)
                            );
                        let wrote = if followed_by_space {
                            fast.write_word_space(text)
                        } else {
                            fast.write_word_no_space(text)
                        };
                        if wrote {
                            *i += 1 + usize::from(followed_by_space);
                            continue;
                        }
                        break InlineStep::Plain(text.as_str(), followed_by_space);
                    }
                    Inline::Space => {
                        if wraps {
                            fast.push_space();
                            *i += 1;
                            continue;
                        }
                        if fast.write_word_no_space(" ") {
                            *i += 1;
                            continue;
                        }
                        break InlineStep::SpaceOverflow;
                    }
                    Inline::SoftBreak if wraps => {
                        fast.push_space();
                        *i += 1;
                        continue;
                    }
                    Inline::Emph(inner)
                    | Inline::Strong(inner)
                    | Inline::Underline(inner)
                    | Inline::Strikeout(inner)
                    | Inline::Superscript(inner)
                    | Inline::Subscript(inner)
                        if can_nest =>
                    {
                        let (open, close) = match &inlines[*i] {
                            Inline::Emph(_) => ("<em>", "</em>"),
                            Inline::Strong(_) => ("<strong>", "</strong>"),
                            Inline::Underline(_) => ("<u>", "</u>"),
                            Inline::Strikeout(_) => ("<del>", "</del>"),
                            Inline::Superscript(_) => ("<sup>", "</sup>"),
                            _ => ("<sub>", "</sub>"),
                        };
                        let cp = fast.checkpoint();
                        if !fast.write_word_no_space(open)
                            || !write_plain_slice_checked(&mut fast, inner, wraps)
                            || !fast.write_word_no_space(close)
                        {
                            fast.rollback(cp);
                            if is_plain_ascii_slice(inner, wraps) {
                                break InlineStep::WrapOverflow(open, close, inner);
                            }
                            break InlineStep::Done;
                        }
                        *i += 1;
                        continue;
                    }
                    Inline::Code(b)
                        if can_nest
                            && b.0.is_empty()
                            && !b.1.is_empty()
                            && (text_flags(&b.1) & (TEXT_ONLY_MASK & !4)) == 0 =>
                    {
                        let code = b.1.as_str();
                        if !fast.write_parts_no_space(&["<code>", code, "</code>"], 13 + code.len())
                        {
                            break InlineStep::CodeOverflow(code);
                        }
                        *i += 1;
                        continue;
                    }
                    Inline::Link(b)
                        if can_nest
                            && !in_link
                            && html5
                            && b.0.id.is_empty()
                            && b.0.attributes.is_empty()
                            && b.0.classes.len() <= 1
                            && !b.2.url.starts_with("mailto:")
                            && (!in_cite || !b.2.url.starts_with("#ref-"))
                            && (!b.2.url.starts_with('#') || plain_fragment_ok)
                            && is_plain_attr_val(&b.2.url)
                            && is_plain_attr_val(&b.2.title)
                            && b.0.classes.first().is_none_or(|c| is_plain_attr_val(c)) =>
                    {
                        let cp = fast.checkpoint();
                        let class =
                            b.0.classes
                                .first()
                                .map(weavon_ast::Text::as_str)
                                .filter(|c| !c.is_empty());
                        let title = (!b.2.title.is_empty()).then_some(b.2.title.as_str());
                        let url = b.2.url.as_str();
                        let open_ok = if !fast.write_word_space("<a") {
                            false
                        } else {
                            match (class, title) {
                                (None, None) => fast
                                    .write_parts_no_space(&["href=\"", url, "\">"], 8 + url.len()),
                                (None, Some(t)) => {
                                    fast.write_parts_no_space(
                                        &["href=\"", url, "\""],
                                        7 + url.len(),
                                    ) && {
                                        fast.push_space();
                                        fast.write_parts_no_space(
                                            &["title=\"", t, "\">"],
                                            9 + t.len(),
                                        )
                                    }
                                }
                                (Some(c), None) => {
                                    fast.write_parts_no_space(
                                        &["href=\"", url, "\""],
                                        7 + url.len(),
                                    ) && {
                                        fast.push_space();
                                        fast.write_parts_no_space(
                                            &["class=\"", c, "\">"],
                                            9 + c.len(),
                                        )
                                    }
                                }
                                (Some(c), Some(t)) => {
                                    fast.write_parts_no_space(
                                        &["href=\"", url, "\""],
                                        7 + url.len(),
                                    ) && {
                                        fast.push_space();
                                        fast.write_parts_no_space(
                                            &["class=\"", c, "\""],
                                            8 + c.len(),
                                        )
                                    } && {
                                        fast.push_space();
                                        fast.write_parts_no_space(
                                            &["title=\"", t, "\">"],
                                            9 + t.len(),
                                        )
                                    }
                                }
                            }
                        };
                        if !open_ok
                            || !write_plain_slice_checked(&mut fast, &b.1, wraps)
                            || !fast.write_word_no_space("</a>")
                        {
                            fast.rollback(cp);
                            if is_plain_ascii_slice(&b.1, wraps) {
                                break InlineStep::LinkOverflow(url, class, title, &b.1);
                            }
                            break InlineStep::Done;
                        }
                        *i += 1;
                        continue;
                    }
                    Inline::Cite(b)
                        if can_nest && html5 && b.0.len() == 1 && is_plain_attr_val(&b.0[0].id) =>
                    {
                        let cp = fast.checkpoint();
                        let id = b.0[0].id.as_str();
                        let ok = fast.write_word_space("<span")
                            && fast.write_word_space("class=\"citation\"")
                            && fast
                                .write_parts_no_space(&["data-cites=\"", id, "\">"], 14 + id.len())
                            && write_plain_slice_checked(&mut fast, &b.1, wraps)
                            && fast.write_word_no_space("</span>");
                        if !ok {
                            fast.rollback(cp);
                            if is_plain_ascii_slice(&b.1, wraps) {
                                break InlineStep::CiteOverflow(id, &b.1);
                            }
                            break InlineStep::Done;
                        }
                        *i += 1;
                        continue;
                    }
                    _ => break InlineStep::Done,
                }
            }
        } else {
            step_without_fast_line(inlines, i, cfg)
        };
        match step {
            InlineStep::Done => return (None, closed),
            InlineStep::Escape(text) => {
                if !write_text_fast(out, text, wraps) {
                    return (Some(text), false);
                }
                *i += 1;
            }
            InlineStep::Plain(text, followed_by_space) => {
                *i += emit_plain_str(out, text, followed_by_space, wraps);
            }
            InlineStep::SpaceOverflow => {
                if wraps {
                    out.space();
                } else {
                    out.text_sized(" ", 1);
                }
                *i += 1;
            }
            InlineStep::WrapOverflow(open, close, inner) => {
                out.text_sized(open, open.len());
                let mut j = 0;
                let (_, inner_closed) =
                    fast_plain_inlines_loop_with_close(out, inner, &mut j, cfg, Some(close));
                if !inner_closed {
                    out.text_sized(close, close.len());
                }
                *i += 1;
            }
            InlineStep::CodeOverflow(code) => {
                out.text_sized("<code>", 6);
                out.text(code);
                out.text_sized("</code>", 7);
                *i += 1;
            }
            InlineStep::LinkOverflow(url, class, title, inner) => {
                match (class, title) {
                    (None, None) => write_tag_attrs_str(out, "a", &[("href", url)], "\">"),
                    (None, Some(t)) => {
                        write_tag_attrs_str(out, "a", &[("href", url), ("title", t)], "\">")
                    }
                    (Some(c), None) => {
                        write_tag_attrs_str(out, "a", &[("href", url), ("class", c)], "\">")
                    }
                    (Some(c), Some(t)) => write_tag_attrs_str(
                        out,
                        "a",
                        &[("href", url), ("class", c), ("title", t)],
                        "\">",
                    ),
                }
                let mut j = 0;
                let (_, inner_closed) =
                    fast_plain_inlines_loop_with_close(out, inner, &mut j, cfg, Some("</a>"));
                if !inner_closed {
                    out.text_sized("</a>", 4);
                }
                *i += 1;
            }
            InlineStep::CiteOverflow(id, inner) => {
                write_tag_attrs_str(
                    out,
                    "span",
                    &[("class", "citation"), ("data-cites", id)],
                    "\">",
                );
                let mut j = 0;
                let (_, inner_closed) =
                    fast_plain_inlines_loop_with_close(out, inner, &mut j, cfg, Some("</span>"));
                if !inner_closed {
                    out.text_sized("</span>", 7);
                }
                *i += 1;
            }
        }
    }
    (None, closed)
}

#[inline]
fn is_fast_renderable_slice(inlines: &[Inline], cfg: FastInlineConfig) -> bool {
    if inlines.is_empty() {
        return false;
    }
    if let Some(Inline::Str(first)) = inlines.first()
        && matches!(first.as_str(), "\u{2610}" | "\u{2612}")
    {
        return false;
    }
    for inline in inlines {
        match inline {
            Inline::Str(text) => {
                if (text_flags(text) & 2) != 0 && text.contains(TEXT_PRESENTATION_ARROWS) {
                    return false;
                }
            }
            Inline::Space => {}
            Inline::SoftBreak if cfg.wraps => {}
            Inline::Emph(inner)
            | Inline::Strong(inner)
            | Inline::Underline(inner)
            | Inline::Strikeout(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner)
                if cfg.can_nest && is_plain_ascii_slice(inner, cfg.wraps) => {}
            Inline::Code(b)
                if cfg.can_nest
                    && b.0.is_empty()
                    && !b.1.is_empty()
                    && (text_flags(&b.1) & (TEXT_ONLY_MASK & !4)) == 0 => {}
            Inline::Link(b)
                if cfg.can_nest
                    && !cfg.in_link
                    && cfg.html5
                    && b.0.id.is_empty()
                    && b.0.attributes.is_empty()
                    && b.0.classes.len() <= 1
                    && !b.2.url.starts_with("mailto:")
                    && (!cfg.in_cite || !b.2.url.starts_with("#ref-"))
                    && (!b.2.url.starts_with('#') || cfg.plain_fragment_ok)
                    && is_plain_attr_val(&b.2.url)
                    && is_plain_attr_val(&b.2.title)
                    && b.0.classes.first().is_none_or(|c| is_plain_attr_val(c))
                    && is_plain_ascii_slice(&b.1, cfg.wraps) => {}
            Inline::Cite(b)
                if cfg.can_nest
                    && cfg.html5
                    && b.0.len() == 1
                    && is_plain_attr_val(&b.0[0].id)
                    && is_plain_ascii_slice(&b.1, cfg.wraps) => {}
            _ => return false,
        }
    }
    true
}

/// Appends a single-line plain ASCII inline slice (plain `Str`, `Space`,
/// `SoftBreak`, simple `Code`/`Emph`/`Strong`) onto `buf`, enforcing
/// `line_len <= limit` when `wraps` is true and rejecting task markers.
#[inline]
fn append_single_line_inlines(
    buf: &mut String,
    inlines: &[Inline],
    line_start: usize,
    wraps: bool,
    limit: usize,
    reject_task: bool,
) -> bool {
    if inlines.is_empty() {
        return false;
    }
    if reject_task
        && let Some(Inline::Str(first)) = inlines.first()
        && matches!(first.as_str(), "\u{2610}" | "\u{2612}")
    {
        return false;
    }
    let mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };
    let mut prev_space = true;
    for inline in inlines {
        match inline {
            Inline::Str(text) => {
                if text.is_empty() {
                    continue;
                }
                if (text_flags(text) & mask) != 0 {
                    return false;
                }
                buf.push_str(text);
                prev_space = false;
            }
            Inline::Space => {
                if wraps && prev_space {
                    return false;
                }
                buf.push(' ');
                prev_space = true;
            }
            Inline::SoftBreak if wraps => {
                if prev_space {
                    return false;
                }
                buf.push(' ');
                prev_space = true;
            }
            Inline::Code(b)
                if b.0.is_empty()
                    && !b.1.is_empty()
                    && (text_flags(&b.1) & (TEXT_ONLY_MASK & !4)) == 0 =>
            {
                buf.push_str("<code>");
                buf.push_str(&b.1);
                buf.push_str("</code>");
                prev_space = false;
            }
            Inline::Emph(inner) | Inline::Strong(inner) => {
                let (open, close) = match inline {
                    Inline::Emph(_) => ("<em>", "</em>"),
                    _ => ("<strong>", "</strong>"),
                };
                buf.push_str(open);
                for sub in inner {
                    match sub {
                        Inline::Str(text) if !text.is_empty() => {
                            if (text_flags(text) & mask) != 0 {
                                return false;
                            }
                            buf.push_str(text);
                            prev_space = false;
                        }
                        Inline::Space if !wraps || !prev_space => {
                            buf.push(' ');
                            prev_space = true;
                        }
                        Inline::SoftBreak if wraps && !prev_space => {
                            buf.push(' ');
                            prev_space = true;
                        }
                        _ => return false,
                    }
                }
                buf.push_str(close);
                prev_space = false;
            }
            _ => return false,
        }
        if wraps && buf.len() - line_start > limit {
            return false;
        }
    }
    !(wraps && prev_space)
}

/// Attempts to render an entire simple `<ul>` or `<ol>` (with optional 1-level
/// nested `<ul>`) directly into `buf` in a single pass and emit it via one
/// `Sink::text_ascii_multiline` call. Returns `true` if handled, or `false`
/// leaving `out` untouched.
#[allow(
    clippy::too_many_arguments,
    reason = "the sink, the buffer, the list tags and the wrap limits are separate inputs"
)]
pub fn try_render_simple_list_fast(
    out: &mut Sink,
    buf: &mut String,
    open_tag: &str,
    close_tag: &str,
    items: &[Vec<Block>],
    wraps: bool,
    limit: usize,
    allow_nested: bool,
) -> bool {
    if items.is_empty() || !open_tag.is_ascii() {
        return false;
    }
    let wrap_open_tag = wraps && open_tag.contains(' ');
    buf.clear();
    if !wrap_open_tag {
        buf.push_str(open_tag);
        buf.push('\n');
    }
    for item in items {
        match item.as_slice() {
            [Block::Plain(inlines)] => {
                let line_start = buf.len();
                buf.push_str("<li>");
                if !append_single_line_inlines(buf, inlines, line_start, wraps, limit, true) {
                    return false;
                }
                buf.push_str("</li>");
                if wraps && buf.len() - line_start > limit {
                    return false;
                }
                buf.push('\n');
            }
            [Block::Plain(inlines), Block::BulletList(sub)] if allow_nested && !sub.is_empty() => {
                let line_start = buf.len();
                buf.push_str("<li>");
                if !append_single_line_inlines(buf, inlines, line_start, wraps, limit, true) {
                    return false;
                }
                buf.push_str("\n<ul>\n");
                for s in sub {
                    let [Block::Plain(si)] = s.as_slice() else {
                        return false;
                    };
                    let sub_start = buf.len();
                    buf.push_str("<li>");
                    if !append_single_line_inlines(buf, si, sub_start, wraps, limit, true) {
                        return false;
                    }
                    buf.push_str("</li>");
                    if wraps && buf.len() - sub_start > limit {
                        return false;
                    }
                    buf.push('\n');
                }
                buf.push_str("</ul></li>\n");
            }
            _ => return false,
        }
    }
    buf.push_str(close_tag);
    if wrap_open_tag {
        let mut parts = open_tag.split(' ');
        if let Some(first) = parts.next() {
            out.text_sized(first, first.len());
            for part in parts {
                out.space();
                out.text_sized(part, part.len());
            }
        }
        out.newline();
    }
    out.text_ascii_multiline(buf, close_tag.len());
    true
}

/// Attempts to render an entire simple `<dl>` (plain single-line `<dt>` and
/// single-`Plain` `<dd>` items) in one pass into `buf` via `text_ascii_multiline`.
pub fn try_render_simple_deflist_fast(
    out: &mut Sink,
    buf: &mut String,
    items: &[(Vec<Inline>, Vec<Vec<Block>>)],
    wraps: bool,
    limit: usize,
) -> bool {
    if items.is_empty() {
        return false;
    }
    buf.clear();
    buf.push_str("<dl>\n");
    for (term, definitions) in items {
        if definitions.is_empty() {
            return false;
        }
        let dt_start = buf.len();
        buf.push_str("<dt>");
        if !append_single_line_inlines(buf, term, dt_start, wraps, limit, false) {
            return false;
        }
        buf.push_str("</dt>");
        if wraps && buf.len() - dt_start > limit {
            return false;
        }
        buf.push('\n');
        for def in definitions {
            let [Block::Plain(inlines)] = def.as_slice() else {
                return false;
            };
            buf.push_str("<dd>\n");
            let dd_start = buf.len();
            if !append_single_line_inlines(buf, inlines, dd_start, wraps, limit, false) {
                return false;
            }
            buf.push_str("\n</dd>\n");
        }
    }
    buf.push_str("</dl>");
    out.text_ascii_multiline(buf, 5);
    true
}

/// Renders a contiguous prefix of plain list items (`<li>...</li>`),
/// including 1-level nested plain `<ul>` lists when `allow_nested` is true,
/// directly in `weavon-html-core` (`"s"`). Returns the index of the first
/// item that requires the cold path.
pub fn try_render_plain_list_items_fast(
    out: &mut Sink,
    items: &[Vec<Block>],
    cfg: FastInlineConfig,
    allow_nested: bool,
) -> usize {
    let mut idx = 0;
    while idx < items.len() {
        match items[idx].as_slice() {
            [Block::Plain(inlines)] if is_fast_renderable_slice(inlines, cfg) => {
                out.cr();
                out.text_sized("<li>", 4);
                let mut i = 0;
                let (_, closed) =
                    fast_plain_inlines_loop_with_close(out, inlines, &mut i, cfg, Some("</li>"));
                if !closed {
                    out.text_sized("</li>", 5);
                }
                idx += 1;
            }
            [Block::Plain(inlines), Block::BulletList(sub)]
                if allow_nested
                    && !sub.is_empty()
                    && is_fast_renderable_slice(inlines, cfg)
                    && sub.iter().all(|s| {
                        matches!(s.as_slice(), [Block::Plain(si)] if is_fast_renderable_slice(si, cfg))
                    }) =>
            {
                out.cr();
                out.text_sized("<li>", 4);
                let mut i = 0;
                fast_plain_inlines_loop(out, inlines, &mut i, cfg);
                out.cr();
                out.text_sized("<ul>", 4);
                out.newline();
                for s in sub {
                    if let [Block::Plain(si)] = s.as_slice() {
                        out.cr();
                        out.text_sized("<li>", 4);
                        let mut j = 0;
                        let (_, closed) = fast_plain_inlines_loop_with_close(
                            out,
                            si,
                            &mut j,
                            cfg,
                            Some("</li>"),
                        );
                        if !closed {
                            out.text_sized("</li>", 5);
                        }
                    }
                }
                out.cr();
                out.text_sized("</ul>", 5);
                out.text_sized("</li>", 5);
                idx += 1;
            }
            _ => break,
        }
    }
    idx
}

/// Formats `prefix` followed by decimal `n` into a stack buffer.
#[doc(hidden)]
#[inline]
pub fn fmt_prefixed_usize<'a>(buf: &'a mut [u8; 32], prefix: &[u8], mut n: usize) -> &'a str {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let dlen = digits.len() - at;
    let plen = prefix.len();
    buf[..plen].copy_from_slice(prefix);
    buf[plen..plen + dlen].copy_from_slice(&digits[at..]);
    std::str::from_utf8(&buf[..plen + dlen]).unwrap_or_default()
}

/// Renders a simple HTML5 header (`<h1>`..`<h6>`) with zero pre-scanning.
///
/// Writes `<hN[ id="..."]>` and runs `fast_plain_inlines_loop` once. If all
/// inlines were rendered, writes `</hN>` and returns `None`; otherwise returns
/// `Some((tag, next_idx))` so the caller finishes `&inlines[next_idx..]` and
/// closes `tag`.
pub fn render_simple_header_fast(
    out: &mut Sink,
    level: i64,
    id: &str,
    inlines: &[Inline],
    cfg: FastInlineConfig,
) -> Option<(&'static str, usize)> {
    let (tag, close_tag) = match level {
        1 => ("h1", "</h1>"),
        2 => ("h2", "</h2>"),
        3 => ("h3", "</h3>"),
        4 => ("h4", "</h4>"),
        5 => ("h5", "</h5>"),
        6 => ("h6", "</h6>"),
        _ => ("h1", "</h1>"),
    };
    if id.is_empty() {
        write_open_empty(out, tag);
    } else {
        write_tag_attrs_str(out, tag, &[("id", id)], "\">");
    }
    let mut i = 0;
    let (hook, closed) =
        fast_plain_inlines_loop_with_close(out, inlines, &mut i, cfg, Some(close_tag));
    if hook.is_none() && i >= inlines.len() {
        if !closed {
            out.text_sized(close_tag, 5);
        }
        return None;
    }
    Some((tag, i))
}

/// Renders a `<p>...</p>` paragraph with zero pre-scanning.
///
/// Writes `<p>` and runs `fast_plain_inlines_loop` once. If all inlines were
/// rendered, writes `</p>` and returns `None`; otherwise returns `Some(next_idx)`
/// so the caller finishes `&inlines[next_idx..]` and writes `</p>`.
pub fn render_simple_para_fast(
    out: &mut Sink,
    inlines: &[Inline],
    cfg: FastInlineConfig,
) -> Option<usize> {
    out.text_sized("<p>", 3);
    let mut i = 0;
    let (hook, closed) =
        fast_plain_inlines_loop_with_close(out, inlines, &mut i, cfg, Some("</p>"));
    if hook.is_none() && i >= inlines.len() {
        if !closed {
            out.text_sized("</p>", 4);
        }
        return None;
    }
    Some(i)
}

/// Writes an HTML5 footnote reference anchor (`<a href="#fnN" ...>`) in `"s"`.
pub fn write_note_ref_html5_fast(out: &mut Sink, number: usize) {
    let mut num_buf = [0u8; 32];
    let num = fmt_prefixed_usize(&mut num_buf, b"", number);
    let nlen = num.len();
    if let Some(mut fast) = out.try_fast_line() {
        let cp = fast.checkpoint();
        let ok = fast.write_word_space("<a")
            && fast.write_parts_no_space(&["href=\"#fn", num, "\""], 10 + nlen)
            && {
                fast.push_space();
                fast.write_word_space("class=\"footnote-ref\"")
            }
            && fast.write_parts_no_space(&["id=\"fnref", num, "\""], 10 + nlen)
            && {
                fast.push_space();
                fast.write_parts_no_space(
                    &["role=\"doc-noteref\"><sup>", num, "</sup></a>"],
                    34 + nlen,
                )
            };
        if ok {
            return;
        }
        fast.rollback(cp);
    }
    out.text_sized("<a", 2);
    out.space();
    out.text_parts_sized(&["href=\"#fn", num, "\""], 10 + nlen, 10 + nlen);
    out.space();
    out.text_sized("class=\"footnote-ref\"", 20);
    out.space();
    out.text_parts_sized(&["id=\"fnref", num, "\""], 10 + nlen, 10 + nlen);
    out.space();
    let tail_len = 34 + nlen;
    out.text_parts_sized(
        &["role=\"doc-noteref\"><sup>", num, "</sup></a>"],
        tail_len,
        tail_len,
    );
}

/// Writes an HTML5 footnote backlink anchor (`<a href="#fnrefN" ...>`) in `"s"`.
pub fn write_note_backlink_html5_fast(out: &mut Sink, number: usize) {
    let mut href_buf = [0u8; 32];
    let href = fmt_prefixed_usize(&mut href_buf, b"#fnref", number);
    out.text_sized("<a", 2);
    out.space();
    out.text_parts_sized(&["href=\"", href, "\""], 7 + href.len(), 7 + href.len());
    out.space();
    out.text_sized("class=\"footnote-back\"", 21);
    out.space();
    out.text_sized("role=\"doc-backlink\">\u{21A9}\u{FE0E}</a>", 25);
}

/// Writes `<li id="fnN">` + recorded note + `</li>` directly in `"s"`.
pub fn write_footnote_li_html5_fast(out: &mut Sink, number: usize, recorded: &weavon_layout::Tape) {
    let mut id_buf = [0u8; 32];
    let id_str = fmt_prefixed_usize(&mut id_buf, b"fn", number);
    out.cr();
    write_tag_attrs_str(out, "li", &[("id", id_str)], "\">");
    out.append(recorded);
    out.text_sized("</li>", 5);
}

/// Renders a simple single-`Para` HTML5 footnote (`<p>...<a class="footnote-back">...</a></p>`)
/// directly in `weavon-html-core` (`"s"`) with zero pre-scanning.
///
/// Returns `Ok(())` if fully rendered, `Err(Some(next_idx))` if `<p>` was
/// emitted and the caller must finish `&inlines[next_idx..]`, write the
/// backlink, and close `</p>`, or `Err(None)` if untouched (not a single `Para`).
pub fn render_simple_note_content_fast(
    out: &mut Sink,
    blocks: &[Block],
    number: usize,
    cfg: FastInlineConfig,
) -> Result<(), Option<usize>> {
    let [Block::Para(inlines)] = blocks else {
        return Err(None);
    };
    out.text_sized("<p>", 3);
    let mut i = 0;
    if fast_plain_inlines_loop(out, inlines, &mut i, cfg).is_none() && i >= inlines.len() {
        write_note_backlink_html5_fast(out, number);
        out.text_sized("</p>", 4);
        return Ok(());
    }
    Err(Some(i))
}

/// Writes a simple unhighlighted `<pre[ class="..."]><code>...</code></pre>` block in `"s"`,
/// reusing `code_buf` to avoid intermediate escaping allocations.
pub fn write_plain_code_block_fast(
    out: &mut Sink,
    code_buf: &mut String,
    class: Option<&str>,
    code: &str,
    wraps: bool,
    _limit: usize,
) {
    let buffered_open = match class {
        Some(c) => !wraps && is_plain_attr_val(c),
        None => true,
    };
    if !code.is_empty() {
        code_buf.clear();
        code_buf.reserve(code.len() + 48);
        if buffered_open {
            match class {
                Some(c) => {
                    code_buf.push_str("<pre class=\"");
                    code_buf.push_str(c);
                    code_buf.push_str("\"><code>");
                }
                None => code_buf.push_str("<pre><code>"),
            }
        }
        let mut all_ascii = true;
        let mut has_nl = false;
        let mut last_nl = 0usize;
        let bytes = code.as_bytes();
        let mut start = 0usize;
        for (idx, &b) in bytes.iter().enumerate() {
            let f = TEXT_FLAGS[usize::from(b)];
            if (f & CODE_ESCAPE_MASK) == 0 {
                continue;
            }
            match b {
                b'\n' => {
                    code_buf.push_str(&code[start..=idx]);
                    has_nl = true;
                    last_nl = code_buf.len();
                    start = idx + 1;
                }
                b'&' | b'<' | b'>' | b'"' | b'\'' => {
                    let esc = match b {
                        b'&' => "&amp;",
                        b'<' => "&lt;",
                        b'>' => "&gt;",
                        b'"' => "&quot;",
                        _ => "&#39;",
                    };
                    code_buf.push_str(&code[start..idx]);
                    code_buf.push_str(esc);
                    start = idx + 1;
                }
                _ => {
                    all_ascii = false;
                }
            }
        }
        code_buf.push_str(&code[start..]);
        code_buf.push_str("</code></pre>");
        if buffered_open {
            if all_ascii {
                if has_nl {
                    out.text_ascii_multiline(code_buf, code_buf.len() - last_nl);
                } else {
                    out.text_sized(code_buf, code_buf.len());
                }
                return;
            }
        } else {
            if let Some(c) = class {
                write_tag_attrs_str(out, "pre", &[("class", c)], "\">");
            } else {
                out.text_sized("<pre>", 5);
            }
            out.text_sized("<code>", 6);
            out.open_flush();
            if all_ascii {
                if has_nl {
                    out.text_ascii_multiline(code_buf, code_buf.len() - last_nl);
                } else {
                    out.text_sized(code_buf, code_buf.len());
                }
            } else {
                out.text(code_buf);
            }
            out.close();
            return;
        }
    }
    match class {
        Some(class) => write_tag_attrs_str(out, "pre", &[("class", class)], "\">"),
        None => out.text_sized("<pre>", 5),
    }
    out.text_sized("<code>", 6);
    out.open_flush();
    out.text_parts(&[&escape_attribute_borrowed(code), "</code></pre>"]);
    out.close();
}

/// Fast path for rendering a standard HTML5 syntax-highlighted code block
/// (`<div class="sourceCode" id="..."><pre class="sourceCode LANG"><code ...>...</code></pre></div>`)
/// directly in `weavon-html-core` (`"s"`).
///
/// # Errors
///
/// Returns any highlighter error string from [`stream_html_fast`].
#[allow(
    clippy::too_many_arguments,
    reason = "the sink, the buffers, the highlighter session and the block text are separate inputs"
)]
pub fn write_highlighted_block_html5_fast<'s>(
    out: &mut Sink,
    code_buf: &mut String,
    id: &str,
    class: &str,
    registry: &'s Registry,
    syntax: &'s Syntax,
    session: &mut SliceSession<'s>,
    code: &str,
    depth: usize,
) -> Result<(), String> {
    let mut line_prefix_buf = [0u8; 64];
    let line_prefix: Cow<'_, str> = if id.is_empty() {
        Cow::Borrowed("")
    } else if id.len() < line_prefix_buf.len() {
        line_prefix_buf[..id.len()].copy_from_slice(id.as_bytes());
        line_prefix_buf[id.len()] = b'-';
        Cow::Borrowed(std::str::from_utf8(&line_prefix_buf[..id.len() + 1]).unwrap_or_default())
    } else {
        Cow::Owned(format!("{id}-"))
    };
    code_buf.clear();
    code_buf.reserve(code.len().saturating_mul(4) + 128);
    code_buf.push_str("<code class=\"sourceCode ");
    for b in syntax.short_name().bytes() {
        let lc = b.to_ascii_lowercase();
        match lc {
            b'&' => code_buf.push_str("&amp;"),
            b'<' => code_buf.push_str("&lt;"),
            b'>' => code_buf.push_str("&gt;"),
            b'"' => code_buf.push_str("&quot;"),
            b'\'' => code_buf.push_str("&#39;"),
            _ => code_buf.push(char::from(lc)),
        }
    }
    code_buf.push_str("\">");
    let _ = stream_html_fast(
        code_buf,
        Some(HtmlVersion::Html5),
        &line_prefix,
        1,
        false,
        registry,
        Some(syntax),
        Some(session),
        code,
        depth,
    )?;
    code_buf.push_str("</code>");
    write_tag_attrs_str(out, "div", &[("class", "sourceCode"), ("id", id)], "\">");
    let mut pre_buf = [0u8; 64];
    const SRC_PREFIX: &[u8] = b"sourceCode ";
    let pre_class: Cow<'_, str> = if SRC_PREFIX.len() + class.len() <= pre_buf.len() {
        pre_buf[..SRC_PREFIX.len()].copy_from_slice(SRC_PREFIX);
        pre_buf[SRC_PREFIX.len()..SRC_PREFIX.len() + class.len()].copy_from_slice(class.as_bytes());
        Cow::Borrowed(
            std::str::from_utf8(&pre_buf[..SRC_PREFIX.len() + class.len()]).unwrap_or_default(),
        )
    } else {
        Cow::Owned(format!("sourceCode {class}"))
    };
    write_tag_attrs_str(out, "pre", &[("class", pre_class.as_ref())], "\">");
    const CLOSE: &str = "</pre></div>";
    code_buf.push_str(CLOSE);
    out.text_sized(code_buf, CLOSE.len());
    Ok(())
}

/// Writes the start tag of an element with no attributes.
#[inline]
pub fn write_open_empty(out: &mut Sink, name: &str) {
    if let Some(tag) = static_open_tag(name) {
        out.text_sized(tag, tag.len());
    } else {
        out.text_parts(&["<", name, ">"]);
    }
}

/// Writes the closing tag of an element.
#[inline]
pub fn write_close(out: &mut Sink, name: &str) {
    if let Some(tag) = static_close_tag(name) {
        out.text_sized(tag, tag.len());
    } else {
        out.text_parts(&["</", name, ">"]);
    }
}

/// Writes a start or void tag with borrowed `(&str, &str)` attribute pairs.
pub fn write_tag_attrs_str(out: &mut Sink, name: &str, attrs: &[(&str, &str)], close_suffix: &str) {
    let Some((last, init)) = attrs.split_last() else {
        if close_suffix == "\">" {
            write_open_empty(out, name);
        } else {
            out.text_parts(&["<", name, " />"]);
        }
        return;
    };
    if let Some(mut fast) = out.try_fast_line() {
        let cp = fast.checkpoint();
        let mut ok = (text_flags(name) & 8) == 0
            && (text_flags(close_suffix) & 8) == 0
            && fast.write_parts_no_space(&["<", name], 1 + name.len());
        if ok {
            for &(key, value) in init {
                if (text_flags(key) & 8) != 0 || (text_flags(value) & CODE_ESCAPE_MASK) != 0 {
                    ok = false;
                    break;
                }
                fast.push_space();
                if !fast
                    .write_parts_no_space(&[key, "=\"", value, "\""], key.len() + value.len() + 3)
                {
                    ok = false;
                    break;
                }
            }
            if ok && (text_flags(last.0) & 8) == 0 && (text_flags(last.1) & CODE_ESCAPE_MASK) == 0 {
                fast.push_space();
                if fast.write_parts_no_space(
                    &[last.0, "=\"", last.1, close_suffix],
                    last.0.len() + last.1.len() + 2 + close_suffix.len(),
                ) {
                    return;
                }
            }
        }
        fast.rollback(cp);
    }
    write_tag_open_prefix(out, name);
    for (key, value) in init {
        out.space();
        write_attr_token(out, key, value, "\"");
    }
    out.space();
    write_attr_token(out, last.0, last.1, close_suffix);
}

/// Writes a start or void tag with owned `(String, String)` attribute pairs.
pub fn write_tag_attrs_owned(
    out: &mut Sink,
    name: &str,
    attrs: &[(String, String)],
    close_suffix: &str,
) {
    let Some((last, init)) = attrs.split_last() else {
        if close_suffix == "\">" {
            write_open_empty(out, name);
        } else {
            out.text_parts(&["<", name, " />"]);
        }
        return;
    };
    write_tag_open_prefix(out, name);
    for (key, value) in init {
        out.space();
        write_attr_token(out, key, value, "\"");
    }
    out.space();
    write_attr_token(out, &last.0, &last.1, close_suffix);
}

#[inline]
fn write_tag_open_prefix(out: &mut Sink, name: &str) {
    let tag = match name {
        "a" => "<a",
        "div" => "<div",
        "span" => "<span",
        "p" => "<p",
        "pre" => "<pre",
        "code" => "<code",
        "th" => "<th",
        "td" => "<td",
        "tr" => "<tr",
        "col" => "<col",
        "h1" => "<h1",
        "h2" => "<h2",
        "h3" => "<h3",
        "h4" => "<h4",
        "h5" => "<h5",
        "h6" => "<h6",
        "li" => "<li",
        "ol" => "<ol",
        "ul" => "<ul",
        "section" => "<section",
        "table" => "<table",
        "img" => "<img",
        "sup" => "<sup",
        _ => "",
    };
    if !tag.is_empty() {
        out.text_sized(tag, tag.len());
        return;
    }
    let nb = name.as_bytes();
    if nb.len() < 31 && nb.iter().all(|&b| (0x20..=0x7e).contains(&b)) {
        let mut buf = [0u8; 32];
        buf[0] = b'<';
        buf[1..1 + nb.len()].copy_from_slice(nb);
        if let Ok(s) = std::str::from_utf8(&buf[..1 + nb.len()]) {
            out.text_sized(s, s.len());
            return;
        }
    }
    out.text_parts(&["<", name]);
}

#[inline]
fn write_attr_token(out: &mut Sink, key: &str, value: &str, suffix: &str) {
    if (text_flags(key) & 8) == 0 && (text_flags(value) & CODE_ESCAPE_MASK) == 0 {
        let total = key.len() + 2 + value.len() + suffix.len();
        out.text_parts_sized(&[key, "=\"", value, suffix], total, total);
        return;
    }
    out.text_parts(&[key, "=\"", &escape_attribute_borrowed(value), suffix]);
}

fn static_open_tag(name: &str) -> Option<&'static str> {
    Some(match name {
        "p" => "<p>",
        "em" => "<em>",
        "strong" => "<strong>",
        "code" => "<code>",
        "li" => "<li>",
        "ul" => "<ul>",
        "ol" => "<ol>",
        "tr" => "<tr>",
        "td" => "<td>",
        "th" => "<th>",
        "thead" => "<thead>",
        "tbody" => "<tbody>",
        "tfoot" => "<tfoot>",
        "table" => "<table>",
        "blockquote" => "<blockquote>",
        "pre" => "<pre>",
        "div" => "<div>",
        "span" => "<span>",
        "a" => "<a>",
        "u" => "<u>",
        "del" => "<del>",
        "sup" => "<sup>",
        "sub" => "<sub>",
        "q" => "<q>",
        "dt" => "<dt>",
        "dd" => "<dd>",
        "dl" => "<dl>",
        "h1" => "<h1>",
        "h2" => "<h2>",
        "h3" => "<h3>",
        "h4" => "<h4>",
        "h5" => "<h5>",
        "h6" => "<h6>",
        "section" => "<section>",
        "aside" => "<aside>",
        "figure" => "<figure>",
        "figcaption" => "<figcaption>",
        "var" => "<var>",
        "mark" => "<mark>",
        "kbd" => "<kbd>",
        "abbr" => "<abbr>",
        "dfn" => "<dfn>",
        _ => return None,
    })
}

fn static_close_tag(name: &str) -> Option<&'static str> {
    Some(match name {
        "p" => "</p>",
        "em" => "</em>",
        "strong" => "</strong>",
        "code" => "</code>",
        "li" => "</li>",
        "ul" => "</ul>",
        "ol" => "</ol>",
        "tr" => "</tr>",
        "td" => "</td>",
        "th" => "</th>",
        "thead" => "</thead>",
        "tbody" => "</tbody>",
        "tfoot" => "</tfoot>",
        "table" => "</table>",
        "blockquote" => "</blockquote>",
        "pre" => "</pre>",
        "div" => "</div>",
        "span" => "</span>",
        "a" => "</a>",
        "u" => "</u>",
        "del" => "</del>",
        "sup" => "</sup>",
        "sub" => "</sub>",
        "q" => "</q>",
        "dt" => "</dt>",
        "dd" => "</dd>",
        "dl" => "</dl>",
        "h1" => "</h1>",
        "h2" => "</h2>",
        "h3" => "</h3>",
        "h4" => "</h4>",
        "h5" => "</h5>",
        "h6" => "</h6>",
        "section" => "</section>",
        "aside" => "</aside>",
        "figure" => "</figure>",
        "figcaption" => "</figcaption>",
        "var" => "</var>",
        "mark" => "</mark>",
        "kbd" => "</kbd>",
        "abbr" => "</abbr>",
        "dfn" => "</dfn>",
        _ => return None,
    })
}

/// Fast path for rendering a plain single-line ASCII table cell into `out`.
///
/// Returns `true` if the cell was emitted directly without falling back to the
/// general inline writer.
pub fn try_render_plain_cell_fast(
    out: &mut Sink,
    buf: &mut String,
    open_full: &str,
    close_tag: &str,
    inlines: &[Inline],
    wraps: bool,
    limit: usize,
) -> bool {
    let mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };
    if let [Inline::Str(text)] = inlines
        && (text_flags(text) & mask) == 0
        && open_full.len() + text.len() + 5 <= limit
    {
        let total = open_full.len() + text.len() + 5;
        out.text_parts_sized(&[open_full, text.as_str(), close_tag], total, total);
        return true;
    }
    let max_buf = limit.min(256);
    if !inlines.is_empty() && open_full.len() + close_tag.len() < max_buf {
        buf.clear();
        buf.push_str(open_full);
        let mut ok = true;
        let mut prev_space = true;
        for inline in inlines {
            match inline {
                Inline::Str(text) if !text.is_empty() => {
                    if buf.len() + text.len() + close_tag.len() > max_buf
                        || (text_flags(text) & mask) != 0
                    {
                        ok = false;
                        break;
                    }
                    buf.push_str(text);
                    prev_space = false;
                }
                Inline::Space if !wraps || !prev_space => {
                    if buf.len() + 1 + close_tag.len() > max_buf {
                        ok = false;
                        break;
                    }
                    buf.push(' ');
                    prev_space = true;
                }
                Inline::SoftBreak if wraps && !prev_space => {
                    if buf.len() + 1 + close_tag.len() > max_buf {
                        ok = false;
                        break;
                    }
                    buf.push(' ');
                    prev_space = true;
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && (!wraps || !prev_space) {
            buf.push_str(close_tag);
            out.text_sized(buf, buf.len());
            return true;
        }
    }
    false
}

/// Attempts to render an entire simple `<tr>...</tr>` row of plain ASCII
/// single-line cells directly into `out`.
///
/// Returns `true` if the entire row was emitted, or `false` (leaving `out`
/// untouched) if any cell needs the general renderer.
#[allow(
    clippy::too_many_arguments,
    reason = "the sink, the buffer, the row and the layout flags are separate inputs"
)]
pub fn try_render_raw_row_fast(
    out: &mut Sink,
    buf: &mut String,
    row: &Row,
    col_specs: &[ColSpec],
    row_heads: usize,
    html5: bool,
    wraps: bool,
    limit: usize,
) -> bool {
    if !row.attr.is_empty() {
        return false;
    }
    let max_buf = limit.min(256);
    for (column, cell) in row.cells.iter().enumerate() {
        if !cell.attr.is_empty() {
            return false;
        }
        let [Block::Plain(inlines)] = cell.content.as_slice() else {
            return false;
        };
        if inlines.is_empty() {
            return false;
        }
        let is_th = column < row_heads;
        let align = match cell.align {
            Alignment::AlignDefault => col_specs
                .get(column)
                .map_or(Alignment::AlignDefault, |spec| spec.align),
            other => other,
        };
        let open_len = cell_open_tag(is_th, html5, align).len();
        if let [Inline::Str(text)] = inlines.as_slice() {
            let ok = text.bytes().all(|b| {
                (0x20..=0x7e).contains(&b)
                    && !matches!(b, b'&' | b'<' | b'>')
                    && (!wraps || b != b' ')
            });
            if !ok || open_len + text.len() + 5 > limit {
                return false;
            }
        } else {
            let mut total = open_len + 5;
            if total >= max_buf {
                return false;
            }
            let mut prev_space = true;
            for inline in inlines {
                match inline {
                    Inline::Str(text) if !text.is_empty() => {
                        let bytes = text.as_bytes();
                        total += bytes.len();
                        if total > max_buf
                            || !bytes.iter().all(|&b| {
                                (0x20..=0x7e).contains(&b)
                                    && !matches!(b, b'&' | b'<' | b'>')
                                    && (!wraps || b != b' ')
                            })
                        {
                            return false;
                        }
                        prev_space = false;
                    }
                    Inline::Space if !wraps || !prev_space => {
                        total += 1;
                        if total > max_buf {
                            return false;
                        }
                        prev_space = true;
                    }
                    Inline::SoftBreak if wraps && !prev_space => {
                        total += 1;
                        if total > max_buf {
                            return false;
                        }
                        prev_space = true;
                    }
                    _ => return false,
                }
            }
            if wraps && prev_space {
                return false;
            }
        }
    }
    out.cr();
    out.text_sized("<tr>", 4);
    out.newline();
    for (column, cell) in row.cells.iter().enumerate() {
        out.cr();
        let is_th = column < row_heads;
        let align = match cell.align {
            Alignment::AlignDefault => col_specs
                .get(column)
                .map_or(Alignment::AlignDefault, |spec| spec.align),
            other => other,
        };
        let open_full = cell_open_tag(is_th, html5, align);
        let close_tag = if is_th { "</th>" } else { "</td>" };
        if let [Block::Plain(inlines)] = cell.content.as_slice() {
            let _ =
                try_render_plain_cell_fast(out, buf, open_full, close_tag, inlines, wraps, limit);
        }
    }
    out.cr();
    out.text_sized("</tr>", 5);
    true
}

fn append_simple_grid_rows(
    buf: &mut String,
    rows: &[Row],
    col_specs: &[ColSpec],
    row_heads: usize,
    html5: bool,
    wraps: bool,
    limit: usize,
) -> bool {
    let columns = col_specs.len();
    let mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };
    let max_buf = limit.min(256);
    for row in rows {
        if !row.attr.is_empty() || row.cells.len() != columns {
            return false;
        }
        buf.push_str("<tr>\n");
        for (column, cell) in row.cells.iter().enumerate() {
            if !cell.attr.is_empty() || cell.row_span > 1 || cell.col_span > 1 {
                return false;
            }
            let [Block::Plain(inlines)] = cell.content.as_slice() else {
                return false;
            };
            if inlines.is_empty() {
                return false;
            }
            let is_th = column < row_heads;
            let align = match cell.align {
                Alignment::AlignDefault => col_specs
                    .get(column)
                    .map_or(Alignment::AlignDefault, |spec| spec.align),
                other => other,
            };
            let open_full = cell_open_tag(is_th, html5, align);
            let close_tag = if is_th { "</th>" } else { "</td>" };
            let cell_start = buf.len();
            buf.push_str(open_full);
            if let [Inline::Str(text)] = inlines.as_slice() {
                if (text_flags(text) & mask) != 0 || open_full.len() + text.len() + 5 > limit {
                    return false;
                }
                buf.push_str(text);
            } else {
                let mut prev_space = true;
                for inline in inlines {
                    match inline {
                        Inline::Str(text) if !text.is_empty() => {
                            if (text_flags(text) & mask) != 0 {
                                return false;
                            }
                            buf.push_str(text);
                            prev_space = false;
                        }
                        Inline::Space if !wraps || !prev_space => {
                            buf.push(' ');
                            prev_space = true;
                        }
                        Inline::SoftBreak if wraps && !prev_space => {
                            buf.push(' ');
                            prev_space = true;
                        }
                        _ => return false,
                    }
                    if buf.len() - cell_start + 5 > max_buf {
                        return false;
                    }
                }
                if wraps && prev_space {
                    return false;
                }
            }
            buf.push_str(close_tag);
            buf.push('\n');
        }
        buf.push_str("</tr>\n");
    }
    true
}

/// Attempts to render an entire simple pipe/grid table (no table/caption/section
/// attributes, no explicit column widths, single body, no foot, plain ASCII cells)
/// directly in `weavon-html-core` (`"s"`) in a single pass via `text_ascii_multiline`.
pub fn try_render_simple_table_fast(
    out: &mut Sink,
    buf: &mut String,
    table: &Table,
    max_table_cells: usize,
    html5: bool,
    wraps: bool,
    limit: usize,
) -> bool {
    if !table.attr.is_empty()
        || !table.caption.long.is_empty()
        || !table.foot.rows.is_empty()
        || table.bodies.len() != 1
        || !table.head.attr.is_empty()
    {
        return false;
    }
    let body = &table.bodies[0];
    if !body.attr.is_empty() || !body.head.is_empty() || body.row_head_columns != 0 {
        return false;
    }
    let columns = table.col_specs.len();
    let total_rows = table.head.rows.len() + body.body.len();
    if columns == 0
        || total_rows.saturating_mul(columns) > max_table_cells
        || table
            .col_specs
            .iter()
            .any(|spec| matches!(spec.width, ColWidth::ColWidth(_)))
    {
        return false;
    }
    let col_specs = &table.col_specs;
    buf.clear();
    buf.reserve(total_rows.saturating_mul(columns.saturating_mul(40) + 16) + 64);
    buf.push_str("<table>\n");
    if !table.head.rows.is_empty() {
        buf.push_str("<thead>\n");
        if !append_simple_grid_rows(
            buf,
            &table.head.rows,
            col_specs,
            usize::MAX,
            html5,
            wraps,
            limit,
        ) {
            return false;
        }
        buf.push_str("</thead>\n");
    }
    buf.push_str("<tbody>\n");
    if !body.body.is_empty()
        && !append_simple_grid_rows(buf, &body.body, col_specs, 0, html5, wraps, limit)
    {
        return false;
    }
    buf.push_str("</tbody>\n</table>");
    out.text_ascii_multiline(buf, 8);
    true
}

#[inline]
fn cell_open_tag(is_th: bool, html5: bool, align: Alignment) -> &'static str {
    match (is_th, html5, align) {
        (true, true, Alignment::AlignLeft) => "<th style=\"text-align: left;\">",
        (true, true, Alignment::AlignRight) => "<th style=\"text-align: right;\">",
        (true, true, Alignment::AlignCenter) => "<th style=\"text-align: center;\">",
        (false, true, Alignment::AlignLeft) => "<td style=\"text-align: left;\">",
        (false, true, Alignment::AlignRight) => "<td style=\"text-align: right;\">",
        (false, true, Alignment::AlignCenter) => "<td style=\"text-align: center;\">",
        (true, false, Alignment::AlignLeft) => "<th align=\"left\">",
        (true, false, Alignment::AlignRight) => "<th align=\"right\">",
        (true, false, Alignment::AlignCenter) => "<th align=\"center\">",
        (false, false, Alignment::AlignLeft) => "<td align=\"left\">",
        (false, false, Alignment::AlignRight) => "<td align=\"right\">",
        (false, false, Alignment::AlignCenter) => "<td align=\"center\">",
        (true, _, Alignment::AlignDefault) => "<th>",
        (false, _, Alignment::AlignDefault) => "<td>",
    }
}

/// Streams highlighted HTML tokens directly into `out`, returning
/// `(all_printable_ascii, last_newline_pos)`.
///
/// # Errors
///
/// Returns any highlighter error message.
#[allow(
    clippy::too_many_arguments,
    reason = "the highlighter registry, the session and the line numbering options are separate inputs"
)]
pub fn stream_html_fast<'s>(
    out: &mut String,
    version: Option<HtmlVersion>,
    line_id_prefix: &str,
    start_number: i64,
    number_lines: bool,
    registry: &'s Registry,
    syntax: Option<&'s Syntax>,
    session: Option<&mut SliceSession<'s>>,
    code: &str,
    depth: usize,
) -> Result<(bool, usize), String> {
    let mut prefix_ascii = true;
    let escaped_prefix: std::borrow::Cow<'_, str> = if line_id_prefix
        .bytes()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        let mut buf = String::with_capacity(line_id_prefix.len() + 8);
        escape_html(&mut buf, line_id_prefix, &mut prefix_ascii);
        std::borrow::Cow::Owned(buf)
    } else {
        prefix_ascii = line_id_prefix.bytes().all(|b| (0x20..=0x7e).contains(&b));
        std::borrow::Cow::Borrowed(line_id_prefix)
    };
    let mut renderer = CodeHtml {
        out,
        escaped_prefix: &escaped_prefix,
        start_number,
        number_lines,
        version,
        line: None,
        token: None,
        all_printable_ascii: prefix_ascii,
        last_nl_pos: 0,
    };
    let line_count = if let Some(syntax) = syntax {
        if let Some(session) = session {
            session
                .tokenize_slices_counted(syntax, code, depth, None, |line, kind, text| {
                    renderer.token(line, kind, text);
                })
                .map_err(|e| e.to_string())?
        } else {
            SliceSession::new(registry)
                .tokenize_slices_counted(syntax, code, depth, None, |line, kind, text| {
                    renderer.token(line, kind, text);
                })
                .map_err(|e| e.to_string())?
        }
    } else {
        let mut count = 0;
        for (line, text) in code.split_terminator('\n').enumerate() {
            renderer.token(line, TokenType::Normal, text);
            count = line + 1;
        }
        count
    };
    if let Some(last) = line_count.checked_sub(1) {
        renderer.advance_to(last);
        renderer.close_line();
    }
    Ok((renderer.all_printable_ascii, renderer.last_nl_pos))
}

#[inline]
fn fmt_i64(buf: &mut [u8; 21], value: i64) -> &[u8] {
    let mut at = buf.len();
    let mut n = value.unsigned_abs();
    loop {
        at -= 1;
        buf[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        at -= 1;
        buf[at] = b'-';
    }
    &buf[at..]
}

struct CodeHtml<'a> {
    out: &'a mut String,
    escaped_prefix: &'a str,
    start_number: i64,
    number_lines: bool,
    version: Option<HtmlVersion>,
    line: Option<usize>,
    token: Option<TokenType>,
    all_printable_ascii: bool,
    last_nl_pos: usize,
}

impl CodeHtml<'_> {
    fn advance_to(&mut self, target: usize) -> bool {
        // The oracle stops at the last number representable by its integer type.
        let last = self
            .version
            .map_or(u64::MAX, |_| i64::MAX.abs_diff(self.start_number));
        let next = self.line.map_or(0, |line| line + 1);
        for line in next..=target.min(usize::try_from(last).unwrap_or(usize::MAX)) {
            if self.line.is_some() {
                self.close_line();
                self.out.push('\n');
                self.last_nl_pos = self.out.len();
            }
            self.line = Some(line);
            if let Some(version) = self.version {
                let number = self.start_number.wrapping_add(line as i64);
                let mut num_buf = [0u8; 21];
                let num_str =
                    std::str::from_utf8(fmt_i64(&mut num_buf, number)).unwrap_or_default();
                self.out
                    .reserve(self.escaped_prefix.len() * 2 + num_str.len() * 2 + 64);
                self.out.push_str("<span id=\"");
                self.out.push_str(self.escaped_prefix);
                self.out.push_str(num_str);
                self.out.push_str("\"><a href=\"#");
                self.out.push_str(self.escaped_prefix);
                self.out.push_str(num_str);
                if version == HtmlVersion::Html5 && !self.number_lines {
                    self.out
                        .push_str("\" aria-hidden=\"true\" tabindex=\"-1\"></a>");
                } else {
                    self.out.push('"');
                    if version == HtmlVersion::Html5 && self.number_lines {
                        self.out.push_str(" aria-label=\"");
                        self.out.push_str(num_str);
                        self.out.push('"');
                    }
                    if !self.number_lines {
                        self.out.push_str(" tabindex=\"-1\"");
                    }
                    self.out.push_str("></a>");
                }
            }
        }
        self.line == Some(target)
    }

    fn token(&mut self, line: usize, kind: TokenType, text: &str) {
        if self.line != Some(line) && !self.advance_to(line) {
            return;
        }
        if self.token != Some(kind) {
            self.close_token();
            // An empty token can end the previous span.
            if text.is_empty() {
                return;
            }
            let open = token_span_open(kind);
            if !open.is_empty() {
                self.out.push_str(open);
            }
            self.token = Some(kind);
        }
        escape_html(self.out, text, &mut self.all_printable_ascii);
    }

    fn close_token(&mut self) {
        if self
            .token
            .take()
            .is_some_and(|kind| kind != TokenType::Normal)
        {
            self.out.push_str("</span>");
        }
    }

    fn close_line(&mut self) {
        self.close_token();
        if self.version.is_some() {
            self.out.push_str("</span>");
        }
    }
}

fn token_span_open(kind: TokenType) -> &'static str {
    match kind {
        TokenType::Keyword => "<span class=\"kw\">",
        TokenType::DataType => "<span class=\"dt\">",
        TokenType::DecVal => "<span class=\"dv\">",
        TokenType::BaseN => "<span class=\"bn\">",
        TokenType::Float => "<span class=\"fl\">",
        TokenType::Char => "<span class=\"ch\">",
        TokenType::String => "<span class=\"st\">",
        TokenType::Comment => "<span class=\"co\">",
        TokenType::Other => "<span class=\"ot\">",
        TokenType::Alert => "<span class=\"al\">",
        TokenType::Function => "<span class=\"fu\">",
        TokenType::RegionMarker => "<span class=\"re\">",
        TokenType::Error => "<span class=\"er\">",
        TokenType::Constant => "<span class=\"cn\">",
        TokenType::SpecialChar => "<span class=\"sc\">",
        TokenType::VerbatimString => "<span class=\"vs\">",
        TokenType::SpecialString => "<span class=\"ss\">",
        TokenType::Import => "<span class=\"im\">",
        TokenType::Documentation => "<span class=\"do\">",
        TokenType::Annotation => "<span class=\"an\">",
        TokenType::CommentVar => "<span class=\"cv\">",
        TokenType::Variable => "<span class=\"va\">",
        TokenType::ControlFlow => "<span class=\"cf\">",
        TokenType::Operator => "<span class=\"op\">",
        TokenType::BuiltIn => "<span class=\"bu\">",
        TokenType::Extension => "<span class=\"ex\">",
        TokenType::Preprocessor => "<span class=\"pp\">",
        TokenType::Attribute => "<span class=\"at\">",
        TokenType::Information => "<span class=\"in\">",
        TokenType::Warning => "<span class=\"wa\">",
        TokenType::Normal => "",
    }
}

#[inline]
fn escape_html(out: &mut String, text: &str, all_printable_ascii: &mut bool) {
    if (text_flags(text) & CODE_ESCAPE_MASK) == 0 {
        out.push_str(text);
        return;
    }
    let bytes = text.as_bytes();
    let mut start = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        if (TEXT_FLAGS[usize::from(byte)] & CODE_ESCAPE_MASK) == 0 {
            continue;
        }
        let escaped = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => {
                *all_printable_ascii = false;
                continue;
            }
        };
        out.push_str(text.get(start..index).unwrap_or_default());
        out.push_str(escaped);
        start = index + 1;
    }
    out.push_str(text.get(start..).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Attr, Cell, ColWidth};

    #[test]
    fn fast_raw_row_renders_single_space_cell_without_wrapping() {
        let row = Row {
            attr: Attr::default(),
            cells: vec![Cell {
                attr: Attr::default(),
                align: Alignment::AlignRight,
                row_span: 1,
                col_span: 1,
                content: vec![Block::Plain(vec![Inline::Space])],
            }],
        };
        let col_specs = [ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }];
        let mut sink = Sink::new(None, usize::MAX);
        let mut buf = String::new();
        assert!(try_render_raw_row_fast(
            &mut sink,
            &mut buf,
            &row,
            &col_specs,
            0,
            true,
            false,
            usize::MAX,
        ));
        assert_eq!(
            sink.finish().as_deref(),
            Some("<tr>\n<td style=\"text-align: right;\"> </td>\n</tr>")
        );
    }

    #[test]
    fn fast_highlighted_block_keeps_following_closing_tag_in_wrap_lookahead() {
        let registry = Registry::embedded();
        let syntax = registry
            .lookup_classes(&["python"])
            .expect("embedded python syntax");
        let mut session = SliceSession::new(registry);
        let mut sink = Sink::new(Some(72), usize::MAX);
        let mut code_buf = String::new();
        sink.text_sized("<td>", 4);
        let res = write_highlighted_block_html5_fast(
            &mut sink,
            &mut code_buf,
            "cb1",
            "python",
            registry,
            syntax,
            &mut session,
            "a = 1\nb = 2",
            64,
        );
        assert!(res.is_ok());
        sink.text_sized("</td>", 5);
        let rendered = sink.finish().unwrap_or_default();
        assert!(
            rendered.starts_with(
                "<td><div class=\"sourceCode\" id=\"cb1\"><pre\nclass=\"sourceCode python\">"
            ),
            "unexpected wrapping: {rendered}"
        );
    }
}
