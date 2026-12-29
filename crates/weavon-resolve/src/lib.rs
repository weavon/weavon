#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Resolved edits, form-field binding and exact number checks.
//!
//! Each command that changes a document first decides what to change. This
//! crate holds that decision as data:
//!
//! - [`resolution`] is the outcome of finding the target of an edit. Only
//!   [`resolution::Resolution::Unique`] carries an edit that may run.
//! - [`binder`] fills form fields from an answer folder. It asks or refuses
//!   when a person, a date or a label is not certain, and it never signs.
//! - [`graph`] holds the numbers of a document and proves the sums, ratios
//!   and equalities between them with exact arithmetic.
//!
//! A value of these types is checked when it is made. Its JSON is always a
//! valid `weavon.resolution` or `weavon.number_graph` document of version
//! 1.0.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod attestation;
pub mod binder;
mod date;
mod decimal;
pub mod graph;
mod json;
mod locator;
mod names;
mod rational;
pub mod resolution;
mod selection;
mod text;
mod unit;

pub use date::CivilDate;
pub use decimal::Decimal;
pub use locator::{Cell, Locator, LocatorError, Part, SheetName, SingleCellRef};
pub use names::{
    FindingId, FormulaText, HtmlId, InvalidText, NonEmpty, NonEmptyText, Probability, QuantityId,
    QuoteExcerpt, RelationId, RuleId, Sha256Digest,
};
pub use selection::{
    AnalysisId, AnchorHint, AnchorTarget, CellSelection, CoordOrigin, Evidence, PageBox, Revision,
    Selection, SelectionError,
};
pub use unit::{CurrencyCode, Unit};
