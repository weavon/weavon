//! The glue argument of `\hskip` and `\vskip`, as Pandoc reads it.
//!
//! The glue is a length with optional `plus` and `minus` clauses, for
//! example `3pt plus 1pt minus .5pt`. A length is an optional `-`, a
//! number, and an optional unit. The unit is in the same word as the
//! number (`3pt`), or it is a control word (`3\baselineskip`).

use super::*;

/// The most tokens that one glue can take.
const MAX_GLUE_TOKENS: usize = 64;

/// The units that can follow the digits of a length in the same word.
const UNITS: [&str; 12] = [
    "pt", "pc", "in", "bp", "cm", "mm", "dd", "cc", "sp", "em", "ex", "mu",
];

/// The index of the token where a glue stops the document. The error
/// names that token.
struct Stops(usize);

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// Reads the glue of `\hskip` or `\vskip`. A word with digits and a
    /// wrong unit stops the document. A clause that is not a glue clause
    /// stays in the text.
    pub(super) fn skip_glue(&mut self) -> R<()> {
        self.split_text_runs();
        let mut words = Vec::new();
        for tok in self.ahead().take(MAX_GLUE_TOKENS) {
            words.push((tok.kind(), self.tok_text(tok)));
        }
        let (count, stops) = match glue_len(&words) {
            Ok(count) => (count, false),
            Err(Stops(index)) => {
                if let Some(reg_len) = glue_register_len(&words) {
                    (reg_len, false)
                } else if self.native_features {
                    (0, false)
                } else {
                    (index, true)
                }
            }
        };
        for _ in 0..count {
            self.bump();
        }
        if stops {
            return Err(self.unexpected_word());
        }
        Ok(())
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
                && UNITS.contains(&next_unit)
            {
                return Ok(Some(after_sp + 1));
            }
        }
        if UNITS.contains(&stripped) {
            return Ok(Some(at));
        }
        return Err(Stops(frac_at.unwrap_or(at)));
    }
    let after_sp = skip_spaces(words, at);
    if matches!(words.get(after_sp), Some((Kind::Letters, "true"))) {
        let after_true = skip_spaces(words, after_sp + 1);
        if let Some(&(Kind::Letters, next_unit)) = words.get(after_true)
            && UNITS.contains(&next_unit)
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
