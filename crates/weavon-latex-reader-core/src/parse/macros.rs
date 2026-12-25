//! The macros of the document, and the conditionals that their bodies open.

use std::sync::OnceLock;

use super::*;

#[derive(Debug, Clone)]
pub struct Macro {
    pub parameters: usize,
    pub default: Option<Vec<Tok>>,
    pub signature: Option<Arc<Signature>>,
    pub body: Arc<[Tok]>,
    pub delimiters: Option<Arc<Delimiters>>,
    /// True when a `\usepackage` file defined the macro.
    pub from_package: bool,
    pub facts: BodyFacts,
}

/// What the body of a macro holds. A copy of the macro keeps the results, so
/// many `\let` commands read a long body one time.
#[derive(Debug, Clone, Default)]
pub struct BodyFacts {
    is_plain_text: OnceLock<bool>,
    has_conditional_word: OnceLock<bool>,
}

impl Macro {
    pub fn has_no_arguments(&self) -> bool {
        self.parameters == 0
            && self.default.is_none()
            && self.signature.is_none()
            && self.delimiters.is_none()
    }

    /// True when the macro stands for one conditional of TeX, such as
    /// `\def\t{\iftrue}`. Pandoc then looks for its `\fi` also in a branch
    /// that it passes over.
    pub fn is_conditional_word(&self, input: &str, pool: &TextPool) -> bool {
        let Some((word, spaces)) = self.body.split_first() else {
            return false;
        };
        self.has_no_arguments()
            && spaces.iter().all(|tok| tok.tag() == KindTag::Space)
            && word
                .word(input, pool)
                .and_then(|word| word.strip_prefix("if"))
                .is_some_and(is_tex_conditional)
    }

    pub fn gives_plain_text(&self) -> bool {
        self.has_no_arguments()
            && *self.facts.is_plain_text.get_or_init(|| {
                let plain = |tok: &Tok| matches!(tok.tag(), KindTag::Letters | KindTag::Space);
                self.body.iter().all(plain)
            })
    }
}

impl Parser<'_, '_> {
    /// The value of the conditional that the macro `tok` opens and does not end,
    /// as for `\def\t{\iftrue}`. `None` for each other token.
    pub fn macro_opens(&self, tok: &Tok) -> Option<bool> {
        if !self.macros_open || tok.frozen {
            return None;
        }
        let mut fuel = MAX_OPTION_TOKENS;
        self.body_opens(self.simple_macro(tok)?, &mut fuel).ok()?
    }

    fn simple_macro(&self, tok: &Tok) -> Option<&Macro> {
        let definition = self.macros.get(self.tok_word(tok)?)?;
        definition.has_no_arguments().then_some(definition)
    }

    /// The conditional that the body of a macro opens. An error for a body with
    /// another conditional word or with a `]`, and for one that uses all the
    /// `fuel`.
    fn body_opens(&self, definition: &Macro, fuel: &mut usize) -> Result<Option<bool>, ()> {
        let tokens = definition.body.len();
        *fuel = fuel.checked_sub(tokens + 1).ok_or(())?;
        self.scanned.set(self.scanned.get() + tokens);
        let mut opened = None;
        for tok in &*definition.body {
            let opens = if tok.is_other(']') {
                return Err(());
            } else if let Some(definition) = self.simple_macro(tok) {
                self.body_opens(definition, fuel)?
            } else if let Some(word) = self.conditional_word(tok) {
                let value = (self.cold.evaluated_condition)(self, word);
                if value.is_none()
                    && (matches!(word, "else" | "fi") || self.starts_conditional(word))
                {
                    return Err(());
                }
                value
            } else {
                None
            };
            if opens.is_some() && opened.replace(opens).is_some() {
                return Err(());
            }
        }
        Ok(opened.flatten())
    }

    pub fn define_macro(
        &mut self,
        name: Text,
        definition: Macro,
        level: u32,
        global: bool,
    ) -> R<()> {
        let was_conditional = self.starts_conditional(&name);
        let has_cond = if let Some(&cached) = definition.facts.has_conditional_word.get() {
            cached
        } else {
            let mut found = false;
            for (i, tok) in definition.body.iter().enumerate() {
                if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                    && self.context.check_deadline().is_err()
                {
                    return Err(Stop::Late);
                }
                if self.conditional_word(tok).is_some() {
                    found = true;
                    break;
                }
            }
            let _ = definition.facts.has_conditional_word.set(found);
            found
        };
        self.macros_open |= has_cond;
        self.macros.define(name.clone(), definition, level, global);
        if self.starts_conditional(&name) != was_conditional {
            self.changed_words.push(name);
        }
        Ok(())
    }
}
