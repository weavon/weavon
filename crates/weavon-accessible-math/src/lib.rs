#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Math for readers who listen to a document or read it in braille.
//!
//! - [`lower`] reads the math of a source format, LaTeX or Word, and gives a
//!   Presentation MathML tree.
//! - [`mathml`] has the tree, reads and writes MathML, and makes the canonical
//!   form.
//! - [`speech`] turns a tree into words. The trait
//!   [`MathSpeechEngine`](speech::MathSpeechEngine) is the connection for a
//!   larger engine such as `MathCAT`.
//! - [`alt`] writes the words as an HTML `aria-label` attribute or as a PDF
//!   text string.
//! - [`equiv`] scores a recognized formula against the correct one.
//!
//! ```
//! use weavon_accessible_math::alt::AltText;
//! use weavon_accessible_math::lower;
//! use weavon_accessible_math::mathml::Display;
//! use weavon_accessible_math::speech::EnglishSpeech;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let formula = lower::latex(r"\sqrt{x^2+1}", Display::Inline)?;
//! let alt = AltText::new(&EnglishSpeech, &formula)?;
//! assert_eq!(alt.text, "square root of x squared plus 1 end root");
//! assert_eq!(
//!     alt.aria_label(),
//!     "aria-label=\"square root of x squared plus 1 end root\""
//! );
//! assert_eq!(alt.pdf_string(), "(square root of x squared plus 1 end root)");
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod alphabet;
mod error;
mod symbols;
mod xml;

pub mod alt;
pub mod equiv;
pub mod lower;
pub mod mathml;
pub mod speech;

pub use error::{MAX_DEPTH, Problem, SourceError};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

/// Returns semantic math and a label for the visual formula in a conversion.
pub fn describe(
    tex: &str,
    display: bool,
    office: Option<&str>,
) -> Result<(mathml::MathNode, alt::AltText), String> {
    use mathml::{Display, MathNode};
    let position = if display {
        Display::Block
    } else {
        Display::Inline
    };
    let mut formula = match office {
        Some(xml) if !xml.trim().is_empty() => lower::omml(xml),
        _ => lower::latex(tex, position),
    }
    .map_err(|e| e.to_string())?;
    if let MathNode::Math { display, .. } = &mut formula {
        *display = position;
    }
    let label = alt::AltText::new(&speech::EnglishSpeech, &formula).map_err(|e| e.to_string())?;
    Ok((formula, label))
}

#[cfg(test)]
mod describe_tests {
    use super::describe;

    #[test]
    fn empty_office_math_falls_back_to_latex() -> Result<(), String> {
        let (_, alt) = describe("x^2 + 1", false, Some(""))?;
        assert_eq!(alt.text, "x squared plus 1");
        let (_, alt_ws) = describe("x", true, Some("   "))?;
        assert_eq!(alt_ws.text, "x");
        Ok(())
    }
}
