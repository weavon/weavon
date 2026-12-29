//! The input and the result of a review pull-back.

use std::fmt;

use crate::ReviewKey;
use crate::crypto::Sha256Digest;
use crate::ids::{
    BlockId, GitOid, HmacKeyRef, Locator, ParaId, ReviewId, SnapshotPath, WeavonVersion,
};
use crate::manifest::{EmbeddedCustomXmlManifest, LocalSidecarManifest};
use crate::normalize::{BlockKind, SourceBlockFormat};

/// A comment on a block.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Comment {
    /// The author of the comment.
    pub author: String,
    /// The text of the comment.
    pub text: String,
}

/// A rendered citation in a block.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Citation {
    /// The text in the DOCX, for example `(Smith, 2020)`.
    pub rendered: String,
    /// The citation in the source, for example `@smith2020`.
    pub source_syntax: Option<String>,
}

/// The mathematics of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MathContent {
    /// The block has no mathematics.
    #[default]
    None,
    /// The conversion to the source and back gave the same OMML.
    Lossless,
    /// The conversion lost something, or no conversion ran.
    Unverified,
}

/// One block, as the DOCX reader gives it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadBackBlock {
    /// The kind of the block.
    pub kind: BlockKind,
    /// The text of the block, before the normalization.
    pub text: String,
    /// The block in the markup of the source format. With it, the pull-back
    /// finds an edit that changes only the formatting, and keeps the
    /// formatting that the author added. The same writer must make the markup
    /// of each document.
    pub markup: Option<String>,
    /// The `w14:paraId` of the block.
    pub para_id: Option<ParaId>,
    /// The place of the block in the current source. Only a local block has one.
    pub source_locator: Option<Locator>,
    /// The `w:id` of each `w:ins` and `w:del` in the block.
    pub revision_ids: Vec<u32>,
    /// The comments on the block.
    pub comments: Vec<Comment>,
    /// The citations in the block.
    pub citations: Vec<Citation>,
    /// The mathematics of the block.
    pub math: MathContent,
}

impl ReadBackBlock {
    /// Returns a block with a kind and a text, and with nothing else.
    pub fn new(kind: BlockKind, text: impl Into<String>) -> Self {
        ReadBackBlock {
            kind,
            text: text.into(),
            markup: None,
            para_id: None,
            source_locator: None,
            revision_ids: Vec::new(),
            comments: Vec::new(),
            citations: Vec::new(),
            math: MathContent::None,
        }
    }
}

/// Where Tier 1 got the merge base.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Tier1Origin {
    /// The exact file that the author sent.
    ExplicitSentCopy,
    /// A Git object with the source of the send.
    GitObject {
        /// The identifier of the object.
        oid: GitOid,
    },
    /// A local copy of the source of the send.
    LocalOptInSnapshot {
        /// The path of the copy.
        path: SnapshotPath,
    },
}

/// A merge base that the caller recovered for Tier 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tier1Base {
    /// Where the base is from.
    pub origin: Tier1Origin,
    /// The digest of the recovered bytes: the DOCX for a sent copy, and the
    /// source for a Git object or a snapshot.
    pub digest: Sha256Digest,
    /// The blocks of the sent DOCX. For a source, the blocks of a new export
    /// with the options of the manifest.
    pub blocks: Vec<ReadBackBlock>,
}

/// The tier that gave the merge base.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecoveryTier {
    /// The exact base of the send.
    Tier1DeterministicReExport {
        /// Where the base is from.
        source_origin: Tier1Origin,
        /// The digest of the source of the send.
        source_digest: Sha256Digest,
    },
    /// The returned DOCX with its tracked changes rejected.
    Tier2TrackChangesRejected {
        /// The number of blocks whose tag matched. The other blocks use Tier 3.
        verified_blocks: usize,
    },
    /// The digests and the tags of the manifest.
    Tier3ReadBackManifest {
        /// Which manifests the pull-back had.
        manifest_source: ManifestSource,
        /// `true` when a `w14:paraId` decided which block is which.
        used_para_id_hints: bool,
    },
}

/// The manifests that Tier 3 had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ManifestSource {
    /// The returned DOCX still had the embedded manifest.
    EmbeddedPlusLocalSidecar,
    /// The returned DOCX had no manifest.
    LocalSidecarOnly,
}

