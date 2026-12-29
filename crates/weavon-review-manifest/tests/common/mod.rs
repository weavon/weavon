#![allow(
    dead_code,
    reason = "Each test binary uses a subset of these review fixtures"
)]

use std::collections::BTreeSet;
use std::error::Error;

use weavon_review_manifest::*;

pub(crate) type TestResult = Result<(), Box<dyn Error>>;

pub(crate) const SENT_VERSION: &str = "0.4.0";
pub(crate) const SOURCE: &[u8] = b"the source of the send";
pub(crate) const EDITED_SOURCE: &[u8] = b"the source after an edit of the author";

pub(crate) fn key() -> Result<ReviewKey, InvalidValue> {
    ReviewKey::from_random_bytes(std::array::from_fn(|i| (i as u8).wrapping_mul(37) ^ 0x5A))
}

pub(crate) fn record() -> Result<SendRecord, InvalidValue> {
    Ok(SendRecord {
        review_id: "rev_0123456789abcdef".parse()?,
        weavon_version: SENT_VERSION.parse()?,
        source_format: SourceFormat::Markdown,
        source_digest: Sha256Digest::of(SOURCE),
        exported_docx_digest: None,
        export_options: ExportOptions {
            compat_mode: ManifestCompatMode::Native,
            track_changes: ManifestTrackChanges::All,
            number_sections: false,
            toc: false,
            extensions: Vec::new(),
            reference_doc_digest: None,
            template_digest: None,
        },
        snapshot_ref: None,
        prior_author_revision_ids: BTreeSet::new(),
    })
}

pub(crate) fn para(text: &str) -> ReadBackBlock {
    ReadBackBlock::new(BlockKind::Para, text)
}

pub(crate) fn code(text: &str) -> ReadBackBlock {
    ReadBackBlock::new(BlockKind::CodeBlock, text)
}

pub(crate) fn with_id(mut block: ReadBackBlock, id: u32) -> Result<ReadBackBlock, InvalidValue> {
    block.para_id = Some(ParaId::new(id)?);
    Ok(block)
}

pub(crate) fn paras(texts: &[&str]) -> Vec<ReadBackBlock> {
    texts.iter().map(|text| para(text)).collect()
}

pub(crate) fn sent_blocks(blocks: &[ReadBackBlock]) -> Result<Vec<SentBlock>, InvalidValue> {
    blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            Ok(SentBlock {
                kind: block.kind,
                text: block.text.clone(),
                locator: format!("msa.docx#b{}", index + 1).parse()?,
                source_locator: Some(format!("msa.md#b{}", index + 1).parse()?),
                para_id: block.para_id,
            })
        })
        .collect()
}

/// A send and the three documents of its pull-back.
pub(crate) struct Review {
    pub(crate) sidecar: LocalSidecarManifest,
    pub(crate) embedded: Option<EmbeddedCustomXmlManifest>,
    pub(crate) key: Option<ReviewKey>,
    pub(crate) running_version: WeavonVersion,
    pub(crate) local_source_digest: Sha256Digest,
    pub(crate) tier1: Vec<Tier1Base>,
    pub(crate) rejected: Option<Vec<ReadBackBlock>>,
    pub(crate) local: Vec<ReadBackBlock>,
    pub(crate) returned: Vec<ReadBackBlock>,
}

impl Review {
    pub(crate) fn of(sent: &[ReadBackBlock]) -> Result<Self, Box<dyn Error>> {
        Self::with_record(record()?, sent)
    }

    pub(crate) fn with_record(
        record: SendRecord,
        sent: &[ReadBackBlock],
    ) -> Result<Self, Box<dyn Error>> {
        let key = key()?;
        Ok(Review {
            sidecar: LocalSidecarManifest::for_send(record, &sent_blocks(sent)?, &key)?,
            embedded: None,
            key: Some(key),
            running_version: SENT_VERSION.parse()?,
            local_source_digest: Sha256Digest::of(SOURCE),
            tier1: Vec::new(),
            rejected: None,
            local: sent.to_vec(),
            returned: sent.to_vec(),
        })
    }

    pub(crate) fn returned(mut self, blocks: Vec<ReadBackBlock>) -> Self {
        self.returned = blocks;
        self
    }

    pub(crate) fn local(mut self, blocks: Vec<ReadBackBlock>) -> Self {
        self.local = blocks;
        self.local_source_digest = Sha256Digest::of(EDITED_SOURCE);
        self
    }

    pub(crate) fn run(&self) -> Pullback {
        reconcile(&PullbackRequest {
            running_version: &self.running_version,
            local_source_digest: self.local_source_digest,
            sidecar: Some(&self.sidecar),
            embedded: self.embedded.as_ref(),
            key: self.key.as_ref(),
            tier1: &self.tier1,
            returned_rejected: self.rejected.as_deref(),
            local: &self.local,
            returned: &self.returned,
        })
    }
}

