use std::ops::Range;

use super::*;
use weavon_core::shared::{IntoText, text_from};

#[inline(always)]
pub(super) fn is_plain_other_payload(
    p: u32,
    tokens: &[Tok],
    pos: usize,
    delimiter: u32,
    is_quote: bool,
    code_text: bool,
) -> bool {
    if p == delimiter || (is_quote && p == u32::from(b'\'')) {
        return false;
    }
    if !code_text {
        if p == u32::from(b'\'') || p == u32::from(b'`') {
            return false;
        }
        if p == u32::from(b'-')
            && tokens
                .get(pos + 1)
                .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'-'))
        {
            return false;
        }
    }
    true
}

#[inline]
pub(super) fn coalesce_plain_text(
    tokens: &[Tok],
    mut pos: usize,
    mut end_byte: usize,
    delimiter: u32,
    is_quote: bool,
    code_text: bool,
) -> (usize, usize) {
    let window = tokens.at(..tokens.len().min(pos + MAX_FAST_SCAN_TOKENS));
    while let Some(&next) = window.get(pos) {
        if !next.span.is_source() || next.span.byte_start() != end_byte {
            break;
        }
        match next.tag() {
            KindTag::Letters => {
                end_byte += next.span.len();
                pos += 1;
            }
            KindTag::Other
                if is_plain_other_payload(
                    next.raw_payload(),
                    tokens,
                    pos,
                    delimiter,
                    is_quote,
                    code_text,
                ) =>
            {
                end_byte += next.span.len();
                pos += 1;
            }
            _ => break,
        }
    }
    (pos, end_byte)
}

#[inline(never)]
#[allow(
    clippy::too_many_arguments,
    reason = "internal fast command scanner avoiding extra struct wrapping"
)]
#[cfg_attr(weavon_dist, optimize(speed))]
pub(super) fn try_fast_inline_cmd(
    w: &[u8],
    tokens: &[Tok],
    input: &str,
    arg_start: usize,
    code_text: bool,
    can_fast_label: bool,
    can_fast_footnote: bool,
    note_count: Option<&mut u64>,
    out: &mut Inlines,
) -> Option<(usize, usize, LastInline)> {
    match w {
        b"emph" | b"textit" | b"textsl" | b"textbf" => {
            let (close_pos, inner_extra, mut inner) =
                scan_plain_group_inlines(tokens, input, arg_start, code_text)?;
            let wrap: fn(Vec<Inline>) -> Inline = if w == b"textbf" {
                Inline::Strong
            } else {
                Inline::Emph
            };
            let is_space = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
            if !inner.0.first().is_some_and(is_space) && !inner.0.last().is_some_and(is_space) {
                out.push(wrap(inner.0));
                return Some((close_pos + 1, inner_extra, LastInline::Other));
            }
            push_extracting_spaces_from(out, &mut inner, wrap);
            Some((close_pos + 1, inner_extra, LastInline::of(out)))
        }
        b"texttt" => {
            let (close_pos, inner_extra, text_slice) =
                scan_plain_source_group(tokens, input, arg_start, true)?;
            let last_inline = if !text_slice.is_empty() {
                out.0
                    .push(Inline::code(Attr::default(), text_from(text_slice)));
                LastInline::Other
            } else {
                LastInline::of(out)
            };
            Some((close_pos + 1, inner_extra, last_inline))
        }
        b"url" => {
            let (close_pos, inner_extra, url_slice) = scan_plain_url_arg(tokens, input, arg_start)?;
            let url = text_from(url_slice);
            out.0.push(Inline::link(
                Attr::new("", vec!["uri".into_text()], vec![]),
                vec![Inline::Str(url.clone())],
                weavon_ast::Target {
                    url,
                    title: Text::default(),
                },
            ));
            Some((close_pos + 1, inner_extra, LastInline::Other))
        }
        b"href" => {
            let (url_close, url_extra, url_slice) = scan_plain_url_arg(tokens, input, arg_start)?;
            if !tokens
                .get(url_close + 1)
                .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
            {
                return None;
            }
            let (text_close, text_extra, text_inlines) =
                scan_plain_group_inlines(tokens, input, url_close + 2, code_text)?;
            out.0.push(Inline::link(
                Attr::default(),
                text_inlines.0,
                weavon_ast::Target {
                    url: text_from(url_slice),
                    title: Text::default(),
                },
            ));
            Some((text_close + 1, url_extra + text_extra, LastInline::Other))
        }
        b"footnote" if can_fast_footnote => {
            let (close_pos, inner_extra, mut inner) =
                scan_plain_group_inlines(tokens, input, arg_start, code_text)?;
            let is_space = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
            while inner.0.last().is_some_and(is_space) {
                inner.0.pop();
            }
            let trimmed = if inner.0.is_empty() {
                Vec::new()
            } else if !inner.0.first().is_some_and(is_space) {
                inner.0
            } else {
                inner.drain_trimmed_exact()
            };
            let blocks = if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![Block::Para(trimmed)]
            };
            if let Some(count) = note_count {
                *count += 1;
            }
            out.0.push(Inline::Note(blocks));
            Some((close_pos + 1, inner_extra, LastInline::Other))
        }
        b"label" if can_fast_label => {
            let (close_pos, inner_extra, label_slice) =
                scan_plain_source_group(tokens, input, arg_start, false)?;
            let label = text_from(label_slice);
            out.0.push(Inline::span(
                Attr::new(label.clone(), vec![], vec![("label".into_text(), label)]),
                vec![],
            ));
            Some((close_pos + 1, inner_extra, LastInline::Other))
        }
        _ => None,
    }
}

