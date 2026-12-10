use super::*;

impl<'a, 'c> Parser<'a, 'c> {
    pub fn inlines(&mut self, until: Until) -> R<Inlines> {
        let mut out = self.take_inlines();
        let previous = self.restricted_inlines;
        self.restricted_inlines |= matches!(until, Until::Argument | Until::Bracket);
        let result = self.inlines_into(&mut out, until);
        self.restricted_inlines = previous;
        if let Err(err) = result {
            self.recycle_inlines(out);
            return Err(err);
        }
        Ok(out)
    }

    /// The inlines up to `until`. On an error, `out` holds the inlines before it.
    pub fn inlines_into(&mut self, out: &mut Inlines, until: Until) -> R<()> {
        self.inlines_into_inner(out, until, false)
    }

    /// Like `inlines_into`, dropping leading spaces/newlines while `out` is empty
    /// because the caller immediately trims the resulting list.
    pub fn inlines_into_trimmed(&mut self, out: &mut Inlines, until: Until) -> R<()> {
        self.inlines_into_inner(out, until, true)
    }

    fn inlines_into_inner(&mut self, out: &mut Inlines, until: Until, trim_leading: bool) -> R<()> {
        let mut open_quotes: Vec<(QuoteType, Inlines, usize)> = Vec::new();
        let result = self.inlines_into_loop(out, &mut open_quotes, until, trim_leading);
        if !matches!(result, Err(Stop::TooDeep)) {
            self.flush_open_quotes(out, &mut open_quotes);
        }
        result
    }

    fn flush_open_quotes(
        &mut self,
        out: &mut Inlines,
        open_quotes: &mut Vec<(QuoteType, Inlines, usize)>,
    ) {
        for (kind, mut inner, _) in open_quotes.drain(..) {
            out.push_str(if kind == QuoteType::DoubleQuote {
                "\u{201c}"
            } else {
                "\u{2018}"
            });
            out.append_from(&mut inner);
            self.recycle_inlines(inner);
        }
    }

