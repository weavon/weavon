//! The glue argument of `\hskip` and `\vskip`, as Pandoc reads it.
//!
//! The glue is a length with optional `plus` and `minus` clauses, for
//! example `3pt plus 1pt minus .5pt`. A length is an optional `-`, a
//! number, and an optional unit. The unit is in the same word as the
//! number (`3pt`), or it is a control word (`3\baselineskip`).

use super::*;

/// The most tokens that one glue can take.
const MAX_GLUE_TOKENS: usize = 64;

/// `true` for a unit that can follow the digits of a length in the same word.
fn is_unit(word: &str) -> bool {
    weavon_ast::is_name!(
        word,
        "pt" | "pc" | "in" | "bp" | "cm" | "mm" | "dd" | "cc" | "sp" | "em" | "ex" | "mu"
    )
}

/// The index of the token where a glue stops the document. The error
/// names that token.
struct Stops(usize);

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// Reads the glue of `\hskip` or `\vskip`. A word with digits and a
    /// wrong unit stops the document. A clause that is not a glue clause
    /// stays in the text.
    pub(super) fn skip_glue(&mut self) -> R<()> {
        self.split_text_runs();
        let glue = self.glue_tokens_ahead();
        let (Ok(count) | Err(count)) = glue;
        for _ in 0..count {
            self.bump();
        }
        if glue.is_err() {
            return Err(self.unexpected_word());
        }
        Ok(())
    }

    /// The number of the next tokens that are a glue, or the index of the
    /// token where a wrong glue stops the document.
    pub(in super::super) fn glue_tokens_ahead(&self) -> Result<usize, usize> {
        let mut words = Vec::new();
        for tok in self.ahead().take(MAX_GLUE_TOKENS) {
            words.push((tok.kind(), self.tok_text(tok)));
        }
        glue_len(&words).or_else(|Stops(index)| match glue_register_len(&words) {
            Some(count) => Ok(count),
            None if self.native_features => Ok(0),
            None => Err(index),
        })
    }

    pub(in super::super) fn skip_dimension(
        &mut self,
        name: &str,
        source: &str,
        out: &mut Inlines,
    ) -> R<()> {
        if name == "kern" && !self.has_tex_length_ahead(0, true) {
            return self.unknown_inline(source, out);
        }
        self.start_record();
        let result: R<()> = (|| {
            if name == "kern" {
                self.skip_options()?;
                return self.tex_length();
            }
            self.skip_glue()
        })();
        let captured = self.stop_record();
        result?;
        if self.raw_tex() {
            let mut raw = Text::with_capacity(source.len() + captured.len());
            raw.push_str(source);
            raw.push_str(&captured);
            push_raw_latex_inline(out, raw);
        }
        Ok(())
    }

    pub(super) fn font_declaration(&mut self, source: &str, out: &mut Inlines) -> R<()> {
        self.split_text_runs();
        self.start_record();
        self.skip_word_spaces();
        if !self
            .peek_raw()
            .is_some_and(|tok| matches!(tok.kind(), Kind::Word | Kind::Symbol(_)))
        {
            let _ = self.stop_record();
            return self.unknown_inline(source, out);
        }
        self.bump();
        self.skip_word_spaces();
        if self.peek_raw().is_some_and(|tok| tok.is_other('=')) {
            self.bump();
            self.skip_word_spaces();
        }
        let mut rounds = Rounds::default();
        while let Some(&tok) = self.peek_raw() {
            self.round(&mut rounds)?;
            if matches!(
                tok.tag(),
                KindTag::Space
                    | KindTag::Newline
                    | KindTag::Par
                    | KindTag::Comment
                    | KindTag::Open
                    | KindTag::Close
            ) {
                break;
            }
            self.bump();
        }
        let mut look = self.ahead();
        let mut sp = 0usize;
        while look.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
            sp += 1;
        }
        if let Some(kw) = look.next()
            && kw.kind() == Kind::Letters
        {
            let kw_text = self.tok_text(kw);
            if kw_text == "scaled" {
                let mut sp2 = 0usize;
                while look.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
                    sp2 += 1;
                }
                let valid = match look.next() {
                    Some(tok) if tok.kind() == Kind::Letters => {
                        let t = self.tok_text(tok);
                        !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
                    }
                    Some(tok) if tok.tag() == KindTag::Word => true,
                    _ => false,
                };
                if valid {
                    for _ in 0..sp + 1 + sp2 {
                        self.bump();
                    }
                    if let Some(tok) = self.bump()
                        && tok.tag() == KindTag::Word
                        && self.peek_raw().is_some_and(|t| {
                            t.kind() == Kind::Letters
                                && self.tok_text(t).bytes().all(|b| b.is_ascii_digit())
                        })
                    {
                        self.bump();
                    }
                }
            } else if kw_text == "at" && self.has_tex_length_ahead(sp + 1, false) {
                for _ in 0..sp + 1 {
                    self.bump();
                }
                self.tex_length()?;
            }
        }
        let captured = self.stop_record();
        if self.raw_tex() {
            let mut raw = Text::with_capacity(source.len() + captured.len());
            raw.push_str(source);
            raw.push_str(&captured);
            push_raw_latex_inline(out, raw);
        }
        Ok(())
    }

    /// A box such as `\scalebox` in a paragraph. Pandoc drops a box that holds
    /// a block, such as a table. Native mode keeps the block.
    pub(super) fn box_command(&mut self, name: &str, source: &str, out: &mut Inlines) -> R<()> {
        if self.raw_tex() {
            return self.unknown_inline(source, out);
        }
        self.box_options(name)?;
        let content = if self.native_features {
            self.argument_inlines_untrimmed()?
        } else {
            self.box_inlines()?.unwrap_or_default()
        };
        out.append(Inlines(content));
        Ok(())
    }

    /// A box at the start of a block. Returns false when the box holds only
    /// inlines, so that it starts a paragraph.
    pub(in super::super) fn box_block_command(
        &mut self,
        name: &str,
        blocks: &mut Vec<Block>,
    ) -> R<bool> {
        let Some(start) = self.snapshot() else {
            return Ok(false);
        };
        self.bump();
        self.skip_overlay(true);
        let options = self.box_options(name);
        self.skip_blank();
        if options.is_err() || !self.as_ref().box_content().may_hold_block {
            self.restore(start);
            return Ok(false);
        }
        let Some(content) = self.snapshot() else {
            self.restore(start);
            return Ok(false);
        };
        if self.box_inlines()?.is_some() {
            self.restore(start);
            return Ok(false);
        }
        self.restore(content);
        self.argument_blocks_into(blocks)?;
        Ok(true)
    }

    fn box_options(&mut self, name: &str) -> R<()> {
        self.star();
        match name {
            "resizebox" => {
                self.box_length()?;
                self.box_length()
            }
            "scalebox" => {
                self.box_length()?;
                self.skip_options()
            }
            "rotatebox" => {
                self.skip_options()?;
                self.box_length()
            }
            _ => self.box_length(),
        }
    }

    fn box_length(&mut self) -> R<()> {
        if !self.native_features {
            self.as_ref().require_group_arg()?;
        }
        self.closed_argument()?;
        Ok(())
    }

    /// The inlines of the content of a box, where a blank line is a space, or
    /// `None` when the content holds a block.
    fn box_inlines(&mut self) -> R<Option<Vec<Inline>>> {
        self.skip_blank();
        let position = self.source_position();
        if position.is_some_and(|at| self.div_rule.failed.get(at).is_some()) {
            self.skip_box_group()?;
            return Ok(None);
        }
        let content = self.as_ref().box_content();
        if !content.may_hold_block && !content.has_blank_line {
            return self.argument_inlines_untrimmed().map(Some);
        }
        let start = if content.has_blank_line {
            None
        } else {
            self.snapshot()
        };
        let tokens = match start {
            Some(_) => None,
            None => Some(self.box_tokens()?),
        };
        let outer = std::mem::replace(&mut self.div_rule.drops_error_text, true);
        let inlines = match tokens {
            Some(tokens) => self.with_tokens(tokens, |parser| parser.argument_inlines_untrimmed()),
            None => self.argument_inlines_untrimmed(),
        };
        self.div_rule.drops_error_text = outer;
        match inlines {
            Ok(inlines) => Ok(Some(inlines)),
            Err(Stop::Unexpected(_)) => {
                if let Some(start) = start {
                    self.restore(start);
                    self.skip_box_group()?;
                }
                if let Some(position) = position {
                    self.div_rule.failed.insert(position, ());
                }
                Ok(None)
            }
            Err(other) => Err(other),
        }
    }

    /// Passes over the group of a box. It jumps to the end of the group, so
    /// that boxes in boxes do not read the inner tokens once for each level.
    fn skip_box_group(&mut self) -> R<()> {
        if self.pending.is_empty()
            && self.skips.is_empty()
            && self.recorders.is_empty()
            && let Some(end) = self.group_ends().of(self.position)
            && let Some(&close) = self.tokens.get(end)
        {
            self.record_source_end(close);
            self.position = end + 1;
            self.bumps += 1;
            self.expansion_call = None;
            return Ok(());
        }
        self.closed_argument()?;
        Ok(())
    }

    /// Takes the group of a box, with a space for each blank line.
    fn box_tokens(&mut self) -> R<Vec<Tok>> {
        let space = self.synthetic(Kind::Space, " ")?;
        let mut tokens = vec![self.synthetic(Kind::Open, "{")?];
        for tok in self.closed_argument()? {
            let is_blank_line = self.as_ref().is_blank_line(&tok);
            tokens.push(if is_blank_line { space } else { tok });
        }
        tokens.push(self.synthetic(Kind::Close, "}")?);
        Ok(tokens)
    }
}

