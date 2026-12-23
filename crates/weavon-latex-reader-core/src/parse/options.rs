//! The `[...]` options of commands: where an option ends, its tokens and
//! its inlines.

use super::*;

impl<'a, 'c> Parser<'a, 'c> {
    /// The number of tokens before the `[` of an optional argument, and
    /// true when a line end is among them.
    pub fn bracket_gap(&self) -> Option<(usize, bool)> {
        let first = self.peek_raw()?;
        match first.kind() {
            Kind::Other('[') => {
                self.scanned.set(self.scanned.get() + 1);
                return Some((0, false));
            }
            Kind::Space | Kind::Newline | Kind::Comment => {}
            _ => {
                self.scanned.set(self.scanned.get() + 1);
                return None;
            }
        }
        let mut tokens = self.ahead();
        let gap = skip_option_gap(&mut tokens, usize::MAX);
        tokens
            .next()
            .filter(|tok| tok.kind() == Kind::Other('['))
            .map(|_| gap)
    }

    /// The `[...]` argument of a macro. Pandoc reads it after spaces, but not
    /// after a line end.
    pub fn bracket_tokens_on_line(&mut self) -> Option<Vec<Tok>> {
        if self.bracket_gap().is_some_and(|(_, line_end)| line_end) {
            return None;
        }
        self.source_bracket_tokens()
    }

