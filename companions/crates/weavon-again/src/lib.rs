//! Resolve recurring report numbers against a new workbook.
//!
//! Use one [Pair] per past period. The last pair supplies the target slot.
//! [rollover()] returns a proposal and the quantities that support it.
//! Only [Resolution::Unique] permits a numeric edit. A [StoryFlip] always
//! requires a person to check the sentence.
//!
//! ```
//! use weavon_again::{Number, Unit};
//! let slot = Number::parse("($1,234.00)", Unit::currency("USD")?, 6)?;
//! let next = Number::parse("2200500000", Unit::currency("USD")?, 0)?;
//! assert_eq!(slot.format(next.value())?, "$2,200.50");
//! # Ok::<(), weavon_again::Error>(())
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented
    )
)]

mod attestation;
mod binding;
mod decimal;
mod discover;
mod json;
mod rollover;
mod sha256;
mod story;
mod text;
mod wire;
mod workbook;

pub use binding::{ConfirmedBinding, InferredBinding};
pub use decimal::{Decimal, Number, Rounding, Unit};
pub use sha256::Digest;

/// Invalid adapter data or an unrepresentable arithmetic result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The printed number or unit is invalid.
    Number,
    /// The result exceeds the signed amount or decimal scale range.
    Overflow,
    /// A revision, locator, label, or table is invalid.
    Input,
    /// The stored confirmation does not match its original evidence.
    Binding,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Number => "Check the number, unit, and display scale.",
            Self::Overflow => "The result exceeds the decimal range.",
            Self::Input => "Check the revision, locator, labels, and table dimensions.",
            Self::Binding => "The binding does not match its evidence.",
        })
    }
}
impl std::error::Error for Error {}

/// RFC 1 refusal reasons used by this engine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum RefusalReason {
    /// The target is a signature, initials, or a notary field.
    SignatureOrAttestationForbidden,
    /// A person must complete the field.
    AttestationRequired,
    /// Two cells have the same semantic key.
    AmbiguousMatch,
    /// The binding or its display contract changed.
    NoMatch,
    /// A required report or source is missing.
    MissingRequiredSource,
    /// A file or its analysis changed.
    StaleRevision,
    /// A workbook formula has no trusted cached value.
    StaleCache,
    /// The evaluator reached its calculation limit.
    FormulaBudgetExhausted,
    /// The evaluator could not compute the formula.
    UnevaluatedFormula,
}

pub use rollover::{
    Candidates, NumberGraph, Proposal, Refusal, Resolution, Rollover, VerifiedEdit, apply_block,
    rollover,
};
pub use story::{StoryChange, StoryFlip, inspect_story};
pub use workbook::{Cell, Pair, Revision, SemanticKey, Sheet, Slot, Target, Workbook};
