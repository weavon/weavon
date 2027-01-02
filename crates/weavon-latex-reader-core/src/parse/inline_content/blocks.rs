use super::*;
use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// In tests: the number of blocks that rules returned in a list, which
    /// their callers move.
    pub static RETURNED_BLOCKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs a rule that adds to `blocks`. On an error, `blocks` holds only the
/// blocks from before the rule.
pub fn add_blocks(blocks: &mut Vec<Block>, rule: impl FnOnce(&mut Vec<Block>) -> R<()>) -> R<()> {
    let before = blocks.len();
    let result = rule(blocks);
    if result.is_err() {
        blocks.truncate(before);
    }
    result
}

impl<'a, 'c> Parser<'a, 'c> {
    pub fn blocks(&mut self, end: End) -> R<Vec<Block>> {
        let mut blocks = if matches!(end, End::Input | End::Environment("document")) {
            Vec::with_capacity((self.input_tokens / 64).min(16_384))
        } else {
            Vec::new()
        };
        self.blocks_into(&mut blocks, end)?;
        #[cfg(any(test, feature = "test-hooks"))]
        RETURNED_BLOCKS.set(RETURNED_BLOCKS.get() + blocks.len());
        Ok(blocks)
    }

    /// The blocks up to `end`. On an error, `blocks` holds the blocks before it.
    #[cfg_attr(weavon_dist, optimize(speed))]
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
                    let skipped = pos - self.position;
                    self.bumps += skipped;
                    self.position = pos;
                    self.expansion_call = None;
                    // A space, a line end or a comment is a complete first
                    // element of an environment body.
                    self.mark_body_progress();
                    if skipped >= MAX_FAST_SCAN_TOKENS && self.is_late() {
                        return Err(Stop::Late);
                    }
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
                KindTag::Close => match end {
                    End::Close | End::BlockGroup => break,
                    // LaTeX goes on after a `}` that closes no group; group
                    // words (`\egroup`, `\endgroup`) are skipped when stray.
                    _ if self.native_features
                        || self.peek_raw().is_some_and(Tok::is_group_word) =>
                    {
                        self.bump();
                    }
                    End::Environment(name) | End::Item(name) => {
                        let message =
                            weavon_ast::join_text!("unexpected }\nexpecting \\end{", name, "}");
                        return Err(self
                            .peek_raw()
                            .map_or(Stop::Unexpected(Text::default()), |tok| {
                                self.error_at(tok, &message)
                            }));
                    }
                    _ if self.depth == self.top_depth => {
                        return Err(self.unexpected());
                    }
                    _ => {
                        self.bump();
                    }
                },
                KindTag::Open if self.unclosed_group_word_ahead() => {
                    self.bump();
                }
                KindTag::Open => {
                    let mode = (self.cold.group_mode)(self);
                    if mode == GroupMode::Inline {
                        self.paragraph(blocks)?;
                    } else {
                        let is_group_word = self.bump().is_some_and(|tok| tok.is_group_word());
                        let inner_end = if is_group_word {
                            End::Close
                        } else {
                            End::BlockGroup
                        };
                        add_blocks(blocks, |blocks| self.group_blocks(blocks, inner_end, mode))?;
                    }
                }
                _ => self.paragraph(blocks)?,
            }
        }
        self.finish_span_round(span_round, blocks);
        Ok(())
    }

    fn group_blocks(&mut self, blocks: &mut Vec<Block>, end: End, mode: GroupMode) -> R<()> {
        self.group(|parser| parser.blocks_into(blocks, end))?;
        if end != End::BlockGroup {
            return self.close_group();
        }
        match self.peek_raw() {
            Some(tok) if tok.tag() == KindTag::Close => {
                self.bump();
            }
            Some(_) => {}
            None => {
                let message = if mode == GroupMode::UnclosedNoBlock {
                    "unexpected ()\nexpecting \\end{document}"
                } else {
                    "unexpected end of input\nexpecting \\end{document}"
                };
                self.ends_inside(message)?;
            }
        }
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
        if !(word == "write" && self.write_stream()) {
            self.check_argument(&word, 1)?;
        }
        if word == "end" {
            let ahead = self.environment_name_ahead_cow();
            if matches!(end, End::Environment(n) | End::Item(n) if Some(n) == ahead.as_deref()) {
                return Ok(LoopStep::Break);
            }
            if end == End::BlockGroup
                && !self.native_features
                && ahead.as_deref() == Some("document")
            {
                return Ok(LoopStep::Break);
            }
            if self.native_features {
                // In native mode, `\end` closes each open group, and
                // `\end{document}` each open environment. Other `\end`
                // commands that close no environment are skipped.
                if matches!(end, End::Close | End::BlockGroup)
                    || end != End::Input && ahead.as_deref() == Some("document")
                {
                    return Ok(LoopStep::Break);
                }
                self.bump();
                self.skip_argument_tokens();
                return Ok(LoopStep::Continue);
            }
            return Err((self.cold.stray_end)(self, end));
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
            let environment = self.environment_name_ahead_cow().unwrap_or_default();
            if environment == "document"
                && (matches!(end, End::Item(_))
                    || self.copies == self.cell_copies && self.copies > 0)
            {
                return Err(Stop::NestedDocument);
            }
            if (self.cold.begin_environment)(self, &environment, blocks)? {
                self.paragraph(blocks)?;
            }
            return Ok(LoopStep::Continue);
        }
        if !weavon_ast::is_name!(&*word, "href" | "url" | "cite" | "footnote")
            && (self.cold.block_command)(self, &word, blocks)?
        {
            return Ok(LoopStep::Continue);
        }
        self.paragraph(blocks)?;
        Ok(LoopStep::Continue)
    }

    fn finish_span_round(
        &mut self,
        round: Option<(usize, usize, weavon_core::RecorderMark)>,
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
                    if self.must_stop_at(at) {
                        return None;
                    }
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
                    only_letters &= text.chars().all(is_haskell_alpha);
                }
                Kind::Space => {
                    inside += 1;
                    only_letters = false;
                }
                Kind::Other(c)
                    if is_haskell_alphanum(c) || matches!(c, ',' | '+' | '-' | '|' | '@' | ':') =>
                {
                    inside += 1;
                    only_letters &= is_haskell_alpha(c);
                }
                _ => return None,
            }
        }
        None
    }
}
