//! The `[...]` options of commands: where an option ends, its tokens and
//! its inlines.

use std::num::NonZeroU32;

use super::*;
use weavon_ast::slicing::SliceExt as _;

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
        let mut tokens = self.scan().peekable();
        let gap = skip_option_gap(&mut tokens, usize::MAX);
        tokens
            .next()
            .filter(|tok| tok.kind() == Kind::Other('['))
            .map(|_| gap)
    }

    /// The `[...]` argument of `\caption` and of a macro: Pandoc reads it
    /// after spaces, but not after a line end.
    pub fn bracket_tokens_on_line(&mut self) -> Option<Vec<Tok>> {
        if self.bracket_gap().is_some_and(|(_, line_end)| line_end) {
            return None;
        }
        self.bracket_tokens()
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
        let (_, inner_brackets) = self.open_option()?;
        let mut tokens = Vec::new();
        self.option_text(inner_brackets, &mut |tok| tokens.push(tok));
        self.bump();
        Some(tokens)
    }

    pub fn take_option(&mut self, keep: &mut dyn FnMut(Tok)) -> bool {
        let Some((open, inner_brackets)) = self.open_option() else {
            return false;
        };
        keep(open);
        self.option_text(inner_brackets, keep);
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

    fn open_option(&mut self) -> Option<(Tok, usize)> {
        let (gap, _) = self.bracket_gap()?;
        let end = self.option_end_ahead(gap)?;
        let inner_brackets = self
            .scan()
            .skip(gap + 1)
            .take(end)
            .filter(|tok| tok.kind() == Kind::Other(']'))
            .count();
        for _ in 0..gap {
            self.bump();
        }
        Some((self.bump()?, inner_brackets))
    }

    /// Consumes the text of an option up to the `]` that ends it, and gives
    /// each token to `keep`.
    fn option_text(&mut self, mut inner_brackets: usize, keep: &mut dyn FnMut(Tok)) {
        loop {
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
        self.option_end_of(&self.scan().skip(offset + 1))
    }

    pub fn option_end_of<'t>(
        &self,
        tokens: &(impl Iterator<Item = &'t Tok> + Clone),
    ) -> Option<usize> {
        if plain_scans() {
            return option_end(tokens.clone());
        }
        if self.option_ends.get().is_none()
            && let Ok(end) = first_option_end(tokens.clone().take(MAX_OPTION_TOKENS))
        {
            return Some(end);
        }
        let rest = match tokens.size_hint() {
            (low, Some(high)) if low == high => low,
            _ => tokens.clone().count(),
        };
        self.far_option_end(rest)
    }

    fn far_option_end(&self, rest: usize) -> Option<usize> {
        let input = self.option_ends.get_or_init(|| {
            let mut ends = vec![OptionEnd::default()];
            for tok in self.tokens.iter().rev() {
                ends.push(OptionEnd::new(tok, ends.len(), |at| ends.copy_at(at)));
            }
            ends
        });
        let rest_of_input = self.tokens.len().saturating_sub(self.raw_position());
        let input = input.get(..=rest_of_input).unwrap_or_default();
        let mut pending = self.pending_option_ends.borrow_mut();
        for tok in self.pending.get(pending.len()..).unwrap_or_default() {
            self.scanned.set(self.scanned.get() + 1);
            let end = OptionEnd::new(tok, input.len() + pending.len(), |at| {
                OptionEnd::find(input, &pending, at)
            });
            pending.push(end);
        }
        let bracket = OptionEnd::find(input, &pending, rest).bracket_from_end?;
        Some(rest - bracket.get() as usize)
    }

    /// The inlines of a `[...]` option, as Pandoc reads most options. Only
    /// `{` and `}` nest in the option. Its text is a paragraph that ends at a
    /// token that starts no inline, such as a `}` or a blank line. The raw
    /// text holds the option as this parse reads it, with its macros
    /// expanded. The option is not a group, so a definition in it stays
    /// after it.
    pub fn bracket_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        let Some((_, inner_brackets)) = self.open_option() else {
            return Ok(None);
        };
        let tokens = self.unrecorded(|parser| {
            let mut tokens = Vec::new();
            parser.option_text(inner_brackets, &mut |tok| tokens.push(tok));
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
        if self.open_option().is_none() {
            return Ok(None);
        }
        let inlines = self.nested(|parser| parser.inlines(Until::Bracket))?;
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

/// The index of the `]` that ends an option whose text starts with
/// `tokens`, or `None` when no `]` ends it. As in Pandoc, only `{` and `}`
/// nest in an option, and a `{` that no `}` closes is plain text.
fn option_end<'t>(tokens: impl Iterator<Item = &'t Tok> + Clone) -> Option<usize> {
    match first_option_end(tokens.clone()) {
        Ok(end) => return Some(end),
        Err(0) => return None,
        Err(_) => {}
    }
    let mut open = Vec::new();
    for (index, tok) in tokens.clone().enumerate() {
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
    for (index, tok) in tokens.enumerate() {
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
fn first_option_end<'t>(tokens: impl Iterator<Item = &'t Tok>) -> Result<usize, usize> {
    let mut depth = 0usize;
    for (index, tok) in tokens.enumerate() {
        match tok.literal_kind() {
            Kind::Open => depth += 1,
            Kind::Close => depth = depth.saturating_sub(1),
            Kind::Other(']') if depth == 0 => return Ok(index),
            _ => {}
        }
    }
    Err(depth)
}

#[derive(Clone, Copy, Default)]
pub struct OptionEnd {
    bracket_from_end: Option<NonZeroU32>,
    brace_from_end: Option<NonZeroU32>,
}

impl OptionEnd {
    fn new(tok: &Tok, at: usize, find: impl Fn(usize) -> Self) -> Self {
        let next = find(at - 1);
        let at = NonZeroU32::new(at as u32);
        match tok.literal_kind() {
            Kind::Other(']') => Self {
                bracket_from_end: at,
                ..next
            },
            Kind::Close => Self {
                brace_from_end: at,
                ..next
            },
            Kind::Open => next
                .brace_from_end
                .map_or(next, |brace| find(brace.get() as usize - 1)),
            _ => next,
        }
    }

    fn find(input: &[Self], pending: &[Self], at: usize) -> Self {
        let entry = at
            .checked_sub(input.len())
            .map_or_else(|| input.get(at), |above| pending.get(above));
        entry.copied().unwrap_or_default()
    }
}
