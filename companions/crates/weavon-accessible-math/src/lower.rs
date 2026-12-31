//! Conversion of the math of a source format to a Presentation MathML tree.
//!
//! The result is in canonical form. A construct that the conversion does not
//! know is an error with its position. It is never dropped, because a reader
//! who listens to the formula cannot see that a part is missing.

use crate::error::{MAX_DEPTH, Problem, SourceError, fail};
use crate::mathml::{Display, MathNode};

mod latex;
mod omml;

/// Converts LaTeX math.
///
/// The source is the content of the formula without its delimiters, as in the
/// math of LaTeX and Markdown. Macros of the document must be expanded.
///
/// # Errors
///
/// The source is not valid, or it has a command or an environment that the
/// conversion does not know.
pub fn latex(source: &str, display: Display) -> Result<MathNode, SourceError> {
    let body = latex::formula(source)?;
    canonical_within_depth(&MathNode::Math { display, body })
}

/// Converts Office Math Markup Language, the math of Word.
///
/// The source is one `m:oMath` or `m:oMathPara` element. A paragraph gives a
/// displayed formula. Deleted text of tracked changes is not part of it.
///
/// # Errors
///
/// The source is not well-formed XML, or it has an element that has no meaning
/// in a formula.
pub fn omml(source: &str) -> Result<MathNode, SourceError> {
    canonical_within_depth(&omml::formula(source)?)
}

fn canonical_within_depth(formula: &MathNode) -> Result<MathNode, SourceError> {
    let formula = formula.canonical();
    if formula.depth() > MAX_DEPTH {
        return fail(0, Problem::TooDeep);
    }
    Ok(formula)
}
