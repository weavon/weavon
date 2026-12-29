//! Byte-preserving edits of PPTX and XLSX files.
//!
//! Each edit takes the bytes of a package and returns the bytes of a new
//! package. An archive entry that the edit does not change is a byte copy of
//! the input entry. A changed XML part is the input part with byte-range
//! splices, so the bytes outside the edited elements stay the same.
//!
//! Before an edit returns, it opens the result again. It checks that the
//! archive opens, that each untouched entry has the bytes of the input
//! entry, that each changed XML part parses, that the reader of the format
//! reads the result, and that each target holds the new content. An edit
//! that fails a check returns `E_VERIFY_FAILED` and no bytes.
//!
//! An [`EditOutcome`] holds the bytes and a
//! [`Receipt`](weavon_core::revision::Receipt) by
//! `docs/adr/0012-revisions-and-anchors.md`. With
//! [`EditOptions::expect_sha256`], an edit of other bytes fails with
//! `E_ADDRESS_STALE`.

mod fill;
pub(crate) mod markup;
mod opc;
pub(crate) mod pptx;
mod session;
#[cfg(test)]
mod tests;
mod tree;
mod types;
mod verify;
pub(crate) mod xlsx;

#[cfg(feature = "editor")]
pub use pptx::slide_spans;
pub use pptx::{PptxEdit, TextTarget, edit_pptx, fill_pptx};
pub use types::{
    CellValue, EditError, EditErrorKind, EditOptions, EditOutcome, FillMode, FillReport,
    SEGMENTATION_VERSION,
};
pub use xlsx::{CellTarget, XlsxEdit, edit_xlsx, fill_xlsx};
#[cfg(feature = "editor")]
pub use xlsx::{calculation, computed};
