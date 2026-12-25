use super::*;
use weavon_core::shared::nfc;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(in super::super) fn accent(&mut self, accent: char, out: &mut Inlines) -> R<()> {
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
        let grouped = self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Open);
        let tokens = self.argument_tokens().unwrap_or_default();
        let tokens = self.unrecorded(|parser| (parser.cold.expand_tokens)(parser, tokens))?;
        let ends = self.match_groups(&tokens);
        let mut from = 0;
        let mut to = tokens.len();
        while to > from && ends.of(from) == Some(to - 1) {
            from += 1;
            to -= 1;
        }
        let tokens = if from == 0 && to == tokens.len() {
            tokens
        } else {
            tokens.into_iter().skip(from).take(to - from).collect()
        };
        if grouped
            && tokens
                .first()
                .is_some_and(|tok| tok.tag() == KindTag::Space)
        {
            let mut all_blank = true;
            for (i, tok) in tokens.iter().enumerate() {
                if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                    && self.context.check_deadline().is_err()
                {
                    return Err(Stop::Late);
                }
                if !matches!(
                    tok.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                ) {
                    all_blank = false;
                    break;
                }
            }
            if !all_blank {
                let inlines = self.unrecorded(|parser| parser.inlines_of(tokens))?;
                out.append(Inlines(inlines));
                return Ok(());
            }
        }
        if grouped && tokens.len() > 1 {
            let mut has_markup = false;
            for (i, tok) in tokens.iter().enumerate() {
                if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                    && self.context.check_deadline().is_err()
                {
                    return Err(Stop::Late);
                }
                if matches!(
                    tok.kind(),
                    Kind::Word | Kind::Symbol(_) | Kind::Open | Kind::Tilde
                ) {
                    has_markup = true;
                    break;
                }
            }
            if has_markup {
                let mut inlines = self.unrecorded(|parser| parser.inlines_of(tokens))?;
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
        }
        let text = match tokens.as_slice() {
            [tok] if tok.tag() == KindTag::Word => {
                let word = self.tok_word_cow(tok).unwrap_or_default();
                if !grouped {
                    self.skip_word_spaces();
                }
                match letter_symbol(&word) {
                    Some(sym) => Text::from(sym),
                    None => self.tokens_text_checked(&tokens)?,
                }
            }
            _ => self.tokens_text_checked(&tokens)?,
        };
        let mut chars = text.chars();
        let Some(base) = chars
            .next()
            .filter(|_| !(grouped && text.trim().is_empty()))
        else {
            match accent {
                '~' | '\'' | '`' | '^' => out.push_char(accent),
                _ => out.push_char(combining),
            }
            return Ok(());
        };
        out.push_str(&nfc(&weavon_ast::join_text!(base, combining)));
        out.push_str(chars.as_str());
        Ok(())
    }

    /// Pandoc reads one argument as inlines and puts the accent on the first
    /// character of a leading `Str`. The combining mark stays alone when the
    /// argument is absent or gives no text.
    pub(super) fn letter_accent(&mut self, name: &str, out: &mut Inlines) -> R<()> {
        self.commit_body();
        let mark = match name {
            "c" => '\u{327}',
            "v" => '\u{30c}',
            "u" => '\u{306}',
            "H" => '\u{30b}',
            "r" => '\u{30a}',
            "k" => '\u{328}',
            "d" => '\u{323}',
            "t" => '\u{361}',
            _ => '\u{331}',
        };
        if !self.accent_argument_ahead()? {
            out.push_char(mark);
            return Ok(());
        }
        // A quote mark in this position is one character.
        if let Some(Kind::Other(base)) = self.peek_raw().map(Tok::kind) {
            self.bump();
            out.push_str(&nfc(&weavon_ast::join_text!(base, mark)));
            return Ok(());
        }
        let mut inlines = self.argument_inlines_buf()?;
        let blank = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
        if inlines.0.iter().all(blank) {
            out.push_char(mark);
        } else {
            if let Some(Inline::Str(text)) = inlines.0.first_mut() {
                let end = text.chars().next().map_or(0, char::len_utf8);
                let (first, rest) = text.split_at(end);
                let accented = weavon_ast::join_text!(first, mark);
                *text = text_from(&weavon_ast::join_text!(nfc(&accented), rest));
            }
            out.append_from(&mut inlines);
        }
        self.recycle_inlines(inlines);
        Ok(())
    }

    fn accent_argument_ahead(&mut self) -> R<bool> {
        self.skip_spaces();
        self.expand()?;
        if self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Par && !self.tok_text(tok).starts_with('\\'))
        {
            let blank = |tok: &Tok| tok.tag() == KindTag::Par || is_option_space(tok.tag());
            let next = self.ahead().find(|tok| !blank(tok));
            if !next.is_some_and(|tok| self.is_accent_argument(tok)) {
                return Ok(false);
            }
            self.skip_blank();
            self.expand()?;
        }
        Ok(self
            .peek_raw()
            .is_some_and(|tok| self.is_accent_argument(tok)))
    }

    fn is_accent_argument(&self, tok: &Tok) -> bool {
        match tok.kind() {
            Kind::Letters
            | Kind::Open
            | Kind::Other(_)
            | Kind::Symbol(_)
            | Kind::Verb { .. }
            | Kind::InlineCode(_) => true,
            Kind::Word => self.tok_word(tok).is_some_and(|word| {
                !matches!(word, "begin" | "end" | "par") && !is_latex_block_only(word)
            }),
            _ => false,
        }
    }
}
