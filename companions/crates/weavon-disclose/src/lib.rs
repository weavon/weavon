#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod cert;
mod decode;
mod encode;
mod frame;
mod handle;
mod path;
mod tree;
mod unit;
mod verify;

pub use cert::*;
pub use encode::{registration_artifact, registration_payload};
pub use frame::*;
pub use handle::*;
pub use path::PublicPath;
pub use tree::{ApprovedPlan, Entropy, PrivateTree, commit, open};
pub use unit::{
    Capacity, Commitment, DisclosedOutputPin, MaskId, NodeId, Unit, UnitData, VisibleUnit,
};
pub use verify::*;
pub use weavon_base::{BoundedBuf, BudgetError, Fuel, hash::Digest32};
use weavon_base::{BoundedVec as List, hash::Sha256, json::JsonError};

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    Capacity,
    Entropy,
    Plan,
    Schema,
    ForbiddenKey,
    Frame,
    EnvelopeOverflow,
    Chain,
    Duplicate,
    Merkle,
    Observation,
    Authorization,
    Signature,
    Witness,
    Certificate,
}

impl From<BudgetError> for Error {
    fn from(error: BudgetError) -> Self {
        Self::Budget(error)
    }
}

impl From<JsonError> for Error {
    fn from(error: JsonError) -> Self {
        match error {
            JsonError::Budget(e) => Self::Budget(e),
            _ => Self::Schema,
        }
    }
}

fn require(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(Error::Schema) }
}

fn product(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b).ok_or(Error::Budget(BudgetError::Overflow))
}

fn list<T>(len: usize, f: &mut Fuel) -> Result<List<T>> {
    let mut items = List::new();
    items.try_reserve_exact(len, f)?;
    Ok(items)
}

fn hash(parts: &[&[u8]], f: &mut Fuel) -> Result<Digest32> {
    let mut h = Sha256::new();
    f.step(64)?;
    for part in parts {
        f.step(part.len())?;
        h.update(part);
    }
    Ok(h.finalize())
}

fn copy_text(text: &str, f: &mut Fuel) -> Result<alloc::string::String> {
    f.step(text.len())?;
    let mut bytes = list(text.len(), f)?;
    bytes.extend_from_slice(text.as_bytes(), f)?;
    alloc::string::String::from_utf8(bytes.into_vec()).map_err(|_| Error::Schema)
}

#[cfg(test)]
#[path = "../tests/internal/small.rs"]
mod small;
