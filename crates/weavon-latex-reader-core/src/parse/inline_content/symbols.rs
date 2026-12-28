use super::*;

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
            '(' => out.push((self.cold.math_until)(
                self,
                Kind::Symbol(')'),
                MathType::InlineMath,
                None,
            )?),
            '[' => out.push((self.cold.math_until)(
                self,
                Kind::Symbol(']'),
                MathType::DisplayMath,
                None,
            )?),
            '^' | '~'
                if self.code_text > 0
                    && self
                        .peek_raw()
                        .is_some_and(|tok| tok.tag() == KindTag::Close) =>
            {
                out.push_char(c);
            }
            '\'' | '`' | '^' | '"' | '~' | '=' | '.' | '|' => self.accent(c, out)?,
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

    #[cold]
    #[inline(never)]
    pub fn accent(&mut self, accent: char, out: &mut Inlines) -> R<()> {
        (self.cold.accent)(self, accent, out)
    }
}
