//! The `[...]` options of commands: where an option ends, its tokens and
//! its inlines.

use std::collections::HashMap;

use super::*;
use weavon_ast::slicing::SliceExt as _;

#[cfg(feature = "test-hooks")]
type OptionTextStep = fn(usize, &Context);

#[cfg(feature = "test-hooks")]
thread_local! {
    pub static OPTION_TEXT_STEP: std::cell::Cell<Option<OptionTextStep>> = const { std::cell::Cell::new(None) };
}

impl<'a, 'c> Parser<'a, 'c> {
    /// The number of tokens before the `[` of an optional argument, and
    /// true when a line end is among them (at most one line end).
    pub fn bracket_gap(&self) -> Option<(usize, bool)> {
        self.bracket_gap_with_newlines(1)
    }

    pub fn bracket_gap_with_newlines(&self, max_newlines: usize) -> Option<(usize, bool)> {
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
        let gap = skip_option_gap(&mut tokens, max_newlines);
        tokens.next().filter(|tok| tok.is_other('[')).map(|_| gap)
    }

    /// The `[...]` argument of a macro. Pandoc reads it after spaces, comments,
    /// and at most one line end.
    pub fn bracket_tokens_on_line(&mut self) -> R<Option<Vec<Tok>>> {
        let mut look = self.ahead();
        skip_option_gap(&mut look, 1);
        if !look.peek().is_some_and(|tok| tok.is_other('[')) {
            return Ok(None);
        }
        self.source_bracket_tokens()
    }

