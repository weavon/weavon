use std::ops::Range;

use weavon_archive::zip::{ArchiveError, ArchiveLimits};

use super::error::DocxEditError;

/// Takes the bytes of an edited part as ranges of the source part and new
/// bytes.
pub(super) trait Sink {
    fn copy(&mut self, range: Range<usize>) -> Result<(), DocxEditError>;
    fn push(&mut self, bytes: &[u8]) -> Result<(), DocxEditError>;
}

/// The bytes that the edited parts of one package can still take. Each part
/// can take [`ArchiveLimits::max_entry`] bytes, and all parts together
/// [`ArchiveLimits::max_total`] bytes.
pub(super) struct Budget {
    limits: ArchiveLimits,
    total_left: u64,
}

impl Budget {
    pub(super) fn new(limits: ArchiveLimits) -> Self {
        Budget {
            limits,
            total_left: limits.max_total,
        }
    }

    pub(super) fn part<'a>(&'a mut self, path: &'a str, source: &'a [u8]) -> PartOutput<'a> {
        PartOutput {
            path,
            source,
            bytes: Vec::new(),
            entry_left: self.limits.max_entry,
            budget: self,
        }
    }
}

/// The bytes of one edited part. Each write takes its length from the budget
/// before the part grows.
pub(super) struct PartOutput<'a> {
    path: &'a str,
    source: &'a [u8],
    bytes: Vec<u8>,
    entry_left: u64,
    budget: &'a mut Budget,
}

impl PartOutput<'_> {
    pub(super) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Returns the error of a write of `len` bytes when the budget cannot
    /// take them.
    pub(super) fn check(&self, len: usize) -> Result<(), DocxEditError> {
        let len = u64::try_from(len).unwrap_or(u64::MAX);
        let limits = self.budget.limits;
        if len > self.entry_left {
            return Err(ArchiveError::EntryTooLarge {
                name: self.path.into(),
                limit: limits.max_entry,
            }
            .into());
        }
        if len > self.budget.total_left {
            return Err(ArchiveError::TotalTooLarge {
                limit: limits.max_total,
            }
            .into());
        }
        Ok(())
    }

    fn take(&mut self, len: usize) -> Result<(), DocxEditError> {
        self.check(len)?;
        let len = u64::try_from(len).unwrap_or(u64::MAX);
        self.entry_left -= len;
        self.budget.total_left -= len;
        Ok(())
    }
}

impl Sink for PartOutput<'_> {
    fn copy(&mut self, range: Range<usize>) -> Result<(), DocxEditError> {
        let source = self.source;
        let bytes = source.get(range).ok_or_else(|| {
            DocxEditError::verify(Some(self.path), "a copied range is not in the part")
        })?;
        self.push(bytes)
    }

    fn push(&mut self, bytes: &[u8]) -> Result<(), DocxEditError> {
        self.take(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}
