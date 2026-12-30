//! Bounded, static checks for Pandoc jobs and opt-in conversions from older versions.
#![cfg_attr(not(feature = "cold-tables"), no_std)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

extern crate alloc;

/// Inspect arguments, defaults and build scripts without executing the job.
pub mod doctor;
/// Recognize API usage in filter and writer source.
pub mod filter_scan;
/// Plan guarded option changes for an explicitly selected source version.
pub mod preset;
mod report;
/// The migration catalog and removed option diagnostics.
pub mod rules;

use alloc::string::String;
pub use report::{Finding, Reference, Report, Source};
use weavon_base::BoundedBuf;
pub use weavon_base::{BudgetError, Fuel};

/// Maximum size of one input in bytes.
pub const MAX_BYTES: usize = 1 << 20;
/// Maximum number of findings in one report.
pub const MAX_FINDINGS: usize = 10_000;

/// Why an inspection or plan could not finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The caller's work or memory budget ran out.
    Budget(BudgetError),
    /// The input exceeded the byte limit.
    TooLarge,
    /// The report exceeded its finding limit.
    TooManyFindings,
    /// The source could not be interpreted as text of the requested kind.
    InvalidInput,
    /// A command option is invalid or conflicts with another option.
    Usage(UsageError),
}

/// An invalid version or mode selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageError {
    /// The source version is outside Pandoc 2.x and 3.1.x.
    InvalidSource,
    /// No preset matches this version.
    InvalidPreset,
    /// One job selects different presets.
    ConflictingPresets,
    /// The caller explicitly selected native mode.
    NativeConflict,
    /// The compatibility mode is unknown.
    InvalidCompat,
}

impl Error {
    /// Returns 6 for invalid options or 2 for an incomplete scan.
    pub fn exit_code(self) -> u8 {
        if matches!(self, Self::Usage(_)) { 6 } else { 2 }
    }
}

impl From<BudgetError> for Error {
    fn from(value: BudgetError) -> Self {
        Self::Budget(value)
    }
}

/// A completed inspection or the reason it failed.
pub type Result<T> = core::result::Result<T, Error>;

fn check_size(n: usize, fuel: &mut Fuel) -> Result<()> {
    if n > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    fuel.step(n + 1)?;
    Ok(())
}

fn join(parts: &[&str], fuel: &mut Fuel) -> Result<String> {
    let mut buf = BoundedBuf::new();
    let size = parts
        .iter()
        .try_fold(0usize, |n, s| n.checked_add(s.len()))
        .ok_or(BudgetError::Overflow)?;
    fuel.step(size)?;
    buf.try_reserve_exact(size, fuel)?;
    for part in parts {
        buf.extend_from_slice(part.as_bytes(), fuel)?;
    }
    into_utf8(buf)
}

#[inline(never)]
pub(crate) fn push_bytes(buf: &mut BoundedBuf, bytes: &[u8], fuel: &mut Fuel) -> Result<()> {
    buf.extend_from_slice(bytes, fuel)?;
    Ok(())
}

#[inline(never)]
pub(crate) fn into_utf8(buf: BoundedBuf) -> Result<String> {
    String::from_utf8(buf.into_vec()).map_err(|_| Error::InvalidInput)
}
