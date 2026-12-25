use super::*;
use weavon_ast::slicing::SliceExt as _;

impl<'a, 'c> ColdRef<'_, 'a, 'c> {
    /// True when the group that the next token opens holds a paragraph
    /// break or a block at any depth. Pandoc reads such a group as blocks.
    /// For the input, two indexes give the answer without a scan: the end
    /// of each group and the next block token. So deep groups are linear.
    pub(super) fn group_holds_block(&self) -> bool {
        if self.group_word_unclosed_in_input() && self.group_close_in_expansion().is_some() {
            return false;
        }
        if !self.finished && self.pending.is_empty() && self.skips.is_empty() && !plain_scans() {
            let base = self.position;
            if self
                .tokens
                .get(base)
                .is_some_and(|tok| tok.tag() == KindTag::Open)
            {
                if self.next_block_tokens.get().is_none()
                    && self.group_ends.get().is_none()
                    && let Some(answer) = self.fast_group_holds_block(base)
                {
                    return answer;
                }
                let next_block = self
                    .next_block_tokens
                    .get_or_init(|| self.next_block_tokens())
                    .get(base)
                    .copied()
                    .unwrap_or(u32::MAX);
                let ends = self.group_ends();
                return match ends.of(base) {
                    Some(end) => (next_block as usize) < end,
                    None if self.native_features => self.tokens_hold_block(self.ahead()),
                    None => next_block != u32::MAX,
                };
            }
        }
        self.tokens_hold_block(self.ahead())
    }

    fn fast_group_holds_block(&self, base: usize) -> Option<bool> {
        const LOCAL_LIMIT: usize = 64;
        let total_budget = (self.tokens.len() / 2).max(4096);
        let used = self.group_block_scans.get();
        if used >= total_budget {
            return None;
        }
        let tokens = &self.tokens;
        if tokens.get(base).is_none_or(Tok::is_group_word) {
            return None;
        }
        let end = tokens.len().min(base + 1 + LOCAL_LIMIT);
        let mut nesting = 1usize;
        let mut pos = base + 1;
        while pos < end {
            let tok = tokens[pos];
            if tok.is_group_word() {
                self.group_block_scans.set(used + (pos - base));
                return None;
            }
            match tok.tag() {
                KindTag::Open => nesting += 1,
                KindTag::Close => {
                    nesting -= 1;
                    if nesting == 0 {
                        self.group_block_scans.set(used + (pos - base));
                        return Some(false);
                    }
                }
                KindTag::Par => {
                    self.group_block_scans.set(used + (pos - base));
                    return Some(true);
                }
                KindTag::Word => {
                    if let Some(word) = self.tok_word(&tok) {
                        if self.native_features && word == "end" {
                            self.group_block_scans.set(used + (pos - base));
                            return None;
                        }
                        if word == "begin" {
                            let is_block = if let Some([open, letters, close]) =
                                tokens.get(pos + 1..pos + 4)
                                && open.tag() == KindTag::Open
                                && letters.tag() == KindTag::Letters
                                && letters.span.is_source()
                                && close.tag() == KindTag::Close
                            {
                                let s = letters.span.byte_start();
                                !is_inline_environment(self.input.at(s..s + letters.span.len()))
                            } else {
                                name_in(
                                    tokens.get(pos + 1..).unwrap_or_default().iter().take(64),
                                    self.input,
                                    &self.pool,
                                )
                                .is_some_and(|env| !is_inline_environment(&env))
                            };
                            if is_block {
                                self.group_block_scans.set(used + (pos - base));
                                return Some(true);
                            }
                        } else if SectionUnit::from_name(word).is_some()
                            || is_meta_command(word)
                            || word == "rule"
                        {
                            self.group_block_scans.set(used + (pos - base));
                            return Some(true);
                        }
                    }
                }
                _ => {}
            }
            pos += 1;
        }
        self.group_block_scans.set(used + (pos - base));
        None
    }

    /// For each input token, the index of the first token at or after it
    /// that is a block for [`Self::group_holds_block`], or `u32::MAX`.
    fn next_block_tokens(&self) -> Vec<u32> {
        let mut next = vec![u32::MAX; self.tokens.len()];
        let mut after = u32::MAX;
        let mut at = next.len();
        for part in self.tokens.rchunks(DEADLINE_STEPS) {
            if self.is_late() {
                break;
            }
            for tok in part.iter().rev() {
                at -= 1;
                if self.is_block_token(tok, self.tokens.get(at + 1..).unwrap_or_default().iter()) {
                    after = u32::try_from(at).unwrap_or(u32::MAX);
                }
                *next.at_mut(at) = after;
            }
        }
        next
    }

    /// True when TOK is a paragraph break or starts a block. REST are the
    /// tokens after it.
    fn is_block_token<'t>(&self, tok: &Tok, rest: impl Iterator<Item = &'t Tok>) -> bool {
        match tok.kind() {
            Kind::Par => true,
            Kind::Word => self.tok_word(tok).is_some_and(|name| {
                if name == "begin" {
                    name_in(rest.take(64), self.input, &self.pool)
                        .is_some_and(|name| !is_inline_environment(&name))
                } else {
                    SectionUnit::from_name(name).is_some()
                        || is_meta_command(name)
                        || name == "rule"
                }
            }),
            _ => false,
        }
    }

    fn tokens_hold_block<'t>(&self, mut tokens: impl Iterator<Item = &'t Tok> + Clone) -> bool {
        let mut nesting = 0usize;
        while let Some(tok) = tokens.next() {
            match self.group_kind(tok) {
                Kind::Open => nesting += 1,
                Kind::Close => {
                    nesting = nesting.saturating_sub(1);
                    if nesting == 0 {
                        return false;
                    }
                }
                _ if self.is_block_token(tok, tokens.clone()) => return true,
                // In native mode, `\end` ends a group that is still open.
                Kind::Word if self.native_features && self.tok_word(tok) == Some("end") => {
                    return false;
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn color_holds_block(&self) -> bool {
        let mut tokens = self.ahead_from(1);
        skip_option_gap(&mut tokens, usize::MAX);
        while tokens.next_if(|tok| tok.is_other('[')).is_some() {
            let Some(end) = self.option_end_of(&tokens) else {
                return false;
            };
            tokens.nth(end);
            skip_option_gap(&mut tokens, usize::MAX);
        }
        if tokens.peek().is_none_or(|tok| tok.tag() != KindTag::Open) {
            return false;
        }
        read_token_group(&mut tokens, |_| {});
        skip_option_gap(&mut tokens, usize::MAX);
        tokens.peek().is_some_and(|tok| tok.tag() == KindTag::Open)
            && self.tokens_hold_block(tokens)
    }
}
