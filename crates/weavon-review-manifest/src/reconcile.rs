//! The review pull-back: the recovery of the merge base in three tiers, and
//! the comparison of the base, the current source and the returned DOCX.

mod align;
mod classify;
mod types;

use self::align::{Alignment, Item, Key, align};
use self::classify::Merge;
pub use self::types::{
    AskCause, BaseTier, BlockContent, BlockOutcome, Candidate, Citation, Comment, EditOp,
    EditProposal, LocalTarget, ManifestSource, MathContent, NoOpReason, Position, Pullback,
    PullbackNote, PullbackOutcome, PullbackRequest, ReadBackBlock, RecoveryTier, Refusal,
    ReviewComment, Tier1Base, Tier1Origin,
};
use crate::crypto::ReviewKey;
use crate::ids::{Locator, ParaId};
use crate::manifest::{EmbeddedCustomXmlManifest, LocalSidecarManifest, SidecarBlock, SnapshotRef};
use crate::normalize::NormalizedText;

/// A block with its normalized text and its identity.
struct Prepared<'a> {
    block: &'a ReadBackBlock,
    text: NormalizedText,
    key: Key,
}

impl Prepared<'_> {
    fn item(&self) -> Item<'_> {
        Item {
            key: self.key,
            para_id: self.block.para_id,
            text: Some(self.text.as_str()),
        }
    }
}

/// One block of the merge base.
struct BaseBlock<'a> {
    entry: Option<&'a SidecarBlock>,
    key: Key,
    para_id: Option<ParaId>,
    /// The block itself, when a tier recovered it.
    content: Option<&'a Prepared<'a>>,
    tier: BaseTier,
}

impl<'a> BaseBlock<'a> {
    fn item(&self) -> Item<'_> {
        Item {
            key: self.key,
            para_id: self.para_id,
            text: self.content.map(|content| content.text.as_str()),
        }
    }

    fn from_entry(entry: &'a SidecarBlock) -> Self {
        BaseBlock {
            entry: Some(entry),
            key: entry_key(entry),
            para_id: entry.para_id_hint,
            content: None,
            tier: BaseTier::Tier3,
        }
    }
}

fn prepare(blocks: &[ReadBackBlock]) -> Vec<Prepared<'_>> {
    blocks
        .iter()
        .map(|block| {
            let text = NormalizedText::new(block.kind, &block.text);
            let key = Key {
                kind: block.kind,
                digest: text.digest(),
            };
            Prepared { block, text, key }
        })
        .collect()
}

fn items<'a>(blocks: &'a [Prepared<'_>]) -> Vec<Item<'a>> {
    blocks.iter().map(Prepared::item).collect()
}

fn entry_key(entry: &SidecarBlock) -> Key {
    Key {
        kind: entry.kind,
        digest: entry.exported_digest_sha256,
    }
}

/// Compares the returned review with the current source.
///
/// The function recovers the merge base in this order:
///
/// 1. The sent copy, a Git object or a local snapshot.
/// 2. The returned DOCX with its tracked changes rejected, for each block
///    whose tag matches the sidecar.
/// 3. The digests and the tags of the sidecar.
///
/// It reads no file and writes no file. When no base has a proof, the result
/// is one [`PullbackOutcome::Refused`].
///
/// ```
/// use std::collections::BTreeSet;
/// use weavon_review_manifest::*;
///
/// let sent = [SentBlock {
///     kind: BlockKind::Para,
///     text: "Payment is due in 30 days.".to_owned(),
///     locator: "memo.docx#b1".parse()?,
///     source_locator: Some("memo.md#b1".parse()?),
///     para_id: None,
/// }];
/// let source_digest = Sha256Digest::of(b"Payment is due in 30 days.\n");
/// let record = SendRecord {
///     review_id: "rev_0123456789abcdef".parse()?,
///     weavon_version: "0.4.0".parse()?,
///     source_format: SourceFormat::Markdown,
///     source_digest,
///     exported_docx_digest: None,
///     export_options: ExportOptions {
///         compat_mode: ManifestCompatMode::Native,
///         track_changes: ManifestTrackChanges::All,
///         number_sections: false,
///         toc: false,
///         extensions: Vec::new(),
///         reference_doc_digest: None,
///         template_digest: None,
///     },
///     snapshot_ref: None,
///     prior_author_revision_ids: BTreeSet::new(),
/// };
/// # let random: [u8; 32] = std::array::from_fn(|i| i as u8);
/// let key = ReviewKey::from_random_bytes(random)?;
/// let sidecar = LocalSidecarManifest::for_send(record, &sent, &key)?;
///
/// let local = [ReadBackBlock::new(BlockKind::Para, "Payment is due in 30 days.")];
/// let returned = [ReadBackBlock::new(BlockKind::Para, "Payment is due in 45 days.")];
/// let result = reconcile(&PullbackRequest {
///     running_version: &"0.4.0".parse()?,
///     local_source_digest: source_digest,
///     sidecar: Some(&sidecar),
///     embedded: None,
///     key: Some(&key),
///     tier1: &[],
///     returned_rejected: None,
///     local: &local,
///     returned: &returned,
/// });
/// assert_eq!(result.unattended_edits().map(|edits| edits.len()), Some(1));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn reconcile(request: &PullbackRequest<'_>) -> Pullback {
    let mut notes = Vec::new();
    match pull_back(request, &mut notes) {
        Ok((tier, outcomes, comments)) => Pullback {
            tier: Some(tier),
            outcomes,
            comments,
            notes,
        },
        Err(refusal) => Pullback {
            tier: None,
            outcomes: vec![BlockOutcome {
                block_id: None,
                returned_index: None,
                outcome: PullbackOutcome::Refused(refusal),
            }],
            comments: Vec::new(),
            notes,
        },
    }
}

