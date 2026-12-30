//! Applies amendments to a contract or a regulation, and refuses when a clause
//! does not show exactly one edit.
//!
//! - [`Document`] reads a text into sections, paragraphs and attachments. Each
//!   [`Node`] has a canonical address, such as `exhibit-b/2.1(c)`, and the bytes
//!   that it covers.
//! - [`Chain`] checks the order of the amendments: their numbers, their dates and
//!   the earlier amendments that they cite.
//! - [`consolidate`] runs each [`Instruction`] on the text that the one before it
//!   made. It gives the full text, or no text at all.
//! - [`Resolution::to_json`] writes a result as a `weavon.resolution` 1.0 object:
//!   the one edit with its evidence, a question with one edit for each answer, or
//!   a refusal with its error code.
//!
//! After each edit the crate reads the new text again. When its tree is not the
//! one that the clause describes, the edit is refused.
//!
//! The crate does not read the wording of an amendment. The caller turns each
//! clause into an [`Operation`], and the clause and its new text must be in the
//! text of the amendment.
//!
//! ```
//! use weavon_current_engine::{
//!     Amendment, AmendmentNumber, Baseline, Consolidation, Date, Document, Effective, Instruction,
//!     Occurrences, Extent, Operation, Reference, SourceId, consolidate,
//! };
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let agreement = "1. Term. The term is two years.\n2. Fee. The fee is $500 each month.\n";
//! let clause = "In Section 2, \"$500\" is replaced with \"$650\".";
//! let operation = Operation::ReplaceQuotedSpan {
//!     within: Reference::parse("Section 2")?,
//!     extent: Extent::Whole,
//!     find: "$500".to_owned(),
//!     replace: "$650".to_owned(),
//!     occurrences: Occurrences::One,
//! };
//! let baseline = Baseline {
//!     document: Document::new(SourceId::new("agreement.txt")?, agreement.to_owned()),
//!     text_date: None,
//!     applied_through: None,
//! };
//! let first = Amendment {
//!     document: Document::new(SourceId::new("amendment-1.txt")?, clause.to_owned()),
//!     number: AmendmentNumber::new(1),
//!     effective: Effective::On(Date::new("2026-02-01")?),
//!     cites: Vec::new(),
//!     instructions: vec![Instruction::new("fee", clause, operation)],
//! };
//!
//! let result = consolidate(&baseline, &[first], Date::new("2026-03-01")?);
//! let Consolidation::Complete { document, edits } = result else {
//!     return Err("the amendment is not clear".into());
//! };
//! assert_eq!(document.text(), agreement.replace("$500", "$650"));
//! assert!(edits[0].to_json().contains("\"outcome\":\"unique\""));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod address;
mod amendment;
mod apply;
mod attestation;
mod builder;
mod chain;
mod change;
mod doc_tree;
mod hidden;
mod json;
mod label;
mod levels;
mod place;
mod quote;
mod redesignate;
mod resolution;
mod scan;
mod sha256;
mod verify;

pub use address::{Address, Reference, Scope, Step};
pub use amendment::{
    Amendment, AmendmentNumber, Baseline, Citation, Date, Effective, Extent, Instruction,
    Occurrences, Operation, Removal,
};
pub use apply::{Consolidation, consolidate};
pub use chain::{Chain, ChainError};
pub use doc_tree::{Document, Doubt, Node, SourceId};
pub use label::{InvalidName, ParagraphLabel, PartKind, PartLabel, SectionNumber};
pub use resolution::{
    Candidate, EditOp, Evidence, InsertPosition, Outcome, ProvenEdit, Refusal, RefusalReason,
    Resolution, Rule, SEGMENTATION_VERSION, Selection,
};
pub use sha256::Digest;