/// The input of [`reconcile`](crate::reconcile).
#[derive(Debug, Clone)]
pub struct PullbackRequest<'a> {
    /// The version of the running Weavon.
    pub running_version: &'a WeavonVersion,
    /// The digest of the current source.
    pub local_source_digest: Sha256Digest,
    /// The local sidecar of the send.
    pub sidecar: Option<&'a LocalSidecarManifest>,
    /// The manifest in the returned DOCX.
    pub embedded: Option<&'a EmbeddedCustomXmlManifest>,
    /// The key of the send.
    pub key: Option<&'a ReviewKey>,
    /// The bases that the caller found for Tier 1, in any order.
    pub tier1: &'a [Tier1Base],
    /// The returned DOCX with the tracked changes of the reviewer rejected.
    /// It is `None` when the DOCX has none. A tracked change that
    /// [`SendRecord::prior_author_revision_ids`] names stays.
    ///
    /// [`SendRecord::prior_author_revision_ids`]: crate::SendRecord::prior_author_revision_ids
    pub returned_rejected: Option<&'a [ReadBackBlock]>,
    /// The export of the current source with the options of the manifest.
    pub local: &'a [ReadBackBlock],
    /// The returned DOCX with the tracked changes accepted.
    pub returned: &'a [ReadBackBlock],
}

/// The tier that verified the base of one block, from the strongest proof to
/// the weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BaseTier {
    /// Tier 1.
    Tier1,
    /// Tier 2.
    Tier2,
    /// Tier 3.
    Tier3,
}

impl BaseTier {
    /// Returns the rule identifier for the evidence of a `weavon.resolution`.
    pub const fn rule_id(self) -> &'static str {
        match self {
            BaseTier::Tier1 => "pull_back.tier1_merge_base",
            BaseTier::Tier2 => "pull_back.tier2_rejected_changes_hmac",
            BaseTier::Tier3 => "pull_back.tier3_manifest_hmac",
        }
    }
}

/// A block of the current source that an edit changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalTarget {
    /// The position of the block in [`PullbackRequest::local`].
    pub index: usize,
    /// The place of the block in the current source.
    pub source_locator: Option<Locator>,
    /// The digest of the normalized text. A writer must refuse the edit when
    /// the block has another digest.
    pub expected_digest: Sha256Digest,
}

/// A place between two blocks of the current source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    /// The block before the place, or `None` for the start of the document.
    pub after: Option<LocalTarget>,
    /// The order of the edits that have the same `after`, from 0.
    pub sequence: usize,
}

/// The new content of a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockContent {
    /// The kind of the block.
    pub kind: BlockKind,
    /// The format of `text`.
    pub format: SourceBlockFormat,
    /// The text of the reviewer, with no normalization.
    pub text: String,
}

/// One RFC 1 block operation. Apply all operations to the same source revision as one batch.
/// A move is a deletion and an insertion with the same block ID and returned index.
/// Insert before the first block when the position has no preceding block.
/// At a shared position, insert in ascending sequence order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOp {
    /// Replaces a block.
    ReplaceBlock {
        /// The block.
        target: LocalTarget,
        /// The new content.
        content: BlockContent,
    },
    /// Adds a block.
    InsertBlock {
        /// The place of the block.
        position: Position,
        /// The content.
        content: BlockContent,
    },
    /// Removes a block.
    DeleteBlock {
        /// The block.
        target: LocalTarget,
    },
}

/// An edit of the reviewer with its evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditProposal {
    /// The change.
    pub op: EditOp,
    /// The tier that verified the base. For an added block, it is the weakest
    /// tier of the document.
    pub base_tier: BaseTier,
    /// The digest of the block in the base. An added block has none.
    pub base_digest: Option<Sha256Digest>,
    /// The digest of the block in the returned DOCX. A removed block has none.
    pub returned_digest: Option<Sha256Digest>,
}

/// Why a block needs no change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoOpReason {
    /// Nobody changed the block.
    Unchanged,
    /// Only the author changed the block.
    LocalEditKept,
    /// The author and the reviewer made the same change.
    SameEditOnBothSides,
}

/// Why the author must decide.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AskCause {
    /// RFC 1 requires an insertion anchor and nonempty content.
    UnverifiedInsertion,
    /// The author and the reviewer changed the same place.
    ConcurrentEdit,
    /// The edit touches a tracked change that the author had before the send.
    PriorAuthorRevision,
    /// The edit is in a block with a citation. The rendered text must not
    /// replace the citation.
    Citation {
        /// The citations in the source.
        source_syntax: Vec<String>,
    },
    /// The edit is in a block with mathematics that does not convert without loss.
    Math,
    /// The reviewer commented on the block, and no tracked change answers the comment.
    ReviewerComment,
    /// The formatting differs, and the base has no formatting to compare. The
    /// edit could remove formatting that the author added after the send.
    Formatting,
    /// The block differs only because another Weavon version exported it.
    ExporterUpgrade,
    /// The edit adds, moves or removes a block beside a block with an open question.
    BesideOpenQuestion,
}

