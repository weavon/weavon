//! Hot unknown-command raw-suffix scanning.

use super::options::is_conditional_word;
use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;
use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};

/// Diagnostic code emitted in native mode when an unknown LaTeX command in the
/// document body skips substantive prose or structural commands.
pub const CONTENT_SKIPPED_DIAGNOSTIC_CODE: &str = "W_LATEX_CONTENT_SKIPPED";

impl<'a, 'c> Parser<'a, 'c> {
    #[inline(never)]
    pub fn unknown_inline(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        let start_origin = self.last_word_origin;
        let after_overlay = self.bumps == self.overlay_end;
        // Pandoc drops the overlay but keeps the spaces before it.
        let with_spaces;
        let source = if after_overlay && !self.overlay_spaces.is_empty() {
            with_spaces = weavon_ast::join_text!(source, &self.overlay_spaces);
            with_spaces.as_str()
        } else {
            source
        };
        // A word such as `\egroup ` that holds its spaces takes no more.
        let skip_spaces = source
            .get(1..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|ch| is_haskell_alpha(ch) || ch == '@')
            && !source.ends_with([' ', '\t'])
            && !after_overlay;
        // Pandoc reads a star only before the overlay. The spaces and the
        // overlay after the star are not in the raw text.
        let star = !after_overlay
            && self
                .ahead()
                .find(|tok| !(skip_spaces && tok.tag() == KindTag::Space))
                .is_some_and(|tok| tok.is_other('*'));
        let space = !after_overlay && self.space_after_expanded(source);
        if !star
            && !space
            && !self.raw_tex()
            && !self.finished
            && self.recorders.is_empty()
            && self.pending.is_empty()
            && self.skips.is_empty()
            && self.copies == 0
        {
            let start_pos = self.position;
            let start_bumps = self.bumps;
            if self.skip_raw_inline_suffix_fast(skip_spaces)? {
                let end_pos = self.position;
                let warn_native = self.native_features && !self.in_preamble && self.field.is_none();
                if self.field.is_none() && (self.context.records_info() || warn_native) {
                    let raw = if end_pos == start_pos {
                        text_from(source)
                    } else if self.tokens.at(start_pos).span.is_source()
                        && self.tokens.at(end_pos - 1).span.is_source()
                    {
                        let first = self.tokens[start_pos];
                        let last = self.tokens[end_pos - 1];
                        let rest_start = first.span.byte_start();
                        let rest_end = last.span.byte_start() + last.span.len();
                        if start_pos > 0
                            && self.tokens[start_pos - 1].span.is_source()
                            && self.tokens[start_pos - 1].span.byte_start()
                                + self.tokens[start_pos - 1].span.len()
                                == rest_start
                            && self.tokens[start_pos - 1].span.len() == source.len()
                            && (std::ptr::eq(
                                self.input
                                    [self.tokens[start_pos - 1].span.byte_start()..rest_start]
                                    .as_ptr(),
                                source.as_ptr(),
                            ) || &self.input
                                [self.tokens.at(start_pos - 1).span.byte_start()..rest_start]
                                == source)
                        {
                            text_from(
                                self.input
                                    .at(self.tokens.at(start_pos - 1).span.byte_start()..rest_end),
                            )
                        } else {
                            let rest = self.input.at(rest_start..rest_end);
                            let mut s = Text::with_capacity(source.len() + rest.len());
                            s.push_str(source);
                            s.push_str(rest);
                            s
                        }
                    } else {
                        let rest = self.tokens_text(self.tokens.at(start_pos..end_pos));
                        let mut s = Text::with_capacity(source.len() + rest.len());
                        s.push_str(source);
                        s.push_str(&rest);
                        s
                    };
                    if warn_native {
                        self.maybe_warn_substantive(&raw, start_origin);
                    }
                    if self.context.records_info() {
                        let pos = if let Some(&next) = self.tokens.get(end_pos)
                            && next.span.is_source()
                        {
                            let (line, column) = self.offset_line_column(next.span.byte_start());
                            SourcePos::new(self.source_name.clone(), line, column)
                        } else {
                            self.position_of_next()
                        };
                        self.context.report(LogMessage::SkippedContent(raw, pos));
                    }
                }
                return Ok(());
            }
            self.position = start_pos;
            self.bumps = start_bumps;
        }
        let warn_native =
            !self.raw_tex() && self.native_features && !self.in_preamble && self.field.is_none();
        let need_raw = self.raw_tex()
            || (self.field.is_none() && (self.context.records_info() || warn_native));
        if need_raw {
            self.start_record_with(source);
        }
        if space {
            self.recorders.push_str(" ");
        }
        if skip_spaces {
            self.skip_word_spaces();
        }
        if star {
            self.take_raw_star(&mut Vec::new());
            self.unrecorded(|parser| parser.skip_overlay(false));
        }
        let result = (self.cold.raw_inline_suffix)(self);
        let raw = need_raw.then(|| self.stop_record());
        result?;
        if let Some(raw) = raw {
            if self.raw_tex() {
                out.push(Inline::raw_inline(Format::new("latex"), raw));
            } else if self.field.is_none() && (self.context.records_info() || warn_native) {
                if warn_native {
                    self.maybe_warn_substantive(&raw, start_origin);
                }
                if self.context.records_info() {
                    let pos = self.position_of_next();
                    self.context.report(LogMessage::SkippedContent(raw, pos));
                }
            }
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn maybe_warn_substantive(&mut self, raw: &str, start_origin: Option<Origin>) {
        if let Some(cmd) = (self.cold.substantive_skipped_latex)(raw) {
            let warn_pos = start_origin
                .map(|origin| self.origin_pos(origin))
                .unwrap_or_else(|| self.position_of_next());
            (self.cold.emit_substantive_skipped_latex)(cmd, &warn_pos, self.context);
        }
    }

    /// Runs `read`, and keeps the tokens that it reads out of the raw text.
    pub fn unrecorded<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let mark = self.recorders.mark();
        let result = read(self);
        self.recorders.truncate(mark);
        result
    }

    /// Reads the star of an unknown command into `consumed`. As in Pandoc,
    /// the spaces, line ends and comments after the star are not in the raw
    /// text.
    pub fn take_raw_star(&mut self, consumed: &mut Vec<Tok>) {
        self.take_raw(consumed);
        self.unrecorded(|parser| {
            parser.take_raw_while(consumed, |tok| is_option_space(tok.tag()));
        });
    }

    pub fn take_raw(&mut self, consumed: &mut Vec<Tok>) {
        if let Some(tok) = self.bump() {
            consumed.push(tok);
        }
    }

    pub fn take_raw_while(&mut self, consumed: &mut Vec<Tok>, keep: impl Fn(&Tok) -> bool) {
        let mut steps = 0usize;
        while self.peek_raw().is_some_and(&keep) {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.is_late() {
                break;
            }
            self.take_raw(consumed);
        }
    }

    /// True when Pandoc puts a space after the control word `source`. The
    /// word comes from a macro, and a letter or a digit comes after it.
    pub fn space_after_expanded(&self, source: &str) -> bool {
        self.last_depth > 0
            && !matches!(self.last_origin, Some(Origin::Included))
            && source.len() > 1
            && source
                .at(1..)
                .chars()
                .all(|ch| is_haskell_alpha(ch) || ch == '@')
            && self
                .peek_raw()
                .is_some_and(|tok| self.tok_text(tok).starts_with(is_haskell_alphanum))
    }

    /// Scans the arguments of an unknown command without a copy. False when
    /// an overlay or a line end before an option needs the full grammar.
    #[inline(never)]
    fn skip_raw_inline_suffix_fast(&mut self, skip_spaces: bool) -> R<bool> {
        let start_pos = self.position;
        let mut pos = start_pos;
        let mut extra_bumps = 0usize;
        let mut steps = 0usize;
        if skip_spaces {
            while self
                .tokens
                .get(pos)
                .is_some_and(|tok| tok.tag() == KindTag::Space)
            {
                pos += 1;
                steps += 1;
                if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
            }
        }
        let source = self.option_source();
        let Some(end) = raw_options_end(&self.tokens, pos, source, &mut extra_bumps)? else {
            return Ok(false);
        };
        pos = end;
        if may_start_raw_dimension(&self.tokens, pos, self.input, &self.pool, self.context)? {
            return Ok(false);
        }
        let (after_groups, closed) = skip_raw_brace_groups(
            &self.tokens,
            pos,
            &self.literal_group_ends,
            self.context,
            &mut extra_bumps,
            &mut steps,
        )?;
        pos = after_groups;
        if pos > start_pos {
            if self.spans.is_some() {
                let last = self.tokens.copy_at(pos - 1);
                if last.depth == 0 && last.span.is_source() {
                    self.source_end = last.span.byte_start() + last.span.len();
                }
            }
            self.bumps += (pos - start_pos) + extra_bumps;
            self.position = pos;
            self.expansion_call = None;
        }
        if !closed && !self.native_features && self.package_end.is_some() {
            self.ends_inside("unexpected end of input")?;
        }
        Ok(true)
    }

    pub fn option_source(&self) -> OptionSource<'_> {
        OptionSource {
            input: self.input,
            pool: &self.pool,
            context: self.context,
            macros_open: self.macros_open,
        }
    }

