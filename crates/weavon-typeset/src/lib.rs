//! The page layout of Weavon.
//!
//! [`layout::render`] lays out a document as pages. Each page is a typed
//! display list ([`display::DisplayList`]) with no syntax of an output
//! format. The caller gives the images through [`graphics::Graphics`].

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod cjk;
mod cold_tables;
pub mod css;
pub mod display;
pub mod font;
mod font_index;
pub mod graphics;
pub mod html;
pub mod hyphen;
pub mod inline_html;
mod knuth_plass;
pub mod latex_boundary;
pub mod layout;
mod math;
mod pack_coverage;
pub mod page_size;
mod sheets;
mod slides;
pub mod source;
mod system_fonts;
pub mod tags;
pub mod text;
pub mod workers;

use weavon_core::error::BoxError;
use weavon_core::{Error, Text};

pub use font_index::system_font_covering;
pub use slides::{has_scene_sections, render_scene_sections, unchanged_scene};

/// The result of a layout step.
pub type PdfResult<T> = std::result::Result<T, BoxError>;

/// Makes an [`Error::Pdf`].
#[cold]
#[inline(never)]
pub fn pdf_err(message: impl Into<Text>) -> BoxError {
    BoxError(Box::new(Error::Pdf(message.into())))
}