/// The number of tokens of the glue at the start of `words`.
fn glue_len(words: &[(Kind, &str)]) -> Result<usize, Stops> {
    let mut end = length(words, 0)?.ok_or_else(|| Stops(skip_signs_and_blank(words, 0)))?;
    loop {
        let at = skip_spaces(words, end);
        if !matches!(words.get(at), Some((Kind::Letters, "plus" | "minus"))) {
            return Ok(end);
        }
        match length(words, at + 1) {
            Ok(Some(next)) => end = next,
            _ => return Ok(end),
        }
    }
}

fn skip_signs_and_blank(words: &[(Kind, &str)], mut at: usize) -> usize {
    loop {
        at = skip_blank(words, at);
        if matches!(words.get(at), Some((Kind::Other('+' | '-'), _))) {
            at += 1;
        } else {
            return at;
        }
    }
}

fn length(words: &[(Kind, &str)], start: usize) -> Result<Option<usize>, Stops> {
    let mut at = skip_signs_and_blank(words, start);
    let point = |at: usize| match (words.get(at), words.get(at + 1)) {
        (Some((Kind::Other('.'), _)), Some(&(Kind::Letters, text))) => Some(Some(text)),
        (Some((Kind::Other('.'), _)), _) => Some(None),
        _ => None,
    };
    let (unit, frac_at) = match words.get(at) {
        Some(&(Kind::Letters, text)) if text.starts_with(|c: char| c.is_ascii_digit()) => {
            at += 1;
            match (without_digits(text), point(at)) {
                ("", Some(Some(fraction))) => {
                    let frac_tok = at + 1;
                    at += 2;
                    (without_digits(fraction), Some(frac_tok))
                }
                (unit, _) => (unit, None),
            }
        }
        _ => match point(at) {
            Some(Some(fraction)) => {
                let frac_tok = at + 1;
                at += 2;
                (without_digits(fraction), Some(frac_tok))
            }
            Some(None) => return Err(Stops(at + 1)),
            None => return Ok(None),
        },
    };
    if !unit.is_empty() {
        let stripped = unit.strip_prefix("true").unwrap_or(unit);
        if unit == "true" {
            let after_sp = skip_spaces(words, at);
            if let Some(&(Kind::Letters, next_unit)) = words.get(after_sp)
                && is_unit(next_unit)
            {
                return Ok(Some(after_sp + 1));
            }
        }
        if is_unit(stripped) {
            return Ok(Some(at));
        }
        return Err(Stops(frac_at.unwrap_or(at)));
    }
    let after_sp = skip_spaces(words, at);
    if matches!(words.get(after_sp), Some((Kind::Letters, "true"))) {
        let after_true = skip_spaces(words, after_sp + 1);
        if let Some(&(Kind::Letters, next_unit)) = words.get(after_true)
            && is_unit(next_unit)
        {
            return Ok(Some(after_true + 1));
        }
    }
    if matches!(words.get(at), Some((Kind::Word, _))) {
        return Ok(Some(skip_spaces(words, at + 1)));
    }
    Ok(Some(at))
}