    fn inlines_into_loop(
        &mut self,
        root_out: &mut Inlines,
        open_quotes: &mut Vec<(QuoteType, Inlines, usize)>,
        until: Until,
        root_trim_leading: bool,
    ) -> R<()> {
        let mut rounds = Rounds::default();
        let is_bracket = until == Until::Bracket;
        loop {
            self.mark_body_progress();
            let effective_until = open_quotes
                .last()
                .map_or(until, |&(kind, _, _)| Until::Quote(kind));
            let is_quote = matches!(effective_until, Until::Quote(_));
            let trim_leading = root_trim_leading && open_quotes.is_empty();
            // Tight inner fast loop for contiguous plain-text & whitespace source tokens:
            // skips `peek_kind`, `expand`, `round`, and per-token field reloads.
            if !self.finished
                && self.pending.is_empty()
                && self.skips.is_empty()
                && self.recorders.is_empty()
            {
                let out: &mut Inlines = open_quotes
                    .last_mut()
                    .map_or(&mut *root_out, |(_, buf, _)| buf);
                let tokens = &self.tokens;
                let input = self.input;
                let input_is_ascii = self.input_is_ascii;
                let code_text = self.code_text > 0;
                let fast_symbols = self.spans.is_none() && self.field.is_none();
                let macro_mask = if self.extensions.contains(Extension::LatexMacros) {
                    self.macros.active_first_byte_mask()
                } else {
                    0
                };
                let env_non_empty = !self.environments.is_empty();
                let fast_unknown = fast_symbols
                    && !self.extensions.contains(Extension::RawTex)
                    && self.copies == 0
                    && self.depth < self.max_depth
                    && self.flags.is_empty();
                let native_features = self.native_features;
                let can_inline_cmd = fast_symbols && self.depth + 2 <= self.max_depth;
                let can_fast_label =
                    fast_unknown && self.floats.is_empty() && self.active_note.is_none();
                let mut lc = self.line_cursor.get();
                let mut lc_dirty = false;
                let line_offsets = &self.line_offsets;
                let last_line_idx = &self.last_line_idx;
                let source_name = &self.source_name;
                let context = &mut *self.context;
                let records_info = context.records_info();
                let mut pos = self.position;
                let mut extra_bumps = 0usize;
                let mut last_kind: u8 = match out.0.last() {
                    None => 0,
                    Some(Inline::Str(s)) if !s.is_empty() => 1,
                    Some(Inline::Space) => 2,
                    Some(Inline::SoftBreak) => 3,
                    Some(Inline::LineBreak) => 4,
                    Some(_) => 5,
                };
                while let Some(&tok) = tokens.get(pos) {
                    if overlay_may_follow(tokens, pos) {
                        break;
                    }
                    match tok.tag() {
                        KindTag::Word if fast_symbols && tok.span.is_source() && !tok.frozen => {
                            let word_start = tok.span.byte_start();
                            let word_len = tok.span.len();
                            let source = &input[word_start..word_start + word_len];
                            let src_bytes = source.as_bytes();
                            if src_bytes.len() >= 2 && src_bytes[0] == b'\\' {
                                let w = &src_bytes[1..];
                                let b0 = w[0];
                                let cannot_expand = (macro_mask & (1u128 << b0.min(127))) == 0
                                    && !(env_non_empty && matches!(b0, b'b' | b'e'))
                                    && (w.len() < 5 || !is_builtin_expandable_prefix(b0, w[1]));
                                if cannot_expand
                                    && fast_unknown
                                    && !known_words::is_maybe_known_word_for(w, native_features)
                                {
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
                                        && !(next.tag() == KindTag::Other
                                            && next.raw_payload() == u32::from(b'['))
                                    {
                                        if records_info {
                                            let suffix_end = t2.span.byte_start() + t2.span.len();
                                            let raw = Text::new(&input[word_start..suffix_end]);
                                            let (line, column) = stream::advance_line_cursor(
                                                input,
                                                input_is_ascii,
                                                &mut lc,
                                                line_offsets,
                                                last_line_idx,
                                                next.span.byte_start(),
                                            );
                                            lc_dirty = true;
                                            context.report(LogMessage::SkippedContent(
                                                raw,
                                                SourcePos::new(source_name.clone(), line, column),
                                            ));
                                        }
                                        pos += 3;
                                        continue;
                                    }
                                    let mut scan = pos + 1;
                                    let mut suffix_extra = 0usize;
                                    if b0.is_ascii_alphabetic() || b0 == b'@' || b0 >= 0x80 {
                                        while tokens
                                            .get(scan)
                                            .is_some_and(|t| t.tag() == KindTag::Space)
                                        {
                                            scan += 1;
                                        }
                                    }
                                    if tokens.get(scan).is_some_and(|t| {
                                        t.tag() == KindTag::Other
                                            && t.raw_payload() == u32::from(b'*')
                                    }) {
                                        scan += 1;
                                    }
                                    let mut closed_ok = true;
                                    while let Some(&t) = tokens.get(scan) {
                                        if t.tag() == KindTag::Other
                                            && t.raw_payload() == u32::from(b'[')
                                        {
                                            scan += 1;
                                            let mut nesting = 0usize;
                                            while let Some(&inner) = tokens.get(scan) {
                                                scan += 1;
                                                match inner.tag() {
                                                    KindTag::Open => nesting += 1,
                                                    KindTag::Close => {
                                                        nesting = nesting.saturating_sub(1);
                                                    }
                                                    KindTag::Other
                                                        if inner.raw_payload()
                                                            == u32::from(b']')
                                                            && nesting == 0 =>
                                                    {
                                                        break;
                                                    }
                                                    KindTag::TextRun => {
                                                        suffix_extra +=
                                                            inner.raw_payload() as usize * 2 - 2;
                                                    }
                                                    _ => {}
                                                }
                                            }
                                        } else {
                                            break;
                                        }
                                    }
                                    if raw_fast::may_start_raw_dimension(
                                        tokens, scan, input, &self.pool,
                                    ) {
                                        break;
                                    }
                                    while let Some(&t) = tokens.get(scan) {
                                        if t.tag() == KindTag::Open {
                                            scan += 1;
                                            let mut nesting = 0usize;
                                            let mut closed = false;
                                            while let Some(&inner) = tokens.get(scan) {
                                                scan += 1;
                                                match inner.tag() {
                                                    KindTag::Open => nesting += 1,
                                                    KindTag::Close if nesting == 0 => {
                                                        closed = true;
                                                        break;
                                                    }
                                                    KindTag::Close => nesting -= 1,
                                                    KindTag::TextRun => {
                                                        suffix_extra +=
                                                            inner.raw_payload() as usize * 2 - 2;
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
                                                && first_suffix.span.byte_start()
                                                    == word_start + word_len
                                            {
                                                last_suffix.span.byte_start()
                                                    + last_suffix.span.len()
                                            } else {
                                                break;
                                            }
                                        };
                                        if records_info {
                                            let raw = Text::new(&input[word_start..suffix_end]);
                                            let (line, column) = stream::advance_line_cursor(
                                                input,
                                                input_is_ascii,
                                                &mut lc,
                                                line_offsets,
                                                last_line_idx,
                                                next.span.byte_start(),
                                            );
                                            lc_dirty = true;
                                            context.report(LogMessage::SkippedContent(
                                                raw,
                                                SourcePos::new(source_name.clone(), line, column),
                                            ));
                                        }
                                        extra_bumps += suffix_extra;
                                        pos = scan;
                                        continue;
                                    }
                                } else if cannot_expand
                                    && can_inline_cmd
                                    && tokens.get(pos + 1).is_some_and(|t| {
                                        t.tag() == KindTag::Open && t.span.len() == 1
                                    })
                                    && let Some((next_pos, added_bumps, new_last)) =
                                        try_fast_inline_cmd(
                                            w,
                                            tokens,
                                            input,
                                            pos + 2,
                                            code_text,
                                            can_fast_label,
                                            out,
                                        )
                                {
                                    last_kind = new_last;
                                    extra_bumps += added_bumps;
                                    pos = next_pos;
                                    continue;
                                }
                            }
                            break;
                        }
                        KindTag::Open
                            if fast_symbols
                                && self.depth < self.max_depth
                                && tok.span.len() == 1
                                && tokens.get(pos + 1).is_some_and(|next| {
                                    next.tag() == KindTag::Close && next.span.len() == 1
                                }) =>
                        {
                            pos += 2;
                        }
                        KindTag::Open
                            if fast_symbols
                                && self.depth < self.max_depth
                                && tok.span.len() == 1
                                && tokens.get(pos + 1).is_some_and(|mid| {
                                    mid.tag() == KindTag::Other
                                        && mid.span.is_source()
                                        && is_plain_other_payload(
                                            mid.raw_payload(),
                                            tokens,
                                            pos + 1,
                                            false,
                                            false,
                                            code_text,
                                        )
                                })
                                && tokens.get(pos + 2).is_some_and(|close| {
                                    close.tag() == KindTag::Close && close.span.len() == 1
                                }) =>
                        {
                            let mid = tokens[pos + 1];
                            let mid_start = mid.span.byte_start();
                            let s = &input[mid_start..mid_start + mid.span.len()];
                            out.0.push(Inline::span(
                                Attr::default(),
                                vec![Inline::Str(Text::new(s))],
                            ));
                            last_kind = 5;
                            pos += 3;
                        }
                        KindTag::Space => {
                            pos += 1;
                            if last_kind == 0 && trim_leading {
                                continue;
                            }
                            if last_kind != 2 && last_kind != 3 && last_kind != 4 {
                                out.0.push(Inline::Space);
                                last_kind = 2;
                            }
                        }
                        KindTag::Newline => {
                            pos += 1;
                            if last_kind == 0 && trim_leading {
                                continue;
                            }
                            if last_kind == 2 {
                                if let Some(last) = out.0.last_mut() {
                                    *last = Inline::SoftBreak;
                                }
                                last_kind = 3;
                            } else if last_kind != 3 && last_kind != 4 {
                                out.0.push(Inline::SoftBreak);
                                last_kind = 3;
                            }
                        }
                        KindTag::Comment => {
                            pos += 1;
                        }
                        KindTag::Tilde => {
                            pos += 1;
                            if last_kind == 1 {
                                if let Some(Inline::Str(last)) = out.0.last_mut() {
                                    last.push_str(NBSP);
                                }
                            } else {
                                out.0.push(Inline::Str(Text::new(NBSP)));
                                last_kind = 1;
                            }
                        }
                        KindTag::Symbol
                            if fast_symbols
                                && tok.raw_payload() == u32::from(b'/')
                                && (macro_mask & (1u128 << b'/')) == 0 =>
                        {
                            pos += 1;
                        }
                        KindTag::Symbol
                            if fast_symbols
                                && matches!(
                                    tok.raw_payload(),
                                    0x25 | 0x26 | 0x24 | 0x23 | 0x5F | 0x7B | 0x7D
                                )
                                && (macro_mask & (1u128 << tok.raw_payload())) == 0 =>
                        {
                            pos += 1;
                            let ch = tok.raw_payload() as u8 as char;
                            if last_kind == 1 {
                                if let Some(Inline::Str(last)) = out.0.last_mut() {
                                    last.push(ch);
                                }
                            } else {
                                let mut text = Text::default();
                                text.push(ch);
                                out.0.push(Inline::Str(text));
                                last_kind = 1;
                            }
                        }
                        KindTag::Symbol
                            if fast_symbols
                                && matches!(tok.raw_payload(), 0x5E | 0x7E | 0x27 | 0x60)
                                && (macro_mask & (1u128 << tok.raw_payload())) == 0
                                && tokens.get(pos + 1).is_some_and(|next| {
                                    next.tag() == KindTag::Open && next.span.len() == 1
                                })
                                && tokens.get(pos + 2).is_some_and(|close| {
                                    close.tag() == KindTag::Close && close.span.len() == 1
                                }) =>
                        {
                            pos += 3;
                            let ch = tok.raw_payload() as u8 as char;
                            if last_kind == 1 {
                                if let Some(Inline::Str(last)) = out.0.last_mut() {
                                    last.push(ch);
                                }
                            } else {
                                let mut text = Text::default();
                                text.push(ch);
                                out.0.push(Inline::Str(text));
                                last_kind = 1;
                            }
                        }
                        KindTag::TextRun if tok.span.is_source() => {
                            let start_byte = tok.span.byte_start();
                            let end_byte = start_byte + tok.span.len();
                            let run = &input[start_byte..end_byte];
                            let words = tok.raw_payload() as usize;
                            extra_bumps += words * 2 - 2;
                            out.0.reserve(words * 2);
                            let run_bytes = run.as_bytes();
                            let mut w_start = 0usize;
                            let mut first_word = true;
                            for (idx, &b) in run_bytes.iter().enumerate() {
                                if b == b' ' {
                                    let word = &run[w_start..idx];
                                    if first_word {
                                        first_word = false;
                                        if last_kind == 1 {
                                            if let Some(Inline::Str(last)) = out.0.last_mut() {
                                                last.push_str(word);
                                            }
                                        } else {
                                            out.0.push(Inline::Str(Text::new(word)));
                                        }
                                    } else {
                                        out.0.push(Inline::Space);
                                        out.0.push(Inline::Str(Text::new(word)));
                                    }
                                    w_start = idx + 1;
                                }
                            }
                            let tail = &run[w_start..];
                            if first_word {
                                if last_kind == 1 {
                                    if let Some(Inline::Str(last)) = out.0.last_mut() {
                                        last.push_str(tail);
                                    }
                                } else {
                                    out.0.push(Inline::Str(Text::new(tail)));
                                }
                            } else {
                                out.0.push(Inline::Space);
                                out.0.push(Inline::Str(Text::new(tail)));
                            }
                            last_kind = 1;
                            pos += 1;
                        }
                        KindTag::Letters if tok.span.is_source() => {
                            let start_byte = tok.span.byte_start();
                            let tok_end = start_byte + tok.span.len();
                            if tokens
                                .get(pos + 1)
                                .is_some_and(|n| n.tag() == KindTag::Space)
                            {
                                let slice = &input[start_byte..tok_end];
                                if last_kind == 1 {
                                    if let Some(Inline::Str(last)) = out.0.last_mut() {
                                        last.push_str(slice);
                                    }
                                } else {
                                    out.0.push(Inline::Str(Text::new(slice)));
                                }
                                out.0.push(Inline::Space);
                                last_kind = 2;
                                pos += 2;
                                continue;
                            }
                            let (next_pos, end_byte) = coalesce_plain_text(
                                tokens,
                                pos + 1,
                                tok_end,
                                is_bracket,
                                is_quote,
                                code_text,
                            );
                            pos = next_pos;
                            let slice = &input[start_byte..end_byte];
                            if last_kind == 1 {
                                if let Some(Inline::Str(last)) = out.0.last_mut() {
                                    last.push_str(slice);
                                }
                            } else {
                                out.0.push(Inline::Str(Text::new(slice)));
                                last_kind = 1;
                            }
                        }
                        KindTag::Other
                            if tok.span.is_source()
                                && is_plain_other_payload(
                                    tok.raw_payload(),
                                    tokens,
                                    pos,
                                    is_bracket,
                                    is_quote,
                                    code_text,
                                ) =>
                        {
                            let start_byte = tok.span.byte_start();
                            let tok_end = start_byte + tok.span.len();
                            if tokens.get(pos + 1).is_none_or(|n| {
                                !matches!(n.tag(), KindTag::Letters | KindTag::Other)
                            }) {
                                let slice = &input[start_byte..tok_end];
                                if last_kind == 1 {
                                    if let Some(Inline::Str(last)) = out.0.last_mut() {
                                        last.push_str(slice);
                                    }
                                } else {
                                    out.0.push(Inline::Str(Text::new(slice)));
                                    last_kind = 1;
                                }
                                pos += 1;
                                continue;
                            }
                            let (next_pos, end_byte) = coalesce_plain_text(
                                tokens,
                                pos + 1,
                                tok_end,
                                is_bracket,
                                is_quote,
                                code_text,
                            );
                            pos = next_pos;
                            let slice = &input[start_byte..end_byte];
                            if last_kind == 1 {
                                if let Some(Inline::Str(last)) = out.0.last_mut() {
                                    last.push_str(slice);
                                }
                            } else {
                                out.0.push(Inline::Str(Text::new(slice)));
                                last_kind = 1;
                            }
                        }
                        _ => break,
                    }
                }
                if lc_dirty {
                    self.line_cursor.set(lc);
                }
                if pos > self.position {
                    self.bumps += (pos - self.position) + extra_bumps;
                    self.position = pos;
                    self.expansion_call = None;
                    self.mark_body_progress();
                }
                if fast_symbols
                    && let Some(&tok) = self.tokens.get(pos)
                    && tok.tag() == KindTag::Word
                    && tok.span.is_source()
                    && !tok.frozen
                {
                    let start_byte = tok.span.byte_start();
                    let source = &self.input[start_byte..start_byte + tok.span.len()];
                    if self.word_bytes_cannot_expand(source.as_bytes()) {
                        self.round(&mut rounds)?;
                        let name = source.strip_prefix('\\').unwrap_or(source);
                        if matches!(until, Until::Paragraph | Until::Quote(_))
                            && self.starts_block(name)
                        {
                            break;
                        }
                        self.inline_word(tok, source, name, out, effective_until)?;
                        continue;
                    }
                }
            }
            let Some(kind) = self.peek_kind()? else {
                break;
            };
            self.round(&mut rounds)?;
            if kind == Kind::Other('`')
                && self.code_text == 0
                && self.extensions.contains(Extension::Smart)
            {
                self.bump();
                let qkind = if self
                    .peek_raw()
                    .is_some_and(|tok| tok.kind() == Kind::Other('`'))
                {
                    self.bump();
                    QuoteType::DoubleQuote
                } else {
                    QuoteType::SingleQuote
                };
                // An empty buffer allocates nothing: a run of open quotes uses
                // memory in proportion to the input.
                open_quotes.push((qkind, Inlines::default(), 0));
                continue;
            }
            if kind == Kind::Other('\'') && self.code_text == 0 {
                match effective_until {
                    Until::Quote(QuoteType::DoubleQuote) if self.next_is_other_after('\'') => {
                        if let Some((qkind, inner, child_depth)) = open_quotes.pop() {
                            let quoted_depth = child_depth + 1;
                            if self.depth + quoted_depth > self.max_depth {
                                self.recycle_inlines(inner);
                                return Err(Stop::TooDeep);
                            }
                            self.bump();
                            self.bump();
                            let exact = self.finish_inlines(inner);
                            if let Some((_, parent, parent_depth)) = open_quotes.last_mut() {
                                parent.push(Inline::Quoted(qkind, exact));
                                *parent_depth = (*parent_depth).max(quoted_depth);
                            } else {
                                root_out.push(Inline::Quoted(qkind, exact));
                            }
                            continue;
                        }
                        break;
                    }
                    Until::Quote(QuoteType::SingleQuote) if !self.next_is_letters_after() => {
                        if let Some((qkind, inner, child_depth)) = open_quotes.pop() {
                            let quoted_depth = child_depth + 1;
                            if self.depth + quoted_depth > self.max_depth {
                                self.recycle_inlines(inner);
                                return Err(Stop::TooDeep);
                            }
                            self.bump();
                            let exact = self.finish_inlines(inner);
                            if let Some((_, parent, parent_depth)) = open_quotes.last_mut() {
                                parent.push(Inline::Quoted(qkind, exact));
                                *parent_depth = (*parent_depth).max(quoted_depth);
                            } else {
                                root_out.push(Inline::Quoted(qkind, exact));
                            }
                            continue;
                        }
                        break;
                    }
                    _ => {}
                }
            }
            match (until, kind) {
                (
                    Until::Close | Until::Argument | Until::Quote(_) | Until::Bracket,
                    Kind::Close,
                ) => {
                    break;
                }
                (Until::Bracket, Kind::Other(']')) => break,
                (Until::Paragraph, Kind::Close) if self.depth == self.top_depth => {
                    return Err(self.unexpected());
                }
                (Until::Paragraph, Kind::Close) => break,
                (Until::Paragraph | Until::Quote(_), Kind::Par) => break,
                (Until::Argument | Until::Bracket, Kind::Par) => {
                    if !open_quotes.is_empty() {
                        self.flush_open_quotes(root_out, open_quotes);
                    }
                    if let Some(tok) = self.bump() {
                        let text = self.tok_text(&tok);
                        if text == "\\par" {
                            self.skip_word_spaces();
                            return Err(self.unexpected_word());
                        }
                        if text.bytes().filter(|&byte| byte == b'\n').count() > 1 {
                            let (line, _) = self.tok_position(&tok);
                            self.stop_at(line + 2, 1, "unexpected ()")?;
                        }
                    }
                    continue;
                }
                (Until::Paragraph | Until::Quote(_), Kind::Open)
                    if (self.cold.group_holds_block)(self) =>
                {
                    break;
                }
                (_, Kind::Word) if self.spans.is_none() && self.field.is_none() => {
                    if let Some(&tok) = self.peek_raw() {
                        let source = self.tok_text_cow(&tok);
                        let name = source.strip_prefix('\\').unwrap_or(&source);
                        if matches!(until, Until::Paragraph | Until::Quote(_))
                            && self.starts_block(name)
                        {
                            break;
                        }
                        let out = open_quotes
                            .last_mut()
                            .map_or(&mut *root_out, |(_, buf, _)| buf);
                        self.inline_word(tok, &source, name, out, effective_until)?;
                        continue;
                    }
                }
                (Until::Paragraph | Until::Quote(_), Kind::Word)
                    if self
                        .peek_raw()
                        .and_then(|tok| self.tok_word(tok))
                        .is_some_and(|name| self.starts_block(name)) =>
                {
                    break;
                }
                _ => {}
            }
            let out = open_quotes
                .last_mut()
                .map_or(&mut *root_out, |(_, buf, _)| buf);
            self.inline(out, effective_until)?;
        }
        Ok(())
    }

    pub fn next_is_other_after(&self, c: char) -> bool {
        self.ahead()
            .nth(1)
            .is_some_and(|tok| tok.kind() == Kind::Other(c))
    }

    pub fn next_is_letters_after(&self) -> bool {
        self.ahead()
            .nth(1)
            .is_some_and(|tok| tok.kind() == Kind::Letters)
    }

    #[inline(always)]
    fn fast_is_latex_block_only(&self, name: &str) -> bool {
        let bytes = name.as_bytes();
        let Some(&b0) = bytes.first() else {
            return false;
        };
        if !matches!(
            b0,
            b'a' | b'b'
                | b'c'
                | b'd'
                | b'e'
                | b'f'
                | b'g'
                | b'i'
                | b'l'
                | b'm'
                | b'n'
                | b'p'
                | b'r'
                | b's'
                | b't'
                | b'u'
                | b'D'
                | b'E'
        ) || bytes.last() == Some(&b'k')
            || (b0 == b't' && bytes.get(1) == Some(&b'e'))
        {
            return false;
        }
        (self.cold.is_latex_block_only)(name)
    }

    #[inline(always)]
    fn fast_is_active_definition(&self, name: &str) -> bool {
        if !self.extensions.contains(Extension::LatexMacros) {
            return false;
        }
        let bytes = name.as_bytes();
        let Some(&b0) = bytes.first() else {
            return false;
        };
        if !matches!(
            b0,
            b'n' | b'r' | b'p' | b'd' | b'g' | b'e' | b'x' | b'l' | b'D' | b'N' | b'R' | b'P'
        ) || !matches!(bytes.last(), Some(b'd' | b'f' | b'l' | b'r' | b't' | b'y'))
        {
            return false;
        }
        (self.cold.is_active_definition)(self, name)
    }

    fn starts_block(&self, name: &str) -> bool {
        match name {
            "begin" => self
                .environment_name_ahead_cow()
                .is_none_or(|environment| !(self.cold.is_inline_environment)(&environment)),
            "end" => true,
            "textcolor" | "colorbox" => (self.cold.color_holds_block)(self),
            "write" => self.write_stream(),
            _ => self.fast_is_latex_block_only(name),
        }
    }

    pub fn blocks(&mut self, end: End) -> R<Vec<Block>> {
        let mut blocks = if matches!(end, End::Input | End::Environment("document")) {
            Vec::with_capacity((self.input_tokens / 64).min(16_384))
        } else {
            Vec::new()
        };
        self.blocks_into(&mut blocks, end)?;
        Ok(blocks)
    }

    /// The blocks up to `end`. On an error, `blocks` holds the blocks before it.
    pub fn blocks_into(&mut self, blocks: &mut Vec<Block>, end: End) -> R<()> {
        let mut rounds = Rounds::default();
        let mut span_round = None;
        loop {
            self.mark_body_progress();
            if self.spans.is_none()
                && !self.finished
                && self.pending.is_empty()
                && self.skips.is_empty()
                && self.recorders.is_empty()
            {
                let mut pos = self.position;
                let input_bytes = self.input.as_bytes();
                while let Some(&tok) = self.tokens.get(pos) {
                    match tok.tag() {
                        KindTag::Space | KindTag::Newline | KindTag::Comment => pos += 1,
                        KindTag::Par
                            if tok.span.is_source()
                                && input_bytes.get(tok.span.byte_start()) != Some(&b'\\') =>
                        {
                            pos += 1;
                        }
                        _ => break,
                    }
                }
                if pos > self.position {
                    self.bumps += pos - self.position;
                    self.position = pos;
                    self.expansion_call = None;
                    // A space, a line end or a comment is a complete first
                    // element of an environment body.
                    self.mark_body_progress();
                }
            } else if self.spans.is_some() {
                self.finish_span_round(span_round.take(), blocks);
                span_round = self
                    .source_start()
                    .zip(self.spans.as_ref().map(weavon_core::SpanRecorder::mark))
                    .map(|(start, mark)| (start, blocks.len(), mark));
            }
            self.block_start = true;
            let peeked = self.peek_kind();
            self.block_start = false;
            let Some(kind) = peeked? else {
                break;
            };
            self.round(&mut rounds)?;
            if kind == Kind::Word {
                let word = self
                    .peek_raw()
                    .and_then(|tok| self.tok_word_cow(tok))
                    .unwrap_or_default();
                if self.fast_is_active_definition(&word) {
                    self.commit_body();
                }
                self.check_argument(&word, 1)?;
                if word == "end" {
                    let ahead = self.environment_name_ahead_cow();
                    if matches!(end, End::Environment(n) | End::Item(n) if Some(n) == ahead.as_deref())
                    {
                        break;
                    }
                    return Err(self.stray_end(end));
                }
                if word == "item" && matches!(end, End::Item(_)) {
                    break;
                }
                if word == "begin" {
                    let environment = self.environment_name_ahead_cow().unwrap_or_default();
                    if environment == "document"
                        && (matches!(end, End::Item(_))
                            || self.copies == self.cell_copies && self.copies > 0)
                    {
                        return Err(Stop::NestedDocument);
                    }
                    if !self.raw_tex()
                        && matches!(&*environment, "enumerate" | "itemize")
                        && !self.environments.contains_key(&environment)
                        && !self.theorems.contains(&environment)
                        && self.pending.is_empty()
                        && self.recorders.is_empty()
                        && self.skips.is_empty()
                        && self.spans.is_none()
                        && !self.finished
                    {
                        let saved_pos = self.position;
                        let saved_bumps = self.bumps;
                        let saved_quotes = self.quote_kinds.len();
                        let saved_sections = self.sections;
                        let prev_len = blocks.len();
                        let res =
                            self.group(|parser| match parser.fast_list(&environment, blocks) {
                                Ok(handled) => Ok(handled),
                                Err(Stop::Unexpected(_)) => {
                                    blocks.truncate(prev_len);
                                    parser.position = saved_pos;
                                    parser.pending.clear();
                                    parser.pending_origins.clear();
                                    parser.last_origin = None;
                                    parser.expansion_call = None;
                                    parser.profile_valid = 0;
                                    parser.quote_kinds.truncate(saved_quotes);
                                    parser.sections = saved_sections;
                                    parser.skip_raw_environment(&environment)?;
                                    Ok(true)
                                }
                                Err(err) => Err(err),
                            });
                        match res {
                            Ok(true) => continue,
                            Ok(false) => {
                                blocks.truncate(prev_len);
                                self.position = saved_pos;
                                self.bumps = saved_bumps;
                                self.overlay_end = usize::MAX;
                                self.pending.clear();
                                self.pending_origins.clear();
                                self.last_origin = None;
                                self.expansion_call = None;
                                self.profile_valid = 0;
                                self.quote_kinds.truncate(saved_quotes);
                                self.sections = saved_sections;
                            }
                            Err(err) => {
                                blocks.truncate(prev_len);
                                return Err(err);
                            }
                        }
                    }
                    if !self.raw_tex()
                        && matches!(&*environment, "Shaded" | "Highlighting")
                        && !self.environments.contains_key(&environment)
                        && !self.theorems.contains(&environment)
                        && self.pending.is_empty()
                        && self.recorders.is_empty()
                        && self.skips.is_empty()
                        && self.spans.is_none()
                        && !self.finished
                    {
                        let saved_pos = self.position;
                        let saved_quotes = self.quote_kinds.len();
                        let saved_sections = self.sections;
                        let prev_len = blocks.len();
                        let res = self.group(|parser| {
                            let body_res: R<()> = (|| {
                                parser.bump();
                                parser.skip_argument_tokens();
                                parser.skip_options()?;
                                let inner = parser.blocks(End::Environment(&environment))?;
                                blocks.push(Block::div(
                                    Attr::new("", vec![Text::new(&*environment)], vec![]),
                                    inner,
                                ));
                                if parser.peek_raw().is_none() {
                                    parser.ends_inside(&format!(
                                        "unexpected end of input\nexpecting \\end{{{environment}}}"
                                    ))?;
                                }
                                parser.end_environment();
                                Ok(())
                            })();
                            match body_res {
                                Ok(()) => Ok(()),
                                Err(Stop::Unexpected(_)) => {
                                    blocks.truncate(prev_len);
                                    parser.position = saved_pos;
                                    parser.pending.clear();
                                    parser.pending_origins.clear();
                                    parser.last_origin = None;
                                    parser.expansion_call = None;
                                    parser.profile_valid = 0;
                                    parser.quote_kinds.truncate(saved_quotes);
                                    parser.sections = saved_sections;
                                    parser.skip_raw_environment(&environment)
                                }
                                Err(err) => Err(err),
                            }
                        });
                        if let Err(err) = res {
                            blocks.truncate(prev_len);
                            return Err(err);
                        }
                        continue;
                    }
                    let is_math = (self.cold.begin_environment)(
                        self,
                        &environment,
                        blocks,
                        matches!(end, End::Item(_)),
                    )?;
                    if is_math {
                        self.paragraph(blocks)?;
                    }
                    continue;
                }
                if let Some(unit) = SectionUnit::from_name(&word) {
                    self.bump();
                    self.skip_overlay(true);
                    self.skip_word_spaces();
                    let star = self.star();
                    self.skip_options()?;
                    let title = self.argument_inlines_untrimmed()?;
                    self.heading_fast(
                        unit.header_level() + self.level_offset,
                        Some(Sectioning { unit, star }),
                        title,
                        blocks,
                    )?;
                    continue;
                }
                if !matches!(
                    &*word,
                    "emph" | "textbf" | "textit" | "texttt" | "href" | "url" | "cite" | "footnote"
                ) && (self.cold.block_command)(self, &word, blocks)?
                {
                    continue;
                }
                self.paragraph(blocks)?;
                continue;
            }
            match kind {
                Kind::Par
                    if self
                        .peek_raw()
                        .is_some_and(|tok| self.tok_text(tok) == "\\par") =>
                {
                    self.bump();
                    self.star();
                    self.skip_options()?;
                }
                Kind::Par | Kind::Space | Kind::Newline | Kind::Comment => {
                    self.bump();
                }
                Kind::Close => match end {
                    End::Close => break,
                    End::Environment(name) | End::Item(name) => {
                        let message = format!("unexpected }}\nexpecting \\end{{{name}}}");
                        return Err(self
                            .peek_raw()
                            .map_or(Stop::Unexpected(Text::default()), |tok| {
                                self.error_at(tok, &message)
                            }));
                    }
                    _ if self.depth == self.top_depth => return Err(self.unexpected()),
                    _ => {
                        self.bump();
                    }
                },
                Kind::Open if (self.cold.group_holds_block)(self) => {
                    let control_group = self
                        .bump()
                        .is_some_and(|tok| self.tok_text(&tok).starts_with("\\begingroup"));
                    let inner = if control_group {
                        self.nested(|parser| parser.blocks(End::Close))?
                    } else {
                        self.group(|parser| parser.blocks(End::Close))?
                    };
                    self.close_group()?;
                    blocks.extend(inner);
                }
                _ => self.paragraph(blocks)?,
            }
        }
        self.finish_span_round(span_round, blocks);
        Ok(())
    }

    fn finish_span_round(
        &mut self,
        round: Option<(usize, usize, weavon_core::spans::RecorderMark)>,
        blocks: &[Block],
    ) {
        let Some((start, count, mark)) = round else {
            return;
        };
        match blocks.get(count..) {
            Some([block]) => self.record_span(weavon_core::NodeKind::of_block(block), start),
            Some([_, _, ..]) => {}
            _ => {
                if let Some(recorder) = self.spans.as_mut() {
                    recorder.truncate(mark);
                }
            }
        }
    }

    fn stray_end(&mut self, end: End) -> Stop {
        match end {
            End::Environment(name) | End::Item(name) => {
                self.bump();
                let expecting = format!("expecting \\end{{{name}}}");
                self.skip_spaces();
                match self.peek_raw() {
                    Some(tok) if tok.kind() != Kind::Open => self.error_at(
                        tok,
                        &format!("unexpected {}\n{expecting}", self.tok_first_text(tok)),
                    ),
                    _ => {
                        self.argument_tokens();
                        let SourcePos { line, column, .. } = self.position_of_next();
                        self.error_at_position(line, column, &expecting)
                    }
                }
            }
            End::Input if self.copies == 0 => self.unexpected(),
            End::Input | End::Close => self.unexpected_word(),
        }
    }

    /// A paragraph. It consumes one token at least, so that each loop
    /// that calls it ends.
    pub fn paragraph(&mut self, blocks: &mut Vec<Block>) -> R<()> {
        let before = self.bumps;
        let mut inlines = self.take_inlines();
        let read = self.inlines_into_trimmed(&mut inlines, Until::Paragraph);
        let trimmed = self.finish_inlines_trimmed(inlines);
        if !trimmed.is_empty() {
            blocks.push(Block::Para(trimmed));
        }
        read?;
        if self.bumps == before {
            self.bump();
        }
        Ok(())
    }

    /// Skips a Beamer overlay specification such as `<2>` or `<+->` after a
    /// command name, as Pandoc does after each control sequence. The spaces
    /// after it stay.
    pub fn skip_overlay(&mut self, after_word: bool) -> bool {
        let Some(len) = self.overlay_len(0, after_word) else {
            return false;
        };
        for _ in 0..len {
            self.bump();
        }
        self.overlay_end = self.bumps;
        true
    }

    /// A control word may have spaces before the overlay. The overlay holds
    /// only letters, digits, spaces, tabs and the characters `, + - | @ :`,
    /// and is not empty and not only letters.
    pub fn overlay_len(&self, skip: usize, after_word: bool) -> Option<usize> {
        let mut tokens = self.scan().skip(skip).peekable();
        let mut spaces = 0;
        if after_word {
            while tokens.next_if(|tok| tok.kind() == Kind::Space).is_some() {
                spaces += 1;
            }
        }
        tokens.next_if(|tok| tok.kind() == Kind::Other('<'))?;
        let mut inside = 0;
        let mut only_letters = true;
        for tok in tokens {
            match tok.kind() {
                Kind::Other('>') if inside > 0 && !only_letters => {
                    return Some(spaces + inside + 2);
                }
                Kind::Letters if tok.tag() == KindTag::TextRun => {
                    inside += tok.bump_count();
                    only_letters = false;
                }
                Kind::Letters => {
                    inside += 1;
                    only_letters &= self.tok_text(tok).chars().all(char::is_alphabetic);
                }
                Kind::Space => {
                    inside += 1;
                    only_letters = false;
                }
                Kind::Other(c)
                    if c.is_alphanumeric() || matches!(c, ',' | '+' | '-' | '|' | '@' | ':') =>
                {
                    inside += 1;
                    only_letters &= c.is_alphabetic();
                }
                _ => return None,
            }
        }
        None
    }

    fn fast_list(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.skip_argument_tokens();
        let opened = self.bumps;
        self.skip_spaces();
        let first_non_blank = self.scan().find(|tok| {
            !matches!(
                tok.kind(),
                Kind::Par | Kind::Space | Kind::Newline | Kind::Comment
            )
        });
        if first_non_blank.is_some_and(|tok| match tok.kind() {
            Kind::Other('[') => true,
            Kind::Word => {
                !self.word_bytes_cannot_expand(self.tok_text(tok).as_bytes())
                    || matches!(self.tok_word(tok), Some("setcounter" | "addtocounter"))
            }
            Kind::Symbol(_) => !self.macros.is_empty(),
            _ => false,
        }) {
            return Ok(false);
        }
        match self.fast_list_body(name, opened) {
            Ok(block) => {
                if self.peek_raw().is_none() {
                    self.ends_inside(&format!(
                        "unexpected end of input\nexpecting \\end{{{name}}}"
                    ))?;
                }
                if self.environment_name_ahead_cow().as_deref() != Some(name) {
                    return Err(Stop::Unexpected(
                        format!("expecting \\end{{{name}}}").into(),
                    ));
                }
                blocks.push(block);
                self.end_environment();
                Ok(true)
            }
            Err(Stop::NestedDocument) => {
                if !self.skip_environment_body(name) {
                    self.ends_inside(&format!(
                        "unexpected end of input\nexpecting \\end{{{name}}}"
                    ))?;
                }
                Ok(true)
            }
            Err(err) => Err(err),
        }
    }

    fn fast_list_body(&mut self, name: &str, opened: usize) -> R<Block> {
        self.skip_blank();
        let bare = if name == "enumerate" {
            true
        } else {
            self.bumps == opened
        };
        let counted = self.bumps;
        let mut items = Vec::new();
        let mut lead = Vec::new();
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.skip_blank();
            match self.fast_list_step(name, &mut items)? {
                FastListStep::Continue => continue,
                FastListStep::Break => break,
                FastListStep::Fallback => {}
            }
            let Some(kind) = self.peek_kind()? else {
                break;
            };
            let next_word = if kind == Kind::Word {
                self.peek_raw().and_then(|tok| self.tok_word(tok))
            } else {
                None
            };
            if next_word != Some("item") {
                if next_word == Some("end") {
                    break;
                }
                let before = self.bumps;
                let part = self.blocks(End::Item(name))?;
                if items.is_empty() {
                    lead.extend(part);
                }
                if self.bumps == before {
                    self.bump();
                }
                continue;
            }
            self.bump();
            self.skip_word_spaces();
            self.skip_overlay(false);
            let _ = self.bracket_inlines()?;
            self.skip_options()?;
            let content = self.blocks(End::Item(name))?;
            items.push(content);
        }
        Ok(if items.is_empty() && bare && self.bumps == counted {
            if name == "itemize" {
                Block::BulletList(items)
            } else {
                Block::ordered_list(
                    weavon_ast::ListAttributes {
                        start: 1,
                        style: weavon_ast::ListNumberStyle::DefaultStyle,
                        delim: weavon_ast::ListNumberDelim::DefaultDelim,
                    },
                    items,
                )
            }
        } else if items.is_empty() {
            Block::div(Attr::new("", vec![Text::new(name)], vec![]), lead)
        } else if name == "itemize" {
            Block::BulletList(items)
        } else {
            Block::ordered_list(
                weavon_ast::ListAttributes {
                    start: 1,
                    style: weavon_ast::ListNumberStyle::DefaultStyle,
                    delim: weavon_ast::ListNumberDelim::DefaultDelim,
                },
                items,
            )
        })
    }

    fn skip_environment_body(&mut self, name: &str) -> bool {
        let mut nesting = 0usize;
        while let Some(tok) = self.peek_raw() {
            let begins = self.is_word(tok, "begin");
            let ends = self.is_word(tok, "end");
            if begins || ends {
                let ahead = self.environment_name_ahead_cow();
                if ahead.as_deref() == Some(name) {
                    if ends && nesting == 0 {
                        self.bump();
                        self.skip_argument_tokens();
                        return true;
                    }
                    if begins {
                        nesting += 1;
                    } else {
                        nesting -= 1;
                    }
                }
            }
            self.bump();
        }
        false
    }

    fn skip_raw_environment(&mut self, name: &str) -> R<()> {
        self.bump();
        self.skip_argument_tokens();
        let mut nesting = 0usize;
        let mut rounds = Rounds::default();
        while let Some(kind) = self.peek_kind()? {
            self.round(&mut rounds)?;
            if kind == Kind::Word
                && let Some(word) = self.peek_raw().and_then(|tok| self.tok_word(tok))
                && (word == "begin" || word == "end")
                && self.environment_name_ahead_cow().as_deref() == Some(name)
            {
                if word == "end" && nesting == 0 {
                    self.bump();
                    self.skip_argument_tokens();
                    return Ok(());
                }
                if word == "begin" {
                    nesting += 1;
                } else {
                    nesting -= 1;
                }
            }
            self.bump();
        }
        self.ends_inside(&format!(
            "unexpected end of input\nexpecting \\end{{{name}}}"
        ))
    }

    fn fast_list_step(&mut self, name: &str, items: &mut Vec<Vec<Block>>) -> R<FastListStep> {
        if self.finished
            || !self.pending.is_empty()
            || !self.skips.is_empty()
            || !self.recorders.is_empty()
        {
            return Ok(FastListStep::Fallback);
        }
        let Some(&tok) = self.tokens.get(self.position) else {
            return Ok(FastListStep::Fallback);
        };
        if tok.tag() != KindTag::Word || !tok.span.is_source() || tok.frozen {
            return Ok(FastListStep::Fallback);
        }
        let start = tok.span.byte_start();
        let src = &self.input[start..start + tok.span.len()];
        if !self.word_bytes_cannot_expand(src.as_bytes()) {
            return Ok(FastListStep::Fallback);
        }
        let w = src.strip_prefix('\\').unwrap_or(src);
        if w == "end" {
            return Ok(FastListStep::Break);
        }
        if w == "item" {
            let mut look = self.position + 1;
            while self
                .tokens
                .get(look)
                .is_some_and(|t| t.tag() == KindTag::Space)
            {
                look += 1;
            }
            if self
                .tokens
                .get(look)
                .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'<'))
            {
                return Ok(FastListStep::Fallback);
            }
            while self.tokens.get(look).is_some_and(|t| {
                matches!(
                    t.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                )
            }) {
                look += 1;
            }
            let has_plain_body = self.tokens.get(look).is_some_and(|t| {
                matches!(
                    t.tag(),
                    KindTag::TextRun | KindTag::Letters | KindTag::Tilde
                ) || (t.tag() == KindTag::Other && t.raw_payload() != u32::from(b'['))
            });
            if !has_plain_body {
                return Ok(FastListStep::Fallback);
            }
            self.bumps += look - self.position;
            self.position = look;
            self.expansion_call = None;
            let mut inlines = self.take_inlines();
            let read = self.inlines_into_trimmed(&mut inlines, Until::Paragraph);
            let trimmed = self.finish_inlines_trimmed(inlines);
            read?;
            self.skip_blank();
            let single_para = !self.finished
                && self.pending.is_empty()
                && self.skips.is_empty()
                && self.recorders.is_empty()
                && self.tokens.get(self.position).is_some_and(|next_tok| {
                    next_tok.tag() == KindTag::Word
                        && next_tok.span.is_source()
                        && !next_tok.frozen
                        && {
                            let s = next_tok.span.byte_start();
                            let nsrc = &self.input[s..s + next_tok.span.len()];
                            self.word_bytes_cannot_expand(nsrc.as_bytes())
                                && match nsrc.strip_prefix('\\') {
                                    Some("item") => true,
                                    Some("end") => {
                                        self.environment_name_ahead_cow().as_deref() == Some(name)
                                    }
                                    _ => false,
                                }
                        }
                });
            if single_para {
                let content = if trimmed.is_empty() {
                    Vec::new()
                } else {
                    vec![Block::Para(trimmed)]
                };
                items.push(content);
                return Ok(FastListStep::Continue);
            }
            let mut content = Vec::with_capacity(2);
            if !trimmed.is_empty() {
                content.push(Block::Para(trimmed));
            }
            self.blocks_into(&mut content, End::Item(name))?;
            items.push(content);
            return Ok(FastListStep::Continue);
        }
        if w == "def" && self.extensions.contains(Extension::LatexMacros) && !self.global {
            let mut scan = self.position + 1;
            while self
                .tokens
                .get(scan)
                .is_some_and(|t| t.tag() == KindTag::Space)
            {
                scan += 1;
            }
            if let Some(&name_tok) = self.tokens.get(scan)
                && name_tok.tag() == KindTag::Word
                && let Some(def_name) = self.tok_word(&name_tok)
                && !matches!(
                    def_name,
                    "pandocbounded" | "pandocfootnotemark" | "pandocfootnotetext"
                )
                && self
                    .tokens
                    .get(scan + 1)
                    .is_some_and(|t| t.tag() == KindTag::Open)
            {
                let def_name = Text::new(def_name);
                let body_start = scan + 2;
                let mut idx = body_start;
                let mut nesting = 0usize;
                let mut close_pos = None;
                while let Some(&t) = self.tokens.get(idx) {
                    match t.tag() {
                        KindTag::TextRun => break,
                        KindTag::Open => nesting += 1,
                        KindTag::Close if nesting == 0 => {
                            close_pos = Some(idx);
                            break;
                        }
                        KindTag::Close => nesting -= 1,
                        _ => {}
                    }
                    idx += 1;
                }
                if let Some(end_idx) = close_pos {
                    self.macros.define(
                        def_name,
                        Macro {
                            parameters: 0,
                            default: None,
                            signature: None,
                            body: std::sync::Arc::from(&self.tokens[body_start..end_idx]),
                            delimiters: None,
                        },
                        self.group_level,
                        false,
                    );
                    self.bumps += end_idx + 1 - self.position;
                    self.position = end_idx + 1;
                    self.expansion_call = None;
                    return Ok(FastListStep::Continue);
                }
            }
        } else if self.flags.is_empty()
            && self.copies == 0
            && !known_words::is_maybe_known_word_for(w.as_bytes(), self.native_features)
        {
            let mut scan = self.position + 1;
            if w.as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@' || *b >= 0x80)
            {
                while self
                    .tokens
                    .get(scan)
                    .is_some_and(|t| t.tag() == KindTag::Space)
                {
                    scan += 1;
                }
            }
            if let Some(&next) = self.tokens.get(scan)
                && next.span.is_source()
                && next.tag() != KindTag::Open
                && !(next.tag() == KindTag::Other && matches!(next.raw_payload(), 0x2A | 0x5B))
                && !raw_fast::may_start_raw_dimension(&self.tokens, scan, self.input, &self.pool)
            {
                let suffix_end = if scan == self.position + 1 {
                    start + tok.span.len()
                } else {
                    let first_suffix = self.tokens[self.position + 1];
                    let last_suffix = self.tokens[scan - 1];
                    if first_suffix.span.is_source()
                        && last_suffix.span.is_source()
                        && first_suffix.span.byte_start() == start + tok.span.len()
                    {
                        last_suffix.span.byte_start() + last_suffix.span.len()
                    } else {
                        return Ok(FastListStep::Fallback);
                    }
                };
                if self.context.records_info() {
                    let raw = Text::new(&self.input[start..suffix_end]);
                    let (line, column) = self.offset_line_column(next.span.byte_start());
                    self.context.report(LogMessage::SkippedContent(
                        raw,
                        SourcePos::new(self.source_name.clone(), line, column),
                    ));
                }
                self.bumps += scan - self.position;
                self.position = scan;
                self.expansion_call = None;
                return Ok(FastListStep::Continue);
            }
        }
        Ok(FastListStep::Fallback)
    }

