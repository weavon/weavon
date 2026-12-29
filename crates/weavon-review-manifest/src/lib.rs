#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Review manifests and review pull-back for Weavon DOCX exports.
//!
//! When an author sends a DOCX for review, Weavon records what it sent.
//! When the DOCX comes back, the pull-back finds the edits of the reviewer
//! and brings them to the source document. It never overwrites a change that
//! the author made in the meantime.
//!
//! - [`LocalSidecarManifest`] is the full record. It stays on the machine of
//!   the author.
//! - [`EmbeddedCustomXmlManifest`] is the part of the record in the DOCX. It
//!   holds opaque identifiers and keyed tags. Its type has no field for a
//!   path, a source digest or a digest without a key.
//! - [`reconcile`] compares the sent document, the current source and the
//!   returned document. A move has two outcomes, a deletion and an insertion.
//! - [`strip_review_manifests`] removes the manifest from a package.
//!
//! The crate reads no file, writes no file and uses the shared digest and Unicode tables. The caller
//! gives it the blocks that the DOCX reader returns.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod crypto;
mod custom_xml;
mod ids;
mod json;
mod manifest;
mod normalize;
mod reconcile;
mod strip;
mod wire;
mod xml;

pub use crypto::{HmacSha256, HmacTag, ReviewKey, Sha256, Sha256Digest, constant_time_eq};
pub use custom_xml::{
    CUSTOM_XML_PROPS_CONTENT_TYPE, CUSTOM_XML_RELATIONSHIP, CustomXmlParts, PackagePart,
};
pub use ids::{
    BlockId, FilingProfileId, GitOid, HmacKeyRef, InvalidValue, Locator, ParaId, ReviewId,
    SnapshotPath, WeavonVersion,
};
pub use manifest::{
    CustomXmlPackaging, EmbeddedCustomXmlManifest, EmbeddedEntry, ExportOptions,
    LocalSidecarManifest, ManifestCompatMode, ManifestError, ManifestProblem, ManifestTrackChanges,
    ReviewManifest, SendRecord, SentBlock, SidecarBlock, SnapshotRef,
};
pub use normalize::{BlockKind, NormalizedText, SourceBlockFormat, SourceFormat, Whitespace};
pub use reconcile::{
    AskCause, BaseTier, BlockContent, BlockOutcome, Candidate, Citation, Comment, EditOp,
    EditProposal, LocalTarget, ManifestSource, MathContent, NoOpReason, Position, Pullback,
    PullbackNote, PullbackOutcome, PullbackRequest, ReadBackBlock, RecoveryTier, Refusal,
    ReviewComment, Tier1Base, Tier1Origin, reconcile,
};
pub use strip::{StripError, StripReport, review_manifest_stripped, strip_review_manifests};
pub use wire::{MANIFEST_NAMESPACE, MANIFEST_SCHEMA};
