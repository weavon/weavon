use super::*;
use weavon_core::shared::nfc;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// An accent command whose name is a letter. Pandoc reads one argument
    /// as inlines and puts the accent on the first character of a leading
    /// `Str`. The combining mark stays alone when the argument is absent or
    /// gives no text.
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

    /// Moves to the argument of an accent. False, with the blank lines not
    /// read, when no argument follows.
    fn accent_argument_ahead(&mut self) -> R<bool> {
        self.skip_spaces();
        self.expand()?;
        if self
            .peek_raw()
            .is_some_and(|tok| tok.tag() == KindTag::Par && !self.tok_text(tok).starts_with('\\'))
        {
            let blank = |tok: &Tok| tok.tag() == KindTag::Par || is_option_space(tok.tag());
            let next = self.scan().find(|tok| !blank(tok));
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
