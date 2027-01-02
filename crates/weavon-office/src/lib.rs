//! Spreadsheet and presentation formats for Weavon.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[macro_use]
mod texts;

mod chart_table;
pub mod charts;
pub mod edit;
pub(crate) use weavon_core::gather;
mod package;
mod pptx;
mod xlsx;

pub use xlsx::{SheetTable, SheetValue, extract_sheet_rows, extract_sheet_values, sheet_cells};

use weavon_core::{FormatId, Reader, Writer};

/// Returns a reader for the requested format, if available.
pub fn reader(format: &str) -> Option<Reader> {
    match FormatId::from_name(format) {
        Some(FormatId::Xlsx) => Some(Reader::binary_source_fn(
            xlsx::read_xlsx,
            xlsx::read_xlsx_source,
        )),
        Some(FormatId::Pptx) => Some(Reader::binary_fn(pptx::read_pptx)),
        _ => None,
    }
}

/// Returns a writer for the requested format, if available.
pub fn writer(format: &str) -> Option<Writer> {
    match FormatId::from_name(format) {
        Some(FormatId::Pptx) => Some(Writer::binary_fn(pptx::write_pptx)),
        _ => None,
    }
}

pub(crate) use weavon_core::error::{BoxError, CrateResult, app_err, app_err_fmt, parse_err_fmt};

#[cfg(test)]
mod tests;
