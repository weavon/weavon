use std::num::NonZeroU32;

use weavon_archive::zip::ArchiveLimits;
use weavon_core::revision::Sha256Digest;

use super::error::DocxEditError;
use super::publish::DocxEditOutput;

/// The paragraph that a new paragraph follows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParagraphAnchor {
    /// One paragraph of the main document part, by its block number.
    Block(NonZeroU32),
    /// The one paragraph with this `w14:paraId`, with the rules of
    /// [`EditTarget::ParaId`](super::EditTarget::ParaId).
    ParaId {
        /// The `w14:paraId`.
        para_id: u32,
        /// The SHA-256 of the text of the paragraph when the caller read it.
        expect_text_sha256: Sha256Digest,
    },
}

/// A new paragraph or a new table row.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DocxInsert {
    /// A paragraph after the anchor, in the same part and the same parent.
    Paragraph {
        /// The paragraph that the new paragraph follows.
        after: ParagraphAnchor,
        /// The text. A `\t` is a `w:tab`, and a `\n` is a `w:br`.
        text: String,
    },
    /// A row of a table of the main document part.
    TableRow {
        /// The table, by its position in the main document part. A table in
        /// a table has its own position.
        table: NonZeroU32,
        /// The number of rows before the new row. `0` puts the new row first.
        after_row: u32,
        /// The text of each cell.
        cells: Vec<String>,
    },
}

/// Inserts a paragraph or a table row into the DOCX package `bytes`.
///
/// # Errors
///
/// The insert is not supported yet.
pub fn insert_docx(
    bytes: &[u8],
    source_id: &str,
    insert: &DocxInsert,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    let _ = (bytes, source_id, insert, limits);
    Err(DocxEditError::NoMatch)
}
