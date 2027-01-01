//! Reads and writes EPUB archives, and checks their accessibility.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod accessibility;
mod book_xml;
mod path;
mod reader;
mod tree;
mod writer;
mod xhtml;

use weavon_core::{FormatId, Reader, Writer};
use weavon_html::EpubVersion;

/// Returns the EPUB reader for EPUB 2 and EPUB 3 archives.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Epub).then(|| Reader::binary_fn(reader::read_epub))
}

/// Returns the writer for the requested EPUB version.
pub fn writer(format: &str) -> Option<Writer> {
    match FormatId::from_name(format) {
        Some(FormatId::Epub2) => Some(Writer::binary_template_fn(|doc, opts, ctx| {
            writer::write_epub(doc, opts, ctx, EpubVersion::Epub2)
        })),
        Some(FormatId::Epub | FormatId::Epub3) => {
            Some(Writer::binary_template_fn(|doc, opts, ctx| {
                writer::write_epub(doc, opts, ctx, EpubVersion::Epub3)
            }))
        }
        _ => None,
    }
}

pub(crate) use weavon_core::error::{BoxError, app_err};

#[cold]
#[inline(never)]
pub(crate) fn parse_err(msg: &str) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_from(msg))
}

#[cold]
#[inline(never)]
pub(crate) fn parse_err_fmt(args: std::fmt::Arguments<'_>) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_owned(args.to_string()))
}

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod accessibility_tests;
#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod conform_tests;
#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod tests;