impl AskCause {
    /// Returns the `ambiguity_code` of a `weavon.resolution`.
    pub const fn ambiguity_code(&self) -> &'static str {
        match self {
            AskCause::ConcurrentEdit
            | AskCause::PriorAuthorRevision
            | AskCause::Citation { .. }
            | AskCause::BesideOpenQuestion => "concurrent_edit",
            AskCause::UnverifiedInsertion
            | AskCause::Math
            | AskCause::ReviewerComment
            | AskCause::Formatting => "unverified_binding",
            AskCause::ExporterUpgrade => "stale_snapshot",
        }
    }

    /// Returns a question for the author.
    pub const fn prompt(&self) -> &'static str {
        match self {
            AskCause::UnverifiedInsertion => {
                "Check the insertion point and the content of this block."
            }
            AskCause::ConcurrentEdit => {
                "Your draft and the returned review both changed this place. Choose which one to keep."
            }
            AskCause::PriorAuthorRevision => {
                "The reviewer changed a block that already had one of your tracked changes. Choose which text to keep."
            }
            AskCause::Citation { .. } => {
                "The reviewer changed a block with a citation. Choose how to keep the citation in the source."
            }
            AskCause::Math => {
                "The reviewer changed a block with mathematics that does not convert back exactly. Choose which text to keep."
            }
            AskCause::ReviewerComment => "The reviewer commented on this block. Read the comment.",
            AskCause::Formatting => {
                "The formatting of this block differs between your draft and the returned review, and the manifest does not show who changed it. Choose which version to keep."
            }
            AskCause::ExporterUpgrade => {
                "Another Weavon version exported the review, and this block differs between the two versions. Choose which text to keep."
            }
            AskCause::BesideOpenQuestion => {
                "This change is beside a block with an open question. Decide both together."
            }
        }
    }
}

/// One answer to an [`AskCause`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Candidate {
    /// Apply the edit of the reviewer.
    ReviewerVersion(Box<EditProposal>),
    /// Keep the current source.
    LocalVersion,
}

impl Candidate {
    /// Returns the `candidate_id` of a `weavon.resolution`.
    pub const fn id(&self) -> &'static str {
        match self {
            Candidate::ReviewerVersion(_) => "reviewer_version",
            Candidate::LocalVersion => "local_version",
        }
    }
}

/// Why the pull-back stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// More than one block or base matches the evidence.
    AmbiguousMatch,
    /// There is no local sidecar.
    NoSidecar,
    /// The sidecar is of another send.
    OtherReview {
        /// The send of the sidecar.
        sidecar: ReviewId,
        /// The send in the returned DOCX.
        returned: ReviewId,
    },
    /// The key file of the send is missing.
    NoKey(HmacKeyRef),
    /// No block of the source or of the returned DOCX is in the sidecar.
    UnrelatedManifest,
    /// The sidecar changed after the send, or the key is of another send.
    TamperedSidecar,
    /// The manifest in the returned DOCX changed after the send.
    TamperedEmbeddedManifest,
    /// The base that the caller named is not the file of the send.
    WrongSentCopy,
}

impl Refusal {
    /// Returns the RFC 1 error code for this refusal.
    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::AmbiguousMatch => "E_AMBIGUOUS",
            Self::NoSidecar
            | Self::OtherReview { .. }
            | Self::NoKey(_)
            | Self::UnrelatedManifest => "E_SOURCE_MISSING",
            Self::TamperedSidecar | Self::TamperedEmbeddedManifest | Self::WrongSentCopy => {
                "E_ADDRESS_STALE"
            }
        }
    }

    /// Returns the `reason` of a `weavon.resolution`.
    pub const fn reason(&self) -> &'static str {
        match self {
            Refusal::AmbiguousMatch => "ambiguous_match",
            Refusal::NoSidecar
            | Refusal::OtherReview { .. }
            | Refusal::NoKey(_)
            | Refusal::UnrelatedManifest => "missing_required_source",
            Refusal::TamperedSidecar
            | Refusal::TamperedEmbeddedManifest
            | Refusal::WrongSentCopy => "stale_revision",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::AmbiguousMatch => {
                f.write_str("More than one block or base matches this review")
            }
            Refusal::NoSidecar => f.write_str(
                "The local manifest of this review is missing, so the edits have no verified base",
            ),
            Refusal::OtherReview { sidecar, returned } => write!(
                f,
                "The local manifest is of the review {sidecar}, and the returned file is of the review {returned}"
            ),
            Refusal::NoKey(key) => write!(f, "The key {key} of this review is missing"),
            Refusal::UnrelatedManifest => f.write_str(
                "The local manifest has no block of the source and no block of the returned file",
            ),
            Refusal::TamperedSidecar => {
                f.write_str("The local manifest and its key do not agree with the blocks")
            }
            Refusal::TamperedEmbeddedManifest => {
                f.write_str("The manifest in the returned file changed after the export")
            }
            Refusal::WrongSentCopy => {
                f.write_str("The base file is not the file that this review sent")
            }
        }
    }
}