    /// True when a `]` ends the option whose `[` is `offset` tokens ahead,
    /// before a line end and within `MAX_OPTION_TOKENS` tokens.
    pub fn closed_raw_option(&self, offset: usize) -> bool {
        self.option_end_ahead(offset).is_some_and(|end| {
            end < MAX_OPTION_TOKENS
                && !self
                    .ahead_from(offset + 1)
                    .take(end)
                    .any(|tok| matches!(tok.tag(), KindTag::Newline | KindTag::Par))
        })
    }
}

const LOCAL_BRACE_SCAN_LIMIT: usize = 64;

#[inline(never)]
pub fn literal_group_close_in(
    tokens: &[Tok],
    pos: usize,
    cache: &std::cell::OnceCell<GroupEnds>,
    context: &Context,
) -> R<Option<usize>> {
    if let Some(ends) = cache.get() {
        return Ok(ends.of(pos));
    }
    let limit = tokens.len().min(pos + 1 + LOCAL_BRACE_SCAN_LIMIT);
    let mut nesting = 0usize;
    let mut scan = pos + 1;
    while scan < limit {
        match tokens[scan].literal_tag() {
            KindTag::Open => nesting += 1,
            KindTag::Close if nesting == 0 => return Ok(Some(scan)),
            KindTag::Close => nesting -= 1,
            _ => {}
        }
        scan += 1;
    }
    if scan == tokens.len() {
        return Ok(None);
    }
    let built = super::groups::match_literal_groups(tokens, context)?;
    let ends = cache.get_or_init(|| built);
    Ok(ends.of(pos))
}

