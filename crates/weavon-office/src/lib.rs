//! Spreadsheet and presentation formats for Weavon.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[macro_use]
mod texts;

mod chart_table;
pub mod charts;
pub mod edit;
mod gather;
mod package;
mod pptx;
mod xlsx;

pub use xlsx::{
    SheetTable, SheetValue, XLSX_FORMULA_UNCACHED_CODE, XlsxCellDiff, XlsxCellState,
    XlsxDefinedNameDiff, XlsxWorkbookDiff, diff_xlsx, diff_xlsx_workbook, extract_sheet_rows,
    extract_sheet_values, sheet_cells,
};

use weavon_core::{FormatId, Reader, Writer};

/// Returns a reader for the requested format, if available.
pub fn reader(format: &str) -> Option<Reader> {
    match FormatId::from_name(format) {
        Some(FormatId::Xlsx) => Some(Reader::Binary(std::sync::Arc::new(xlsx::XlsxReader))),
        Some(FormatId::Pptx) => Some(Reader::Binary(std::sync::Arc::new(pptx::PptxReader))),
        _ => None,
    }
}

/// Returns a writer for the requested format, if available.
pub fn writer(format: &str) -> Option<Writer> {
    match FormatId::from_name(format) {
        Some(FormatId::Pptx) => Some(Writer::Binary(std::sync::Arc::new(pptx::PptxWriter))),
        _ => None,
    }
}

pub(crate) use weavon_core::error::{BoxError, app_err, app_err_fmt};

#[cold]
#[inline(never)]
pub(crate) fn parse_err_fmt(args: std::fmt::Arguments<'_>) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_owned(args.to_string()))
}

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod tests;
