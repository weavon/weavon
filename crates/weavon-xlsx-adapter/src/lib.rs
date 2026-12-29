//! The boundary between a workbook, a formula engine and an XLSX file.
//!
//! - [`CellContent`] and [`FormulaState`] say what is known about the value of
//!   a cell. A cached value is never the same type of fact as a computed one.
//! - [`classify`] reads a formula and names each construct that the engine must
//!   not evaluate.
//! - [`Workbook::settle`] takes the report of an engine. Each formula ends as
//!   [`FormulaState::Evaluated`], or as [`FormulaState::StaleUncomputed`] with a
//!   [`Refusal`].
//! - [`WorkbookXml`] writes the cells and the `calcPr` element.
//!
//! ```
//! use weavon_xlsx_adapter::{
//!     Cell, CellContent, CellValue, FormulaState, Sheet, Workbook, WorkbookXml,
//! };
//!
//! let mut sheet = Sheet::new("Summary");
//! let total = CellContent::formula("=SUM(B1:B3)", FormulaState::Cached(CellValue::from(true)));
//! sheet.cells.insert("B4".parse()?, Cell::from(total));
//! let mut workbook = Workbook::default();
//! workbook.push(sheet)?;
//!
//! let xml = WorkbookXml::write(&workbook)?;
//! assert!(xml.sheet_data[0].contains("<f>SUM(B1:B3)</f><v>1</v>"));
//! assert!(xml.calc_pr.contains(r#"fullCalcOnLoad="1""#));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

mod cell;
mod classify;
mod dependents;
mod functions;
mod lexer;
mod position;
mod refusal;
mod shift;
mod workbook;
mod writer;

pub use cell::{Cell, CellContent, CellValue, ErrorValue, FormulaState, Number};
pub use classify::{Classification, Precedents, UnaryPlus, classify};
pub use functions::is_supported;
pub use position::{CellAddress, CellPos, InvalidCell, LAST_COLUMN, LAST_ROW, Reference};
pub use refusal::{ErrorCode, Refusal, RefusalReason, UnevaluatedCause};
pub use shift::shift_formula;
pub use workbook::{
    BudgetExhausted, CellsMut, DuplicateSheet, Evaluation, Sheet, SheetMut, Workbook,
};
pub use writer::{WorkbookXml, WriteError, WriteErrorKind};
