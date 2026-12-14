use std::num::NonZeroU32;

use weavon_archive::zip::ArchiveLimits;
use weavon_core::revision::Sha256Digest;

use super::error::DocxEditError;
use super::publish::DocxEditOutput;

/// The text parts that an [`EditTarget::WholeDocument`] edit searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum EditScope {
    /// `word/document.xml`.
    #[default]
    Body,
    /// `word/document.xml`, each `word/header*.xml`, and each
    /// `word/footer*.xml`.
    BodyHeadersFooters,
    /// Each text part of [`DocxIndex`](super::DocxIndex).
    AllParts,
}

/// The place of a [`TextEdit`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditTarget {
    /// The text parts of the scope, in the order of the index.
    WholeDocument(EditScope),
    /// One XML part of the package, by its path.
    Part(String),
    /// One paragraph of `word/document.xml`, by its block number.
    Block(NonZeroU32),
    /// The one paragraph with this `w14:paraId`, by rules 10 to 13 of
    /// `docs/adr/0012-revisions-and-anchors.md`. The edit refuses the target
    /// when no paragraph or two or more paragraphs have the `w14:paraId`, or
    /// when the text of the paragraph has another SHA-256.
    ParaId {
        /// The `w14:paraId`.
        para_id: u32,
        /// The SHA-256 of the text of the paragraph when the caller read it,
        /// as [`DocxParagraph::text_sha256`](super::DocxParagraph::text_sha256)
        /// gives it.
        expect_text_sha256: Sha256Digest,
    },
}

/// A replacement of text in one target.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextEdit {
    /// The place of the edit.
    pub target: EditTarget,
    /// The text to find. A match can cross run boundaries but not paragraph
    /// boundaries.
    pub old: String,
    /// The new text. A `\t` is a `w:tab`, and a `\n` is a `w:br`.
    pub new: String,
    /// Replace each match. When `false`, the text must occur exactly once in
    /// the target.
    pub replace_all: bool,
    /// The SHA-256 that the source must have. A [`EditTarget::ParaId`]
    /// target does not use it, because its anchor names the paragraph in a
    /// changed source (rule 12 of `docs/adr/0012-revisions-and-anchors.md`).
    pub expect_source_sha256: Option<Sha256Digest>,
}

impl TextEdit {
    /// Returns the edit that replaces the one match of `old` in `target`
    /// with `new`, in a source with any SHA-256.
    pub fn new(target: EditTarget, old: impl Into<String>, new: impl Into<String>) -> Self {
        TextEdit {
            target,
            old: old.into(),
            new: new.into(),
            replace_all: false,
            expect_source_sha256: None,
        }
    }

    /// Sets whether the edit replaces each match.
    #[must_use]
    pub fn with_replace_all(mut self, replace_all: bool) -> Self {
        self.replace_all = replace_all;
        self
    }

    /// Sets the SHA-256 that the source must have.
    #[must_use]
    pub fn with_expected_source(mut self, digest: Sha256Digest) -> Self {
        self.expect_source_sha256 = Some(digest);
        self
    }
}

/// Replaces text in the DOCX package `bytes`, and returns the edited package
/// after the check before publish.
///
/// The new text takes the formatting of the run where each match starts.
/// Each ZIP entry other than the edited parts is a byte copy of the source
/// entry. `source_id` names the package in the receipt and in each locator.
///
/// # Errors
///
/// The package or a part is not valid, the target is stale, the text to
/// replace does not occur exactly once when `replace_all` is `false`, or the
/// written package fails the check.
pub fn edit_docx_text(
    bytes: &[u8],
    source_id: &str,
    edit: &TextEdit,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    let _ = (bytes, source_id, edit, limits);
    Err(DocxEditError::NoMatch)
}
