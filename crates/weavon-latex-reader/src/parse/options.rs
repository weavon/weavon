//! The `[...]` options of commands. Pandoc reads a `[` that no `]` ends as
//! text, so each method here reads an option only when it is closed. The
//! methods hide the methods of `Parser` with the same name, which take the
//! rest of the input as the option.

use super::*;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// Whether a `]` ends the option that comes next, if one comes.
    pub(super) fn option_is_closed(&self) -> Option<bool> {
        let (gap, _) = self.bracket_gap()?;
        Some(self.option_end_ahead(gap).is_some())
    }

    fn closed_option_ahead(&self) -> bool {
        self.option_is_closed() == Some(true)
    }

    pub(super) fn skip_options(&mut self) -> R<()> {
        let mut rounds = Rounds::default();
        while self.closed_option_ahead() {
            self.round(&mut rounds)?;
            self.skip_bracket_tokens();
        }
        Ok(())
    }

    pub(super) fn bracket_tokens(&mut self) -> Option<Vec<Tok>> {
        self.closed_option_ahead()
            .then(|| self.0.bracket_tokens())
            .flatten()
    }

    pub(super) fn bracket_tokens_on_line(&mut self) -> Option<Vec<Tok>> {
        self.closed_option_ahead()
            .then(|| self.0.bracket_tokens_on_line())
            .flatten()
    }

    pub(super) fn bracket_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        if self.closed_option_ahead() {
            self.0.bracket_inlines()
        } else {
            Ok(None)
        }
    }

    /// `bracket_inlines` with the spaces at the ends of the option.
    pub(super) fn option_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        if !self.closed_option_ahead() {
            return Ok(None);
        }
        for _ in 0..self.bracket_gap().map_or(0, |(gap, _)| gap) {
            self.bump();
        }
        let mut tokens = Vec::new();
        self.unrecorded(|parser| parser.take_option(|tok| tokens.push(tok)));
        let close = tokens.pop();
        let inlines = self.with_tokens(tokens, |parser| {
            parser.bump();
            let inlines = parser.inlines(Until::Paragraph)?;
            while parser.bump().is_some() {}
            Ok(inlines)
        })?;
        self.with_tokens(Vec::from_iter(close), |parser| {
            parser.bump();
            Ok(())
        })?;
        Ok(Some(self.finish_inlines(inlines)))
    }

    pub(super) fn inlines_until_bracket(&mut self, trim: bool) -> R<Option<Vec<Inline>>> {
        if self.closed_option_ahead() {
            self.0.inlines_until_bracket(trim)
        } else {
            Ok(None)
        }
    }
}
