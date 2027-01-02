//! Offset reads of an Office package. The index retains the directory and
//! local byte ranges. Only requested parts are inflated.

use super::{
    ArchiveError, ArchiveLimits, FlateCodec, KernelSource, RATIO_CHECK_MIN_BYTES, budget::Budget,
    corrupt,
};
use crate::gather::Gather as _;
use weavon_core::{Context, Error, Result};
use weavon_opc_kernel::{Fuel, ReadAt, Session, Source, zip::Index};

/// An Office archive that borrows its input and checks each part on demand.
pub struct SourceArchive<'a> {
    index: Index<'a>,
    session: Session<'a>,
    budget: Budget,
}

impl<'a> SourceArchive<'a> {
    /// Returns a stop check independent of later mutable borrows of the context.
    pub fn stop(context: &Context) -> impl FnMut() -> bool + use<> {
        let token = context.cancel_token().cloned();
        let deadline = context.deadline();
        move || {
            token.as_ref().is_some_and(|t| t.is_cancelled())
                || Context::check_deadline_at(deadline).is_err()
        }
    }

    /// Opens an indexed ZIP. When a dialect needs the legacy archive parser
    /// the caller receives `None` and can preserve its compatibility diagnostics.
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn open(
        source: &'a KernelSource<'_>,
        context: &Context,
        stop: &'a mut dyn FnMut() -> bool,
    ) -> Result<Option<Self>> {
        context.check_deadline()?;
        let mut limits = ArchiveLimits::from_limits(&context.limits);
        if source.len() > limits.max_input {
            return Err(Error::Parse(
                "input exceeds the configured byte limit".into(),
            ));
        }
        let capacity = limits.max_total.saturating_add(limits.max_input);
        let bytes = usize::try_from(capacity).unwrap_or(usize::MAX);
        let fuel = Fuel::new(
            bytes,
            bytes.saturating_mul(32),
            context.limits.max_nesting_depth,
        );
        let mut session = Session::new(fuel, FlateCodec::default()).with_stop(stop);
        let index =
            match Index::open_limited(Source::Reader(source), &mut session, limits.max_entries) {
                Ok(index) => index,
                Err(_) => {
                    context.check_deadline()?;
                    if let Some(error) = source.take_error() {
                        return Err(weavon_core::error::io_error("input", "read", &error));
                    }
                    return Ok(None);
                }
            };
        if context.compat_mode().is_compat() && index.has_stored_descriptor() {
            return Ok(None);
        }
        if let Some(ratio) = limits.max_ratio {
            limits.max_total = limits.max_total.min(
                source
                    .len()
                    .saturating_mul(ratio)
                    .max(RATIO_CHECK_MIN_BYTES),
            );
        }
        Ok(Some(Self {
            index,
            session,
            budget: Budget::new(limits),
        }))
    }

    /// Returns the directory names in archive order.
    pub fn entry_names(&self) -> Vec<&str> {
        self.index.members().map(|member| member.name()).gather()
    }

    /// Returns whether this part occurs in the directory.
    pub fn contains(&self, name: &str) -> bool {
        self.index.member(name).is_some()
    }

    /// Inflates one part and verifies its size and checksum.
    pub fn read(&mut self, name: &str) -> std::result::Result<Option<Vec<u8>>, ArchiveError> {
        let Some(member) = self.index.member(name) else {
            return Ok(None);
        };
        self.budget
            .check_declared(name, member.len(), member.compressed_len())?;
        self.budget.charge(member.len());
        member
            .read(&mut self.session)
            .map(Some)
            .map_err(|_| corrupt(name, "invalid ZIP entry"))
    }
}
