use std::ops::RangeInclusive;

use super::*;

pub(super) struct DelimitedMatch {
    pub(in super::super) arguments: Vec<Vec<Tok>>,
    pub(in super::super) consumed: usize,
    pub(super) carry: Option<Tok>,
}

enum DelimiterMiss {
    Mismatch,
    /// The places where each other call of the macro has no match too. `None`
    /// when a group holds the delimiter.
    End(Option<RangeInclusive<usize>>),
    Paragraph,
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// The arguments of a macro with delimited parameters, as TeX matches
    /// its parameter text: the arguments, the number of tokens after the
    /// macro name that they take, and the rest of a letter run that the
    /// last undelimited argument split. `None` when the input does not
    /// match: Pandoc then reads the macro as an unknown command.
    pub(super) fn delimited_arguments(
        &mut self,
        delimiters: &Delimiters,
    ) -> R<Option<DelimitedMatch>> {
        self.split_text_runs();
        let place = self.next_place();
        let failed = self
            .failed_delimiters
            .get(delimiters.id)
            .and_then(|slot| slot.as_ref());
        if failed.is_some_and(|places| places.contains(&place)) && !plain_scans() {
            return Ok(None);
        }
        match self.match_delimited(&delimiters.chunks) {
            Ok(found) => Ok(Some(found)),
            Err(DelimiterMiss::End(places)) => {
                if let Some(places) = places {
                    let last = self.tokens.len().min(*places.end());
                    if self.failed_delimiters.len() <= delimiters.id {
                        self.failed_delimiters.resize(delimiters.id + 1, None);
                    }
                    if let Some(slot) = self.failed_delimiters.get_mut(delimiters.id) {
                        *slot = Some(*places.start()..=last);
                    }
                }
                Ok(None)
            }
            Err(DelimiterMiss::Mismatch) => Ok(None),
            Err(DelimiterMiss::Paragraph) => {
                if let Some(tok) = self.peek_raw() {
                    return Err(self.error_at(tok, "unexpected ()"));
                }
                Ok(None)
            }
        }
    }

