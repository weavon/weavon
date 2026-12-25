use super::*;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn option_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        self.option_inlines_with_newlines(1)
    }

    pub(super) fn option_inlines_after_option(&mut self) -> R<Option<Vec<Inline>>> {
        self.option_inlines_with_newlines(usize::MAX)
    }

    fn option_inlines_with_newlines(&mut self, max_newlines: usize) -> R<Option<Vec<Inline>>> {
        if self.option_is_closed_with_newlines(max_newlines) != Some(true) {
            return Ok(None);
        }
        for _ in 0..self
            .bracket_gap_with_newlines(max_newlines)
            .map_or(0, |(gap, _)| gap)
        {
            self.bump();
        }
        let mut tokens = Vec::new();
        self.unrecorded(|parser| parser.take_option(&mut |tok| tokens.push(tok)))?;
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
}

impl<'a, 'c> ColdRef<'_, 'a, 'c> {
    /// Pandoc does not expand a macro with an optional argument before a `[`
    /// after spaces/comments/one line end that no `]` ends.
    pub(super) fn open_option_after_word(&self) -> bool {
        let mut tokens = self.ahead_from(1);
        skip_option_gap(&mut tokens, 1);
        !self.native_features
            && tokens.next_if(|tok| tok.is_other('[')).is_some()
            && self.option_end_in(&tokens, Conditionals::Source).is_none()
    }
}
