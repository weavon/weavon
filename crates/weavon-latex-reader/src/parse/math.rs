use super::*;
use weavon_core::shared::text_from;

impl<'a, 'c> Cold<'_, 'a, 'c> {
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
            None => self.math_ends_in_expansion()?,
        };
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

    pub(super) fn math_until(
        &mut self,
        close: Kind,
        math: MathType,
        start: Option<Origin>,
    ) -> R<Inline> {
        let previous = self.math_mode.replace(true);
        let result = self.math_tokens_until(close, start);
        self.math_mode = previous;
        Ok(Inline::Math(math, result?))
    }

    fn math_tokens_until(&mut self, close: Kind, start: Option<Origin>) -> R<Text> {
        self.expand()?;
        let first = self.peek_raw().copied();
        let second = self.ahead().nth(1).copied();
        let mut text = Text::default();
        let mut previous_word = false;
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
        }
        Ok(trim_latex_math(&text))
    }
}

fn trim_latex_math(raw: &str) -> Text {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if raw.contains('\n') {
            Text::new("\n")
        } else {
            Text::default()
        };
    }
    let lead_nl = raw
        .get(..raw.len() - raw.trim_start().len())
        .is_some_and(|head| head.contains('\n'));
    let tail_nl = raw
        .get(raw.trim_end().len()..)
        .is_some_and(|tail| tail.contains('\n'));
    let trail_space = !tail_nl && trimmed.ends_with('\\');
    if !lead_nl && !tail_nl && !trail_space {
        return text_from(trimmed);
    }
    let mut out = Text::with_capacity(
        usize::from(lead_nl) + trimmed.len() + usize::from(tail_nl || trail_space),
    );
    if lead_nl {
        out.push('\n');
    }
    out.push_str(trimmed);
    if tail_nl {
        out.push('\n');
    } else if trail_space {
        out.push(' ');
    }
    out
}