/// The result for one block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullbackOutcome {
    /// The source needs no change.
    NoOp(NoOpReason),
    /// One edit that only the reviewer made.
    Unique(Box<EditProposal>),
    /// The author must decide.
    Ask {
        /// The cause.
        cause: AskCause,
        /// The possible answers.
        candidates: Vec<Candidate>,
    },
    /// There is no verified base. The refusal is for the whole document.
    Refused(Refusal),
}

/// The result for one block, with the identity of the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockOutcome {
    /// The block in the manifest. An added block and a refusal have none.
    pub block_id: Option<BlockId>,
    /// The position of the block in [`PullbackRequest::returned`].
    pub returned_index: Option<usize>,
    /// The result.
    pub outcome: PullbackOutcome,
}

/// A new comment of the reviewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    /// The block in the manifest.
    pub block_id: Option<BlockId>,
    /// The place of the block in the current source.
    pub source_locator: Option<Locator>,
    /// The comment.
    pub comment: Comment,
}

/// A fact about the recovery that the author should know.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PullbackNote {
    /// The running Weavon is not the version that made the export.
    VersionMismatch {
        /// The version of the export.
        sent: WeavonVersion,
        /// The running version.
        running: WeavonVersion,
    },
    /// The new exporter changed these verified Tier 2 blocks without a source edit.
    ExporterDrift {
        /// The affected blocks in send order.
        block_ids: Vec<BlockId>,
    },
    /// The pull-back did not use a Tier 1 base.
    Tier1BaseSkipped {
        /// Where the base is from.
        origin: Tier1Origin,
        /// The cause.
        cause: &'static str,
    },
    /// These blocks have changes that Word did not track, so they use Tier 3.
    UntrackedEdits {
        /// The blocks.
        block_ids: Vec<BlockId>,
    },
    /// The author removed these blocks, and the returned ones have formatting.
    /// Tier 3 has no formatting to compare, so a change of only the formatting
    /// is not visible there.
    FormattingNotCompared {
        /// The blocks.
        block_ids: Vec<BlockId>,
    },
}

impl fmt::Display for PullbackNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PullbackNote::VersionMismatch { sent, running } => write!(
                f,
                "Weavon {sent} exported this review, and this is Weavon {running}"
            ),
            PullbackNote::ExporterDrift { block_ids } => {
                f.write_str("The new exporter changed these blocks")?;
                for id in block_ids {
                    write!(f, " {id}")?;
                }
                Ok(())
            }
            PullbackNote::Tier1BaseSkipped { origin, cause } => {
                match origin {
                    Tier1Origin::ExplicitSentCopy => f.write_str("The sent copy")?,
                    Tier1Origin::GitObject { oid } => write!(f, "The Git object {oid}")?,
                    Tier1Origin::LocalOptInSnapshot { path } => write!(f, "The snapshot {path}")?,
                }
                write!(f, " is not the base because {cause}")
            }
            PullbackNote::UntrackedEdits { block_ids } => write!(
                f,
                "{} blocks have changes that were not tracked",
                block_ids.len()
            ),
            PullbackNote::FormattingNotCompared { block_ids } => write!(
                f,
                "{} blocks that you removed have formatting that the reviewer could have changed",
                block_ids.len()
            ),
        }
    }
}

/// The result of a review pull-back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pullback {
    /// The tier that gave the base. A refused pull-back has none.
    pub tier: Option<RecoveryTier>,
    /// The result of each block, in the order of the returned DOCX. A removed
    /// block is after the block that was before it.
    pub(super) outcomes: Vec<BlockOutcome>,
    /// The new comments of the reviewer.
    pub comments: Vec<ReviewComment>,
    /// The facts about the recovery.
    pub notes: Vec<PullbackNote>,
}

impl Pullback {
    /// Returns the decisions in document order. Callers cannot remove a refusal or a question.
    ///
    /// ```compile_fail,E0616
    /// fn remove_guard(result: &mut weavon_review_manifest::Pullback) {
    ///     result.outcomes.clear();
    /// }
    /// ```
    ///
    /// ```compile_fail,E0594
    /// fn replace_guard(result: &mut weavon_review_manifest::Pullback) {
    ///     result.outcomes()[0] = result.outcomes()[1].clone();
    /// }
    /// ```
    pub fn outcomes(&self) -> &[BlockOutcome] {
        &self.outcomes
    }

    /// Returns all edits, or `None` when one block needs a decision or the
    /// pull-back refused. Then a run with no user must write nothing.
    pub fn unattended_edits(&self) -> Option<Vec<&EditProposal>> {
        self.outcomes
            .iter()
            .filter_map(|block| match &block.outcome {
                PullbackOutcome::NoOp(_) => None,
                PullbackOutcome::Unique(proposal) => Some(Some(&**proposal)),
                PullbackOutcome::Ask { .. } | PullbackOutcome::Refused(_) => Some(None),
            })
            .collect()
    }
}
