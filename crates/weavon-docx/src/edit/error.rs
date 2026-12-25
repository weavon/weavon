use std::fmt;
use std::num::NonZeroU32;

use weavon_archive::ooxml::ReplaceError;
use weavon_archive::zip::ArchiveError;
use weavon_core::locator::{Loc, Locator, LocatorError};
use weavon_core::revision::Sha256Digest;
use weavon_core::{Diagnostic, DiagnosticEntry};

use super::fill::{DataProblem, TemplateIssue};

/// An error of an edit, an index, or a template fill. An edit that returns
/// an error writes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DocxEditError {
    /// The package cannot be opened, read, or written.
    Archive(ArchiveError),
    /// The source identifier cannot be the path of a locator.
    SourceId(LocatorError),
    /// The package has no part with this path.
    MissingPart {
        /// The path of the part in the package.
        part: String,
    },
    /// A part is not UTF-8 or not well-formed XML.
    MalformedPart {
        /// The path of the part in the package.
        part: String,
        /// The byte offset of the fault in the part.
        offset: usize,
        /// The fault.
        detail: String,
    },
    /// The address of the edit does not name exactly one part of the current
    /// source (`E_ADDRESS_STALE`).
    Stale(Box<StaleAddress>),
    /// The text to find does not occur in the target.
    NoMatch,
    /// The text to find occurs more than once, and the edit asked for one
    /// match.
    ManyMatches {
        /// The number of matches.
        count: usize,
        /// The locator of each paragraph with a match, in document order.
        candidates: Vec<Locator>,
    },
    /// The text to replace is empty, or the new text has a character that
    /// a DOCX part cannot hold.
    Replace(ReplaceError),
    /// The template has tags that do not make a valid template.
    Template(Vec<TemplateIssue>),
    /// The data of a template fill has no usable value for a tag.
    TemplateData {
        /// The key of the tag, as the template writes it.
        key: String,
        /// The paragraph of the tag.
        locator: Locator,
        /// The problem.
        problem: DataProblem,
    },
    /// The table does not exist, or it cannot take the new row at this
    /// position with this number of cells.
    TableRow {
        /// The table, by its position in the main document part.
        table: NonZeroU32,
        /// The fault.
        detail: String,
    },
    /// The anchor of a comment is not in the main document part.
    CommentOutsideBody {
        /// The part of the anchor.
        part: String,
    },
    /// The written package did not pass the check before the edit returns it.
    Verify {
        /// The part that failed the check, or `None` for the package.
        part: Option<String>,
        /// The fault.
        detail: String,
    },
}

pub(super) type EditResult<T> = std::result::Result<T, Box<DocxEditError>>;