#[inline(never)]
pub fn scan_plain_group_inlines(
    tokens: &[Tok],
    input: &str,
    start_pos: usize,
    code_text: bool,
) -> Option<(usize, usize, Inlines)> {
    if let Some(&first) = tokens.get(start_pos)
        && first.tag() == KindTag::Letters
        && first.span.is_source()
        && tokens
            .get(start_pos + 1)
            .is_some_and(|close| close.tag() == KindTag::Close && close.span.len() == 1)
    {
        let start_byte = first.span.byte_start();
        let slice = input.at(start_byte..start_byte + first.span.len());
        return Some((
            start_pos + 1,
            0,
            Inlines(vec![Inline::Str(text_from(slice))]),
        ));
    }
    let cap = tokens
        .get(start_pos)
        .filter(|tok| tok.tag() == KindTag::TextRun)
        .map_or(16, |tok| (tok.raw_payload() as usize * 2 + 8).max(16));
    let mut inner = Inlines(Vec::with_capacity(cap));
    let end = tokens.len().min(start_pos + MAX_FAST_SCAN_TOKENS);
    let (pos, extra_bumps) = scan_plain_inlines(
        tokens,
        input,
        start_pos..end,
        NO_DELIMITER,
        code_text,
        &mut inner,
    );
    tokens
        .get(pos)
        .is_some_and(|tok| tok.tag() == KindTag::Close && tok.span.len() == 1)
        .then_some((pos, extra_bumps, inner))
}

/// Reads the inlines of a table cell into the empty list `out`. Returns the
/// number of `bump` steps for `tokens`, or `None` for a cell that holds more
/// than plain source text.
pub fn plain_cell_inlines(
    tokens: &[Tok],
    input: &str,
    code_text: bool,
    context: &Context,
    out: &mut Inlines,
) -> R<Option<usize>> {
    let mut pos = 0;
    let mut bumps = tokens.len();
    let mut plain = context.deadline().is_some() || context.cancel_token().is_some();
    loop {
        let end = tokens.len().min(pos + MAX_FAST_SCAN_TOKENS);
        let (scanned, extra_bumps, all_inline) =
            scan_plain_inlines_tracked(tokens, input, pos..end, NO_DELIMITER, code_text, out);
        plain &= all_inline;
        bumps += extra_bumps;
        pos = scanned;
        if pos < end {
            return Ok(None);
        }
        if context.check_deadline().is_err() {
            if plain {
                std::mem::forget(out.0.drain(..));
            }
            return Err(Stop::Late);
        }
        if pos == tokens.len() {
            return Ok(Some(bumps));
        }
    }
}