/// Skips zero or more consecutive balanced `{...}` groups starting at `pos`.
/// Returns `(new_pos, all_closed)`.
#[inline(never)]
pub fn skip_raw_brace_groups(
    tokens: &[Tok],
    mut pos: usize,
    literal_group_ends: &std::cell::OnceCell<GroupEnds>,
    context: &Context,
    extra_bumps: &mut usize,
    steps: &mut usize,
) -> R<(usize, bool)> {
    while let Some(&tok) = tokens.get(pos) {
        if tok.literal_tag() != KindTag::Open {
            break;
        }
        let Some(close) = literal_group_close_in(tokens, pos, literal_group_ends, context)? else {
            return Ok((pos, false));
        };
        for inner in &tokens[pos + 1..close] {
            *steps += 1;
            if *steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            if inner.literal_tag() == KindTag::TextRun {
                *extra_bumps += inner.raw_payload() as usize * 2 - 2;
            }
        }
        pos = close + 1;
    }
    Ok((pos, true))
}

#[inline(never)]
pub fn may_start_raw_dimension(
    tokens: &[Tok],
    mut pos: usize,
    input: &str,
    pool: &TextPool,
    context: &Context,
) -> R<bool> {
    let mut steps = 0usize;
    while tokens
        .get(pos)
        .is_some_and(|tok| tok.tag() == KindTag::Space)
    {
        pos += 1;
        steps += 1;
        if steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
    }
    if tokens
        .get(pos)
        .is_some_and(|tok| tok.tag() == KindTag::Newline)
    {
        pos += 1;
        while tokens
            .get(pos)
            .is_some_and(|tok| tok.tag() == KindTag::Space)
        {
            pos += 1;
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
        }
    }
    let Some(&tok) = tokens.get(pos) else {
        return Ok(false);
    };
    Ok(match tok.tag() {
        KindTag::Other => matches!(tok.raw_payload() as u8, b'=' | b'-' | b'.'),
        KindTag::Letters | KindTag::TextRun => tok
            .text(input, pool)
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit),
        _ => false,
    })
}