    fn match_delimited(&self, delimiters: &[Delimiter]) -> Result<DelimitedMatch, DelimiterMiss> {
        let mut tokens = self.ahead_from(1);
        let mut used = 0usize;
        while tokens.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
            used += 1;
        }
        let (prefix, rest) = delimiters.split_first().ok_or(DelimiterMiss::Mismatch)?;
        for index in 0..prefix.tokens.len() {
            used += 1;
            if tokens
                .next()
                .is_none_or(|tok| !prefix.matches(index, tok.literal_kind(), self.tok_text(tok)))
            {
                return Err(DelimiterMiss::Mismatch);
            }
        }
        let mut carry: Option<Tok> = None;
        let mut arguments = Vec::new();
        let mut from = self.next_place();
        for delimiter in rest {
            let mut argument = Vec::new();
            if delimiter.tokens.is_empty() {
                if carry.is_none() {
                    while tokens.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
                        used += 1;
                    }
                }
                let tok = match carry.take() {
                    Some(tok) => tok,
                    None => {
                        used += 1;
                        *tokens.next().ok_or(DelimiterMiss::Mismatch)?
                    }
                };
                match tok.literal_kind() {
                    Kind::Open => {
                        let mut nesting = 0usize;
                        loop {
                            used += 1;
                            let place = tokens.place;
                            let inner = tokens.next().ok_or(DelimiterMiss::Mismatch)?;
                            match inner.literal_kind() {
                                Kind::Open => nesting += 1,
                                Kind::Close if nesting == 0 => {
                                    from = place;
                                    break;
                                }
                                Kind::Close => nesting -= 1,
                                _ => {}
                            }
                            argument.push(*inner);
                        }
                    }
                    Kind::Close => return Err(DelimiterMiss::Mismatch),
                    Kind::Letters => {
                        let text = self.tok_text(&tok);
                        let mut chars = text.chars();
                        if let Some(first_ch) = chars.next()
                            && !chars.as_str().is_empty()
                        {
                            let first_len = first_ch.len_utf8();
                            argument.push(Tok::with_meta(
                                Kind::Letters,
                                tok.span.slice(0, first_len),
                                tok.depth,
                                tok.frozen,
                            ));
                            carry = Some(Tok::with_meta(
                                Kind::Letters,
                                tok.span.slice(first_len, text.len() - first_len),
                                tok.depth,
                                tok.frozen,
                            ));
                        } else {
                            argument.push(tok);
                        }
                    }
                    _ => argument.push(tok),
                }
            } else {
                let mut nesting = 0usize;
                let mut paragraph = false;
                let mut in_group = false;
                if let Some(tok) = carry.take() {
                    argument.push(tok);
                }
                let mut matched = 0;
                loop {
                    used += 1;
                    let place = tokens.place;
                    let failed =
                        |end: usize| DelimiterMiss::End((!in_group).then(|| end + 1..=from));
                    let Some(tok) = tokens.next() else {
                        return Err(failed(0));
                    };
                    paragraph |= tok.tag() == KindTag::Par;
                    matched = delimiter.advance(matched, tok.literal_kind(), self.tok_text(tok));
                    let found = matched == delimiter.tokens.len();
                    if found && nesting > 0 {
                        in_group = true;
                        matched = 0;
                    } else if !found && nesting == 0 && self.ends_note(tok) {
                        return Err(failed(place));
                    }
                    match tok.literal_kind() {
                        Kind::Open => nesting += 1,
                        Kind::Close if nesting == 0 => return Err(DelimiterMiss::Mismatch),
                        Kind::Close => nesting -= 1,
                        _ => {}
                    }
                    argument.push(*tok);
                    if matched == delimiter.tokens.len() {
                        if in_group {
                            from = place;
                        }
                        if paragraph && self.restricted_inlines {
                            return Err(DelimiterMiss::Paragraph);
                        }
                        argument.truncate(argument.len() - matched);
                        if delimiter
                            .tokens
                            .last()
                            .is_some_and(|tok| tok.tag() == KindTag::Word)
                        {
                            while tokens.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
                                used += 1;
                            }
                        }
                        break;
                    }
                }
                // TeX strips one outer `{...}` pair only when it wraps the
                // entire delimited argument (`{a}` -> `a`, `{{a}}` -> `{a}`,
                // `{a}b` stays `{a}b`).
                if argument.len() >= 2
                    && argument
                        .first()
                        .is_some_and(|t| t.literal_kind() == Kind::Open)
                    && argument
                        .last()
                        .is_some_and(|t| t.literal_kind() == Kind::Close)
                {
                    let mut depth = 0usize;
                    let mut wraps_all = true;
                    for (idx, tok) in argument.iter().enumerate() {
                        match tok.literal_kind() {
                            Kind::Open => depth += 1,
                            Kind::Close => {
                                depth = depth.saturating_sub(1);
                                if depth == 0 && idx + 1 < argument.len() {
                                    wraps_all = false;
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if wraps_all && depth == 0 {
                        argument.pop();
                        argument.drain(..1);
                    }
                }
            }
            arguments.push(argument);
        }
        Ok(DelimitedMatch {
            arguments,
            consumed: used,
            carry,
        })
    }

    fn ends_note(&self, tok: &Tok) -> bool {
        self.note_copies == Some(self.copies) && tok.is_other(')')
    }

    /// True when `count` required arguments follow the macro name. Pandoc
    /// reads a macro without them as an unknown command. An argument is a
    /// group or one token after blank space; a `}` or the end of the input
    /// is none.
    pub(in super::super) fn arguments_ahead(&mut self, count: usize) -> bool {
        if plain_scans() {
            return self.count_arguments(1, count).0;
        }
        let in_input = self.pending.is_empty() && self.skips.is_empty();
        let start = self.raw_position();
        if in_input
            && let Some((from, to, found)) = self.failed_arguments
            && from < start
            && start < to
            && found < count
        {
            return false;
        }
        let (ahead, found, examined) = self.count_arguments(1, count);
        // Without a group in the range, a search from a later position in
        // it sees a part of the same tokens, so it finds fewer arguments.
        let grouped = self
            .tokens
            .get(start..start + examined)
            .is_none_or(|range| range.iter().any(|tok| tok.tag() == KindTag::Open));
        if !ahead && in_input && !grouped {
            self.failed_arguments = Some((start, start + examined, found));
        }
        ahead
    }

    pub(in super::super) fn count_arguments(
        &self,
        skip: usize,
        count: usize,
    ) -> (bool, usize, usize) {
        let examined = std::cell::Cell::new(1usize);
        let mut tokens = self
            .ahead_from(skip)
            .inspect(|_| examined.set(examined.get() + 1));
        let mut found = 0usize;
        while found < count {
            if examined.get() & (DEADLINE_STEPS - 1) == 0 && self.is_late() {
                return (false, found, examined.get());
            }
            let mut seen_nl = 0usize;
            let mut extra_nl = false;
            let mut next = None;
            for tok in tokens.by_ref() {
                match tok.literal_kind() {
                    Kind::Space | Kind::Comment => {}
                    Kind::Newline => {
                        if seen_nl >= 1 {
                            extra_nl = true;
                        }
                        seen_nl += 1;
                    }
                    _ => {
                        next = Some(tok);
                        break;
                    }
                }
            }
            let Some(tok) = next else {
                return (false, found, examined.get());
            };
            if extra_nl && tok.literal_kind() != Kind::Open {
                return (false, found, examined.get());
            }
            match tok.literal_kind() {
                Kind::Close => return (false, found, examined.get()),
                Kind::Par if self.tok_text(tok) == "\n" => {
                    return (false, found, examined.get());
                }
                Kind::Dollar if self.math_mode == Some(true) => {
                    return (false, found, examined.get());
                }
                Kind::Open => {
                    let mut nesting = 1usize;
                    while nesting > 0 {
                        if examined.get() & (DEADLINE_STEPS - 1) == 0 && self.is_late() {
                            return (false, found, examined.get());
                        }
                        match tokens.next().map(Tok::literal_kind) {
                            None => return (false, found, examined.get()),
                            Some(Kind::Open) => nesting += 1,
                            Some(Kind::Close) => nesting -= 1,
                            Some(_) => {}
                        }
                    }
                    found += 1;
                }
                Kind::Letters => {
                    if tok.tag() == KindTag::TextRun {
                        found += tok.span.len() - (tok.raw_payload() as usize - 1);
                    } else {
                        found += self.tok_text(tok).chars().count();
                    }
                }
                _ => found += 1,
            }
        }
        (true, found, examined.get())
    }

    /// The arguments of a macro or user environment use.
    pub(super) fn macro_arguments(
        &mut self,
        count: usize,
        default: Option<Vec<Tok>>,
        _option_after_spaces: bool,
    ) -> R<Vec<Vec<Tok>>> {
        let mut arguments = Vec::new();
        if let Some(default) = default {
            let option = self.bracket_tokens_on_line()?;
            arguments.push(option.unwrap_or(default));
        }
        while arguments.len() < count {
            let Some(argument) = self.macro_argument_tokens() else {
                if self.late.get() {
                    return Err(Stop::Late);
                }
                break;
            };
            if self.late.get() {
                return Err(Stop::Late);
            }
            arguments.push(argument);
        }
        Ok(arguments)
    }

    /// Reads one required macro argument: a braced `{...}` group after any
    /// spaces/comments/newlines, or one token (including `Par`) after spaces,
    /// comments, and at most one newline.
    fn macro_argument_tokens(&mut self) -> Option<Vec<Tok>> {
        let mut look = self.ahead();
        let (one_line_gap, _) = skip_option_gap(&mut look, 1);
        let mut full_gap = one_line_gap;
        while look
            .next_if(|tok| {
                matches!(
                    tok.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                )
            })
            .is_some()
        {
            full_gap += 1;
        }
        let next = look.peek()?;
        if next.literal_tag() == KindTag::Open {
            for _ in 0..full_gap {
                self.bump();
            }
            return self.argument_tokens();
        }
        if full_gap > one_line_gap {
            return None;
        }
        for _ in 0..one_line_gap {
            self.bump();
        }
        if let Some(tok) = self.peek_raw()
            && tok.tag() == KindTag::Par
        {
            if self.tok_text(tok) == "\n" {
                return None;
            }
            return self.bump().map(|tok| vec![tok]);
        }
        self.argument_tokens()
    }
}
