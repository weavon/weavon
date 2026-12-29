#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "Invalid fixture data must stop the test"
)]
#![allow(dead_code, reason = "each test file uses a part of this module")]

use weavon_accessible_math::lower;
use weavon_accessible_math::mathml::{Display, MathNode};
use weavon_accessible_math::speech::EnglishSpeech;

pub(crate) fn latex(source: &str) -> MathNode {
    lower::latex(source, Display::Inline).unwrap_or_else(|error| panic!("{source}: {error}"))
}

pub(crate) fn omml(content: &str) -> MathNode {
    let source = format!("<m:oMath>{content}</m:oMath>");
    lower::omml(&source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

pub(crate) fn mathml(content: &str) -> MathNode {
    let source = format!("<math>{content}</math>");
    let formula = MathNode::parse(&source).unwrap_or_else(|error| panic!("{source}: {error}"));
    formula.canonical()
}

pub(crate) fn content(formula: &MathNode) -> String {
    let source = formula.to_mathml();
    let start = source.find('>').expect("the source has a start tag") + 1;
    source[start..].trim_end_matches("</math>").to_owned()
}

pub(crate) fn words(formula: &MathNode) -> String {
    EnglishSpeech.words(formula)
}
