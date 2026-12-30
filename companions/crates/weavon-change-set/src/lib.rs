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
#[cfg(feature = "std")]
extern crate std;

mod attempt;
mod disk;
#[cfg(all(feature = "std", unix))]
mod fs;
#[cfg(all(feature = "std", unix))]
mod lock;
mod manifest;
mod mem;
mod publish;
mod read_set;
mod recover;
mod snapshot;
mod stage;
mod text;

pub use attempt::{Attempt, Commit, Gate, Outcome, Readback, Refusal, Stage, Store, Write};
pub use disk::{Bytes, Disk, FileId, Found};
#[cfg(all(feature = "std", unix))]
pub use fs::{FsDisk, FsStore};
pub use mem::{MemDisk, MemStore};
pub use publish::Managed;
pub use read_set::ReadSet;
pub use snapshot::{Revision, Snapshot, Source};

use core::fmt;
use weavon_base::{BoundedBuf, BoundedVec, BudgetError, hash::Digest32, json::JsonError};

pub type V<T> = BoundedVec<T>;
pub type Buf = BoundedBuf;
pub type D = Digest32;
pub type R<T> = core::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The caller's budget ran out before the pointer moved.
    Budget(BudgetError),
    /// A name, path or byte is outside the managed project. This includes a
    /// managed file that something else changed, and a name that a read set
    /// lists as absent although the project holds it.
    Unmanaged,
    /// Two names or two paths lead to one file.
    Alias,
    /// The request is malformed.
    Invalid,
    /// The disk failed and this call did not move the pointer.
    Io,
    /// The bytes differ from the analysis. Pin again and analyze again.
    Reanalyze,
    /// The pointer may have moved, now or in an earlier run, and the disk could
    /// not confirm it. Call [`Store::recover`] with the same binding, or repeat
    /// the same [`Managed::create`] or [`Managed::admit`].
    Indeterminate,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Budget(_) => "the budget ran out",
            Self::Unmanaged => "a name or a file is outside the managed project",
            Self::Alias => "two names lead to one file",
            Self::Invalid => "the request is malformed",
            Self::Io => "the disk failed and this call did not move the pointer",
            Self::Reanalyze => "the files need a new analysis",
            Self::Indeterminate => "the disk could not confirm the published pointer",
        })
    }
}
impl core::error::Error for Error {}
impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<JsonError> for Error {
    fn from(e: JsonError) -> Self {
        match e {
            JsonError::Budget(e) => Self::Budget(e),
            _ => Self::Invalid,
        }
    }
}
