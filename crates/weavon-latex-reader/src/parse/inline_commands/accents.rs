use super::*;
use weavon_core::shared::{PushCold as _, nfc};

pub(crate) fn letter_symbol(name: &str) -> Option<&'static str> {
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
            | b'q'
            | b'r'
            | b's'
            | b'S'
            | b't'
    ) {
        return None;
    }
    command_text! { name,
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
        "textonequarter" => "¼",
        "textonehalf" => "½",
        "textthreequarters" => "¾",
        "texttwosuperior" => "²",
        "textthreesuperior" => "³",
        "textpertenthousand" => "‱",
        "textasciitilde" => "~",
        "textasciicircum" => "^",
        "textless" => "<",
        "textgreater" => ">",
        "textquotesingle" => "'",
        "textquotedbl" | "dq" => "\"",
        "textquoteleft" | "lq" | "grq" => "‘",
        "textquoteright" | "rq" => "’",
        "textquotedblleft" | "grqq" => "“",
        "textquotedblright" => "”",
        "glq" => "‚",
        "quotedblbase" | "glqq" => "„",
        "guilsinglleft" | "flq" => "‹",
        "guilsinglright" | "frq" => "›",
        "guillemotleft" | "guillemetleft" | "flqq" => "«",
        "guillemotright" | "guillemetright" | "frqq" => "»",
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
        "sep" | "quotesinglbase" => ",",
    }
}

pub(in super::super) fn code_inlines_into(content: &mut Vec<Inline>, out: &mut Inlines) {
    if content.len() == 1 && matches!(content.first(), Some(Inline::Str(_))) {
        if let Some(Inline::Str(text)) = content.pop()
            && !text.is_empty()
        {
            out.push(Inline::code(Attr::default(), text));
        }
        return;
    }
    let mut code = Text::default();
    code_into(content, &mut code, out);
    flush_code(&mut code, out);
}

fn code_inlines(mut content: Vec<Inline>) -> Vec<Inline> {
    let mut out = Inlines::default();
    let mut code = Text::default();
    code_into(&mut content, &mut code, &mut out);
    flush_code(&mut code, &mut out);
    out.0
}

fn flush_code(code: &mut Text, out: &mut Inlines) {
    if !code.is_empty() {
        out.push(Inline::code(Attr::default(), std::mem::take(code)));
    }
}

fn code_into(content: &mut Vec<Inline>, code: &mut Text, out: &mut Inlines) {
    for inline in content.drain(..) {
        let converted = match inline {
            Inline::Str(text) => {
                code.push_str_cold(&text);
                continue;
            }
            Inline::Space | Inline::SoftBreak => {
                code.push_cold(' ');
                continue;
            }
            Inline::Quoted(kind, mut inner) => {
                let (open, close) = match kind {
                    QuoteType::DoubleQuote => ('\u{201c}', '\u{201d}'),
                    QuoteType::SingleQuote => ('\u{2018}', '\u{2019}'),
                };
                code.push_cold(open);
                code_into(&mut inner, code, out);
                code.push_cold(close);
                continue;
            }
            Inline::Emph(inner) => Inline::Emph(code_inlines(inner)),
            Inline::Strong(inner) => Inline::Strong(code_inlines(inner)),
            Inline::SmallCaps(inner) => Inline::SmallCaps(code_inlines(inner)),
            Inline::Underline(inner) => Inline::Underline(code_inlines(inner)),
            Inline::Strikeout(inner) => Inline::Strikeout(code_inlines(inner)),
            Inline::Superscript(inner) => Inline::Superscript(code_inlines(inner)),
            Inline::Subscript(inner) => Inline::Subscript(code_inlines(inner)),
            Inline::Span(b) => {
                let (attr, inner) = *b;
                Inline::span(attr, code_inlines(inner))
            }
            Inline::Link(b) => {
                let (attr, inner, target) = *b;
                Inline::link(attr, code_inlines(inner), target)
            }
            Inline::Image(b) => {
                let (attr, inner, target) = *b;
                Inline::image(attr, code_inlines(inner), target)
            }
            Inline::Note(blocks) => {
                let blocks = blocks
                    .into_iter()
                    .map(|block| match block {
                        Block::Para(inner) => Block::Para(code_inlines(inner)),
                        Block::Plain(inner) => Block::Plain(code_inlines(inner)),
                        other => other,
                    })
                    .collect();
                Inline::Note(blocks)
            }
            other => other,
        };
        flush_code(code, out);
        out.push(converted);
    }
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(in super::super) fn accent(&mut self, accent: char, out: &mut Inlines) -> R<()> {
        if accent == '|' {
            return self.letter_accent("|", out);
        }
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
            "|" => '\u{30d}',
            _ => '\u{331}',
        };
        let mut separator = None;
        while let Some(tag) = self
            .peek_raw()
            .map(Tok::tag)
            .filter(|tag| is_option_space(*tag))
        {
            if tag != KindTag::Space {
                separator = Some(Inline::SoftBreak);
            } else if name == "|" && separator.is_none() {
                // Only a control word takes the spaces after it.
                separator = Some(Inline::Space);
            }
            self.bump();
        }
        if !self.accent_argument_ahead()? {
            out.push_char(mark);
            if let Some(separator) = separator {
                out.push(separator);
            }
            return Ok(());
        }
        // The text of these commands is in the token after the word. Pandoc
        // puts no accent on code.
        let is_code = |word| matches!(word, "verb" | "lstinline" | "mintinline");
        if self
            .peek_raw()
            .and_then(|tok| self.tok_word(tok))
            .is_some_and(is_code)
        {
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
        self.expand()?;
        if self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Par && !self.tok_text(tok).starts_with('\\'))
        {
            let blank = |tok: &Tok| tok.tag() == KindTag::Par || is_option_space(tok.tag());
            if !self.starts_accent_argument(self.ahead().skip_while(|tok| blank(tok))) {
                return Ok(false);
            }
            self.skip_blank();
            self.expand()?;
        }
        Ok(self.starts_accent_argument(self.ahead()))
    }

    fn starts_accent_argument<'t>(&self, mut tokens: impl Iterator<Item = &'t Tok>) -> bool {
        let Some(tok) = tokens.next() else {
            return false;
        };
        match tok.kind() {
            Kind::Letters
            | Kind::Open
            | Kind::Other(_)
            | Kind::Symbol(_)
            | Kind::Verb { .. }
            | Kind::InlineCode(_) => true,
            Kind::Word => self.tok_word(tok).is_some_and(|word| match word {
                "begin" => name_in(tokens.take(64), self.input, &self.pool)
                    .is_some_and(|name| is_inline_environment(&name)),
                "end" | "par" => false,
                _ => !is_latex_block_only(word),
            }),
            _ => false,
        }
    }
}