    /// Skips each `[...]` argument that follows, as Pandoc does after a
    /// footnote, a section, a table and most environments.
    pub fn skip_options(&mut self) -> R<()> {
        if !plain_scans()
            && !self.finished
            && self.pending.is_empty()
            && self.skips.is_empty()
            && self.recorders.is_empty()
            && !self.macros_open
            && self.spans.is_none()
        {
            if let Some(&first) = self.tokens.get(self.position)
                && !is_option_space(first.tag())
                && !(first.tag() == KindTag::Other && first.raw_payload() == u32::from(b'['))
            {
                return Ok(());
            }
            if self.try_skip_options_fast()? {
                return Ok(());
            }
        }
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            if !self.skip_bracket_tokens()? {
                return Ok(());
            }
        }
    }

    #[inline(never)]
    fn try_skip_options_fast(&mut self) -> R<bool> {
        let mut steps = 0usize;
        let mut skipped_opts = 0usize;
        loop {
            let tokens = &self.tokens;
            let input = self.input;
            let mut look = self.position;
            let mut newlines = 0usize;
            while let Some(t) = tokens.get(look) {
                match t.tag() {
                    KindTag::Space | KindTag::Comment => {}
                    KindTag::Newline if newlines == 0 => newlines = 1,
                    _ => break,
                }
                look += 1;
                steps += 1;
                if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
            }
            if !tokens
                .get(look)
                .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'['))
            {
                return Ok(true);
            }
            if skipped_opts >= 64 {
                return Ok(false);
            }
            let mut pos = look + 1;
            let limit = tokens.len().min(pos + MAX_OPTION_TOKENS);
            let mut depth = 0usize;
            let mut extra_bumps = 0usize;
            let mut closed_at = None;
            while pos < limit {
                steps += 1;
                if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
                let tok = tokens[pos];
                match tok.literal_tag() {
                    KindTag::Open => depth += 1,
                    KindTag::Close => depth = depth.saturating_sub(1),
                    KindTag::Other if depth == 0 && tok.raw_payload() == u32::from(b']') => {
                        closed_at = Some(pos + 1);
                        break;
                    }
                    KindTag::TextRun => {
                        extra_bumps += tok.raw_payload() as usize * 2 - 2;
                    }
                    KindTag::Word => {
                        if !tok.span.is_source() {
                            return Ok(false);
                        }
                        let s = tok.span.byte_start();
                        let wb = input.at(s..s + tok.span.len()).as_bytes();
                        if wb.len() >= 3
                            && matches!((wb[1], wb[2]), (b'i', b'f') | (b'e', b'l') | (b'f', b'i'))
                        {
                            return Ok(false);
                        }
                    }
                    _ => {}
                }
                pos += 1;
            }
            let Some(next_pos) = closed_at else {
                return Ok(false);
            };
            self.bumps += (next_pos - self.position) + extra_bumps;
            self.position = next_pos;
            self.expansion_call = None;
            self.mark_body_progress();
            skipped_opts += 1;
        }
    }

    /// Consumes a `[...]` optional argument without allocating a `Vec<Tok>`.
    pub fn skip_bracket_tokens(&mut self) -> R<bool> {
        self.take_option(&mut |_| {})
    }

    /// The tokens of a `[...]` argument without its brackets.
    pub fn bracket_tokens(&mut self) -> R<Option<Vec<Tok>>> {
        self.bracket_tokens_in(Conditionals::Evaluated)
    }

    /// The tokens of a `[...]` argument that keeps its conditionals.
    pub fn source_bracket_tokens(&mut self) -> R<Option<Vec<Tok>>> {
        self.bracket_tokens_in(Conditionals::Source)
    }

    fn bracket_tokens_in(&mut self, conditionals: Conditionals) -> R<Option<Vec<Tok>>> {
        let Some(option) = self.open_option(conditionals)? else {
            return Ok(None);
        };
        let mut tokens = Vec::new();
        self.option_text(&option, &mut |tok| tokens.push(tok))?;
        self.bump();
        Ok(Some(tokens))
    }

    pub fn take_option(&mut self, keep: &mut dyn FnMut(Tok)) -> R<bool> {
        let Some(option) = self.open_option(Conditionals::Evaluated)? else {
            return Ok(false);
        };
        keep(option.open);
        self.option_text(&option, keep)?;
        if let Some(close) = self.bump() {
            keep(close);
        }
        Ok(true)
    }

    /// True for a `[` that a `]` ends, false for a `[` that no `]` ends, and
    /// `None` when no `[` comes next. Pandoc reads a `[` that no `]` ends as
    /// text.
    pub fn option_is_closed(&self) -> Option<bool> {
        self.option_is_closed_with_newlines(1)
    }

    pub fn option_is_closed_with_newlines(&self, max_newlines: usize) -> Option<bool> {
        let (gap, _) = self.bracket_gap_with_newlines(max_newlines)?;
        Some(self.option_end_ahead(gap).is_some())
    }

    /// A caller can loop until no option with an end follows, so a search that
    /// the deadline stops must be an error.
    fn open_option(&mut self, conditionals: Conditionals) -> R<Option<OpenOption>> {
        let option = self.find_option(conditionals);
        if self.late.get() {
            return Err(Stop::Late);
        }
        Ok(option)
    }

    fn find_option(&mut self, conditionals: Conditionals) -> Option<OpenOption> {
        let (gap, _) = self.bracket_gap()?;
        let tokens = self.ahead_from(gap + 1);
        let end = self.option_end_in(&tokens, conditionals)?;
        let brackets_before_end = |conditionals| {
            self.chosen(&tokens, end + 1, conditionals)
                .filter(|(_, tok)| tok.is_other(']'))
                .position(|(at, _)| at == end)
        };
        let (conditionals, inner_brackets) = match brackets_before_end(conditionals) {
            Some(count) => (conditionals, count),
            None => (
                Conditionals::Source,
                brackets_before_end(Conditionals::Source)?,
            ),
        };
        for i in 0..gap {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                return None;
            }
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
    fn option_text(&mut self, option: &OpenOption, keep: &mut dyn FnMut(Tok)) -> R<()> {
        let mut inner_brackets = option.inner_brackets;
        for read in 0usize.. {
            #[cfg(feature = "test-hooks")]
            if let Some(step) = OPTION_TEXT_STEP.get() {
                step(read, self.context);
            }
            if read > 0
                && read.is_multiple_of(DEADLINE_ROUNDS)
                && self.context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            if option.conditionals == Conditionals::Evaluated
                && self.peek_raw().is_some_and(|tok| {
                    self.conditional_word(tok).is_some() || self.macro_opens(tok).is_some()
                })
                && (self.cold.read_conditional)(self)
            {
                continue;
            }
            if self.peek_raw().is_some_and(|tok| tok.is_other(']')) {
                if inner_brackets == 0 {
                    break;
                }
                inner_brackets -= 1;
            }
            let Some(tok) = self.bump() else {
                break;
            };
            keep(tok);
        }
        Ok(())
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
        self.read_changed_words();
        let opens_in_macro = conditionals == Conditionals::Evaluated && self.macros_open;
        let read_tokens = self.closes.is_empty(conditionals) || !self.pending.is_empty();
        if read_tokens && !opens_in_macro {
            let mut chosen = self.chosen(tokens, MAX_OPTION_TOKENS, conditionals);
            if let Ok(end) = first_option_end(&mut chosen)
                && !chosen.is_cut
            {
                return Some(end);
            }
        }
        if self.late.get() {
            return None;
        }
        let start = self.closes_at(tokens.place, conditionals);
        let pending = tokens.place.saturating_sub(self.tokens.len());
        if conditionals == Conditionals::Evaluated
            && (opens_in_macro || self.closes.has_pending_word(pending))
            && self.may_rescan()
        {
            let scanned = self.scanned.get();
            let end = option_end(self.chosen(tokens, usize::MAX, conditionals));
            self.charge_rescan(scanned);
            return end;
        }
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
        self.read_changed_words();
        ChosenTokens {
            parser: self,
            tokens: tokens.clone(),
            read: 0,
            count,
            conditionals,
            open: Vec::new(),
            without_end: 0,
            is_cut: false,
            macro_opens_by_word: HashMap::new(),
        }
    }

    pub fn chosen_after<'p>(
        &'p self,
        tokens: &Ahead<'p, 'a, 'c>,
        end: usize,
    ) -> ChosenTokens<'p, 'a, 'c> {
        let mut chosen = self.chosen(tokens, usize::MAX, Conditionals::Evaluated);
        while chosen.tokens.place > end && chosen.next().is_some() {}
        chosen
    }

    /// Pandoc reads `\ifthenelse` and `\ifpdf` as other commands.
    pub fn starts_conditional(&self, word: &str) -> bool {
        word.strip_prefix("if")
            .is_some_and(|name| is_tex_conditional(name) || self.flags.contains_key(name))
            || self.macros_open
                && self
                    .macros
                    .get(word)
                    .is_some_and(|body| body.is_conditional_word(self.input, &self.pool))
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
        let Some(option) = self.open_option(Conditionals::Evaluated)? else {
            return Ok(None);
        };
        let tokens = self.unrecorded(|parser| -> R<_> {
            let mut tokens = Vec::new();
            parser.option_text(&option, &mut |tok| tokens.push(tok))?;
            Ok(tokens)
        })?;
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
        if self.open_option(Conditionals::Evaluated)?.is_none() {
            return Ok(None);
        }
        let inlines = self.nested(|parser| parser.inlines(Until::Delimiter(']')))?;
        if self.peek_raw().is_some_and(|tok| tok.is_other(']')) {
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

pub fn flag_word(name: &str) -> Text {
    let mut word = Text::with_capacity(2 + name.len());
    word.push_str("if");
    word.push_str(name);
    word
}

pub fn is_tex_conditional(name: &str) -> bool {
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

/// The number of searches for a `\fi` that find none before the rest of an
/// option keeps its conditionals. Each search can read the full text.
const MAX_WITHOUT_END: usize = 8;

struct OpenOption {
    open: Tok,
    inner_brackets: usize,
    conditionals: Conditionals,
}

#[derive(Clone, Copy)]
struct OpenBranch {
    start: usize,
    divided: bool,
}

#[derive(Clone)]
pub struct ChosenTokens<'p, 'a, 'c> {
    parser: &'p Parser<'a, 'c>,
    tokens: Ahead<'p, 'a, 'c>,
    read: usize,
    count: usize,
    conditionals: Conditionals,
    /// The value is `None` for a conditional that Pandoc does not evaluate.
    open: Vec<Option<OpenBranch>>,
    /// The number of false conditionals that no `\fi` ends. Pandoc reads them
    /// as other commands.
    without_end: usize,
    /// True when `count` stopped the search for the end of a branch.
    is_cut: bool,
    macro_opens_by_word: HashMap<Text, usize>,
}

impl<'p, 'a, 'c> ChosenTokens<'p, 'a, 'c> {
    /// The index of the input token at `place`. The tokens of `pending` come
    /// before the next input token.
    fn index_of(&self, place: usize) -> usize {
        let index = self.parser.tokens.len().checked_sub(place);
        index.unwrap_or(self.parser.position)
    }

    /// True when the `\else` or `\fi` at `index` belongs to a conditional of
    /// `pending` or of a macro, and not to one of the input.
    fn ends_open(&self, index: usize) -> bool {
        let Some(Some(branch)) = self.open.last() else {
            return false;
        };
        let marks = self.parser.conditionals.get();
        let start = marks.and_then(|marks| marks.borrow().start_of(index));
        start.is_some_and(|start| start < branch.start)
    }

    fn open_branch(&mut self, place: usize, divided: bool) {
        let start = self.index_of(place);
        self.open.push(Some(OpenBranch { start, divided }));
    }

    pub fn pass_branch_end(&mut self, tokens: &mut Ahead<'p, 'a, 'c>) -> bool {
        let Some(&Some(branch)) = self.open.last() else {
            return false;
        };
        self.tokens = tokens.clone();
        let passes = match self.read().and_then(|tok| self.parser.tok_word(tok)) {
            Some("fi") => true,
            Some("else") => !branch.divided && self.pass_branch(false),
            _ => false,
        };
        if passes {
            self.open.pop();
            *tokens = self.tokens.clone();
        }
        passes
    }

    fn macro_opens(&mut self, tok: &'p Tok) -> Option<bool> {
        let parser = self.parser;
        if !parser.macros_open || tok.frozen {
            return None;
        }
        let word = parser.tok_word(tok)?;
        if let Some(&encoded) = self.macro_opens_by_word.get(word) {
            return match encoded {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            };
        }
        let opens = parser.macro_opens(tok);
        let encoded = match opens {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        self.macro_opens_by_word.insert(Text::from(word), encoded);
        opens
    }

    fn read(&mut self) -> Option<&'p Tok> {
        if self.read == self.count
            || self.parser.late.get()
            || self.read > 0 && self.read.is_multiple_of(DEADLINE_ROUNDS) && self.parser.is_late()
        {
            return None;
        }
        self.read += 1;
        self.tokens.next()
    }

    fn pass_branch(&mut self, to_else: bool) -> bool {
        let (start, read) = (self.tokens.clone(), self.read);
        let mut nesting = 0usize;
        let mut in_input = false;
        loop {
            if !in_input && self.tokens.place <= self.parser.tokens.len() {
                in_input = true;
                let from = self.index_of(self.tokens.place);
                let marks = self.parser.conditionals.get();
                if marks.is_some_and(|marks| {
                    self.parser
                        .branches_after(&marks.borrow(), from, nesting + 1)
                        .is_none()
                }) {
                    break;
                }
            }
            let Some(tok) = self.read() else {
                self.is_cut |= self.read == self.count;
                break;
            };
            match self.parser.tok_word(tok) {
                None => {}
                Some("fi") if nesting == 0 => return true,
                Some("fi") => nesting -= 1,
                Some("else") if nesting == 0 && to_else => {
                    self.open_branch(self.tokens.place, true);
                    return true;
                }
                Some("else") => {}
                Some(word) if self.parser.starts_conditional(word) => nesting += 1,
                Some(_) => {}
            }
        }
        (self.tokens, self.read) = (start, read);
        self.without_end += 1;
        if self.without_end == MAX_WITHOUT_END {
            self.conditionals = Conditionals::Source;
        }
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
            let next = in_input.and_then(|index| {
                let next = parser.after_conditional_word(index, tok)?;
                (!self.ends_open(index)).then_some(next)
            });
            if parser.late.get() {
                return None;
            }
            if let Some(next) = next {
                let next = parser.tokens.len() - next;
                while self.tokens.place > next && self.read().is_some() {}
                continue;
            }
            let evaluated = if let Some(value) = self.macro_opens(tok) {
                if value {
                    self.open_branch(place, false);
                }
                value || self.pass_branch(true)
            } else {
                match parser.conditional_word(tok) {
                    Some("fi") => self.open.pop().flatten().is_some(),
                    Some("else") => {
                        let branch = self.open.last().copied().flatten();
                        branch.is_some_and(|branch| !branch.divided)
                            && self.open.pop().is_some()
                            && self.pass_branch(false)
                    }
                    Some(word) if parser.starts_conditional(word) => {
                        let value = match in_input {
                            Some(_) => None,
                            None => (parser.cold.evaluated_condition)(parser, word),
                        };
                        if value == Some(false) {
                            self.pass_branch(true)
                        } else {
                            let start = self.index_of(place);
                            self.open.push(value.map(|_| OpenBranch {
                                start,
                                divided: false,
                            }));
                            value.is_some()
                        }
                    }
                    _ => false,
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
