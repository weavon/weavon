#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Checks a document against the format rules of a destination.
//!
//! A destination is a printer, a court, a patent office or a journal. Its rules are data: a
//! [`DestinationPack`] holds each rule with the words and the address of the primary source.
//! An inspector measures a submission and fills [`DocumentFacts`], and [`evaluate`] compares
//! the two. The crate reads no file and opens no network connection.
//!
//! ```
//! use weavon_for::{CheckType, DocumentFacts, FactKey, Status, Unit, builtin_pack, evaluate};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut facts = DocumentFacts::new("brief.pdf");
//! facts.measure(FactKey::new(CheckType::PageWidth.into()), 8.5, Unit::Inch)?;
//!
//! let pack = builtin_pack("scotus-rule-33").ok_or("no such destination")?;
//! let report = evaluate(pack, &facts)?;
//! assert_eq!(report.status, Status::Fail);
//! assert_eq!(report.failed_rule_ids(), ["SCOTUS-01"]);
//! # Ok(())
//! # }
//! ```
//!
//! A rule never passes without a measurement. The result is then `not_measured`, and the status
//! of the report is `incomplete`.
//!
//! Some formats have an official validator, for example Factur-X and PDF/A. Their packs hold no
//! rules. The report for them comes from the output of that validator, and it is `incomplete`
//! when the output is missing.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod check;
mod evaluate;
mod extension;
mod facts;
mod json;
mod pack;
mod packs;
mod report;
mod rule;
mod scope;
mod unit;
mod upstream;
mod vocabulary;
mod wire;

pub use check::{Check, CheckSpec};
pub use evaluate::evaluate;
pub use extension::ExtensionCheck;
pub use facts::{DocumentFacts, FactError, FactKey, FactValue, Observation};
pub use pack::{DestinationPack, PackBacking, PackError, Source};
pub use packs::{BUILTIN_PACKS, builtin_pack};
pub use report::{
    Diagnostic, ForReport, Outcome, REPORT_SCHEMA, REPORT_SCHEMA_VERSION, RuleResult, Status,
};
pub use rule::{Case, Condition, Limit, Operator, Rule, RuleValue, Severity};
pub use scope::{ALL_DOCUMENTS, Element, FileKind, Scope};
pub use unit::{Quantity, Unit};
pub use upstream::{
    UpstreamBinding, UpstreamFinding, UpstreamReport, UpstreamVerdict, ValidationStage,
};
pub use vocabulary::CheckType;