/// Returns the index where [`scan_plain_inlines`] would stop on `range`, without
/// building any [`Inline`] values.
pub fn scan_plain_inlines_end(
    tokens: &[Tok],
    range: Range<usize>,
    delimiter: u32,
    code_text: bool,
) -> usize {
    let mut pos = range.start;
    let window = tokens.at(..range.end);
    while let Some(&tok) = window.get(pos) {
        match tok.tag() {
            KindTag::Space | KindTag::Newline | KindTag::Comment | KindTag::Tilde => pos += 1,
            KindTag::TextRun if tok.span.is_source() => pos += 1,
            tag @ (KindTag::Letters | KindTag::Other)
                if tok.span.is_source()
                    && (tag == KindTag::Letters
                        || is_plain_other_payload(
                            tok.raw_payload(),
                            tokens,
                            pos,
                            delimiter,
                            false,
                            code_text,
                        )) =>
            {
                let (next_pos, _) = coalesce_plain_text(
                    tokens,
                    pos + 1,
                    tok.span.byte_start() + tok.span.len(),
                    delimiter,
                    false,
                    code_text,
                );
                pos = next_pos;
            }
            _ => break,
        }
    }
    pos
}

/// Returns the place where the scan ends and the number of `bump` steps above
/// one for each token. The last text can end up to [`MAX_FAST_SCAN_TOKENS`] tokens after
/// `range`.
#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
pub fn scan_plain_inlines(
    tokens: &[Tok],
    input: &str,
    range: Range<usize>,
    delimiter: u32,
    code_text: bool,
    inner: &mut Inlines,
) -> (usize, usize) {
    let (pos, extra, _) =
        scan_plain_inlines_tracked(tokens, input, range, delimiter, code_text, inner);
    (pos, extra)
}

#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
pub(super) fn scan_plain_inlines_tracked(
    tokens: &[Tok],
    input: &str,
    range: Range<usize>,
    delimiter: u32,
    code_text: bool,
    inner: &mut Inlines,
) -> (usize, usize, bool) {
    let mut pos = range.start;
    let mut extra_bumps = 0usize;
    let mut all_inline = true;
    let mut last_inline = LastInline::of(inner);
    let window = tokens.at(..range.end);
    while let Some(&tok) = window.get(pos) {
        match tok.tag() {
            KindTag::Space => {
                pos += 1;
                if last_inline != LastInline::Space && last_inline != LastInline::SoftBreak {
                    inner.0.push(Inline::Space);
                    last_inline = LastInline::Space;
                }
            }
            KindTag::Newline => {
                pos += 1;
                if last_inline == LastInline::Space {
                    if let Some(last) = inner.0.last_mut() {
                        *last = Inline::SoftBreak;
                    }
                    last_inline = LastInline::SoftBreak;
                } else if last_inline != LastInline::SoftBreak {
                    inner.0.push(Inline::SoftBreak);
                    last_inline = LastInline::SoftBreak;
                }
            }
            KindTag::Comment => {
                pos += 1;
            }
            KindTag::Tilde => {
                pos += 1;
                if last_inline == LastInline::NonEmptyStr {
                    if let Some(Inline::Str(last)) = inner.0.last_mut() {
                        last.push_str(NBSP);
                        if last.is_heap_allocated() {
                            all_inline = false;
                        }
                    }
                } else {
                    inner.0.push(Inline::Str(Text::new(NBSP)));
                    last_inline = LastInline::NonEmptyStr;
                }
            }
            KindTag::TextRun if tok.span.is_source() => {
                let start_byte = tok.span.byte_start();
                let end_byte = start_byte + tok.span.len();
                let run = input.at(start_byte..end_byte);
                let words = tok.raw_payload() as usize;
                extra_bumps += words * 2 - 2;
                let need = words * 2;
                if inner.0.capacity() - inner.0.len() < need {
                    inner.0.reserve(need);
                }
                let run_bytes = run.as_bytes();
                let mut i = 0usize;
                while i < run_bytes.len() && run_bytes[i] != b' ' {
                    i += 1;
                }
                if last_inline == LastInline::NonEmptyStr {
                    if let Some(Inline::Str(last)) = inner.0.last_mut() {
                        last.push_str(run.at(..i));
                        if last.is_heap_allocated() {
                            all_inline = false;
                        }
                    }
                } else {
                    let s = text_from(run.at(..i));
                    if s.is_heap_allocated() {
                        all_inline = false;
                    }
                    inner.0.push(Inline::Str(s));
                }
                while i < run_bytes.len() {
                    let w_start = i + 1;
                    i = w_start;
                    while i < run_bytes.len() && run_bytes[i] != b' ' {
                        i += 1;
                    }
                    inner.0.push(Inline::Space);
                    let s = text_from(run.at(w_start..i));
                    if s.is_heap_allocated() {
                        all_inline = false;
                    }
                    inner.0.push(Inline::Str(s));
                }
                last_inline = LastInline::NonEmptyStr;
                pos += 1;
            }
            tag @ (KindTag::Letters | KindTag::Other)
                if tok.span.is_source()
                    && (tag == KindTag::Letters
                        || is_plain_other_payload(
                            tok.raw_payload(),
                            tokens,
                            pos,
                            delimiter,
                            false,
                            code_text,
                        )) =>
            {
                let start_byte = tok.span.byte_start();
                let (next_pos, end_byte) = coalesce_plain_text(
                    tokens,
                    pos + 1,
                    start_byte + tok.span.len(),
                    delimiter,
                    false,
                    code_text,
                );
                pos = next_pos;
                let slice = input.at(start_byte..end_byte);
                if last_inline == LastInline::NonEmptyStr {
                    if let Some(Inline::Str(last)) = inner.0.last_mut() {
                        last.push_str(slice);
                        if last.is_heap_allocated() {
                            all_inline = false;
                        }
                    }
                } else {
                    let s = text_from(slice);
                    if s.is_heap_allocated() {
                        all_inline = false;
                    }
                    inner.0.push(Inline::Str(s));
                    last_inline = LastInline::NonEmptyStr;
                }
            }
            _ => break,
        }
    }
    (pos, extra_bumps, all_inline)
}