type Merged = (RecoveryTier, Vec<BlockOutcome>, Vec<ReviewComment>);

fn pull_back(
    request: &PullbackRequest<'_>,
    notes: &mut Vec<PullbackNote>,
) -> Result<Merged, Refusal> {
    let sidecar = request.sidecar.ok_or(Refusal::NoSidecar)?;
    let record = sidecar.record();
    if !sidecar.is_intact() {
        return Err(Refusal::TamperedSidecar);
    }
    if let Some(embedded) = request.embedded {
        check_embedded(sidecar, embedded)?;
    }
    let blocks = sidecar.blocks();
    if duplicate_anchor(blocks.iter().map(|b| &b.locator))
        || duplicate_anchor(blocks.iter().filter_map(|b| b.source_locator.as_ref()))
        || duplicate_anchor(
            request
                .local
                .iter()
                .filter_map(|b| b.source_locator.as_ref()),
        )
    {
        return Err(Refusal::AmbiguousMatch);
    }
    let is_upgraded = *request.running_version != record.weavon_version;
    if is_upgraded {
        notes.push(PullbackNote::VersionMismatch {
            sent: record.weavon_version.clone(),
            running: request.running_version.clone(),
        });
    }

    let local = prepare(request.local);
    let returned = prepare(request.returned);
    let rejected = request.returned_rejected.map(prepare);
    let tier1 = tier1_base(request, sidecar, notes)?;
    let tier1_blocks = tier1.map(|base| (base, prepare(&base.blocks)));

    let (mut base, tier) = match &tier1_blocks {
        Some((found, blocks)) => {
            let tier = RecoveryTier::Tier1DeterministicReExport {
                source_origin: found.origin.clone(),
                source_digest: record.source_digest,
            };
            (base_of_tier1(sidecar, blocks)?, Some(tier))
        }
        None => {
            let key = request
                .key
                .ok_or_else(|| Refusal::NoKey(sidecar.hmac_key_ref().clone()))?;
            let known = local
                .iter()
                .chain(&returned)
                .chain(rejected.iter().flatten());
            check_tags(sidecar, key, known, request.embedded.is_some())?;
            let mut base: Vec<BaseBlock<'_>> =
                sidecar.blocks().iter().map(BaseBlock::from_entry).collect();
            let verified = rejected
                .as_ref()
                .map_or(Ok(0), |rejected| recover_tier2(&mut base, rejected, notes))?;
            let tier = (verified > 0).then_some(RecoveryTier::Tier2TrackChangesRejected {
                verified_blocks: verified,
            });
            (base, tier)
        }
    };

    let to_local = align(&base_items(&base), &items(&local))?;
    for (block, at) in base.iter_mut().zip(&to_local.to_other) {
        let same = at
            .map(|at| &local[at])
            .filter(|local| local.key == block.key);
        if block.content.is_none() {
            block.content = same;
        }
    }
    let to_returned = align(
        &items_with_local_text(&base, &to_local, &local),
        &items(&returned),
    )?;
    let tier = tier.unwrap_or(RecoveryTier::Tier3ReadBackManifest {
        manifest_source: match request.embedded {
            Some(_) => ManifestSource::EmbeddedPlusLocalSidecar,
            None => ManifestSource::LocalSidecarOnly,
        },
        used_para_id_hints: to_local.used_para_id || to_returned.used_para_id,
    });

    let weakest_tier = base.iter().map(|block| block.tier).max();
    let merge = Merge {
        weakest_tier: weakest_tier.unwrap_or(BaseTier::Tier3),
        base,
        local: &local,
        returned: &returned,
        to_local,
        to_returned,
        record,
        is_source_unchanged: request.local_source_digest == record.source_digest,
        is_upgraded,
    };
    let block_ids = merge.exporter_drift();
    if !block_ids.is_empty() {
        notes.push(PullbackNote::ExporterDrift { block_ids });
    }
    let block_ids = merge.removed_with_formatting();
    if !block_ids.is_empty() {
        notes.push(PullbackNote::FormattingNotCompared { block_ids });
    }
    let (outcomes, comments) = merge.classify();
    Ok((tier, outcomes, comments))
}