/// Writes one word for each outcome, for example `replace` or `ask:concurrent_edit`.
pub(crate) fn summary(pullback: &Pullback) -> Vec<String> {
    pullback
        .outcomes()
        .iter()
        .map(|block| match &block.outcome {
            PullbackOutcome::NoOp(NoOpReason::Unchanged) => "same".to_owned(),
            PullbackOutcome::NoOp(NoOpReason::LocalEditKept) => "keep-local".to_owned(),
            PullbackOutcome::NoOp(NoOpReason::SameEditOnBothSides) => "both-same".to_owned(),
            PullbackOutcome::Unique(edit) => match edit.op {
                EditOp::ReplaceBlock { .. } => "replace".to_owned(),
                EditOp::InsertBlock { .. } => "insert".to_owned(),
                EditOp::DeleteBlock { .. } => "delete".to_owned(),
            },
            PullbackOutcome::Ask { cause, .. } => format!("ask:{}", cause.ambiguity_code()),
            PullbackOutcome::Refused(refusal) => format!("refused:{}", refusal.reason()),
        })
        .collect()
}

/// Applies the unique edits to the local blocks, as a writer does.
pub(crate) fn apply(local: &[ReadBackBlock], pullback: &Pullback) -> Vec<(BlockKind, String)> {
    let mut texts: Vec<Option<(BlockKind, String)>> =
        local.iter().map(|block| Some(form(block))).collect();
    let mut placed: Vec<(usize, usize, (BlockKind, String))> = Vec::new();
    let slot = |position: &Position| position.after.as_ref().map_or(0, |after| after.index + 1);
    let edits = pullback
        .outcomes()
        .iter()
        .filter_map(|block| match &block.outcome {
            PullbackOutcome::Unique(edit) => Some(&edit.op),
            _ => None,
        });
    for op in edits {
        match op {
            EditOp::ReplaceBlock { target, content } => {
                texts[target.index] = Some((content.kind, content.text.clone()));
            }
            EditOp::DeleteBlock { target } => texts[target.index] = None,
            EditOp::InsertBlock { position, content } => placed.push((
                slot(position),
                position.sequence,
                (content.kind, content.text.clone()),
            )),
        }
    }
    placed.sort_by_key(|(slot, sequence, _)| (*slot, *sequence));
    let mut placed = placed.into_iter().peekable();
    let mut out = Vec::new();
    for at in 0..=texts.len() {
        while let Some((_, _, text)) = placed.next_if(|(slot, ..)| *slot == at) {
            out.push(text);
        }
        out.extend(texts.get(at).cloned().flatten());
    }
    out
}

pub(crate) fn texts(blocks: &[ReadBackBlock]) -> Vec<(BlockKind, String)> {
    blocks.iter().map(form).collect()
}

/// The block as a writer puts it in the source.
fn form(block: &ReadBackBlock) -> (BlockKind, String) {
    let text = block.markup.as_ref().unwrap_or(&block.text);
    (block.kind, text.clone())
}

pub(crate) const A: &str = "The supplier delivers the goods within ten days of the order.";
pub(crate) const B: &str = "Payment is due thirty days after the date of the invoice.";
pub(crate) const C: &str = "Either party may end this agreement with written notice.";
pub(crate) const D: &str = "The laws of the State of New York govern this agreement.";
pub(crate) const B_REVIEWER: &str = "Payment is due forty-five days after the date of the invoice.";
pub(crate) const B_AUTHOR: &str = "Payment is due thirty days after the receipt of the invoice.";

pub(crate) fn sent_copy(blocks: &[ReadBackBlock], digest: Sha256Digest) -> Tier1Base {
    Tier1Base {
        origin: Tier1Origin::ExplicitSentCopy,
        digest,
        blocks: blocks.to_vec(),
    }
}

pub(crate) fn git_object(blocks: &[ReadBackBlock]) -> Result<Tier1Base, InvalidValue> {
    Ok(Tier1Base {
        origin: Tier1Origin::GitObject {
            oid: "a".repeat(40).parse()?,
        },
        digest: Sha256Digest::of(SOURCE),
        blocks: blocks.to_vec(),
    })
}

pub(crate) fn snapshot(blocks: &[ReadBackBlock]) -> Result<Tier1Base, InvalidValue> {
    let digest = Sha256Digest::of(SOURCE);
    Ok(Tier1Base {
        origin: Tier1Origin::LocalOptInSnapshot {
            path: format!(".weavon/snapshots/{digest}.md").parse()?,
        },
        digest,
        blocks: blocks.to_vec(),
    })
}

pub(crate) fn unique(pullback: &Pullback, at: usize) -> Result<&EditProposal, String> {
    match &pullback.outcomes()[at].outcome {
        PullbackOutcome::Unique(edit) => Ok(edit),
        outcome => Err(format!("{outcome:?}")),
    }
}

pub(crate) fn cause(pullback: &Pullback, at: usize) -> Result<&AskCause, String> {
    match &pullback.outcomes()[at].outcome {
        PullbackOutcome::Ask { cause, .. } => Ok(cause),
        outcome => Err(format!("{outcome:?}")),
    }
}

pub(crate) fn refusal(pullback: &Pullback) -> Result<&Refusal, String> {
    match pullback.outcomes() {
        [
            BlockOutcome {
                outcome: PullbackOutcome::Refused(refusal),
                ..
            },
        ] if pullback.tier.is_none() && pullback.unattended_edits().is_none() => Ok(refusal),
        outcomes => Err(format!("{outcomes:?}")),
    }
}