#[inline(never)]
fn scan_plain_url_arg<'a>(
    tokens: &[Tok],
    input: &'a str,
    start_pos: usize,
) -> Option<(usize, usize, &'a str)> {
    if let Some(&tok) = tokens.get(start_pos)
        && tok.tag() == KindTag::Verb
        && tok.span.is_source()
        && tok.raw_payload() == 0
        && tokens
            .get(start_pos + 1)
            .is_some_and(|close| close.tag() == KindTag::Close && close.span.len() == 1)
    {
        let s = tok.span.byte_start();
        let url_slice = input.at(s..s + tok.span.len());
        if url_slice.len() > BYTES_PER_DEADLINE_CHECK || url_slice.as_bytes().contains(&b'\\') {
            return None;
        }
        return Some((start_pos + 1, 0, url_slice));
    }
    scan_plain_source_group(tokens, input, start_pos, false)
}

#[inline(never)]
pub fn scan_plain_source_group<'a>(
    tokens: &[Tok],
    input: &'a str,
    start_pos: usize,
    code_only: bool,
) -> Option<(usize, usize, &'a str)> {
    let mut pos = start_pos;
    let mut extra_bumps = 0usize;
    let first = tokens.get(pos)?;
    if first.tag() == KindTag::Close && first.span.len() == 1 {
        return Some((pos, 0, ""));
    }
    if !first.span.is_source() {
        return None;
    }
    let start_byte = first.span.byte_start();
    let mut expected_byte = start_byte;
    let window = tokens.at(..tokens.len().min(start_pos + MAX_FAST_SCAN_TOKENS));
    while let Some(&tok) = window.get(pos) {
        if tok.tag() == KindTag::Close && tok.span.len() == 1 {
            return Some((pos, extra_bumps, input.at(start_byte..expected_byte)));
        }
        if !tok.span.is_source() || tok.span.byte_start() != expected_byte {
            return None;
        }
        match tok.tag() {
            KindTag::Letters | KindTag::Other => {}
            KindTag::Space
            | KindTag::Newline
            | KindTag::Tilde
            | KindTag::Sup
            | KindTag::Sub
            | KindTag::Tab
                if !code_only => {}
            KindTag::TextRun => {
                extra_bumps += tok.raw_payload() as usize * 2 - 2;
            }
            _ => return None,
        }
        expected_byte += tok.span.len();
        pos += 1;
    }
    None
}

