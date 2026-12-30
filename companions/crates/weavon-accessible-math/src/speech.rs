//! Words for formulas.

use std::fmt;

use crate::mathml::MathNode;

mod english;

/// An engine that turns formulas into speech, and into braille when it can.
///
/// The built-in engine is [`EnglishSpeech`]. An adapter for a larger engine
/// implements this trait and keeps its own settings, for example the speech
/// style and the braille code.
///
/// The formula goes to the engine as a tree. An engine that reads MathML
/// source takes [`MathNode::to_mathml`].
pub trait MathSpeechEngine {
    /// The language of the speech as a BCP 47 tag, for example `en`.
    ///
    /// Put it in the `lang` attribute or the PDF `/Lang` entry when the
    /// document has a different language.
    fn language(&self) -> &str;

    /// The words for a formula.
    ///
    /// # Errors
    ///
    /// The engine cannot read the formula.
    fn speak(&self, formula: &MathNode) -> Result<String, SpeechError>;

    /// The formula in Unicode braille patterns, or `None` when the engine has
    /// no braille.
    ///
    /// # Errors
    ///
    /// The engine has braille but cannot read the formula.
    fn braille(&self, formula: &MathNode) -> Result<Option<String>, SpeechError> {
        let _ = formula;
        Ok(None)
    }
}

/// The message of an engine that cannot read a formula.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeechError(pub String);

impl fmt::Display for SpeechError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the speech engine cannot read the formula: {}", self.0)
    }
}

impl std::error::Error for SpeechError {}

/// The built-in engine. It needs no data files and it always has an answer.
///
/// The words follow the structure of the formula and do not guess its subject.
/// A part that has more than one symbol gets an end word, such as `end root`,
/// so a listener can hear where it stops. A capital letter gets the word `cap`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnglishSpeech;

impl EnglishSpeech {
    /// The words for a formula.
    #[must_use]
    pub fn words(self, formula: &MathNode) -> String {
        english::words(&formula.canonical())
    }
}

impl MathSpeechEngine for EnglishSpeech {
    fn language(&self) -> &str {
        "en"
    }

    fn speak(&self, formula: &MathNode) -> Result<String, SpeechError> {
        Ok(self.words(formula))
    }
}