    fn heading_fast(
        &mut self,
        level: i64,
        section: Option<Sectioning>,
        title: Vec<Inline>,
        blocks: &mut Vec<Block>,
    ) -> R<()> {
        let mut attr = Attr::default();
        if section.is_none_or(|section| section.star) {
            attr.classes.push("unnumbered".into());
        }
        let number = section.and_then(|section| self.sections.count(section));
        self.skip_blank();
        if self
            .peek_raw()
            .is_some_and(|tok| self.is_word(tok, "label"))
        {
            self.bump();
            attr.id = self.argument_text()?;
            self.identifiers.register(&attr.id);
            if let Some(number) = number {
                self.section_numbers.push((attr.id.clone(), number));
            }
        }
        if attr.id.is_empty() && self.extensions.contains(Extension::AutoIdentifiers) {
            let exts = self.extensions;
            attr.id = self
                .identifiers
                .unique(&weavon_core::shared::auto_identifier(&title, exts));
        }
        blocks.push(Block::header(level, attr, title));
        Ok(())
    }

    fn next_group_has_no_backslash(&self) -> bool {
        if !self.finished && self.pending.is_empty() && self.skips.is_empty() {
            let mut at = self.position + 1;
            let mut nesting = 1usize;
            while let Some(&tok) = self.tokens.get(at) {
                at += 1;
                match tok.tag() {
                    KindTag::Open => nesting += 1,
                    KindTag::Close => {
                        nesting -= 1;
                        if nesting == 0 {
                            return true;
                        }
                    }
                    KindTag::Word | KindTag::Symbol => return false,
                    KindTag::Verbatim | KindTag::Verb | KindTag::InlineCode
                        if self.tok_text(&tok).as_bytes().contains(&b'\\') =>
                    {
                        return false;
                    }
                    _ => {}
                }
            }
        }
        false
    }

