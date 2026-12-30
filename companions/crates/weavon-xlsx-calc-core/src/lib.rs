//! An evaluator for the formulas of Excel workbooks.
//!
//! The engine computes the value of a formula from the constants of a
//! [`Workbook`], or it refuses the formula and says why. A workbook has no place
//! for the values that a file caches, so a result is never an old one.
//!
//! ```
//! use weavon_xlsx_calc_core::{CellPos, Engine, Value, Workbook};
//!
//! let mut book = Workbook::new();
//! let sheet = book.add_sheet("Rates");
//! let cell = |name| CellPos::parse(name).unwrap_or(CellPos::new(0, 0));
//! book.set_value(sheet, cell("A1"), 19.5);
//! book.set_value(sheet, cell("A2"), 22.5);
//! book.set_formula(sheet, cell("A3"), "SUM(A1:A2)*2");
//!
//! let mut engine = Engine::new(book);
//! assert_eq!(engine.value(sheet, cell("A3")), Ok(Value::Number(84.0)));
//!
//! let refusal = engine.evaluate(sheet, cell("B1"), "GETPIVOTDATA(\"Sales\",A1)");
//! assert_eq!(refusal.map_err(|r| r.code()), Err("E_FORMULA_UNEVALUATED"));
//! ```

#![forbid(unsafe_code)]

mod address;
mod ast;
mod coerce;
mod criteria;
mod dates;
mod engine;
mod eval;
mod fn_array;
mod fn_convert;
mod fn_date;
mod fn_info;
mod fn_logic;
mod fn_lookup;
mod fn_math;
mod fn_stats;
mod fn_sum;
mod fn_text;
mod grid;
mod lexer;
mod number_format;
mod operand;
mod parser;
mod refusal;
mod registry;
mod value;
mod workbook;

pub use address::{CellPos, MAX_COLS, MAX_ROWS, SheetId};
pub use engine::{Engine, FormulaProbe};
pub use refusal::{Budget, CalcRefusal, Limits};
pub use registry::supported_functions;
pub use value::{ExcelError, Value};
pub use workbook::{ArrayKind, DateSystem, FormulaId, HiddenBy, Workbook};