/// The unit after the digits at the start of `text`.
fn without_digits(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_ascii_digit())
}

fn skip_spaces(words: &[(Kind, &str)], mut at: usize) -> usize {
    while matches!(words.get(at), Some((Kind::Space, _))) {
        at += 1;
    }
    at
}

fn skip_blank(words: &[(Kind, &str)], mut at: usize) -> usize {
    while matches!(
        words.get(at),
        Some((Kind::Space | Kind::Newline | Kind::Comment, _))
    ) {
        at += 1;
    }
    at
}

fn glue_register_len(words: &[(Kind, &str)]) -> Option<usize> {
    let mut at = skip_blank(words, 0);
    if matches!(words.get(at), Some((Kind::Other('-'), _))) {
        at += 1;
    }
    match words.get(at) {
        Some((Kind::Word, _)) => Some(skip_spaces(words, at + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, length};

    #[test]
    fn a_length_ends_after_a_whole_unit() {
        let after_true = |unit| {
            let words = [
                (Kind::Letters, "2"),
                (Kind::Letters, "true"),
                (Kind::Letters, unit),
            ];
            length(&words, 0).ok().flatten()
        };
        assert_eq!(after_true("pt"), Some(3));
        for part in ["p", "m", "t p", ""] {
            assert_eq!(after_true(part), Some(1), "{part}");
        }
    }
}
