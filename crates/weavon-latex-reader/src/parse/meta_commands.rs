use super::*;
use weavon_core::shared::IntoText;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn meta_command(&mut self, name: &str) -> R<bool> {
        self.start_command_options()?;
        let value = match name {
            "author" | "institute" => self.author_meta_value()?,
            "title" => {
                if self.as_ref().argument_holds_block_at(0) {
                    MetaValue::MetaBlocks(self.argument_blocks()?)
                } else {
                    let tokens = self.argument_closed_or("unexpected ()")?;
                    MetaValue::MetaInlines(self.inlines_of_untrimmed(tokens)?)
                }
            }
            "date" | "address" => self.block_or_inline_meta_value()?,
            _ => {
                let tokens = self.meta_argument_tokens()?;
                MetaValue::MetaInlines(self.inlines_of_untrimmed(tokens)?)
            }
        };
        self.append_meta(name, value);
        Ok(true)
    }

    fn block_or_inline_meta_value(&mut self) -> R<MetaValue> {
        let mut line_ends = 0;
        while let Some(tok) = self.peek_raw().filter(|tok| {
            matches!(
                tok.tag(),
                KindTag::Space | KindTag::Newline | KindTag::Comment | KindTag::Par
            )
        }) {
            line_ends += self.tok_text(tok).matches('\n').count();
            self.bump();
        }
        if self.peek_raw().is_none() {
            self.ends_inside(if line_ends > 1 {
                "unexpected end of input"
            } else {
                "unexpected ()"
            })?;
        }
        if self.as_ref().argument_holds_block_at(0) {
            return Ok(MetaValue::MetaBlocks(self.argument_blocks()?));
        }
        let tokens = self.argument_closed_or("unexpected ()")?;
        Ok(MetaValue::MetaInlines(self.inlines_of_untrimmed(tokens)?))
    }

    #[inline(never)]
    fn author_meta_value(&mut self) -> R<MetaValue> {
        self.skip_spaces();
        if !self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Open)
        {
            let tokens = self.argument_tokens().unwrap_or_default();
            if tokens.is_empty() {
                return Ok(MetaValue::MetaList(Vec::new()));
            }
            return Ok(MetaValue::MetaList(vec![MetaValue::MetaInlines(
                self.inlines_of(tokens)?,
            )]));
        }
        self.bump();
        let mut tokens = Vec::new();
        let mut close_tok = None;
        let mut depth = 0usize;
        let mut rounds = Rounds::default();
        while let Some(tok) = self.bump() {
            self.round(&mut rounds)?;
            match tok.kind() {
                Kind::Open => {
                    depth += 1;
                    tokens.push(tok);
                }
                Kind::Close if depth == 0 => {
                    close_tok = Some(tok);
                    break;
                }
                Kind::Close => {
                    depth -= 1;
                    tokens.push(tok);
                }
                _ => tokens.push(tok),
            }
        }
        if close_tok.is_none() {
            self.ends_inside("unexpected end of input")?;
        }
        if tokens.is_empty() {
            return Ok(MetaValue::MetaList(Vec::new()));
        }
        let mut has_and = false;
        for (i, tok) in tokens.iter().enumerate() {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                && self.context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            if tok.tag() == KindTag::Word && tok.is_word("and", self.input, &self.pool) {
                has_and = true;
                break;
            }
        }
        if !has_and {
            return Ok(MetaValue::MetaList(vec![MetaValue::MetaInlines(
                self.inlines_of(tokens)?,
            )]));
        }
        let mut parts: Vec<Vec<Tok>> = vec![Vec::new()];
        let mut brace_depth = 0usize;
        let mut after_and = false;
        let mut idx = 0usize;
        while idx < tokens.len() {
            if idx & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                && self.context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            let tok = tokens[idx];
            if after_and
                && matches!(
                    tok.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                )
            {
                idx += 1;
                continue;
            }
            if tok.is_word("and", self.input, &self.pool) {
                let trailing_space = tokens
                    .get(idx + 1)
                    .is_some_and(|next| next.tag() == KindTag::Space);
                let msg = if trailing_space {
                    "unexpected \\and "
                } else {
                    "unexpected \\and"
                };
                if brace_depth > 0 || after_and || parts.last().is_some_and(Vec::is_empty) {
                    return Err(self.error_at(&tok, msg));
                }
                parts.push(Vec::new());
                after_and = true;
                idx += 1;
                continue;
            }
            after_and = false;
            match tok.kind() {
                Kind::Open => brace_depth += 1,
                Kind::Close => brace_depth = brace_depth.saturating_sub(1),
                _ => {}
            }
            if let Some(part) = parts.last_mut() {
                part.push(tok);
            }
            idx += 1;
        }
        if after_and && let Some(tok) = close_tok {
            return Err(self.error_at(&tok, "unexpected }"));
        }
        let mut authors = Vec::with_capacity(parts.len());
        for (i, part) in parts.into_iter().enumerate() {
            if i & 255 == 255 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            authors.push(MetaValue::MetaInlines(self.inlines_of(part)?));
        }
        Ok(MetaValue::MetaList(authors))
    }

    pub(super) fn append_meta(&mut self, name: &str, value: MetaValue) {
        use weavon_ast::ordered_map::Entry;
        match self.meta.0.entry(name.into_text()) {
            Entry::Vacant(entry) => {
                entry.insert(value);
            }
            Entry::Occupied(mut entry) => match entry.get_mut() {
                MetaValue::MetaList(values) => match value {
                    MetaValue::MetaList(more) => values.extend(more),
                    value => values.push(value),
                },
                current => {
                    let previous = std::mem::replace(current, MetaValue::MetaList(Vec::new()));
                    *current = MetaValue::MetaList(vec![previous, value]);
                }
            },
        }
    }

    pub(super) fn newcolumntype_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.start_record();
        self.bump();
        self.closed_argument()?;
        self.skip_options()?;
        self.closed_argument()?;
        let raw = self.stop_record();
        if self.raw_tex() {
            push_raw_latex(blocks, raw);
        }
        Ok(true)
    }

    pub(super) fn tcolorbox_def_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.start_record();
        self.bump();
        self.star();
        self.skip_options()?;
        self.closed_argument()?;
        self.skip_options()?;
        self.closed_argument()?;
        let raw = self.stop_record();
        if self.raw_tex() {
            push_raw_latex(blocks, raw);
        }
        Ok(true)
    }

    pub(super) fn titleformat_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.start_record();
        self.bump();
        let starred = self.star();
        if starred {
            self.closed_argument()?;
            self.closed_argument()?;
        } else {
            self.closed_argument()?;
            let _ = self.skip_bracket_tokens()?;
            for _ in 0..4 {
                self.closed_argument()?;
            }
            if self.skip_bracket_tokens()? {
                self.skip_word_spaces();
            }
        }
        let raw = self.stop_record();
        if self.raw_tex() {
            push_raw_latex(blocks, raw);
        }
        Ok(true)
    }

    pub(super) fn and_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.start_record();
        self.bump();
        self.skip_word_spaces();
        let raw = self.stop_record();
        let at_line_end = |parser: &Self| {
            matches!(
                parser.peek_raw().map(|tok| tok.tag()),
                None | Some(KindTag::Newline | KindTag::Par | KindTag::Comment)
            )
        };
        if at_line_end(self) {
            if self.raw_tex() {
                push_raw_latex(blocks, raw);
            }
            return Ok(true);
        }
        if let Some(tok) = self.peek_raw()
            && tok.tag() == KindTag::Word
        {
            let next_word = self.tok_word_cow(tok).unwrap_or_default();
            if next_word != "and" && next_word != "begin" && next_word != "end" {
                let is_unknown = is_latex_unknown_command(&next_word, self.native_features)
                    && !self.is_active_definition(&next_word);
                if self.raw_tex() {
                    push_raw_latex(blocks, raw);
                }
                if is_unknown {
                    let next_raw = self.unknown_command_raw()?;
                    if self.raw_tex() {
                        push_raw_latex(blocks, next_raw);
                    }
                } else {
                    self.check_argument(&next_word, 1)?;
                    if !self.block_command(&next_word, blocks)? {
                        return Err(self.unexpected_word());
                    }
                }
                self.skip_word_spaces();
                if at_line_end(self) {
                    return Ok(true);
                }
                return Err(self.unexpected_word());
            }
        }
        let error = self.unexpected_word();
        while self
            .peek_raw()
            .is_some_and(|tok| tok.literal_tag() == KindTag::Open)
        {
            self.closed_argument()?;
        }
        Err(error)
    }
}