    /// Skips each `[...]` argument that follows, as Pandoc does after a
    /// footnote, a section, a table and most environments.
    pub fn skip_options(&mut self) -> R<()> {
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            if !self.skip_bracket_tokens() {
                return Ok(());
            }
        }
    }

    /// Consumes a `[...]` optional argument without allocating a `Vec<Tok>`.
    pub fn skip_bracket_tokens(&mut self) -> bool {
        self.take_option(&mut |_| {})
    }

    /// The tokens of a `[...]` argument without its brackets.
    pub fn bracket_tokens(&mut self) -> Option<Vec<Tok>> {
        self.bracket_tokens_in(Conditionals::Evaluated)
    }

    /// The tokens of a `[...]` argument that keeps its conditionals.
    pub fn source_bracket_tokens(&mut self) -> Option<Vec<Tok>> {
        self.bracket_tokens_in(Conditionals::Source)
    }

    fn bracket_tokens_in(&mut self, conditionals: Conditionals) -> Option<Vec<Tok>> {
        let option = self.open_option(conditionals)?;
        let mut tokens = Vec::new();
        self.option_text(&option, &mut |tok| tokens.push(tok));
        self.bump();
        Some(tokens)
    }

    pub fn take_option(&mut self, keep: &mut dyn FnMut(Tok)) -> bool {
        let Some(option) = self.open_option(Conditionals::Evaluated) else {
            return false;
        };
        keep(option.open);
        self.option_text(&option, keep);
        if let Some(close) = self.bump() {
            keep(close);
        }
        true
    }

    /// True for a `[` that a `]` ends, false for a `[` that no `]` ends, and
    /// `None` when no `[` comes next. Pandoc reads a `[` that no `]` ends as
    /// text.
    pub fn option_is_closed(&self) -> Option<bool> {
        let (gap, _) = self.bracket_gap()?;
        Some(self.option_end_ahead(gap).is_some())
    }

    fn open_option(&mut self, conditionals: Conditionals) -> Option<OpenOption> {
        let (gap, _) = self.bracket_gap()?;
        let tokens = self.ahead_from(gap + 1);
        let end = self.option_end_in(&tokens, conditionals)?;
        let brackets_before_end = |conditionals| {
            self.chosen(&tokens, end + 1, conditionals)
                .filter(|(_, tok)| tok.kind() == Kind::Other(']'))
                .position(|(at, _)| at == end)
        };
        let (conditionals, inner_brackets) = match brackets_before_end(conditionals) {
            Some(count) => (conditionals, count),
            None => (
                Conditionals::Source,
                brackets_before_end(Conditionals::Source)?,
            ),
        };
        for _ in 0..gap {
            self.bump();
        }
        Some(OpenOption {
            open: self.bump()?,
            inner_brackets,
            conditionals,
        })
    }

    /// Consumes the text of an option up to the `]` that ends it, and gives
    /// each token to `keep`.
    fn option_text(&mut self, option: &OpenOption, keep: &mut dyn FnMut(Tok)) {
        let mut inner_brackets = option.inner_brackets;
        loop {
            if option.conditionals == Conditionals::Evaluated
                && self
                    .peek_raw()
                    .is_some_and(|tok| self.conditional_word(tok).is_some())
                && (self.cold.read_conditional)(self)
            {
                continue;
            }
            if self
                .peek_raw()
                .is_some_and(|tok| tok.kind() == Kind::Other(']'))
            {
                if inner_brackets == 0 {
                    return;
                }
                inner_brackets -= 1;
            }
            let Some(tok) = self.bump() else {
                return;
            };
            keep(tok);
        }
    }

    pub fn option_end_ahead(&self, offset: usize) -> Option<usize> {
        self.option_end_of(&self.ahead_from(offset + 1))
    }

    pub fn option_end_of(&self, tokens: &Ahead) -> Option<usize> {
        self.option_end_in(tokens, Conditionals::Evaluated)
    }

    pub fn option_end_in(&self, tokens: &Ahead, conditionals: Conditionals) -> Option<usize> {
        if plain_scans() {
            return option_end(self.chosen(tokens, usize::MAX, conditionals));
        }
        if self.closes.is_empty(conditionals) || !self.pending.is_empty() {
            let mut chosen = self.chosen(tokens, MAX_OPTION_TOKENS, conditionals);
            if let Ok(end) = first_option_end(&mut chosen)
                && chosen.conditionals == conditionals
            {
                return Some(end);
            }
        }
        let start = self.closes_at(tokens.place, conditionals);
        let bracket = self.closes_at(start.bracket?.get() as usize, conditionals);
        Some((start.live - bracket.live) as usize)
    }

    /// The tokens that Pandoc reads in an option, out of the next `count` of
    /// `tokens`. Each one has its index in `tokens`.
    pub fn chosen<'p>(
        &'p self,
        tokens: &Ahead<'p, 'a, 'c>,
        count: usize,
        conditionals: Conditionals,
    ) -> ChosenTokens<'p, 'a, 'c> {
        ChosenTokens {
            parser: self,
            tokens: tokens.clone(),
            read: 0,
            count,
            conditionals,
            open: Vec::new(),
        }
    }

    /// True for a conditional of TeX or a flag of `\newif`. Each one needs a
    /// `\fi`. Pandoc reads `\ifthenelse` and `\ifpdf` as other commands. After
    /// more than [`MAX_FLAG_RESCANS`] rescans, each word that starts with `if`
    /// counts.
    pub fn starts_conditional(&self, word: &str) -> bool {
        word.strip_prefix("if").is_some_and(|name| {
            is_tex_conditional(name)
                || self.flags.contains_key(name)
                || self.flag_rescans > MAX_FLAG_RESCANS
        })
    }

    /// The name of a word that can start, divide or end a conditional.
    pub fn conditional_word<'s>(&'s self, tok: &'s Tok) -> Option<&'s str> {
        self.tok_word(tok).filter(|word| is_conditional_word(word))
    }

    /// The inlines of a `[...]` option, as Pandoc reads most options. Only
    /// `{` and `}` nest in the option. Its text is a paragraph that ends at a
    /// token that starts no inline, such as a `}` or a blank line. The raw
    /// text holds the option as this parse reads it, with its macros
    /// expanded. The option is not a group, so a definition in it stays
    /// after it.
    pub fn bracket_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        let Some(option) = self.open_option(Conditionals::Evaluated) else {
            return Ok(None);
        };
        let tokens = self.unrecorded(|parser| {
            let mut tokens = Vec::new();
            parser.option_text(&option, &mut |tok| tokens.push(tok));
            tokens
        });
        let inlines = self.with_tokens(tokens, |parser| {
            let inlines = parser.inlines(Until::Paragraph)?;
            while parser.bump().is_some() {}
            Ok(inlines)
        })?;
        self.bump();
        Ok(Some(self.finish_inlines_trimmed(inlines)))
    }

    /// The inlines of a `[...]` option up to the first `]` outside a group,
    /// as Pandoc reads the short title of a caption and the unit option of
    /// `\SI`.
    pub fn inlines_until_bracket(&mut self, trim: bool) -> R<Option<Vec<Inline>>> {
        if self.open_option(Conditionals::Evaluated).is_none() {
            return Ok(None);
        }
        let inlines = self.nested(|parser| parser.inlines(Until::Delimiter(']')))?;
        if self
            .peek_raw()
            .is_some_and(|tok| tok.kind() == Kind::Other(']'))
        {
            self.bump();
        }
        Ok(Some(if trim {
            self.finish_inlines_trimmed(inlines)
        } else {
            self.finish_inlines(inlines)
        }))
    }
}

pub(super) fn is_conditional_word(word: &str) -> bool {
    matches!(word, "else" | "fi") || word.starts_with("if")
}