pub struct OptionSource<'r> {
    pub input: &'r str,
    pub pool: &'r TextPool,
    pub context: &'r Context,
    /// A command can be a macro that opens a conditional.
    pub macros_open: bool,
}

/// Where the options of an unknown command end, from `scan` after the
/// spaces of its name. As in Pandoc, an option in brackets holds the spaces,
/// the line end and the comments after it. None when a star, an overlay, a
/// space before the first option, an option with `\else`, `\fi` or a word that
/// starts with `if`, or an option that no `]` ends within `MAX_OPTION_TOKENS`
/// tokens needs the full grammar.
/// `extra` gets the bumps of the text runs in the options.
#[inline(never)]
pub fn raw_options_end(
    tokens: &[Tok],
    mut scan: usize,
    source: OptionSource<'_>,
    extra: &mut usize,
) -> R<Option<usize>> {
    let mut steps = 0usize;
    let mut gap = scan;
    let mut newlines = 0usize;
    while let Some(tok) = tokens.get(gap) {
        match tok.tag() {
            KindTag::Space | KindTag::Comment => {}
            KindTag::Newline if newlines == 0 => newlines = 1,
            _ => break,
        }
        gap += 1;
        steps += 1;
        if steps & (DEADLINE_STEPS - 1) == 0 && source.context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
    }
    if gap > scan && tokens.get(gap).is_some_and(|tok| is_other(tok, b'[')) {
        return Ok(None);
    }
    while let Some(tok) = tokens.get(scan) {
        if is_other(tok, b'*') || is_other(tok, b'<') {
            return Ok(None);
        }
        if !is_other(tok, b'[') {
            break;
        }
        scan += 1;
        steps += 1;
        if steps & (DEADLINE_STEPS - 1) == 0 && source.context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        let option = scan;
        let mut nesting = 0usize;
        loop {
            if scan - option == MAX_OPTION_TOKENS {
                return Ok(None);
            }
            let Some(&inner) = tokens.get(scan) else {
                return Ok(None);
            };
            scan += 1;
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && source.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            match inner.literal_tag() {
                KindTag::Open => nesting += 1,
                KindTag::Close => nesting = nesting.saturating_sub(1),
                KindTag::Other if inner.raw_payload() == u32::from(b']') && nesting == 0 => break,
                KindTag::TextRun => *extra += inner.raw_payload() as usize * 2 - 2,
                KindTag::Word
                    if source.macros_open
                        || inner
                            .word(source.input, source.pool)
                            .is_some_and(is_conditional_word) =>
                {
                    return Ok(None);
                }
                _ => {}
            }
        }
        while tokens
            .get(scan)
            .is_some_and(|inner| is_option_space(inner.tag()))
        {
            scan += 1;
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && source.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
        }
    }
    Ok(Some(scan))
}

/// True for a token that Pandoc reads before and after an option: a space,
/// a line end or a comment.
pub fn is_option_space(tag: KindTag) -> bool {
    matches!(tag, KindTag::Space | KindTag::Newline | KindTag::Comment)
}

fn is_other(tok: &Tok, byte: u8) -> bool {
    tok.tag() == KindTag::Other && tok.raw_payload() == u32::from(byte)
}