    pub fn write_stream(&self) -> bool {
        self.ahead()
            .nth(1)
            .is_some_and(|tok| tok.tag() != KindTag::TextRun && self.tok_text(tok) == "18")
            && self
                .ahead()
                .nth(2)
                .is_some_and(|tok| tok.kind() == Kind::Open)
    }

    pub fn inline(&mut self, out: &mut Inlines, until: Until) -> R<()> {
        let Some(start) = self.source_start() else {
            return self.inline_untracked(out, until);
        };
        let before = out.0.len();
        self.inline_untracked(out, until)?;
        if out.0.len() == before + 1
            && let Some(inline) = out.0.last()
            && !matches!(inline, Inline::Str(_) | Inline::Space | Inline::SoftBreak)
        {
            let kind = weavon_core::NodeKind::of_inline(inline);
            self.record_span(kind, start);
        }
        Ok(())
    }

    #[inline]
    fn inline_word(
        &mut self,
        tok: Tok,
        source: &str,
        name: &str,
        out: &mut Inlines,
        until: Until,
    ) -> R<()> {
        if matches!(until, Until::Argument | Until::Bracket) && self.fast_is_latex_block_only(name)
        {
            return Err(self.block_in_argument());
        }
        if self.fast_is_active_definition(name) {
            self.commit_body();
        }
        self.check_argument(name, 1)?;
        let depth = self.next_depth();
        if !self.finished
            && self.pending.is_empty()
            && self.skips.is_empty()
            && self.recorders.is_empty()
            && self.spans.is_none()
        {
            self.last_origin = None;
            self.position += 1;
            self.expansion_call = None;
            self.bumps += 1;
        } else {
            self.bump();
        }
        if name == "end" {
            return Err(self.error_at(&tok, "unexpected \\end"));
        }
        if name == "begin"
            && matches!(until, Until::Close | Until::Argument | Until::Bracket)
            && self
                .environment_name_ahead_of_argument()
                .is_none_or(|environment| !(self.cold.is_inline_environment)(&environment))
        {
            return Err(self.error_at(&tok, "unexpected \\begin"));
        }
        self.skip_overlay(true);
        if self.fast_is_active_definition(name) {
            let origin = self.tok_origin(&tok);
            (self.cold.definition)(self, name, origin)?;
        } else {
            self.nested(|parser| {
                if !known_words::is_maybe_known_word_for(name.as_bytes(), parser.native_features) {
                    return parser.unknown_inline(source, out);
                }
                match name {
                    "emph" | "textit" | "textsl" | "textbf" => {
                        if parser
                            .peek_raw()
                            .is_some_and(|t| t.kind() == Kind::Other('*'))
                        {
                            parser.bump();
                            parser.skip_word_spaces();
                        }
                        parser.require_text_argument()?;
                        let mut content = parser.argument_inlines_buf()?;
                        let wrap: fn(Vec<Inline>) -> Inline = if name == "textbf" {
                            Inline::Strong
                        } else {
                            Inline::Emph
                        };
                        push_extracting_spaces_from(out, &mut content, wrap);
                        parser.recycle_inlines(content);
                        Ok(())
                    }
                    "texttt" => {
                        if parser
                            .peek_raw()
                            .is_some_and(|t| t.kind() == Kind::Other('*'))
                        {
                            parser.bump();
                            parser.skip_word_spaces();
                        }
                        parser.require_text_argument()?;
                        parser.code_text += 1;
                        let content = parser.argument_inlines_buf();
                        parser.code_text -= 1;
                        let mut content = content?;
                        code_inlines_into(&mut content.0, out);
                        parser.recycle_inlines(content);
                        Ok(())
                    }
                    "url"
                        if parser.peek_raw().is_some_and(|t| t.kind() == Kind::Open)
                            && parser.next_group_has_no_backslash() =>
                    {
                        let url = parser.argument_text()?;
                        let url = unescape_owned(url);
                        out.push(Inline::link(
                            Attr::new("", vec!["uri".into()], vec![]),
                            vec![Inline::Str(url.clone())],
                            weavon_ast::Target::new(url, ""),
                        ));
                        Ok(())
                    }
                    "href"
                        if parser.peek_raw().is_some_and(|t| t.kind() == Kind::Open)
                            && parser.next_group_has_no_backslash() =>
                    {
                        let url = parser.argument_text()?;
                        let url = unescape_owned(url);
                        parser.require_link_text()?;
                        let text = parser.argument_inlines_untrimmed()?;
                        out.push(Inline::link(
                            Attr::default(),
                            text,
                            weavon_ast::Target::new(url, ""),
                        ));
                        Ok(())
                    }
                    "textless" | "textgreater" | "textbackslash" | "textasciitilde"
                    | "textquotesingle" | "textasciigrave" => {
                        if parser
                            .peek_raw()
                            .is_some_and(|t| t.kind() == Kind::Other('*'))
                        {
                            parser.bump();
                            parser.skip_word_spaces();
                        }
                        if let Some(text) = letter_symbol(name) {
                            parser.skip_word_spaces();
                            out.push_str(text);
                        }
                        Ok(())
                    }
                    _ => (parser.cold.command)(parser, name, source, depth, out, until),
                }
            })?;
        }
        Ok(())
    }