fn duplicate_anchor<'a>(locators: impl Iterator<Item = &'a Locator>) -> bool {
    let mut seen: Vec<&str> = locators.map(Locator::as_str).collect();
    weavon_base::sort::sort_unstable(&mut seen);
    seen.windows(2).any(|pair| pair[0] == pair[1])
}

fn base_items<'a>(base: &'a [BaseBlock<'_>]) -> Vec<Item<'a>> {
    base.iter().map(BaseBlock::item).collect()
}

/// Returns the base with the text of the local block where the base text is
/// not known. The text only helps to find an edited block again.
fn items_with_local_text<'a>(
    base: &'a [BaseBlock<'_>],
    to_local: &Alignment,
    local: &'a [Prepared<'_>],
) -> Vec<Item<'a>> {
    base.iter()
        .zip(&to_local.to_other)
        .map(|(block, at)| {
            let item = block.item();
            Item {
                text: item.text.or(at.map(|at| local[at].text.as_str())),
                ..item
            }
        })
        .collect()
}

/// Checks that the manifest in the returned file is the one of the sidecar.
fn check_embedded(
    sidecar: &LocalSidecarManifest,
    embedded: &EmbeddedCustomXmlManifest,
) -> Result<(), Refusal> {
    let record = sidecar.record();
    if *embedded.review_id() != record.review_id {
        return Err(Refusal::OtherReview {
            sidecar: record.review_id.clone(),
            returned: embedded.review_id().clone(),
        });
    }
    let entries = embedded.entries();
    let is_same = *embedded.weavon_version() == record.weavon_version
        && entries.len() == sidecar.blocks().len()
        && entries.iter().zip(sidecar.blocks()).all(|(entry, block)| {
            entry.block_id == block.block_id
                && entry.kind == block.kind
                && entry
                    .para_id_hint
                    .is_none_or(|id| block.para_id_hint == Some(id))
                && entry
                    .exported_hmac_sha256
                    .is_none_or(|tag| tag == block.exported_hmac_sha256)
        });
    is_same
        .then_some(())
        .ok_or(Refusal::TamperedEmbeddedManifest)
}

/// Checks the tag of each sidecar block whose text one of the documents has.
fn check_tags<'a>(
    sidecar: &LocalSidecarManifest,
    key: &ReviewKey,
    known: impl Iterator<Item = &'a Prepared<'a>>,
    has_embedded: bool,
) -> Result<(), Refusal> {
    let mut texts: Vec<(Key, &NormalizedText)> =
        known.map(|block| (block.key, &block.text)).collect();
    weavon_base::sort::sort_unstable_by(&mut texts, |a, b| a.0.cmp(&b.0));
    let mut is_related = has_embedded;
    for entry in sidecar.blocks() {
        let wanted = entry_key(entry);
        if let Ok(pos) = texts.binary_search_by(|(k, _)| k.cmp(&wanted)) {
            if key.tag(&entry.block_id, texts[pos].1) != entry.exported_hmac_sha256 {
                return Err(Refusal::TamperedSidecar);
            }
            is_related = true;
        }
    }
    is_related.then_some(()).ok_or(Refusal::UnrelatedManifest)
}

