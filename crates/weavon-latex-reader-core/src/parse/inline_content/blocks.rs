use super::*;
use weavon_core::shared::text_from;

impl<'a, 'c> Parser<'a, 'c> {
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
                let tokens = self.scan_window();
                while let Some(&tok) = tokens.get(pos) {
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
            let peeked = self.peek_tag();
            self.block_start = false;
            let Some(tag) = peeked? else {
                break;
            };
            self.round(&mut rounds)?;
            if tag == KindTag::Word {
                match self.block_word(blocks, end)? {
                    LoopStep::Break => break,
                    LoopStep::Continue | LoopStep::Fallback => continue,
                }
            }
            match tag {
                KindTag::Par
                    if self
                        .peek_raw()
                        .is_some_and(|tok| self.tok_text(tok) == "\\par") =>
                {
                    self.bump();
                    self.star();
                    self.skip_options()?;
                }
                KindTag::Par | KindTag::Space | KindTag::Newline | KindTag::Comment => {
                    self.bump();
                }
                // Pandoc reads a group word such as `\bgroup` at the start of
                // a block as a command, and not as a group.
                KindTag::Open | KindTag::Close
                    if !self.native_features
                        && (tag == KindTag::Open || end != End::Close)
                        && self.peek_raw().is_some_and(Tok::is_group_word) =>
                {
                    if !(self.cold.raw_block_command)(self, blocks)? {
                        self.paragraph(blocks)?;
                    }
                }
                KindTag::Close => match end {
                    End::Close => break,
                    // LaTeX goes on after a `}` that closes no group.
                    _ if self.native_features => {
                        self.bump();
                    }
                    End::Environment(name) | End::Item(name) => {
                        let message = format!("unexpected }}\nexpecting \\end{{{name}}}");
                        return Err(self
                            .peek_raw()
                            .map_or(Stop::Unexpected(Text::default()), |tok| {
                                self.error_at(tok, &message)
                            }));
                    }
                    _ if self.depth == self.top_depth
                        && !self.peek_raw().is_some_and(Tok::is_group_word) =>
                    {
                        return Err(self.unexpected());
                    }
                    _ => {
                        self.bump();
                    }
                },
                KindTag::Open if self.unclosed_group_word_ahead() => {
                    self.bump();
                }
                KindTag::Open if (self.cold.group_holds_block)(self) => {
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

    #[inline(always)]
    fn block_word(&mut self, blocks: &mut Vec<Block>, end: End) -> R<LoopStep> {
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
            if matches!(end, End::Environment(n) | End::Item(n) if Some(n) == ahead.as_deref()) {
                return Ok(LoopStep::Break);
            }
            if self.native_features {
                // In native mode, `\end` closes each open group, and
                // `\end{document}` each open environment. Other `\end`
                // commands that close no environment are skipped.
                if end == End::Close || end != End::Input && ahead.as_deref() == Some("document") {
                    return Ok(LoopStep::Break);
                }
                self.bump();
                self.skip_argument_tokens();
                return Ok(LoopStep::Continue);
            }
            return Err(self.stray_end(end));
        }
        if word == "item" {
            if matches!(end, End::Item(_)) {
                return Ok(LoopStep::Break);
            }
            if self.in_list && !self.native_features {
                return Err(self.unexpected());
            }
        }
        if word == "begin" {
            self.begin_block_environment(blocks, end)?;
            return Ok(LoopStep::Continue);
        }
        if let Some(unit) = SectionUnit::from_name(&word) {
            if !plain_scans()
                && self.pending.is_empty()
                && self.skips.is_empty()
                && self.recorders.is_empty()
                && self.spans.is_none()
                && !self.finished
                && self.field.is_none()
                && self.flags.is_empty()
                && !self.macros_open
                && self.code_text == 0
                && self
                    .tokens
                    .get(self.position + 1)
                    .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
                && let Some((close_pos, inner_extra, inner)) = plain_scan::scan_plain_group_inlines(
                    &self.tokens,
                    self.input,
                    self.position + 2,
                    false,
                )
            {
                let next_pos = close_pos + 1;
                self.bumps += (next_pos - self.position) + inner_extra;
                self.position = next_pos;
                self.expansion_call = None;
                self.heading_fast(
                    unit.header_level() + self.level_offset,
                    Some(Sectioning { unit, star: false }),
                    inner.0,
                    blocks,
                )?;
                return Ok(LoopStep::Continue);
            }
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
            return Ok(LoopStep::Continue);
        }
        if !plain_scans()
            && word == "def"
            && self.extensions.contains(Extension::LatexMacros)
            && !self.global
            && self.pending.is_empty()
            && self.skips.is_empty()
            && self.recorders.is_empty()
            && self.spans.is_none()
            && !self.finished
            && self.field.is_none()
            && matches!(self.fast_def()?, LoopStep::Continue)
        {
            return Ok(LoopStep::Continue);
        }
        if !plain_scans()
            && !self.raw_tex()
            && !self.in_preamble
            && !self.context.records_info()
            && self.flags.is_empty()
            && self.toggles.is_empty()
            && self.pending.is_empty()
            && self.skips.is_empty()
            && self.recorders.is_empty()
            && self.spans.is_none()
            && self.field.is_none()
            && !self.finished
            && self.copies == 0
            && !known_words::is_maybe_known_word_for(word.as_bytes(), self.native_features)
            && let Some(consumed_block) = self.try_fast_unknown_block_command()?
        {
            if !consumed_block {
                self.paragraph(blocks)?;
            }
            return Ok(LoopStep::Continue);
        }
        if !weavon_ast::is_name!(
            &*word,
            "emph" | "textbf" | "textit" | "texttt" | "href" | "url" | "cite" | "footnote"
        ) && (self.cold.block_command)(self, &word, blocks)?
        {
            return Ok(LoopStep::Continue);
        }
        self.paragraph(blocks)?;
        Ok(LoopStep::Continue)
    }

    #[inline(never)]
    fn begin_block_environment(&mut self, blocks: &mut Vec<Block>, end: End) -> R<()> {
        let environment = self.environment_name_ahead_cow().unwrap_or_default();
        if environment == "document"
            && (matches!(end, End::Item(_)) || self.copies == self.cell_copies && self.copies > 0)
        {
            return Err(Stop::NestedDocument);
        }
        if matches!(&*environment, "tabular" | "longtable")
            && self.try_fast_table(&environment, blocks)?
        {
            return Ok(());
        }
        let plain_env = !self.raw_tex()
            && !self.environments.contains_key(&environment)
            && !self.theorems.contains(&environment)
            && self.pending.is_empty()
            && self.recorders.is_empty()
            && self.skips.is_empty()
            && self.spans.is_none()
            && !self.finished;
        if plain_env {
            match &*environment {
                "description" if !plain_scans() && !self.in_list => {
                    if self.fast_description(blocks)? {
                        return Ok(());
                    }
                }
                "quote" | "quotation" if !plain_scans() => {
                    if self.fast_quote(&environment, blocks)? {
                        return Ok(());
                    }
                }
                "enumerate" | "itemize" => {
                    if self.fast_list_env(&environment, blocks)? {
                        return Ok(());
                    }
                }
                "Shaded" | "Highlighting" => {
                    self.fast_shaded_env(&environment, blocks)?;
                    return Ok(());
                }
                _ => {}
            }
        }
        if (self.cold.begin_environment)(self, &environment, blocks)? {
            self.paragraph(blocks)?;
        }
        Ok(())
    }

    fn fast_list_env(&mut self, environment: &str, blocks: &mut Vec<Block>) -> R<bool> {
        let saved_pos = self.position;
        let saved_bumps = self.bumps;
        let saved_quotes = self.quote_kinds.len();
        let numbers = self.number_mark();
        let prev_len = blocks.len();
        let res = self.group(|parser| match parser.fast_list(environment, blocks) {
            Ok(handled) => Ok(handled),
            Err(Stop::Unexpected(_)) => {
                blocks.truncate(prev_len);
                parser.position = saved_pos;
                parser.pending.clear();
                parser.pending_origins.clear();
                parser.last_origin = None;
                parser.expansion_call = None;
                parser.truncate_pending_tables(0);
                parser.math_failed = false;
                parser.quote_kinds.truncate(saved_quotes);
                parser.restore_numbers(numbers);
                if parser.native_features {
                    parser.skip_raw_environment(environment, RawEnd::Own)?;
                    return Ok(true);
                }
                if let Some(position) = parser.source_position() {
                    parser.div_rule.failed.insert(position, ());
                }
                Ok(false)
            }
            Err(err) => Err(err),
        });
        match res {
            Ok(true) => Ok(true),
            Ok(false) => {
                blocks.truncate(prev_len);
                self.position = saved_pos;
                self.bumps = saved_bumps;
                self.overlay_end = usize::MAX;
                self.pending.clear();
                self.pending_origins.clear();
                self.last_origin = None;
                self.expansion_call = None;
                self.truncate_pending_tables(0);
                self.quote_kinds.truncate(saved_quotes);
                self.restore_numbers(numbers);
                Ok(false)
            }
            Err(err) => {
                blocks.truncate(prev_len);
                Err(err)
            }
        }
    }

    fn fast_shaded_env(&mut self, environment: &str, blocks: &mut Vec<Block>) -> R<()> {
        let saved_pos = self.position;
        let saved_quotes = self.quote_kinds.len();
        let numbers = self.number_mark();
        let prev_len = blocks.len();
        let res = self.group(|parser| {
            let body_res: R<()> = (|| {
                parser.bump();
                parser.skip_argument_tokens();
                parser.skip_options()?;
                let inner = parser.blocks(End::Environment(environment))?;
                blocks.push(Block::div(
                    Attr::new("", vec![text_from(environment)], vec![]),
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
                    parser.truncate_pending_tables(0);
                    parser.math_failed = false;
                    parser.quote_kinds.truncate(saved_quotes);
                    parser.restore_numbers(numbers);
                    let end = if parser.native_features {
                        RawEnd::Own
                    } else {
                        RawEnd::First
                    };
                    parser.skip_raw_environment(environment, end)
                }
                Err(err) => Err(err),
            }
        });
        if let Err(err) = res {
            blocks.truncate(prev_len);
            return Err(err);
        }
        Ok(())
    }

    #[inline(never)]
    fn fast_quote(&mut self, environment: &str, blocks: &mut Vec<Block>) -> R<bool> {
        let saved_pos = self.position;
        let saved_bumps = self.bumps;
        let saved_quotes = self.quote_kinds.len();
        let numbers = self.number_mark();
        let prev_len = blocks.len();
        let res = self.group(|parser| {
            parser.bump();
            parser.skip_argument_tokens();
            let inner = parser.blocks(End::Environment(environment))?;
            if parser.peek_raw().is_none() {
                parser.ends_inside(&format!(
                    "unexpected end of input\nexpecting \\end{{{environment}}}"
                ))?;
            }
            parser.end_environment();
            blocks.push(Block::BlockQuote(inner));
            Ok(())
        });
        match res {
            Ok(()) => Ok(true),
            Err(Stop::Unexpected(_)) => {
                blocks.truncate(prev_len);
                self.position = saved_pos;
                self.bumps = saved_bumps;
                self.overlay_end = usize::MAX;
                self.pending.clear();
                self.pending_origins.clear();
                self.last_origin = None;
                self.expansion_call = None;
                self.truncate_pending_tables(0);
                self.math_failed = false;
                self.quote_kinds.truncate(saved_quotes);
                self.restore_numbers(numbers);
                Ok(false)
            }
            Err(err) => {
                blocks.truncate(prev_len);
                Err(err)
            }
        }
    }

    #[inline(never)]
    fn try_fast_unknown_block_command(&mut self) -> R<Option<bool>> {
        let tokens = &self.tokens;
        let input = self.input;
        let start_pos = self.position;
        let mut pos = start_pos;
        let mut extra_bumps = 0usize;
        let mut steps = 0usize;
        let mut cmd_count = 0usize;
        loop {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            let Some(&tok) = tokens.get(pos) else {
                return Ok(None);
            };
            if tok.tag() != KindTag::Word || !tok.span.is_source() || tok.frozen {
                return Ok(None);
            }
            let s = tok.span.byte_start();
            let src = input.at(s..s + tok.span.len());
            if !self.word_bytes_cannot_expand(src.as_bytes()) {
                return Ok(None);
            }
            let w = src.strip_prefix('\\').unwrap_or(src);
            let wb = w.as_bytes();
            if known_words::is_maybe_known_word_for(wb, self.native_features)
                || (cmd_count > 0 && wb.starts_with(b"start"))
            {
                return Ok(None);
            }
            let b0 = wb.first().copied().unwrap_or(0);
            pos += 1;
            cmd_count += 1;
            if b0.is_ascii_alphabetic() || b0 == b'@' || b0 >= 0x80 {
                while tokens.get(pos).is_some_and(|t| t.tag() == KindTag::Space) {
                    pos += 1;
                    steps += 1;
                    if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                }
            }
            if !tokens
                .get(pos)
                .is_some_and(|t| t.literal_tag() == KindTag::Open)
            {
                if tokens.get(pos).is_some_and(|t| {
                    t.tag() == KindTag::Other && matches!(t.raw_payload(), 0x2A | 0x3C)
                }) {
                    return Ok(None);
                }
                let Some(after_opts) =
                    raw_fast::raw_options_end(tokens, pos, self.option_source(), &mut extra_bumps)?
                else {
                    return Ok(None);
                };
                pos = after_opts;
                if raw_fast::may_start_raw_dimension(tokens, pos, input, &self.pool) {
                    return Ok(None);
                }
            }
            while let Some(&t) = tokens.get(pos) {
                if t.literal_tag() != KindTag::Open {
                    break;
                }
                pos += 1;
                let mut nesting = 0usize;
                let mut closed = false;
                while let Some(&inner) = tokens.get(pos) {
                    pos += 1;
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
                            extra_bumps += inner.raw_payload() as usize * 2 - 2;
                        }
                        _ => {}
                    }
                }
                if !closed {
                    return Ok(None);
                }
            }
            // Check whether another unknown command joins the raw-block attempt.
            let Some(&next) = tokens.get(pos) else {
                break;
            };
            if next.is_group_word() {
                return Ok(None);
            }
            if next.tag() == KindTag::Word {
                if !next.span.is_source() || next.frozen {
                    return Ok(None);
                }
                let ns = next.span.byte_start();
                let nsrc = input.at(ns..ns + next.span.len());
                if !self.word_bytes_cannot_expand(nsrc.as_bytes()) {
                    return Ok(None);
                }
                let nw = nsrc.strip_prefix('\\').unwrap_or(nsrc);
                if nw == "global" && !self.native_features {
                    return Ok(None);
                }
                if !known_words::is_maybe_known_word_for(nw.as_bytes(), self.native_features)
                    && !nw.starts_with("start")
                {
                    continue;
                }
            }
            break;
        }
        // Check `raw_blocks_end_ahead`: skip spaces, then check terminator.
        let mut look = pos;
        while tokens.get(look).is_some_and(|t| t.tag() == KindTag::Space) {
            look += 1;
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
        }
        let ends_raw_block = match tokens.get(look) {
            None => false,
            Some(tok) if matches!(tok.tag(), KindTag::Par | KindTag::Newline) => true,
            Some(tok) if tok.tag() == KindTag::Word => {
                if !tok.span.is_source() || tok.frozen {
                    return Ok(None);
                }
                let ns = tok.span.byte_start();
                let nsrc = input.at(ns..ns + tok.span.len());
                if !self.word_bytes_cannot_expand(nsrc.as_bytes()) {
                    return Ok(None);
                }
                let nw = nsrc.strip_prefix('\\').unwrap_or(nsrc);
                nw.starts_with("start")
                    || ((self.cold.is_latex_block_only)(nw) && !matches!(nw, "begin" | "end"))
            }
            Some(tok) if tok.tag() == KindTag::Symbol && self.can_expand(tok) => {
                return Ok(None);
            }
            Some(_) => false,
        };
        if ends_raw_block {
            self.bumps += (pos - start_pos) + extra_bumps;
            self.position = pos;
            self.expansion_call = None;
            Ok(Some(true))
        } else {
            Ok(Some(false))
        }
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
                    Some(tok) if tok.tag() != KindTag::Open => self.error_at(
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
        let mut inlines = self.take_inlines_cap(64);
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
        self.overlay_spaces.clear();
        let mut before = after_word;
        for _ in 0..len {
            match self.bump() {
                Some(tok) if before && tok.tag() == KindTag::Space => {
                    let text = self.tok_text_cow(&tok);
                    self.overlay_spaces.push_str(&text);
                }
                _ => before = false,
            }
        }
        self.overlay_end = self.bumps;
        true
    }

    /// A control word may have spaces before the overlay. The overlay holds
    /// only letters, digits, spaces, tabs and the characters `, + - | @ :`,
    /// and is not empty. An overlay of only letters must be the name of one
    /// Beamer mode, such as `handout`.
    pub fn overlay_len(&self, skip: usize, after_word: bool) -> Option<usize> {
        if !self.finished && self.pending.is_empty() && self.skips.is_empty() {
            let mut at = self.position + skip;
            if after_word {
                while self
                    .tokens
                    .get(at)
                    .is_some_and(|tok| tok.tag() == KindTag::Space)
                {
                    at += 1;
                }
            }
            if !self.tokens.get(at).is_some_and(|tok| {
                tok.tag() == KindTag::Other && tok.raw_payload() == u32::from(b'<')
            }) {
                return None;
            }
        }
        const MODES: [&str; 6] = [
            "beamer",
            "second",
            "handout",
            "trans",
            "presentation",
            "article",
        ];
        let mut tokens = self.ahead_from(skip);
        let mut spaces = 0;
        if after_word {
            while tokens.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
                spaces += 1;
            }
        }
        tokens.next_if(|tok| tok.is_other('<'))?;
        let mut inside = 0;
        let mut only_letters = true;
        let mut mode = false;
        for tok in tokens {
            match tok.kind() {
                Kind::Other('>') if inside > 0 && (!only_letters || mode && inside == 1) => {
                    return Some(spaces + inside + 2);
                }
                Kind::Letters if tok.tag() == KindTag::TextRun => {
                    inside += tok.bump_count();
                    only_letters = false;
                }
                Kind::Letters => {
                    let text = self.tok_text(tok);
                    mode = inside == 0 && MODES.contains(&text);
                    inside += 1;
                    only_letters &= text.chars().all(char::is_alphabetic);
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
}
