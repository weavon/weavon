#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Checks the numbers of a document against each other.
//!
//! The checker adds up the parts of each labelled total and compares the
//! numbers of a sentence with the table cell that the sentence names. It
//! reports a number only when the document itself proves what the number must
//! be. In every other case it abstains, and it records why.
//!
//! - A column is added only when its header, its cells or the unit line of the
//!   table prove that its numbers can be added. See [`ColumnAdditivity`].
//! - A row is a total only when its label or the layout says so.
//! - A difference is an error only when it is outside the rounding interval of
//!   all printed numbers in the sum. See [`Interval`].
//!
//! ```
//! use weavon_truth_checker::{CellRef, Document, Place, Revision, Table, Verdict, check};
//!
//! let grid = [
//!     ["Region", "2025 ($)", "2026 ($)"],
//!     ["North", "1,204", "1,310"],
//!     ["South", "2,417", "2,290"],
//!     ["Total", "3,621", "3,700"],
//! ];
//! let grid: Vec<Vec<String>> = grid
//!     .iter()
//!     .map(|row| row.iter().map(ToString::to_string).collect())
//!     .collect();
//! let document = Document {
//!     revision: Revision::new("sales.pdf", &"0".repeat(64), "example-1")?,
//!     tables: vec![Table::from_grid(Place::block(1, 1)?, "Sales by region", 1, &grid)],
//!     passages: Vec::new(),
//! };
//! let graph = check(&document)?;
//! let total = |column| graph.verdict(CellRef { table: 0, row: 2, column });
//! assert_eq!(total(1), Some(&Verdict::Holds));
//! assert!(matches!(total(2), Some(Verdict::Discrepancy(_))));
//! assert_eq!(graph.discrepancies().count(), 1);
//! # Ok::<(), weavon_truth_checker::InputError>(())
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod check;
mod classify;
mod fixed;
mod graph;
mod horizontal;
mod json;
mod number;
mod period;
mod prose;
mod roles;
mod table;
mod totals;
mod unit;
mod verify;
mod wire;
mod words;

pub use check::check;
pub use classify::{ColumnAdditivity, ScaleSource};
pub use fixed::{Fixed, Interval};
pub use graph::{
    CellRef, Discrepancy, DisplayRounding, Finding, FindingKind, NumberGraph, Origin, Quantity,
    Relation, RelationKind, RelationStatus, Severity, Silence, Verdict,
};
pub use number::{SignConvention, parses_to};
pub use table::{Document, HeaderCell, InputError, Note, Passage, Place, Revision, Row, Table};
pub use unit::{Currency, Unit};
pub use verify::Abstention;
