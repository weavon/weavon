use std::ops::ControlFlow;

use super::*;

const TOKENS_PER_DEADLINE_CHECK: usize = 256;

pub(super) struct FastRun<'r> {
    pub(super) tokens: &'r [Tok],
    pub(super) input: &'r str,
    pub(super) code_text: bool,
    pub(super) fast_symbols: bool,
    pub(super) macro_mask: u128,
    pub(super) macros_open: bool,
    pub(super) flags_empty: bool,
    pub(super) env_non_empty: bool,
    pub(super) fast_unknown: bool,
    pub(super) native_features: bool,
    pub(super) can_inline_cmd: bool,
    pub(super) can_fast_label: bool,
    pub(super) can_fast_footnote: bool,
    pub(super) dollar_math_ok: bool,
    pub(super) note_count: &'r mut u64,
    pub(super) below_max_depth: bool,
    pub(super) delimiter: u32,
    pub(super) is_quote: bool,
    pub(super) trim_leading: bool,
    pub(super) lc: (usize, u32, usize),
    pub(super) lc_dirty: bool,
    pub(super) line_offsets: &'r std::cell::OnceCell<Vec<usize>>,
    pub(super) last_line_idx: &'r std::cell::Cell<usize>,
    pub(super) source_name: &'r Text,
    pub(super) pool: &'r TextPool,
    pub(super) context: &'r mut Context,
    pub(super) records_info: bool,
    pub(super) pos: usize,
    pub(super) extra_bumps: usize,
    pub(super) last_inline: LastInline,
}