    fn inline_untracked(&mut self, out: &mut Inlines, until: Until) -> R<()> {
        if self.field.is_some()
            && let Some(name) = (self.cold.field_definition_name)(self)
        {
            self.start_record();
            let result = (self.cold.consume_field_definition)(self, &name);
            let raw = self.stop_record();
            result?;
            out.push(Inline::raw_inline(Format::new("latex"), raw));
            return Ok(());
        }
        if let Some(&tok) = self.peek_raw() {
            if tok.kind() == Kind::Word {
                let source = self.tok_text_cow(&tok);
                let name = source.strip_prefix('\\').unwrap_or(&source);
                return self.inline_word(tok, &source, name, out, until);
            }
            if let Kind::Param(n @ 1..) = tok.kind() {
                if self.field.is_some() {
                    return Err(self.error_at(&tok, "unexpected macro parameter"));
                }
                if self.group_level > 0 {
                    return Err(self.error_at(&tok, &format!("unexpected #{n}")));
                }
                return Err(self.unexpected());
            }
        }
        let Some(tok) = self.bump() else {
            return Ok(());
        };
        match tok.kind() {
            Kind::Letters => out.push_str(self.tok_text(&tok)),
            Kind::Space => out.push(Inline::Space),
            Kind::Newline | Kind::Par => out.push(Inline::SoftBreak),
            Kind::Comment | Kind::Close => {}
            Kind::Tilde => out.push_str(NBSP),
            Kind::Open => {
                let mut inner_buf = if self.whole_group_after(0) {
                    self.group(Self::argument_inlines_buf)?
                } else {
                    self.group(|parser| {
                        parser.inlines(if until == Until::Argument {
                            Until::Argument
                        } else {
                            Until::Close
                        })
                    })?
                };
                if let Err(err) = self.close_group() {
                    self.recycle_inlines(inner_buf);
                    return Err(err);
                }
                if !inner_buf.0.is_empty() {
                    match self.field {
                        Some(FieldOptions {
                            keep_brace_spans: false,
                        }) => {
                            out.append_from(&mut inner_buf);
                            self.recycle_inlines(inner_buf);
                        }
                        Some(FieldOptions {
                            keep_brace_spans: true,
                        }) => {
                            let mut attr = Attr::default();
                            if inner_buf.0.iter().any(|inline| matches!(inline, Inline::Str(text)
                                if text.split([' ', '-']).any(|word| word.starts_with(char::is_lowercase))))
                            {
                                attr.classes.push("nocase".into());
                            }
                            let inner = self.finish_inlines(inner_buf);
                            out.push(Inline::span(attr, inner));
                        }
                        None => {
                            let inner = self.finish_inlines(inner_buf);
                            out.push(Inline::span(Attr::default(), inner));
                        }
                    }
                } else {
                    self.recycle_inlines(inner_buf);
                    if self.tok_text(&tok).starts_with("\\begingroup") {
                        self.star();
                        (self.cold.raw_inline_suffix)(self, false)?;
                    }
                }
            }
            Kind::Dollar => self.dollar_math(out)?,
            Kind::Tab => {
                if self.field.is_none() {
                    let (line, column) = self.tok_position(&tok);
                    self.context.report(LogMessage::ParsingUnescaped(
                        "&".into(),
                        SourcePos::new(self.source_name.as_str(), line, column),
                    ));
                }
                out.push_char('&');
            }
            Kind::Param(_) if self.field.is_some() && tok.span.len() > 1 => {
                return Err(self.error_at(&tok, "unexpected macro parameter"));
            }
            Kind::Param(_) => {
                if self.field.is_none() {
                    let (line, column) = self.tok_position(&tok);
                    self.context.report(LogMessage::ParsingUnescaped(
                        "#".into(),
                        SourcePos::new(self.source_name.as_str(), line, column),
                    ));
                }
                out.push_char('#');
            }
            Kind::Sup => out.push_char('^'),
            Kind::Sub => out.push_char('_'),
            Kind::Other(c) => self.punctuation(c, out, until)?,
            Kind::Symbol('!' | ':' | ';') => {
                let source = self.tok_text_cow(&tok);
                self.unknown_inline(&source, out)?;
            }
            Kind::Symbol(c) => self.symbol(c, out)?,
            Kind::Verb { .. } => {
                let body = Text::new(self.verb_body(&tok));
                out.push(Inline::code(Attr::default(), body));
            }
            Kind::InlineCode(idx) => {
                let (language, text) = self.pool.inline_code(self.input, idx);
                out.push(Inline::code(
                    Attr::new("", language.map(Text::new).into_iter().collect(), vec![]),
                    Text::new(text),
                ));
            }
            Kind::Verbatim => {
                let body = Text::new(self.tok_text(&tok));
                out.push(Inline::code(Attr::default(), body));
            }
            Kind::Word => {}
        }
        Ok(())
    }

