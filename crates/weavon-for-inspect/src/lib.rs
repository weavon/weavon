#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Measures a PDF, a DOCX file or a figure for the format rules of a destination.
//!
//! A destination is a printer, a court, a patent office or a journal. The crate `weavon-for`
//! holds the rules and compares them with facts. This crate reads a file and finds the facts.
//!
//! ```
//! use weavon_for_inspect::{Check, FactValue, FileKind, Limits, Unit, inspect};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let figure = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 360 216\n%%EOF\n";
//! let set = inspect(figure, FileKind::Figure, Limits::default())?;
//!
//! assert_eq!(set.file_kind, FileKind::EpsFigure);
//! let width: Vec<_> = set.values(Check::ImageWidth).collect();
//! assert_eq!(width, [&FactValue::Measure(5.0, Unit::Inch)]);
//! assert_eq!(set.gap(Check::ResolutionDpi), Some("a vector figure has no pixels"));
//! # Ok(())
//! # }
//! ```
//!
//! [`inspect`] finds the format from the first bytes of the file. For the measurements of one
//! format, use [`inspect_pdf`], [`inspect_docx`], [`inspect_docx_parts`] or [`inspect_image`].
//!
//! A measurement of only a part of a file is not a fact. A page with a filter that this crate
//! does not run, for example, gives a [`Gap`] for each check that needs all pages.
//!
//! The crate opens no file and runs no program that a file contains.
//! [`Limits`] bounds the work on a hostile file.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod bridge;
mod docx_inspect;
mod error;
mod geometry;
mod image_inspect;
mod link;
mod pdf_inspect;
mod role;
mod typeface;

pub use bridge::{
    Check, Element, ExtractedFact, ExtractedFactSet, FactValue, FileKind, Gap, Unit, inspect,
    inspect_document,
};
pub use docx_inspect::{
    ApplicationPart, DocxFacts, DocxSection, DocxTextUse, LineSpacing, Margins, ParagraphUse,
    StyleTypeface, TextLength, TextLook, TypefaceClass, inspect_docx, inspect_docx_parts,
};
pub use error::{InspectError, Limits};
pub use geometry::Rect;
pub use image_inspect::{EpsFont, ImageFacts, ImageFormat, ImagePage, inspect_image};
pub use pdf_inspect::{
    Annotation, ColorModel, ColorUse, FontKind, PageBoxes, PdfFacts, PdfFont, PdfMetadata, PdfPage,
    PlacedImage, TextUse, Unread, inspect_pdf,
};
pub use role::TextRole;

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}
