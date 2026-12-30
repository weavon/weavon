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
mod entities;
mod error;
mod nfc;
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
