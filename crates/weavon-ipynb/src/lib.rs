//! Reader and writer for Jupyter notebooks.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod base64;
mod place;
mod reader;
mod schema;
mod writer;

use weavon_core::{FormatId, Reader, Writer};

pub(crate) use weavon_core::error::BoxError;

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[inline(never)]
fn unboxed<T>(result: CrateResult<T>) -> weavon_core::Result<T> {
    result.map_err(Into::into)
}

#[inline(never)]
fn check_deadline(context: &weavon_core::Context) -> CrateResult<()> {
    Ok(context.check_deadline()?)
}

/// Returns the Jupyter notebook reader for `ipynb`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Ipynb).then(|| {
        Reader::text_fn(|sources, options, context| {
            unboxed(reader::read(sources, options, context))
        })
    })
}

/// Returns the Jupyter notebook writer for `ipynb`.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Ipynb).then(|| {
        Writer::text_fn(|doc, options, context| unboxed(writer::write(doc, options, context)))
    })
}

#[cfg(test)]
mod tests;
