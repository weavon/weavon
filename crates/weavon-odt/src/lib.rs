//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> compatible ODT, FODT, and OpenDocument readers and writers, and
//! readers of OpenDocument spreadsheets and presentations.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod ns;
mod ods;
mod reader;

pub use ods::sheet_cells;

use std::sync::Arc;

use weavon_ast::{Pandoc, Text};
use weavon_core::shared::text_from;
use weavon_core::{BinaryReader, Context, Error, FormatId, Reader, ReaderOptions, Result, Sources};

use crate::reader::Body;

/// Returns the reader of an OpenDocument format.
///
/// Pandoc knows only `odt` and `fodt`. In compat mode the readers of `ods`,
/// `odp`, `fods` and `fodp` give [`Error::UnknownReader`].
pub fn reader(format: &str) -> Option<Reader> {
    let body = match format {
        "ods" | "fods" => Body::Spreadsheet,
        "odp" | "fodp" => Body::Presentation,
        _ => match FormatId::from_name(format)? {
            FormatId::Odt | FormatId::Fodt => Body::Text,
            _ => return None,
        },
    };
    let name = text_from(format);
    Some(if format.starts_with('f') {
        Reader::Text(Arc::new(
            move |sources: &Sources, options: &ReaderOptions, context: &mut Context| {
                check_mode(body, &name, context)?;
                reader::read_flat(body, sources, options, context).map_err(Into::into)
            },
        ))
    } else {
        Reader::Binary(Arc::new(PackageReader { body, name }))
    })
}

fn check_mode(body: Body, name: &Text, context: &Context) -> Result<()> {
    if body != Body::Text && context.compat_mode().is_compat() {
        return Err(Error::UnknownReader(name.clone()));
    }
    Ok(())
}

struct PackageReader {
    body: Body,
    name: Text,
}

impl BinaryReader for PackageReader {
    fn read(&self, bytes: &[u8], options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
        check_mode(self.body, &self.name, context)?;
        reader::read_package(self.body, bytes, options, context).map_err(Into::into)
    }
}

mod writer;

/// Returns an OpenDocument writer for a supported format.
pub fn writer(format: &str) -> Option<weavon_core::Writer> {
    writer::writer(format)
}

pub(crate) use weavon_core::error::{BoxError, app_err_fmt};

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
