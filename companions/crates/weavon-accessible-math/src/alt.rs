//! Text alternatives for HTML and PDF.

use crate::mathml::{self, MathNode};
use crate::speech::{MathSpeechEngine, SpeechError};

/// The words for a formula, ready for a writer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AltText {
    /// The words.
    pub text: String,
    /// The language of the words as a BCP 47 tag.
    pub language: String,
}

impl AltText {
    /// Asks an engine for the words.
    ///
    /// # Errors
    ///
    /// The engine cannot read the formula.
    pub fn new(engine: &dyn MathSpeechEngine, formula: &MathNode) -> Result<Self, SpeechError> {
        Ok(Self {
            text: engine.speak(formula)?,
            language: engine.language().to_owned(),
        })
    }

    /// The HTML attribute with its name and its quotation marks, for example
    /// `aria-label="x squared"`.
    #[must_use]
    pub fn aria_label(&self) -> String {
        mathml::attribute("aria-label", &self.text)
            .trim_start()
            .to_owned()
    }

    /// The `math` element of the formula with the `aria-label` attribute.
    #[must_use]
    pub fn label(&self, formula: &MathNode) -> String {
        formula.to_mathml_with(&mathml::attribute("aria-label", &self.text))
    }

    /// The PDF text string with its delimiters.
    ///
    /// It is the value of `/ActualText` or `/Alt`. PDF/UA-1 needs `/Alt` on
    /// each `Formula` structure element.
    #[must_use]
    pub fn pdf_string(&self) -> String {
        if self.text.chars().all(|ch| matches!(ch, ' '..='~')) {
            let mut out = String::from("(");
            for ch in self.text.chars() {
                if matches!(ch, '(' | ')' | '\\') {
                    out.push('\\');
                }
                out.push(ch);
            }
            out.push(')');
            return out;
        }
        let units: String = self
            .text
            .encode_utf16()
            .map(|unit| format!("{unit:04X}"))
            .collect();
        format!("<FEFF{units}>")
    }
}