/// Checks each candidate before choosing the strongest verified origin.
fn tier1_base<'a>(
    request: &PullbackRequest<'a>,
    sidecar: &LocalSidecarManifest,
    notes: &mut Vec<PullbackNote>,
) -> Result<Option<&'a Tier1Base>, Refusal> {
    let record = sidecar.record();
    let has_sent_blocks = |base: &Tier1Base| {
        prepare(&base.blocks)
            .iter()
            .map(|block| block.key)
            .eq(sidecar.blocks().iter().map(entry_key))
    };
    let mut bases: Vec<&Tier1Base> = request.tier1.iter().collect();
    weavon_base::sort::sort_by_key(&mut bases, |base| (&base.origin, base.digest));
    let mut selected: Option<&Tier1Base> = None;
    let mut ambiguous = false;
    let mut wrong_copy = false;
    let upgraded = *request.running_version != record.weavon_version;
    for base in bases {
        let cause = if base.origin == Tier1Origin::ExplicitSentCopy {
            let in_snapshot_ref = match record.snapshot_ref {
                Some(SnapshotRef::SentCopy {
                    exported_docx_digest,
                }) => Some(exported_docx_digest),
                _ => None,
            };
            let valid = match record.exported_docx_digest.or(in_snapshot_ref) {
                Some(digest) => digest == base.digest && (upgraded || has_sent_blocks(base)),
                None => has_sent_blocks(base),
            };
            wrong_copy |= !valid;
            None
        } else if upgraded {
            Some("another Weavon version made the export")
        } else if base.digest != record.source_digest {
            Some("it is not the source of the send")
        } else if !has_sent_blocks(base) {
            Some("its export has other blocks than the sent file")
        } else {
            None
        };
        if let Some(cause) = cause {
            notes.push(PullbackNote::Tier1BaseSkipped {
                origin: base.origin.clone(),
                cause,
            });
        } else if let Some(found) = selected {
            if std::mem::discriminant(&base.origin) == std::mem::discriminant(&found.origin) {
                ambiguous |= base.blocks != found.blocks;
            }
        } else {
            selected = Some(base);
        }
    }
    if wrong_copy {
        Err(Refusal::WrongSentCopy)
    } else if ambiguous {
        Err(Refusal::AmbiguousMatch)
    } else {
        Ok(selected)
    }
}

fn base_of_tier1<'a>(
    sidecar: &'a LocalSidecarManifest,
    blocks: &'a [Prepared<'a>],
) -> Result<Vec<BaseBlock<'a>>, Refusal> {
    let entries: Vec<BaseBlock<'_>> = sidecar.blocks().iter().map(BaseBlock::from_entry).collect();
    let to_entries = align(&base_items(&entries), &items(blocks))?;
    Ok(blocks
        .iter()
        .zip(&to_entries.to_base)
        .map(|(block, entry)| BaseBlock {
            entry: entry.map(|at| &sidecar.blocks()[at]),
            key: block.key,
            para_id: block.block.para_id,
            content: Some(block),
            tier: BaseTier::Tier1,
        })
        .collect())
}

/// Takes each block of the rejected document that is the sent block. Returns
/// the number of these blocks. [`check_tags`] already checked their tags.
fn recover_tier2<'a>(
    base: &mut [BaseBlock<'a>],
    rejected: &'a [Prepared<'a>],
    notes: &mut Vec<PullbackNote>,
) -> Result<usize, Refusal> {
    let to_rejected = align(&base_items(base), &items(rejected))?;
    let mut untracked = Vec::new();
    for (block, at) in base.iter_mut().zip(&to_rejected.to_other) {
        match at
            .map(|at| &rejected[at])
            .filter(|found| found.key == block.key)
        {
            Some(found) => {
                block.content = Some(found);
                block.tier = BaseTier::Tier2;
            }
            None => untracked.extend(block.entry.map(|entry| entry.block_id.clone())),
        }
    }
    let verified = base.len() - untracked.len();
    if !untracked.is_empty() {
        notes.push(PullbackNote::UntrackedEdits {
            block_ids: untracked,
        });
    }
    Ok(verified)
}