fn is_tex_conditional(name: &str) -> bool {
    matches!(
        name,
        "" | "x"
            | "case"
            | "cat"
            | "csname"
            | "defined"
            | "dim"
            | "eof"
            | "false"
            | "fontchar"
            | "hbox"
            | "hmode"
            | "incsname"
            | "inner"
            | "mmode"
            | "num"
            | "odd"
            | "true"
            | "vbox"
            | "vmode"
            | "void"
    )
}

struct OpenOption {
    open: Tok,
    inner_brackets: usize,
    conditionals: Conditionals,
}

#[derive(Clone)]
pub struct ChosenTokens<'p, 'a, 'c> {
    parser: &'p Parser<'a, 'c>,
    tokens: Ahead<'p, 'a, 'c>,
    read: usize,
    count: usize,
    conditionals: Conditionals,
    open: Vec<bool>,
}

impl<'p> ChosenTokens<'p, '_, '_> {
    fn read(&mut self) -> Option<&'p Tok> {
        if self.read == self.count {
            return None;
        }
        self.read += 1;
        self.tokens.next()
    }

    fn pass_branch(&mut self, to_else: bool) -> bool {
        let (start, read) = (self.tokens.clone(), self.read);
        let mut nesting = 0usize;
        while let Some(tok) = self.read() {
            match self.parser.conditional_word(tok) {
                None => {}
                Some("fi") if nesting == 0 => return true,
                Some("fi") => nesting -= 1,
                Some("else") if nesting == 0 && to_else => {
                    self.open.push(true);
                    return true;
                }
                Some("else") => {}
                Some(word) if self.parser.starts_conditional(word) => nesting += 1,
                Some(_) => {}
            }
        }
        (self.tokens, self.read) = (start, read);
        self.conditionals = Conditionals::Source;
        false
    }
}

impl<'p> Iterator for ChosenTokens<'p, '_, '_> {
    type Item = (usize, &'p Tok);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (parser, at, place) = (self.parser, self.read, self.tokens.place);
            let tok = self.read()?;
            if self.conditionals == Conditionals::Source {
                return Some((at, tok));
            }
            let in_input = parser.tokens.len().checked_sub(place);
            if let Some(next) = in_input.and_then(|index| parser.after_conditional_word(index, tok))
            {
                let next = parser.tokens.len() - next;
                while self.tokens.place > next && self.read().is_some() {}
                continue;
            }
            let evaluated = match parser.conditional_word(tok) {
                None => return Some((at, tok)),
                Some("fi") => self.open.pop() == Some(true),
                Some("else") => {
                    let evaluated = self.open.last() == Some(&true);
                    evaluated && self.open.pop().is_some() && self.pass_branch(false)
                }
                Some(word) if !parser.starts_conditional(word) => false,
                Some(word) => {
                    let value = match in_input {
                        Some(_) => None,
                        None => (parser.cold.evaluated_condition)(parser, word),
                    };
                    if value == Some(false) {
                        self.pass_branch(true)
                    } else {
                        self.open.push(value.is_some());
                        value.is_some()
                    }
                }
            };
            if !evaluated {
                return Some((at, tok));
            }
        }
    }
}

/// The index of the `]` that ends an option whose text starts with
/// `tokens`, or `None` when no `]` ends it. As in Pandoc, only `{` and `}`
/// nest in an option, and a `{` that no `}` closes is plain text.
fn option_end(tokens: ChosenTokens) -> Option<usize> {
    match first_option_end(&mut tokens.clone()) {
        Ok(end) => return Some(end),
        Err(0) => return None,
        Err(_) => {}
    }
    let mut open = Vec::new();
    for (index, tok) in tokens.clone() {
        match tok.literal_kind() {
            Kind::Open => open.push(index),
            Kind::Close => {
                open.pop();
            }
            _ => {}
        }
    }
    let mut unclosed = open.into_iter().peekable();
    let mut depth = 0usize;
    for (index, tok) in tokens {
        match tok.literal_kind() {
            Kind::Open if unclosed.next_if_eq(&index).is_none() => depth += 1,
            Kind::Close => depth = depth.saturating_sub(1),
            Kind::Other(']') if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

/// The index of the first `]` outside `{}`, or the number of `{` that are
/// open at the end of `tokens`.
fn first_option_end(tokens: &mut ChosenTokens) -> Result<usize, usize> {
    let mut depth = 0usize;
    for (index, tok) in tokens {
        match tok.literal_kind() {
            Kind::Open => depth += 1,
            Kind::Close => depth = depth.saturating_sub(1),
            Kind::Other(']') if depth == 0 => return Ok(index),
            _ => {}
        }
    }
    Err(depth)
}
