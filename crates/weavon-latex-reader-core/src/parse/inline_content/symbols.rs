use super::*;
use weavon_core::shared::text_from;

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
    Some(weavon_ast::match_name! { name,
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
        "bar" => "|",
        "slash" => "/",
        "sep" => ",",
        _ => return None,
    })
}

impl<'a, 'c> Parser<'a, 'c> {
    #[inline]
    pub(super) fn punctuation(&mut self, c: char, out: &mut Inlines, until: Until) -> R<()> {
        if self.code_text > 0 {
            out.push_char(c);
            return Ok(());
        }
        let next_is =
            |parser: &Self, wanted: char| parser.peek_raw().is_some_and(|tok| tok.is_other(wanted));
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

    pub(super) fn symbol(&mut self, c: char, out: &mut Inlines) -> R<()> {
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
                    .is_some_and(|tok| matches!(tok.tag(), KindTag::Space | KindTag::Newline))
                {
                    self.bump();
                }
                self.skip_overlay(false);
            }
            '\\' => {
                if !self.skip_blank_line() && self.bracket_tokens()?.is_some() {
                    self.skip_blank_line();
                }
                out.push(Inline::LineBreak);
            }
            '(' => out.push(self.math_until(Kind::Symbol(')'), MathType::InlineMath, None)?),
            '[' => out.push(self.math_until(Kind::Symbol(']'), MathType::DisplayMath, None)?),
            '^' | '~'
                if self.code_text > 0
                    && self
                        .peek_raw()
                        .is_some_and(|tok| tok.tag() == KindTag::Close) =>
            {
                out.push_char(c);
            }
            '\'' | '`' | '^' | '"' | '~' | '=' | '.' => self.accent(c, out)?,
            _ => {}
        }
        Ok(())
    }

    fn skip_blank_line(&mut self) -> bool {
        self.skip_spaces();
        let blank = self.peek_raw().is_some_and(|tok| {
            tok.tag() == KindTag::Par
                && self.tok_text(tok).bytes().filter(|&b| b == b'\n').count() > 1
        });
        if blank {
            self.bump();
            self.skip_spaces();
        }
        blank
    }

    #[inline(never)]
    pub(super) fn dollar_math(&mut self, out: &mut Inlines) -> R<()> {
        let in_body = self.body.is_some_and(|body| self.depth <= body.depth);
        if in_body {
            self.commit_body();
        }
        let previous = self.math_mode.replace(true);
        let result = self.dollar_math_in_mode();
        self.math_mode = previous;
        self.math_failed = matches!(result, Err(Stop::Unexpected(_)));
        if in_body
            && self.math_failed
            && let Some(body) = &mut self.body
        {
            body.committed = !body.figure;
        }
        out.push(result?);
        Ok(())
    }

    fn dollar_math_in_mode(&mut self) -> R<Inline> {
        let start = self.peek_raw().map(|tok| self.tok_origin(tok));
        if !self.take_dollar()? {
            return self.math_until(Kind::Dollar, MathType::InlineMath, start);
        }
        let ends = match self.dollar_ahead() {
            Some(ends) => ends,
            None => (self.cold.math_ends_in_expansion)(self)?,
        };
        // Pandoc reads two dollars without an end as empty math.
        if !ends {
            return Ok(Inline::Math(MathType::InlineMath, Text::default()));
        }
        let start = self.peek_raw().map(|tok| self.tok_origin(tok));
        let math = self.math_until(Kind::Dollar, MathType::DisplayMath, start)?;
        if !self.take_dollar()? {
            return Err(self.unexpected_word());
        }
        Ok(math)
    }

    fn take_dollar(&mut self) -> R<bool> {
        self.expand()?;
        let dollar = self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Dollar);
        if dollar {
            self.bump();
        }
        Ok(dollar)
    }

    /// True when a `$` outside each group ends the math that starts at the
    /// next token, and false when the group around the math or the input ends
    /// first. `None` when a token before that can expand.
    fn dollar_ahead(&self) -> Option<bool> {
        let mut place = self.next_place();
        let mut groups = 0usize;
        while let Some(tok) = self.tok_at(place) {
            if self.must_stop_at(self.scanned.get()) {
                return None;
            }
            let read_groups = self.count_math_scan();
            match tok.literal_kind() {
                Kind::Dollar if groups == 0 => return Some(true),
                Kind::Close if groups == 0 => return Some(false),
                Kind::Close => groups -= 1,
                Kind::Open if read_groups => groups += 1,
                Kind::Open => match self.group_close(place) {
                    Some(close) => place = close,
                    None => return Some(false),
                },
                _ if self.can_expand(tok) => return None,
                _ => {}
            }
            place = self.place_after(place);
        }
        Some(false)
    }

    /// False when the lookaheads for the end of math used their budget. They
    /// then pass over a whole group in one step, and do not see a conditional
    /// in it that has a brace of the group in one branch only.
    pub fn count_math_scan(&self) -> bool {
        self.scanned.set(self.scanned.get() + 1);
        self.rescans.set(self.rescans.get() + 1);
        self.may_rescan()
    }

    pub fn charge_rescan(&self, scanned_before: usize) {
        let rescans = self.rescans.get() + self.scanned.get() - scanned_before;
        self.rescans.set(rescans);
    }

    pub fn may_rescan(&self) -> bool {
        let tokens = self.input_tokens + self.expanded;
        plain_scans() || self.rescans.get() <= RESCANS_PER_TOKEN * tokens + BASE_RESCANS
    }

    /// `start` is the position of the first token after the opening `$` or
    /// `$$`. Pandoc reports a `}` without a `{` there.
    fn math_until(&mut self, close: Kind, math: MathType, start: Option<Origin>) -> R<Inline> {
        let previous = self.math_mode.replace(true);
        let result = self.math_tokens_until(close, start);
        self.math_mode = previous;
        Ok(Inline::Math(math, result?))
    }

    #[inline(never)]
    fn math_tokens_until(&mut self, close: Kind, start: Option<Origin>) -> R<Text> {
        self.expand()?;
        let first = self.peek_raw().copied();
        let second = self.ahead().nth(1).copied();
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
            if groups == 0 && tok.kind() == close {
                break;
            }
            match tok.literal_kind() {
                // Only the braces of `$` math must be in pairs.
                Kind::Open if start.is_some() => groups += 1,
                Kind::Close if groups > 0 => groups -= 1,
                Kind::Close if !self.native_features => {
                    if let (Some(start), Some(first)) = (start, first) {
                        let spelling = self.diagnostic_spelling(&first, second.as_ref());
                        let message = weavon_ast::join_text!("unexpected ", spelling);
                        return Err(self.error_at_origin(start, &message));
                    }
                }
                _ => {}
            }
            if previous_word && tok.kind() == Kind::Letters {
                text.push(' ');
            }
            previous_word = tok.depth > 0 && tok.tag() == KindTag::Word;
            text.push_str(self.tok_text(&tok));
            if matches!(tok.kind(), Kind::Symbol(' ' | '\n' | '\t')) {
                escaped_space_end = text.len();
            }
        }
        text.truncate(text.trim_end().len().max(escaped_space_end));
        Ok(text_from(text.trim_start()))
    }

    #[cold]
    #[inline(never)]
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
                // The argument is read as inlines, and the accent
                // goes on the first character of a leading `Str` only.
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
            // Pandoc gives the character of a symbol accent, and the
            // combining mark of the other accents.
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
}
