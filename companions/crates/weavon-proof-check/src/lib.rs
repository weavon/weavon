#![doc = include_str!("../README.md")]
#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::dbg_macro,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unwrap_used
    )
)]

extern crate alloc;

pub mod arithmetic;
pub mod cost;
pub mod coverage;
pub mod disarm;
mod envelope;
pub mod glyph;
mod grammar;
mod json;
pub mod ledger;
pub mod living;
pub mod norm;
mod recovered;
mod request;
mod text;
pub mod wire;

pub use arithmetic::{BigRational, Fraction};
pub use coverage::Pins;
pub use envelope::{Profile, envelope, verify};
pub use living::{Sign, paired_sign_95};
pub use norm::*;

use weavon_base::{BoundedBuf, BoundedVec, BudgetError, hash::Digest32, json::JsonError};

pub type V<T> = BoundedVec<T>;
pub type Buf = BoundedBuf;
pub type D = Digest32;
pub type R<T> = core::result::Result<T, Error>;

/// Why a proof or its input was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The caller's budget ran out. This says nothing about the proof.
    Budget(BudgetError),
    /// The bytes are not one closed document of the expected shape.
    Syntax,
    /// A value has the wrong type or sort.
    Type,
    /// A number, date or fraction is outside its permitted set.
    Range,
    ZeroDenominator,
    /// A reference names nothing in the case.
    Unbound,
    /// An independent inventory, count or digest differs.
    Inventory,
    /// The witness path does not follow the pinned policy.
    Transition,
    /// The core rows are not one minimal circuit.
    Rank,
    /// The positive multipliers and the named core differ.
    Support,
    Split,
    Derivation,
    Deletion,
    Model,
    /// The evidence is missing or cannot support the claim.
    Evidence,
    /// A replayed value differs from the claimed value.
    Mismatch,
}

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<JsonError> for Error {
    fn from(e: JsonError) -> Self {
        match e {
            JsonError::Budget(e) => Self::Budget(e),
            _ => Self::Syntax,
        }
    }
}