    fn block_in_argument(&mut self) -> Stop {
        self.bump();
        self.skip_word_spaces();
        if self.peek_raw().is_some_and(|tok| tok.kind() == Kind::Open) {
            let mut depth = self.depth;
            for tok in self.scan() {
                match tok.kind() {
                    Kind::Open => {
                        depth += 1;
                        if depth > self.max_depth {
                            return Stop::TooDeep;
                        }
                    }
                    Kind::Close => {
                        depth -= 1;
                        if depth == self.depth {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.unexpected_word()
    }

    #[inline]
    fn punctuation(&mut self, c: char, out: &mut Inlines, until: Until) -> R<()> {
        if self.code_text > 0 {
            out.push_char(c);
            return Ok(());
        }
        let next_is = |parser: &Self, wanted: char| {
            parser
                .peek_raw()
                .is_some_and(|tok| tok.kind() == Kind::Other(wanted))
        };
        match c {
            '-' if next_is(self, '-') => {
                self.bump();
                if next_is(self, '-') {
                    self.bump();
                    out.push_str("\u{2014}");
                } else {
                    out.push_str("\u{2013}");
                }
            }
            '`' if self.extensions.contains(Extension::Smart) => {
                let kind = if next_is(self, '`') {
                    self.bump();
                    QuoteType::DoubleQuote
                } else {
                    QuoteType::SingleQuote
                };
                let mut inner = self.nested(|parser| parser.inlines(Until::Quote(kind)))?;
                if next_is(self, '\'') {
                    self.bump();
                    if kind == QuoteType::DoubleQuote {
                        self.bump();
                    }
                    let exact = self.finish_inlines(inner);
                    out.push(Inline::Quoted(kind, exact));
                } else {
                    out.push_str(if kind == QuoteType::DoubleQuote {
                        "\u{201c}"
                    } else {
                        "\u{2018}"
                    });
                    out.append_from(&mut inner);
                    self.recycle_inlines(inner);
                }
            }
            '\'' if next_is(self, '\'') && !matches!(until, Until::Quote(_)) => {
                self.bump();
                out.push_str("\u{201d}");
            }
            '\'' => out.push_str("\u{2019}"),
            c => out.push_char(c),
        }
        Ok(())
    }

    fn symbol(&mut self, c: char, out: &mut Inlines) -> R<()> {
        if !matches!(c, ' ' | '\n' | '\t') {
            self.skip_overlay(false);
        }
        match c {
            '%' | '&' | '$' | '#' | '_' | '{' | '}' => out.push_char(c),
            ',' => out.push_str("\u{2006}"),
            '-' => out.push_str("\u{ad}"),
            ' ' | '\n' | '\t' => {
                out.push_str(NBSP);
                while self
                    .peek_raw()
                    .is_some_and(|tok| matches!(tok.kind(), Kind::Space | Kind::Newline))
                {
                    self.bump();
                }
                self.skip_overlay(false);
            }
            '\\' => {
                self.skip_spaces();
                if self.peek_raw().is_some_and(|tok| {
                    tok.kind() == Kind::Par
                        && self.tok_text(tok).bytes().filter(|&b| b == b'\n').count() > 1
                }) {
                    self.bump();
                    self.skip_spaces();
                } else {
                    self.bracket_tokens();
                }
                out.push(Inline::LineBreak);
            }
            '(' => {
                let text = self.math_until(|kind| kind == Kind::Symbol(')'))?;
                out.push(Inline::Math(MathType::InlineMath, text));
            }
            '[' => {
                let text = self.math_until(|kind| kind == Kind::Symbol(']'))?;
                out.push(Inline::Math(MathType::DisplayMath, text));
            }
            '^' | '~'
                if self.code_text > 0
                    && self.peek_raw().is_some_and(|tok| tok.kind() == Kind::Close) =>
            {
                out.push_char(c);
            }
            '\'' | '`' | '^' | '"' | '~' | '=' | '.' => self.accent(c, out)?,
            _ => {}
        }
        Ok(())
    }

    fn dollar_math(&mut self, out: &mut Inlines) -> R<()> {
        if self
            .peek_raw()
            .is_some_and(|tok| tok.kind() == Kind::Dollar)
        {
            if self.field.is_none()
                && self.macros.is_empty()
                && !self.scan().skip(1).any(|tok| tok.kind() == Kind::Dollar)
            {
                self.bump();
                out.push(Inline::Math(MathType::InlineMath, Text::default()));
                return Ok(());
            }
            self.bump();
            let text = self.math_until(|kind| kind == Kind::Dollar)?;
            if !self
                .peek_raw()
                .is_some_and(|tok| tok.kind() == Kind::Dollar)
            {
                return Err(self.unexpected());
            }
            self.bump();
            out.push(Inline::Math(MathType::DisplayMath, text));
        } else {
            let text = self.math_until(|kind| kind == Kind::Dollar)?;
            out.push(Inline::Math(MathType::InlineMath, text));
        }
        Ok(())
    }

    /// The source text up to a closing token, which it consumes.
    fn math_until(&mut self, closes: impl Fn(Kind) -> bool) -> R<Text> {
        let previous = self.math_mode.replace(true);
        let result = self.math_tokens_until(closes);
        self.math_mode = previous;
        result
    }

    fn math_tokens_until(&mut self, closes: impl Fn(Kind) -> bool) -> R<Text> {
        let mut text = Text::default();
        let mut previous_word = false;
        let mut escaped_space_end = 0;
        let mut groups = 0usize;
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.expand()?;
            let Some(tok) = self.bump() else {
                if self.field.is_some() {
                    return Err(self.unexpected());
                }
                self.ends_inside("unexpected end of input")?;
                break;
            };
            if groups == 0 && closes(tok.kind()) {
                break;
            }
            match tok.kind() {
                Kind::Open => groups += 1,
                Kind::Close => groups = groups.saturating_sub(1),
                _ => {}
            }
            if previous_word && tok.kind() == Kind::Letters {
                text.push(' ');
            }
            previous_word = tok.depth > 0 && tok.kind() == Kind::Word;
            text.push_str(self.tok_text(&tok));
            if matches!(tok.kind(), Kind::Symbol(' ' | '\n' | '\t')) {
                escaped_space_end = text.len();
            }
        }
        text.truncate(text.trim_end().len().max(escaped_space_end));
        Ok(weavon_ast::Text::new(text.trim_start()))
    }

    pub fn accent(&mut self, accent: char, out: &mut Inlines) -> R<()> {
        self.commit_body();
        let combining = match accent {
            '\'' => '\u{301}',
            '`' => '\u{300}',
            '^' => '\u{302}',
            '"' => '\u{308}',
            '~' => '\u{303}',
            '=' => '\u{304}',
            '.' => '\u{307}',
            'c' => '\u{327}',
            'v' => '\u{30c}',
            'u' => '\u{306}',
            'H' => '\u{30b}',
            'r' => '\u{30a}',
            'k' => '\u{328}',
            'd' => '\u{323}',
            't' => '\u{361}',
            _ => '\u{331}',
        };
        self.skip_spaces();
        self.expand()?;
        let grouped = self.peek_raw().is_some_and(|tok| tok.kind() == Kind::Open);
        let tokens = self.argument_tokens().unwrap_or_default();
        let tokens = (self.cold.expand_tokens)(self, tokens)?;
        let ends = match_groups(&tokens);
        let mut from = 0;
        let mut to = tokens.len();
        while to > from && ends.get(&from) == Some(&(to - 1)) {
            from += 1;
            to -= 1;
        }
        let tokens: Vec<_> = tokens.into_iter().skip(from).take(to - from).collect();
        if grouped
            && tokens.first().is_some_and(|tok| tok.kind() == Kind::Space)
            && !tokens
                .iter()
                .all(|tok| matches!(tok.kind(), Kind::Space | Kind::Newline | Kind::Comment))
        {
            out.append(Inlines(self.inlines_of(tokens)?));
            return Ok(());
        }
        let markup = |tok: &Tok| {
            matches!(
                tok.kind(),
                Kind::Word | Kind::Symbol(_) | Kind::Open | Kind::Tilde
            )
        };
        if grouped && tokens.len() > 1 && tokens.iter().any(markup) {
            // The argument is read as inlines, and the accent
            // goes on the first character of a leading `Str` only.
            let mut inlines = self.inlines_of(tokens)?;
            if let Some(Inline::Str(text)) = inlines.first_mut() {
                let mut chars = text.chars();
                if let Some(base) = chars.next() {
                    let mut combined = Text::default();
                    combined.push(base);
                    combined.push(combining);
                    let mut accented = Text::new(nfc(&combined));
                    accented.push_str(chars.as_str());
                    *text = accented;
                }
            }
            out.append(Inlines(inlines));
            return Ok(());
        }
        let text = match tokens.as_slice() {
            [tok] if tok.kind() == Kind::Word => {
                let word = self.tok_word_cow(tok).unwrap_or_default();
                if !grouped {
                    self.skip_word_spaces();
                }
                letter_symbol(&word).map_or_else(|| self.tokens_text(&tokens), Text::from)
            }
            _ => self.tokens_text(&tokens),
        };
        let mut chars = text.chars();
        let Some(base) = chars
            .next()
            .filter(|_| !(grouped && text.trim().is_empty()))
        else {
            // Pandoc gives the character of a symbol accent, and the
            // combining mark of the other accents.
            if grouped || self.field.is_some() {
                match accent {
                    '~' | '\'' | '`' | '^' => out.push_char(accent),
                    _ => out.push_char(combining),
                }
            }
            return Ok(());
        };
        out.push_str(&nfc(&format!("{base}{combining}")));
        out.push_str(chars.as_str());
        Ok(())
    }
}

#[inline(always)]
fn is_plain_other_payload(
    p: u32,
    tokens: &[Tok],
    pos: usize,
    is_bracket: bool,
    is_quote: bool,
    code_text: bool,
) -> bool {
    if (is_bracket && p == u32::from(b']')) || (is_quote && p == u32::from(b'\'')) {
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
fn coalesce_plain_text(
    tokens: &[Tok],
    mut pos: usize,
    mut end_byte: usize,
    is_bracket: bool,
    is_quote: bool,
    code_text: bool,
) -> (usize, usize) {
    while let Some(&next) = tokens.get(pos) {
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
                    is_bracket,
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

#[derive(Clone, Copy)]
enum FastListStep {
    Continue,
    Break,
    Fallback,
}

fn try_fast_inline_cmd(
    w: &[u8],
    tokens: &[Tok],
    input: &str,
    arg_start: usize,
    code_text: bool,
    can_fast_label: bool,
    out: &mut Inlines,
) -> Option<(usize, usize, u8)> {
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
                return Some((close_pos + 1, inner_extra, 5));
            }
            push_extracting_spaces_from(out, &mut inner, wrap);
            let last_kind = match out.0.last() {
                None => 0,
                Some(Inline::Str(s)) if !s.is_empty() => 1,
                Some(Inline::Space) => 2,
                Some(Inline::SoftBreak) => 3,
                Some(Inline::LineBreak) => 4,
                Some(_) => 5,
            };
            Some((close_pos + 1, inner_extra, last_kind))
        }
        b"texttt" => {
            let (close_pos, inner_extra, text_slice) =
                scan_plain_code_group(tokens, input, arg_start)?;
            let last_kind = if !text_slice.is_empty() {
                out.0
                    .push(Inline::code(Attr::default(), Text::new(text_slice)));
                5
            } else {
                match out.0.last() {
                    None => 0,
                    Some(Inline::Str(s)) if !s.is_empty() => 1,
                    Some(Inline::Space) => 2,
                    Some(Inline::SoftBreak) => 3,
                    Some(Inline::LineBreak) => 4,
                    Some(_) => 5,
                }
            };
            Some((close_pos + 1, inner_extra, last_kind))
        }
        b"url" => {
            let (close_pos, inner_extra, url_slice) = scan_plain_url_arg(tokens, input, arg_start)?;
            let url = Text::new(url_slice);
            out.0.push(Inline::link(
                Attr::new("", vec!["uri".into()], vec![]),
                vec![Inline::Str(url.clone())],
                weavon_ast::Target::new(url, ""),
            ));
            Some((close_pos + 1, inner_extra, 5))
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
                weavon_ast::Target::new(Text::new(url_slice), ""),
            ));
            Some((text_close + 1, url_extra + text_extra, 5))
        }
        b"label" if can_fast_label => {
            let (close_pos, inner_extra, label_slice) =
                scan_plain_arg_text(tokens, input, arg_start)?;
            let label = Text::new(label_slice);
            out.0.push(Inline::span(
                Attr::new(label.clone(), vec![], vec![("label".into(), label)]),
                vec![],
            ));
            Some((close_pos + 1, inner_extra, 5))
        }
        _ => None,
    }
}

#[inline]
fn scan_plain_group_inlines(
    tokens: &[Tok],
    input: &str,
    start_pos: usize,
    code_text: bool,
) -> Option<(usize, usize, Inlines)> {
    // Common case: single TextRun inside `{...}`, e.g. `\emph{lower tank}` or `\href{...}{operating limits}`.
    if let Some(&first) = tokens.get(start_pos)
        && first.tag() == KindTag::TextRun
        && first.span.is_source()
        && tokens
            .get(start_pos + 1)
            .is_some_and(|close| close.tag() == KindTag::Close && close.span.len() == 1)
    {
        let start_byte = first.span.byte_start();
        let run = &input[start_byte..start_byte + first.span.len()];
        let words = first.raw_payload() as usize;
        let mut vec = Vec::with_capacity(words * 2 - 1);
        let run_bytes = run.as_bytes();
        let mut w_start = 0usize;
        for (idx, &b) in run_bytes.iter().enumerate() {
            if b == b' ' {
                if !vec.is_empty() {
                    vec.push(Inline::Space);
                }
                vec.push(Inline::Str(Text::new(&run[w_start..idx])));
                w_start = idx + 1;
            }
        }
        if !vec.is_empty() {
            vec.push(Inline::Space);
        }
        vec.push(Inline::Str(Text::new(&run[w_start..])));
        return Some((start_pos + 1, words * 2 - 2, Inlines(vec)));
    }
    let mut pos = start_pos;
    let mut extra_bumps = 0usize;
    let mut inner = Inlines(Vec::with_capacity(4));
    let mut last_kind: u8 = 0;
    while let Some(&tok) = tokens.get(pos) {
        match tok.tag() {
            KindTag::Close if tok.span.len() == 1 => {
                return Some((pos, extra_bumps, inner));
            }
            KindTag::Space => {
                pos += 1;
                if last_kind != 2 && last_kind != 3 {
                    inner.0.push(Inline::Space);
                    last_kind = 2;
                }
            }
            KindTag::Newline => {
                pos += 1;
                if last_kind == 2 {
                    if let Some(last) = inner.0.last_mut() {
                        *last = Inline::SoftBreak;
                    }
                    last_kind = 3;
                } else if last_kind != 3 {
                    inner.0.push(Inline::SoftBreak);
                    last_kind = 3;
                }
            }
            KindTag::Comment => {
                pos += 1;
            }
            KindTag::Tilde => {
                pos += 1;
                if last_kind == 1 {
                    if let Some(Inline::Str(last)) = inner.0.last_mut() {
                        last.push_str(NBSP);
                    }
                } else {
                    inner.0.push(Inline::Str(Text::new(NBSP)));
                    last_kind = 1;
                }
            }
            KindTag::TextRun if tok.span.is_source() => {
                let start_byte = tok.span.byte_start();
                let end_byte = start_byte + tok.span.len();
                let run = &input[start_byte..end_byte];
                let words = tok.raw_payload() as usize;
                extra_bumps += words * 2 - 2;
                inner.0.reserve(words * 2);
                let mut iter = run.split(' ');
                if let Some(first) = iter.next() {
                    if last_kind == 1 {
                        if let Some(Inline::Str(last)) = inner.0.last_mut() {
                            last.push_str(first);
                        }
                    } else {
                        inner.0.push(Inline::Str(Text::new(first)));
                    }
                    for word in iter {
                        inner.0.push(Inline::Space);
                        inner.0.push(Inline::Str(Text::new(word)));
                    }
                    last_kind = 1;
                }
                pos += 1;
            }
            KindTag::Letters if tok.span.is_source() => {
                let start_byte = tok.span.byte_start();
                let (next_pos, end_byte) = coalesce_plain_text(
                    tokens,
                    pos + 1,
                    start_byte + tok.span.len(),
                    false,
                    false,
                    code_text,
                );
                pos = next_pos;
                let slice = &input[start_byte..end_byte];
                if last_kind == 1 {
                    if let Some(Inline::Str(last)) = inner.0.last_mut() {
                        last.push_str(slice);
                    }
                } else {
                    inner.0.push(Inline::Str(Text::new(slice)));
                    last_kind = 1;
                }
            }
            KindTag::Other
                if tok.span.is_source()
                    && is_plain_other_payload(
                        tok.raw_payload(),
                        tokens,
                        pos,
                        false,
                        false,
                        code_text,
                    ) =>
            {
                let start_byte = tok.span.byte_start();
                let (next_pos, end_byte) = coalesce_plain_text(
                    tokens,
                    pos + 1,
                    start_byte + tok.span.len(),
                    false,
                    false,
                    code_text,
                );
                pos = next_pos;
                let slice = &input[start_byte..end_byte];
                if last_kind == 1 {
                    if let Some(Inline::Str(last)) = inner.0.last_mut() {
                        last.push_str(slice);
                    }
                } else {
                    inner.0.push(Inline::Str(Text::new(slice)));
                    last_kind = 1;
                }
            }
            _ => return None,
        }
    }
    None
}

#[inline]
fn scan_plain_code_group<'a>(
    tokens: &[Tok],
    input: &'a str,
    start_pos: usize,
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
    while let Some(&tok) = tokens.get(pos) {
        if tok.tag() == KindTag::Close && tok.span.len() == 1 {
            return Some((pos, extra_bumps, &input[start_byte..expected_byte]));
        }
        if !tok.span.is_source() || tok.span.byte_start() != expected_byte {
            return None;
        }
        match tok.tag() {
            KindTag::Letters | KindTag::Other => {}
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

#[inline]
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
        let url_slice = &input[s..s + tok.span.len()];
        for &b in url_slice.as_bytes() {
            if b == b'\\' {
                return None;
            }
        }
        return Some((start_pos + 1, 0, url_slice));
    }
    scan_plain_arg_text(tokens, input, start_pos)
}

#[inline]
fn scan_plain_arg_text<'a>(
    tokens: &[Tok],
    input: &'a str,
    start_pos: usize,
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
    while let Some(&tok) = tokens.get(pos) {
        if tok.tag() == KindTag::Close && tok.span.len() == 1 {
            return Some((pos, extra_bumps, &input[start_byte..expected_byte]));
        }
        if !tok.span.is_source() || tok.span.byte_start() != expected_byte {
            return None;
        }
        match tok.tag() {
            KindTag::Letters
            | KindTag::Other
            | KindTag::Space
            | KindTag::Newline
            | KindTag::Tilde
            | KindTag::Sup
            | KindTag::Sub
            | KindTag::Tab => {}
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

/// Moves the spaces at the ends of `content` out of the element, as the
/// `extractSpaces` rule of Pandoc does for `\emph{ x }`, leaving `content`
/// empty with capacity intact for scratch reuse.
pub fn push_extracting_spaces_from(
    out: &mut Inlines,
    content: &mut Inlines,
    wrap: impl FnOnce(Vec<Inline>) -> Inline,
) {
    let is_space = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
    let has_lead = content.0.first().is_some_and(is_space);
    let lead = if has_lead {
        Some(content.0[0].clone())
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

pub fn letter_symbol(name: &str) -> Option<&'static str> {
    let bytes = name.as_bytes();
    let &b0 = bytes.first()?;
    if b0 == b't' && bytes.len() < 8 {
        return None;
    }
    if !matches!(
        b0,
        b'a' | b'A'
            | b'b'
            | b'c'
            | b'd'
            | b'e'
            | b'f'
            | b'g'
            | b'h'
            | b'i'
            | b'j'
            | b'l'
            | b'L'
            | b'o'
            | b'O'
            | b'p'
            | b'P'
            | b's'
            | b'S'
            | b't'
    ) {
        return None;
    }
    Some(match name {
        "ss" => "\u{df}",
        "o" => "\u{f8}",
        "O" => "\u{d8}",
        "ae" => "\u{e6}",
        "AE" => "\u{c6}",
        "oe" => "\u{153}",
        "OE" => "\u{152}",
        "aa" => "\u{e5}",
        "AA" => "\u{c5}",
        "l" => "\u{142}",
        "L" => "\u{141}",
        "i" => "\u{131}",
        "j" => "\u{237}",
        "textbackslash" => "\\",
        "copyright" | "textcopyright" => "\u{a9}",
        "textregistered" => "®",
        "textdegree" => "°",
        "textasciitilde" => "~",
        "textasciicircum" => "^",
        "textless" => "<",
        "textgreater" => ">",
        "textquoteleft" => "‘",
        "textquoteright" => "’",
        "textquotedblleft" => "“",
        "textquotedblright" => "”",
        "guillemotleft" => "«",
        "guillemotright" => "»",
        "S" => "§",
        "P" => "¶",
        "pounds" => "£",
        "euro" => "€",
        "hyp" => "-",
        "bshyp" => "\\\u{00ad}",
        "fshyp" => "/\u{00ad}",
        "dothyp" => ".\u{00ad}",
        "colonhyp" => ":\u{00ad}",
        "textbullet" => "•",
        "slash" => "/",
        "sep" => ",",
        _ => return None,
    })
}

fn overlay_may_follow(tokens: &[Tok], pos: usize) -> bool {
    let after_word = match tokens.get(pos).map(Tok::tag) {
        Some(KindTag::Word) => true,
        Some(KindTag::Symbol) => false,
        _ => return false,
    };
    tokens[pos + 1..]
        .iter()
        .find(|tok| !(after_word && tok.tag() == KindTag::Space))
        .is_some_and(|tok| tok.tag() == KindTag::Other && tok.raw_payload() == u32::from(b'<'))
}