#[inline(never)]
pub(super) fn scan_fast_inline_math(
    tokens: &[Tok],
    input: &str,
    open_pos: usize,
    is_dollar: bool,
    allow_tab: bool,
    macro_mask: u128,
    env_non_empty: bool,
) -> Option<(usize, usize, Text)> {
    let start_tok = open_pos + 1;
    let limit = tokens.len().min(start_tok + 128);
    let mut scan = start_tok;
    let first = *tokens.get(scan)?;
    if !first.span.is_source() || (is_dollar && first.tag() == KindTag::Dollar) {
        return None;
    }
    let content_start = first.span.byte_start();
    let mut expected = content_start;
    let mut extra = 0usize;
    let mut groups = 0usize;
    while scan < limit {
        let tok = tokens[scan];
        if is_dollar {
            if tok.tag() == KindTag::Dollar {
                if groups != 0 {
                    return None;
                }
                let raw = input.at(content_start..expected);
                return Some((scan + 1, extra, text_from(raw.trim())));
            }
        } else if tok.tag() == KindTag::Symbol && tok.raw_payload() == u32::from(b')') {
            let raw = input.at(content_start..expected);
            return Some((scan + 1, extra, text_from(raw.trim())));
        }
        if !tok.span.is_source() || tok.span.byte_start() != expected {
            return None;
        }
        match tok.tag() {
            KindTag::Letters
            | KindTag::Other
            | KindTag::Space
            | KindTag::Newline
            | KindTag::Sup
            | KindTag::Sub
            | KindTag::Tilde => {}
            KindTag::Tab if allow_tab => {}
            KindTag::Open if !tok.is_group_word() => {
                if is_dollar {
                    groups += 1;
                }
            }
            KindTag::Close if !tok.is_group_word() => {
                if is_dollar {
                    if groups == 0 {
                        return None;
                    }
                    groups -= 1;
                }
            }
            KindTag::Symbol => {
                let p = tok.raw_payload();
                if matches!(p, 0x20 | 0x09 | 0x0A)
                    || (!allow_tab && p == u32::from(b'\\'))
                    || (macro_mask & (1u128 << p.min(127))) != 0
                {
                    return None;
                }
            }
            KindTag::TextRun => {
                extra += tok.raw_payload() as usize * 2 - 2;
            }
            KindTag::Word if tok.depth == 0 && !tok.frozen => {
                let s = tok.span.byte_start();
                let bytes = input.at(s..s + tok.span.len()).as_bytes();
                if bytes.len() < 2 || bytes[0] != b'\\' {
                    return None;
                }
                let w = &bytes[1..];
                let b0 = w[0];
                if (!allow_tab && matches!(w, b"begin" | b"end" | b"parbox" | b"tabularnewline"))
                    || matches!(w, b"else" | b"fi")
                    || (macro_mask & (1u128 << b0.min(127))) != 0
                    || (env_non_empty && matches!(b0, b'b' | b'e'))
                    || is_builtin_expandable_prefix(b0, w.get(1).copied().unwrap_or(0), w.len())
                {
                    return None;
                }
            }
            _ => return None,
        }
        expected += tok.span.len();
        scan += 1;
    }
    None
}

/// Moves the spaces at the ends of `content` out of the element, as the
/// `extractSpaces` rule of Pandoc does for `\emph{ x }`, leaving `content`
/// empty with capacity intact for scratch reuse.
#[inline(never)]
pub fn push_extracting_spaces_from(
    out: &mut Inlines,
    content: &mut Inlines,
    wrap: fn(Vec<Inline>) -> Inline,
) {
    let is_space = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
    let has_lead = content.0.first().is_some_and(is_space);
    let lead = if has_lead {
        Some(content.0.at(0).clone())
    } else {
        None
    };
    let start = usize::from(has_lead);
    let trail = if content.0.last().is_some_and(is_space) {
        content.0.pop()
    } else {
        None
    };
    let exact = if content.0.len() <= start {
        content.0.clear();
        Vec::new()
    } else if start == 0 {
        content.drain_exact()
    } else {
        let mut exact = Vec::with_capacity(content.0.len() - start);
        exact.extend(content.0.drain(start..));
        content.0.clear();
        exact
    };
    if let Some(space) = lead {
        out.push(space);
    }
    out.push(wrap(exact));
    if let Some(space) = trail {
        out.push(space);
    }
}
