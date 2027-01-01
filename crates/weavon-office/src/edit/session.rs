use weavon_archive::xml::{Splice, XmlBudget, XmlLimits};
use weavon_archive::zip::{Archive, ArchiveError, ArchiveLimits, ArchiveOverlay};
use weavon_core::locator::{Locator, PageNo, Part};
use weavon_core::revision::{AddressMove, AnalysisId, EditChange, Receipt, Revision, Sha256Digest};
use weavon_core::{Diagnostic, Limits};

use super::markup;
use super::tree::XmlPart;
use super::types::{
    EditError, EditErrorKind, EditOptions, EditOutcome, EditResult, FillReport,
    SEGMENTATION_VERSION,
};
use super::verify::{self, ReadDocument};
use crate::gather::{Gather as _, Keep as _};
use crate::texts::Quoted;

pub(super) struct Parts<'a> {
    overlay: ArchiveOverlay<'a>,
    names: Vec<String>,
    budget: XmlBudget,
}

impl<'a> Parts<'a> {
    pub(super) fn open(bytes: &'a [u8], limits: &Limits) -> EditResult<Self> {
        let archive_limits = ArchiveLimits::from_limits(limits);
        let names = Archive::open(bytes, archive_limits)
            .map_err(archive_error)?
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .gather();
        Ok(Parts {
            overlay: ArchiveOverlay::open(bytes, archive_limits).map_err(archive_error)?,
            names,
            budget: XmlBudget::new(XmlLimits::from_limits(limits)),
        })
    }

    pub(super) fn names(&self) -> &[String] {
        &self.names
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.names.iter().any(|known| known == name)
    }

    pub(super) fn read(&mut self, name: &str) -> EditResult<Option<Vec<u8>>> {
        Ok(self
            .overlay
            .part(name)
            .map_err(archive_error)?
            .map(|bytes| bytes.into_owned()))
    }

    pub(super) fn xml(&mut self, name: &str) -> EditResult<XmlPart> {
        let bytes = self
            .read(name)?
            .ok_or_else(|| edit_err!(Parse, "The package has no part {}", name))?;
        XmlPart::parse(name, bytes, &self.budget)
    }

    pub(super) fn splice(&mut self, part: &XmlPart, edits: Vec<Splice>) -> EditResult<()> {
        self.replace(part, markup::apply(&part.tree.bytes, edits)?)
    }

    pub(super) fn replace(&mut self, part: &XmlPart, bytes: Vec<u8>) -> EditResult<()> {
        if bytes == part.tree.bytes {
            return Ok(());
        }
        self.overlay
            .replace(part.name.as_str(), bytes)
            .map_err(archive_error)
    }

    pub(super) fn add(&mut self, name: &str, bytes: Vec<u8>) -> EditResult<()> {
        self.overlay.add(name, bytes).map_err(archive_error)?;
        self.names.push(name.to_owned());
        Ok(())
    }

    pub(super) fn remove(&mut self, name: &str) -> EditResult<()> {
        self.overlay.remove(name).map_err(archive_error)?;
        self.names.keep(|known| known != name);
        Ok(())
    }
}

pub(super) fn archive_error(error: ArchiveError) -> EditError {
    let kind = match error {
        ArchiveError::InputTooLarge { .. }
        | ArchiveError::TooManyEntries { .. }
        | ArchiveError::EntryTooLarge { .. }
        | ArchiveError::TotalTooLarge { .. }
        | ArchiveError::CompressionRatioExceeded { .. } => EditErrorKind::Limit,
        _ => EditErrorKind::Parse,
    };
    EditError::new(kind, error.to_string())
}

pub(super) struct Session<'a> {
    pub(super) parts: Parts<'a>,
    pub(super) options: &'a EditOptions,
    base: Revision,
    pub(super) changes: Vec<EditChange>,
    pub(super) moves: Vec<AddressMove>,
    pub(super) fill: Option<FillReport>,
    pub(super) warnings: Vec<Diagnostic>,
}

impl<'a> Session<'a> {
    #[cold]
    #[inline(never)]
    pub(super) fn open(
        input: &'a [u8],
        options: &'a EditOptions,
        stale_at: Option<&Part>,
    ) -> EditResult<Self> {
        let source = options.source_id();
        if let Some(page) = PageNo::new(1) {
            Locator::new(source, Part::Page { page }).map_err(|error| {
                edit_err!(
                    InvalidLocator,
                    "The source id {} is not a locator path: {}",
                    Quoted(source),
                    error
                )
            })?;
        }
        let digest = Sha256Digest::of(input);
        if let Some(expected) = options.expected_sha256()
            && expected != digest
        {
            let error = edit_err!(
                Stale,
                "The source has the SHA-256 {}, not the expected {}",
                digest,
                expected
            );
            return Err(
                match stale_at.and_then(|part| Locator::new(source, part.clone()).ok()) {
                    Some(locator) => error.at(locator),
                    None => error,
                },
            );
        }
        Ok(Session {
            parts: Parts::open(input, options.limits())?,
            options,
            base: revision(source, digest),
            changes: Vec::new(),
            moves: Vec::new(),
            fill: None,
            warnings: Vec::new(),
        })
    }

    pub(super) fn locator(&self, part: Part) -> EditResult<Locator> {
        Locator::new(self.options.source_id(), part)
            .map_err(|error| edit_err!(InvalidLocator, "{}", error))
    }

    pub(super) fn locate(&self, part: EditResult<Part>) -> EditResult<Locator> {
        self.locator(part?)
    }

    pub(super) fn replaced(&mut self, locator: Locator, before: &str, after: &str) {
        self.changes.push(EditChange::Replaced {
            locator,
            before: text_digest(before),
            after: text_digest(after),
        });
    }

    #[cold]
    #[inline(never)]
    pub(super) fn finish(
        self,
        read: ReadDocument,
        input: &[u8],
        check: &dyn Fn(&[u8], &Limits) -> EditResult<()>,
    ) -> EditResult<EditOutcome> {
        let Session {
            parts,
            options,
            base,
            changes,
            moves,
            fill,
            warnings,
        } = self;
        let written = parts.overlay.write().map_err(archive_error)?;
        let limits = options.limits();
        if written.bytes.len() as u64 > limits.max_output_size {
            return Err(edit_err!(
                Limit,
                "The output has {} bytes, more than the limit of {}",
                written.bytes.len(),
                limits.max_output_size
            ));
        }
        let output_limits = verify::output_limits(limits);
        let untouched_entries = verify::package(input, &written, limits, read)?;
        check(&written.bytes, &output_limits).map_err(EditError::in_output)?;
        let mut receipt = Receipt::new(
            base,
            revision(options.source_id(), Sha256Digest::of(&written.bytes)),
        );
        receipt.changes = changes;
        receipt.moves = moves;
        let touched_parts = [
            written.changed_parts,
            written.added_parts,
            written.removed_parts,
        ]
        .concat();
        Ok(EditOutcome {
            bytes: written.bytes,
            receipt,
            touched_parts,
            untouched_entries,
            fill,
            warnings,
        })
    }
}

fn revision(source: &str, digest: Sha256Digest) -> Revision {
    Revision::new(source, digest, AnalysisId::new(SEGMENTATION_VERSION))
}

pub(super) fn text_digest(text: &str) -> Sha256Digest {
    Sha256Digest::of(text.as_bytes())
}