impl FastRun<'_> {
    #[inline(always)]
    pub(super) fn run(&mut self, out: &mut Inlines) -> R<()> {
        loop {
            let end = self.tokens.len().min(self.pos + TOKENS_PER_DEADLINE_CHECK);
            self.run_to(end, out)?;
            if self.pos < end || end == self.tokens.len() {
                return Ok(());
            }
            if self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
        }
    }

    #[inline(always)]
    fn run_to(&mut self, end: usize, out: &mut Inlines) -> R<()> {
        let tokens = self.tokens;
        let window = tokens.at(..end);
        while let Some(&tok) = window.get(self.pos) {
            let pos = self.pos;
            match tok.tag() {
                KindTag::Word if self.fast_symbols && tok.span.is_source() && !tok.frozen => {
                    if overlay_may_follow(tokens, pos) {
                        break;
                    }
                    if self.word_token(tok, out)?.is_break() {
                        break;
                    }
                }
                KindTag::Open
                    if self.fast_symbols
                        && self.below_max_depth
                        && tok.span.len() == 1
                        && tokens.get(pos + 1).is_some_and(|next| {
                            next.tag() == KindTag::Close && next.span.len() == 1
                        }) =>
                {
                    self.pos += 2;
                }
                KindTag::Open
                    if self.fast_symbols
                        && self.below_max_depth
                        && tok.span.len() == 1
                        && tokens.get(pos + 1).is_some_and(|mid| {
                            mid.tag() == KindTag::Other
                                && mid.span.is_source()
                                && is_plain_other_payload(
                                    mid.raw_payload(),
                                    tokens,
                                    pos + 1,
                                    NO_DELIMITER,
                                    false,
                                    self.code_text,
                                )
                        })
                        && tokens.get(pos + 2).is_some_and(|close| {
                            close.tag() == KindTag::Close && close.span.len() == 1
                        }) =>
                {
                    self.one_char_group(out);
                }
                KindTag::Space => self.space_token(out),
                KindTag::Newline => self.newline_token(out),
                KindTag::Comment => {
                    self.pos += 1;
                }
                KindTag::Tilde => {
                    self.pos += 1;
                    push_text(out, self.last_inline, NBSP);
                    self.last_inline = LastInline::NonEmptyStr;
                }
                KindTag::Symbol
                    if self.fast_symbols
                        && !overlay_may_follow(tokens, pos)
                        && tok.raw_payload() == u32::from(b'/')
                        && (self.macro_mask & (1u128 << b'/')) == 0 =>
                {
                    self.pos += 1;
                }
                KindTag::Symbol
                    if self.fast_symbols
                        && !overlay_may_follow(tokens, pos)
                        && matches!(
                            tok.raw_payload(),
                            0x25 | 0x26 | 0x24 | 0x23 | 0x5F | 0x7B | 0x7D
                        )
                        && (self.macro_mask & (1u128 << tok.raw_payload())) == 0 =>
                {
                    self.symbol_char(tok, out, 1);
                }
                KindTag::Symbol
                    if self.fast_symbols
                        && !overlay_may_follow(tokens, pos)
                        && matches!(tok.raw_payload(), 0x5E | 0x7E | 0x27 | 0x60)
                        && (self.macro_mask & (1u128 << tok.raw_payload())) == 0
                        && tokens.get(pos + 1).is_some_and(|next| {
                            next.tag() == KindTag::Open && next.span.len() == 1
                        })
                        && tokens.get(pos + 2).is_some_and(|close| {
                            close.tag() == KindTag::Close && close.span.len() == 1
                        }) =>
                {
                    self.symbol_char(tok, out, 3);
                }
                KindTag::Dollar if self.dollar_math_ok => {
                    if !self.try_fast_inline_math(true, out) {
                        break;
                    }
                }
                KindTag::Symbol
                    if self.fast_symbols
                        && !self.macros_open
                        && self.flags_empty
                        && tok.raw_payload() == u32::from(b'(')
                        && (self.macro_mask & ((1u128 << b'(') | (1u128 << b')'))) == 0
                        && !overlay_may_follow(tokens, pos) =>
                {
                    if !self.try_fast_inline_math(false, out) {
                        break;
                    }
                }
                KindTag::TextRun if tok.span.is_source() => self.text_run_token(tok, out),
                KindTag::Letters if tok.span.is_source() => self.letters_token(tok, out),
                KindTag::Other
                    if !self.code_text
                        && tok.raw_payload() == u32::from(b'-')
                        && self.delimiter != u32::from(b'-')
                        && tokens.get(pos + 1).is_some_and(|t| {
                            t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'-')
                        }) =>
                {
                    let is_em = tokens.get(pos + 2).is_some_and(|t| {
                        t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'-')
                    });
                    push_text(
                        out,
                        self.last_inline,
                        if is_em { "\u{2014}" } else { "\u{2013}" },
                    );
                    self.last_inline = LastInline::NonEmptyStr;
                    self.pos += if is_em { 3 } else { 2 };
                }
                KindTag::Other
                    if tok.span.is_source()
                        && is_plain_other_payload(
                            tok.raw_payload(),
                            tokens,
                            pos,
                            self.delimiter,
                            self.is_quote,
                            self.code_text,
                        ) =>
                {
                    self.other_token(tok, out);
                }
                _ => break,
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn word_token(&mut self, tok: Tok, out: &mut Inlines) -> R<ControlFlow<()>> {
        let tokens = self.tokens;
        let pos = self.pos;
        let word_start = tok.span.byte_start();
        let word_len = tok.span.len();
        let source = &self.input[word_start..word_start + word_len];
        let src_bytes = source.as_bytes();
        if src_bytes.len() >= 2 && src_bytes[0] == b'\\' {
            let w = &src_bytes[1..];
            let b0 = w[0];
            let cannot_expand = (self.macro_mask & (1u128 << b0.min(127))) == 0
                && !(self.env_non_empty && matches!(b0, b'b' | b'e'))
                && !is_builtin_expandable_prefix(b0, w.get(1).copied().unwrap_or(0), w.len());
            if cannot_expand
                && self.fast_unknown
                && !known_words::is_maybe_known_word_for(w, self.native_features)
            {
                return self.skip_unknown_command(word_start, word_len, b0);
            }
            if cannot_expand
                && self.can_inline_cmd
                && tokens
                    .get(pos + 1)
                    .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
                && let Some((next_pos, added_bumps, new_last)) = try_fast_inline_cmd(
                    w,
                    tokens.at(..tokens.len().min(pos + MAX_FAST_SCAN_TOKENS)),
                    self.input,
                    pos + 2,
                    self.code_text,
                    self.can_fast_label,
                    self.can_fast_footnote,
                    Some(&mut *self.note_count),
                    out,
                )
            {
                self.last_inline = new_last;
                self.extra_bumps += added_bumps;
                self.pos = next_pos;
                return Ok(ControlFlow::Continue(()));
            }
        }
        Ok(ControlFlow::Break(()))
    }

    #[inline]
    fn try_fast_inline_math(&mut self, is_dollar: bool, out: &mut Inlines) -> bool {
        let Some((next_pos, extra, math)) = plain_scan::scan_fast_inline_math(
            self.tokens,
            self.input,
            self.pos,
            is_dollar,
            true,
            self.macro_mask,
            self.env_non_empty,
        ) else {
            return false;
        };
        out.0.push(Inline::Math(MathType::InlineMath, math));
        self.last_inline = LastInline::Other;
        self.extra_bumps += extra;
        self.pos = next_pos;
        true
    }

    #[inline(never)]
    fn skip_unknown_command(
        &mut self,
        word_start: usize,
        word_len: usize,
        b0: u8,
    ) -> R<ControlFlow<()>> {
        let tokens = self.tokens;
        let pos = self.pos;
        // Super-common fast path: `\cmd{}` (e.g. `\textbar{}`) with no further args.
        if let Some(&t1) = tokens.get(pos + 1)
            && t1.tag() == KindTag::Open
            && t1.span.is_source()
            && t1.span.byte_start() == word_start + word_len
            && let Some(&t2) = tokens.get(pos + 2)
            && t2.tag() == KindTag::Close
            && t2.span.is_source()
            && let Some(&next) = tokens.get(pos + 3)
            && next.span.is_source()
            && next.tag() != KindTag::Open
            && !(next.tag() == KindTag::Other && next.raw_payload() == u32::from(b'['))
        {
            let suffix_end = t2.span.byte_start() + t2.span.len();
            self.report_skipped(word_start, suffix_end, next.span.byte_start());
            self.pos += 3;
            return Ok(ControlFlow::Continue(()));
        }
        let mut scan = pos + 1;
        let mut suffix_extra = 0usize;
        let mut steps = 0usize;
        if b0.is_ascii_alphabetic() || b0 == b'@' || b0 >= 0x80 {
            while tokens.get(scan).is_some_and(|t| t.tag() == KindTag::Space) {
                scan += 1;
                steps += 1;
                if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
            }
        }
        if !tokens
            .get(scan)
            .is_some_and(|t| t.literal_tag() == KindTag::Open)
        {
            let source = raw_fast::OptionSource {
                input: self.input,
                pool: self.pool,
                context: self.context,
                macros_open: false,
            };
            let Some(end) = raw_fast::raw_options_end(tokens, scan, source, &mut suffix_extra)?
            else {
                return Ok(ControlFlow::Break(()));
            };
            scan = end;
            if raw_fast::may_start_raw_dimension(tokens, scan, self.input, self.pool) {
                return Ok(ControlFlow::Break(()));
            }
        }
        let mut closed_ok = true;
        while let Some(&t) = tokens.get(scan) {
            if t.literal_tag() == KindTag::Open {
                scan += 1;
                let mut nesting = 0usize;
                let mut closed = false;
                while let Some(&inner) = tokens.get(scan) {
                    scan += 1;
                    steps += 1;
                    if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                    match inner.literal_tag() {
                        KindTag::Open => nesting += 1,
                        KindTag::Close if nesting == 0 => {
                            closed = true;
                            break;
                        }
                        KindTag::Close => nesting -= 1,
                        KindTag::TextRun => {
                            suffix_extra += inner.raw_payload() as usize * 2 - 2;
                        }
                        _ => {}
                    }
                }
                if !closed {
                    closed_ok = false;
                    break;
                }
            } else {
                break;
            }
        }
        if closed_ok
            && let Some(&next) = tokens.get(scan)
            && next.span.is_source()
        {
            let suffix_end = if scan == pos + 1 {
                word_start + word_len
            } else {
                let first_suffix = tokens[pos + 1];
                let last_suffix = tokens[scan - 1];
                if first_suffix.span.is_source()
                    && last_suffix.span.is_source()
                    && first_suffix.span.byte_start() == word_start + word_len
                {
                    last_suffix.span.byte_start() + last_suffix.span.len()
                } else {
                    return Ok(ControlFlow::Break(()));
                }
            };
            self.report_skipped(word_start, suffix_end, next.span.byte_start());
            self.extra_bumps += suffix_extra;
            self.pos = scan;
            return Ok(ControlFlow::Continue(()));
        }
        Ok(ControlFlow::Break(()))
    }

    #[cold]
    #[inline(never)]
    fn report_skipped(&mut self, word_start: usize, suffix_end: usize, next_start: usize) {
        if self.records_info {
            let raw = Text::new(&self.input[word_start..suffix_end]);
            let (line, column) = stream::advance_line_cursor(
                self.input,
                &mut self.lc,
                self.line_offsets,
                self.last_line_idx,
                next_start,
                self.context,
            );
            self.lc_dirty = true;
            self.context.report(LogMessage::SkippedContent(
                raw,
                SourcePos::new(self.source_name.clone(), line, column),
            ));
        }
    }

    #[inline(always)]
    fn one_char_group(&mut self, out: &mut Inlines) {
        let mid = self.tokens[self.pos + 1];
        let mid_start = mid.span.byte_start();
        let s = &self.input[mid_start..mid_start + mid.span.len()];
        out.0.push(Inline::span(
            Attr::default(),
            vec![Inline::Str(Text::new(s))],
        ));
        self.last_inline = LastInline::Other;
        self.pos += 3;
    }

    #[inline(always)]
    fn space_token(&mut self, out: &mut Inlines) {
        self.pos += 1;
        if self.last_inline == LastInline::Empty && self.trim_leading {
            return;
        }
        if self.last_inline != LastInline::Space
            && self.last_inline != LastInline::SoftBreak
            && self.last_inline != LastInline::LineBreak
        {
            out.0.push(Inline::Space);
            self.last_inline = LastInline::Space;
        }
    }

    #[inline(always)]
    fn newline_token(&mut self, out: &mut Inlines) {
        self.pos += 1;
        if self.last_inline == LastInline::Empty && self.trim_leading {
            return;
        }
        if self.last_inline == LastInline::Space {
            if let Some(last) = out.0.last_mut() {
                *last = Inline::SoftBreak;
            }
            self.last_inline = LastInline::SoftBreak;
        } else if self.last_inline != LastInline::SoftBreak
            && self.last_inline != LastInline::LineBreak
        {
            out.0.push(Inline::SoftBreak);
            self.last_inline = LastInline::SoftBreak;
        }
    }

    #[inline(always)]
    fn symbol_char(&mut self, tok: Tok, out: &mut Inlines, len: usize) {
        self.pos += len;
        let ch = tok.raw_payload() as u8 as char;
        if self.last_inline == LastInline::NonEmptyStr {
            if let Some(Inline::Str(last)) = out.0.last_mut() {
                last.push(ch);
            }
        } else {
            let mut text = Text::default();
            text.push(ch);
            out.0.push(Inline::Str(text));
            self.last_inline = LastInline::NonEmptyStr;
        }
    }

    #[inline(always)]
    fn text_run_token(&mut self, tok: Tok, out: &mut Inlines) {
        let start_byte = tok.span.byte_start();
        let end_byte = start_byte + tok.span.len();
        let run = &self.input[start_byte..end_byte];
        let words = tok.raw_payload() as usize;
        self.extra_bumps += words * 2 - 2;
        out.0.reserve(words * 2);
        let run_bytes = run.as_bytes();
        let mut i = 0usize;
        while i < run_bytes.len() && run_bytes[i] != b' ' {
            i += 1;
        }
        push_text(out, self.last_inline, &run[..i]);
        while i < run_bytes.len() {
            let w_start = i + 1;
            i = w_start;
            while i < run_bytes.len() && run_bytes[i] != b' ' {
                i += 1;
            }
            out.0.push(Inline::Space);
            out.0.push(Inline::Str(Text::new(&run[w_start..i])));
        }
        self.last_inline = LastInline::NonEmptyStr;
        self.pos += 1;
    }

    #[inline(always)]
    fn letters_token(&mut self, tok: Tok, out: &mut Inlines) {
        let start_byte = tok.span.byte_start();
        let tok_end = start_byte + tok.span.len();
        if self
            .tokens
            .get(self.pos + 1)
            .is_some_and(|n| n.tag() == KindTag::Space)
        {
            push_text(out, self.last_inline, &self.input[start_byte..tok_end]);
            out.0.push(Inline::Space);
            self.last_inline = LastInline::Space;
            self.pos += 2;
            return;
        }
        self.coalesced_text(out, start_byte, tok_end);
    }

    #[inline(always)]
    fn other_token(&mut self, tok: Tok, out: &mut Inlines) {
        let start_byte = tok.span.byte_start();
        let tok_end = start_byte + tok.span.len();
        if self
            .tokens
            .get(self.pos + 1)
            .is_none_or(|n| !matches!(n.tag(), KindTag::Letters | KindTag::Other))
        {
            push_text(out, self.last_inline, &self.input[start_byte..tok_end]);
            self.last_inline = LastInline::NonEmptyStr;
            self.pos += 1;
            return;
        }
        self.coalesced_text(out, start_byte, tok_end);
    }

    #[inline(always)]
    fn coalesced_text(&mut self, out: &mut Inlines, start_byte: usize, tok_end: usize) {
        let (next_pos, end_byte) = coalesce_plain_text(
            self.tokens,
            self.pos + 1,
            tok_end,
            self.delimiter,
            self.is_quote,
            self.code_text,
        );
        self.pos = next_pos;
        push_text(out, self.last_inline, &self.input[start_byte..end_byte]);
        self.last_inline = LastInline::NonEmptyStr;
    }
}

#[inline(always)]
fn push_text(out: &mut Inlines, last_inline: LastInline, text: &str) {
    if last_inline == LastInline::NonEmptyStr {
        if let Some(Inline::Str(last)) = out.0.last_mut() {
            last.push_str(text);
        }
    } else {
        out.0.push(Inline::Str(Text::new(text)));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LastInline {
    Empty,
    NonEmptyStr,
    Space,
    SoftBreak,
    LineBreak,
    Other,
}

impl LastInline {
    #[inline(always)]
    pub(super) fn of(out: &Inlines) -> Self {
        match out.0.last() {
            None => Self::Empty,
            Some(Inline::Str(s)) if !s.is_empty() => Self::NonEmptyStr,
            Some(Inline::Space) => Self::Space,
            Some(Inline::SoftBreak) => Self::SoftBreak,
            Some(Inline::LineBreak) => Self::LineBreak,
            Some(_) => Self::Other,
        }
    }
}
