use weavon_core::shared::IntoText;

use super::{ArchiveError, ArchiveLimits, RATIO_CHECK_MIN_BYTES, excess_ratio};

/// The limits of one archive and the decompressed bytes that its reads used.
/// A read asks [`Budget::check_declared`] before it reads, adds each byte
/// with [`Budget::charge`], and a failed read gives no byte back.
pub(super) struct Budget {
    limits: ArchiveLimits,
    used: u64,
}

impl Budget {
    pub(super) fn new(limits: ArchiveLimits) -> Self {
        Self { limits, used: 0 }
    }

    pub(super) fn used(&self) -> u64 {
        self.used
    }

    fn remaining(&self) -> u64 {
        self.limits.max_total.saturating_sub(self.used)
    }

    /// The most bytes that the next read may give.
    pub(super) fn read_cap(&self) -> u64 {
        self.limits.max_entry.min(self.remaining())
    }

    /// The most bytes that `compressed` bytes may give before the ratio limit.
    pub(super) fn ratio_cap(&self, compressed: u64) -> u64 {
        self.limits.max_ratio.map_or(u64::MAX, |max_ratio| {
            RATIO_CHECK_MIN_BYTES.max(max_ratio.saturating_mul(compressed.max(1)))
        })
    }

    pub(super) fn charge(&mut self, bytes: u64) {
        self.used = self.used.saturating_add(bytes);
    }

    /// Checks the size that the archive declares for an entry, before the read.
    pub(super) fn check_declared(
        &self,
        name: &str,
        declared: u64,
        compressed: u64,
    ) -> Result<(), ArchiveError> {
        if let Some((ratio, limit)) = excess_ratio(self.limits.max_ratio, declared, compressed) {
            return Err(ArchiveError::CompressionRatioExceeded {
                name: name.into_text(),
                ratio,
                limit,
            });
        }
        if declared > self.limits.max_entry {
            return Err(ArchiveError::EntryTooLarge {
                name: name.into_text(),
                limit: self.limits.max_entry,
            });
        }
        if declared > self.remaining() {
            return Err(ArchiveError::TotalTooLarge {
                limit: self.limits.max_total,
            });
        }
        Ok(())
    }

    /// Checks the size that a read gave, after its [`Budget::charge`].
    #[inline]
    pub(super) fn check_actual(
        &self,
        name: &str,
        actual: u64,
        compressed: u64,
    ) -> Result<(), ArchiveError> {
        if actual > self.limits.max_entry {
            return Err(ArchiveError::EntryTooLarge {
                name: name.into_text(),
                limit: self.limits.max_entry,
            });
        }
        if let Some((ratio, limit)) = excess_ratio(self.limits.max_ratio, actual, compressed) {
            return Err(ArchiveError::CompressionRatioExceeded {
                name: name.into_text(),
                ratio,
                limit,
            });
        }
        if self.used > self.limits.max_total {
            return Err(ArchiveError::TotalTooLarge {
                limit: self.limits.max_total,
            });
        }
        Ok(())
    }
}

#[cfg(kani)]
mod proofs;