impl DocxEditError {
    #[cfg_attr(not(test), allow(dead_code, reason = "used in edit unit tests"))]
    pub(super) fn verify(part: Option<&str>, detail: impl Into<String>) -> Self {
        DocxEditError::Verify {
            part: part.map(str::to_owned),
            detail: detail.into(),
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn verify_cold(part: Option<&str>, slot: usize) -> Box<Self> {
        Self::verify_box(part, crate::cold::get(slot))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn verify_box(part: Option<&str>, detail: &str) -> Box<Self> {
        Box::new(DocxEditError::Verify {
            part: part.map(str::to_owned),
            detail: detail.to_owned(),
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn verify_owned(part: Option<&str>, detail: String) -> Box<Self> {
        Box::new(DocxEditError::Verify {
            part: part.map(str::to_owned),
            detail,
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn missing_part(part: &str) -> Box<Self> {
        Box::new(DocxEditError::MissingPart {
            part: part.to_owned(),
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn malformed(part: &str, offset: usize, detail: &str) -> Box<Self> {
        Box::new(DocxEditError::MalformedPart {
            part: part.to_owned(),
            offset,
            detail: detail.to_owned(),
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn source_id(error: LocatorError) -> Box<Self> {
        Box::new(DocxEditError::SourceId(error))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn replace_err(error: ReplaceError) -> Box<Self> {
        Box::new(DocxEditError::Replace(error))
    }
}

impl From<ArchiveError> for DocxEditError {
    fn from(error: ArchiveError) -> Self {
        DocxEditError::Archive(error)
    }
}

impl From<ArchiveError> for Box<DocxEditError> {
    #[cold]
    #[inline(never)]
    fn from(error: ArchiveError) -> Self {
        Box::new(DocxEditError::Archive(error))
    }
}

impl From<StaleAddress> for DocxEditError {
    fn from(stale: StaleAddress) -> Self {
        DocxEditError::Stale(Box::new(stale))
    }
}

impl From<StaleAddress> for Box<DocxEditError> {
    #[cold]
    #[inline(never)]
    fn from(stale: StaleAddress) -> Self {
        Box::new(DocxEditError::Stale(Box::new(stale)))
    }
}

impl fmt::Display for DocxEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::cold::{self, write_fmt};
        match self {
            DocxEditError::Archive(error) => write_fmt(f, cold::FMT_EDIT_ARCHIVE, &[error]),
            DocxEditError::SourceId(error) => write_fmt(f, cold::FMT_EDIT_SOURCE_ID, &[error]),
            DocxEditError::MissingPart { part } => {
                write_fmt(f, cold::FMT_EDIT_MISSING_PART, &[part])
            }
            DocxEditError::MalformedPart {
                part,
                offset,
                detail,
            } => write_fmt(f, cold::FMT_EDIT_MALFORMED_PART, &[part, offset, detail]),
            DocxEditError::Stale(stale) => stale.fmt(f),
            DocxEditError::NoMatch => f.write_str(cold::get(cold::FMT_EDIT_NO_MATCH)),
            DocxEditError::ManyMatches { count, .. } => {
                write_fmt(f, cold::FMT_EDIT_MANY_MATCHES, &[count])
            }
            DocxEditError::Replace(error) => error.fmt(f),
            DocxEditError::Template(issues) => match issues.as_slice() {
                [issue] => issue.fmt(f),
                _ => write_fmt(f, cold::FMT_EDIT_TEMPLATE_MANY, &[&issues.len()]),
            },
            DocxEditError::TemplateData {
                key,
                locator,
                problem,
            } => write_fmt(f, cold::FMT_EDIT_TEMPLATE_DATA, &[key, locator, problem]),
            DocxEditError::TableRow { table, detail } => {
                write_fmt(f, cold::FMT_EDIT_TABLE_ROW, &[table, detail])
            }
            DocxEditError::CommentOutsideBody { part } => {
                write_fmt(f, cold::FMT_EDIT_COMMENT_OUTSIDE, &[part])
            }
            DocxEditError::Verify { part, detail } => match part {
                Some(part) => write_fmt(f, cold::FMT_EDIT_VERIFY_PART, &[part, detail]),
                None => write_fmt(f, cold::FMT_EDIT_VERIFY_PKG, &[detail]),
            },
        }
    }
}

impl std::error::Error for DocxEditError {}

/// An address that does not name exactly one part of the current source.
/// Rules 8, 12, and 13 of `docs/adr/0012-revisions-and-anchors.md` refuse
/// each of these addresses with the error `E_ADDRESS_STALE`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StaleAddress {
    /// The source does not have the expected SHA-256.
    SourceDigest {
        /// The SHA-256 that the edit expects.
        expected: Sha256Digest,
        /// The SHA-256 of the source.
        actual: Sha256Digest,
        /// The block or the part of the edit, or else the source.
        loc: Loc,
    },
    /// The main document part has no paragraph with this block number.
    MissingBlock {
        /// The block number of the edit.
        block: NonZeroU32,
        /// The number of paragraphs of the main document part.
        blocks: usize,
        /// The locator of the block.
        loc: Loc,
    },
    /// No paragraph has this `w14:paraId`.
    MissingParaId {
        /// The `w14:paraId` of the edit.
        para_id: u32,
        /// The source.
        loc: Loc,
    },
    /// Two or more paragraphs have this `w14:paraId`.
    DuplicateParaId {
        /// The `w14:paraId` of the edit.
        para_id: u32,
        /// The locator of each paragraph with the `w14:paraId`.
        candidates: Vec<Locator>,
        /// The source.
        loc: Loc,
    },
    /// The text of the paragraph with this `w14:paraId` changed.
    TextDigest {
        /// The `w14:paraId` of the edit.
        para_id: u32,
        /// The paragraph with the `w14:paraId`.
        locator: Locator,
        /// The SHA-256 of the text that the edit expects.
        expected: Sha256Digest,
        /// The SHA-256 of the current text.
        actual: Sha256Digest,
    },
}

impl StaleAddress {
    /// The diagnostic code of a stale address in `docs/adr/0011-errors.md`.
    pub const CODE: &'static str = "E_ADDRESS_STALE";

    /// Returns the diagnostic of the address. Its `loc` is the place that
    /// the address names. That is the block of a block target, the part of
    /// a part target, or the paragraph of a `w14:paraId` whose text changed.
    /// For other addresses it is the source. Each candidate of a duplicate
    /// `w14:paraId` is a secondary item.
    pub fn to_diagnostic(&self) -> DiagnosticEntry {
        let entry = DiagnosticEntry::from(Diagnostic::error(Self::CODE, self.to_string()));
        match self {
            StaleAddress::TextDigest { locator, .. } => {
                entry.with_loc(Loc::Locator(locator.clone()))
            }
            StaleAddress::DuplicateParaId {
                candidates, loc, ..
            } => candidates
                .iter()
                .fold(entry.with_loc(loc.clone()), |entry, candidate| {
                    entry.with_secondary_loc(Loc::Locator(candidate.clone()), "candidate")
                }),
            StaleAddress::SourceDigest { loc, .. }
            | StaleAddress::MissingBlock { loc, .. }
            | StaleAddress::MissingParaId { loc, .. } => entry.with_loc(loc.clone()),
        }
    }
}

impl fmt::Display for StaleAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::cold::{self, Hex8, write_fmt};
        match self {
            StaleAddress::SourceDigest {
                expected, actual, ..
            } => write_fmt(f, cold::FMT_STALE_SOURCE_DIGEST, &[actual, expected]),
            StaleAddress::MissingBlock { block, blocks, .. } => {
                write_fmt(f, cold::FMT_STALE_MISSING_BLOCK, &[blocks, block])
            }
            StaleAddress::MissingParaId { para_id, .. } => {
                write_fmt(f, cold::FMT_STALE_MISSING_PARA_ID, &[&Hex8(*para_id)])
            }
            StaleAddress::DuplicateParaId {
                para_id,
                candidates,
                ..
            } => write_fmt(
                f,
                cold::FMT_STALE_DUP_PARA_ID,
                &[&candidates.len(), &Hex8(*para_id)],
            ),
            StaleAddress::TextDigest {
                para_id,
                locator,
                expected,
                actual,
            } => write_fmt(
                f,
                cold::FMT_STALE_TEXT_DIGEST,
                &[locator, &Hex8(*para_id), actual, expected],
            ),
        }
    }
}
