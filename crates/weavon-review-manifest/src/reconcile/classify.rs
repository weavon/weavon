//! The result for each block, from the base, the current source and the
//! returned DOCX.

use super::align::Alignment;
use super::types::{
    AskCause, BaseTier, BlockContent, BlockOutcome, Candidate, Comment, EditOp, EditProposal,
    LocalTarget, MathContent, NoOpReason, Position, PullbackOutcome, ReadBackBlock, ReviewComment,
};
use super::{BaseBlock, Prepared};
use crate::ids::BlockId;
use crate::manifest::SendRecord;
use crate::normalize::SourceBlockFormat;

/// The three documents and their alignments.
pub(super) struct Merge<'a> {
    pub(super) base: Vec<BaseBlock<'a>>,
    pub(super) local: &'a [Prepared<'a>],
    pub(super) returned: &'a [Prepared<'a>],
    pub(super) to_local: Alignment,
    pub(super) to_returned: Alignment,
    pub(super) record: &'a SendRecord,
    pub(super) weakest_tier: BaseTier,
    /// `true` when the source is the one of the send.
    pub(super) is_source_unchanged: bool,
    /// `true` when another Weavon version made the export.
    pub(super) is_upgraded: bool,
}

/// What one side did with a base block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Same,
    /// The text is the same and the formatting is not. The formatting of the
    /// send is not known, so the author of the change is not known.
    FormattingUnclear,
    Edited,
    Deleted,
}

/// The place of an added or moved block.
struct Place {
    position: Position,
    /// `true` when the author did not change the blocks around the place.
    is_clean: bool,
    /// The base blocks around the place.
    neighbours: [Option<usize>; 2],
}

/// The place of each block of the returned document, found in two passes.
struct Places {
    /// The last block before each position that is in base order.
    before: Vec<Option<usize>>,
    /// The last block before each position that is also in the current source.
    anchor: Vec<Option<usize>>,
    /// The first block after each position that is in base order.
    after: Vec<Option<usize>>,
    /// The number of local blocks before each local position that the author
    /// added or moved.
    local_changes: Vec<usize>,
    local_insert_offset: Vec<Option<usize>>,
    /// `true` for each moved block that the author moved to the same place.
    is_in_place: Vec<bool>,
    local_reordered: Vec<bool>,
    returned_reordered: Vec<bool>,
}

impl Merge<'_> {
    pub(super) fn classify(&self) -> (Vec<BlockOutcome>, Vec<ReviewComment>) {
        let places = self.places();
        let mut content: Vec<PullbackOutcome> = (0..self.base.len())
            .map(|at| self.content_outcome(at, &places))
            .collect();
        join_open_questions(&mut content);
        let has_open_question: Vec<bool> = content
            .iter()
            .map(|o| matches!(o, PullbackOutcome::Ask { .. }))
            .collect();

        let mut outcomes = Vec::new();
        let mut previous = None;
        for (at, outcome) in content.into_iter().enumerate() {
            let returned = self.to_returned.to_other[at];
            previous = returned.or(previous);
            let order = match returned {
                Some(returned) => (Some(returned), 0, at),
                None => (previous, 2, at),
            };
            let block_id = self.base[at].entry.map(|entry| entry.block_id.clone());
            let mut push = |order, outcome| {
                let block = BlockOutcome {
                    block_id: block_id.clone(),
                    returned_index: returned,
                    outcome,
                };
                outcomes.push((order, block));
            };
            if has_open_question[at] {
                push(order, outcome);
                continue;
            }
            match returned.and_then(|r| self.move_edits(at, r, &places, &has_open_question)) {
                Some(Ok([delete, insert])) => {
                    push(order, delete);
                    push((returned, 1, at), insert);
                }
                Some(Err(cause)) => push(order, self.ask(cause, None)),
                None => push(order, outcome),
            }
        }
        for (returned, base) in self.to_returned.to_base.iter().enumerate() {
            if base.is_none() {
                let block = BlockOutcome {
                    block_id: None,
                    returned_index: Some(returned),
                    outcome: self.insert_outcome(returned, &places, &has_open_question),
                };
                outcomes.push(((Some(returned), 0, 0), block));
            }
        }
        weavon_base::sort::sort_by_key(&mut outcomes, |(order, _)| *order);
        let outcomes = outcomes.into_iter().map(|(_, block)| block).collect();
        (outcomes, self.comments())
    }

    fn local_of(&self, at: usize) -> Option<usize> {
        self.to_local.to_other[at]
    }

    fn change(&self, at: usize, other: Option<&Prepared<'_>>) -> Change {
        let base = &self.base[at];
        let Some(other) = other else {
            return Change::Deleted;
        };
        if other.key != base.key {
            return Change::Edited;
        }
        let known = base.content.map(|content| content.block);
        match (known.and_then(|b| b.markup.as_ref()), &other.block.markup) {
            (Some(known), Some(markup)) if known != markup => {
                if self.is_sent_formatting_known(at) {
                    Change::Edited
                } else {
                    Change::FormattingUnclear
                }
            }
            _ => Change::Same,
        }
    }

    /// Returns `true` when each local difference is from the export, because
    /// the source is the one of the send.
    fn has_exporter_drift(&self) -> bool {
        self.is_upgraded && self.is_source_unchanged
    }

    pub(super) fn exporter_drift(&self) -> Vec<BlockId> {
        if !self.has_exporter_drift() {
            return Vec::new();
        }
        self.base
            .iter()
            .enumerate()
            .filter_map(|(at, base)| {
                let entry = base.entry.filter(|_| base.tier == BaseTier::Tier2)?;
                let local = self.local_of(at);
                let changed = self.change(at, local.map(|i| &self.local[i])) != Change::Same
                    || local.is_some_and(|i| self.to_local.is_moved[i]);
                changed.then(|| entry.block_id.clone())
            })
            .collect()
    }

    /// Tier 3 has only the digest of the text. The formatting of the current
    /// source is the one of the send only when nothing changed since then.
    fn is_sent_formatting_known(&self, at: usize) -> bool {
        self.base[at].tier != BaseTier::Tier3 || (self.is_source_unchanged && !self.is_upgraded)
    }

    fn content_outcome(&self, at: usize, places: &Places) -> PullbackOutcome {
        let local_at = self.local_of(at);
        let returned_at = self.to_returned.to_other[at];
        let local = local_at.map(|at| &self.local[at]);
        let returned = returned_at.map(|at| &self.returned[at]);
        let local_change = self.change(at, local);
        let returned_change = self.change(at, returned);

        let ask = |cause| self.ask(cause, self.reviewer_edit(at, places));
        let outcome = match (local_change, returned_change) {
            (Change::Same, Change::Same) => PullbackOutcome::NoOp(NoOpReason::Unchanged),
            (Change::Deleted, Change::Deleted) => {
                PullbackOutcome::NoOp(NoOpReason::SameEditOnBothSides)
            }
            (Change::Same, Change::Deleted) if places.local_reordered[at] => {
                ask(self.conflict_cause())
            }
            (Change::Deleted, Change::Same) if places.returned_reordered[at] => {
                ask(self.conflict_cause())
            }
            (_, Change::Same) => {
                if self.has_exporter_drift() && self.base[at].tier == BaseTier::Tier3 {
                    ask(AskCause::ExporterUpgrade)
                } else if self.may_hide_formatting_edit(at, local, returned) {
                    ask(AskCause::Formatting)
                } else {
                    PullbackOutcome::NoOp(NoOpReason::LocalEditKept)
                }
            }
            (_, Change::FormattingUnclear) => ask(AskCause::Formatting),
            (Change::Same, Change::Edited | Change::Deleted) => {
                let blocks = [self.base[at].content, local, returned].map(|b| b.map(|b| b.block));
                let cause = self
                    .edit_guard(blocks, returned)
                    .or_else(|| self.formatting_guard(at, local, returned));
                match (cause, self.reviewer_edit(at, places)) {
                    (None, Some(edit)) => PullbackOutcome::Unique(edit),
                    (cause, edit) => self.ask(cause.unwrap_or(self.conflict_cause()), edit),
                }
            }
            (_, Change::Edited | Change::Deleted) => {
                if is_same_block(local, returned) {
                    PullbackOutcome::NoOp(NoOpReason::SameEditOnBothSides)
                } else {
                    ask(self.conflict_cause())
                }
            }
        };
        match returned.filter(|_| !self.new_comments(returned_at, Some(at)).is_empty()) {
            Some(returned) => self.with_comment(outcome, returned),
            None => outcome,
        }
    }

    fn conflict_cause(&self) -> AskCause {
        if self.has_exporter_drift() {
            AskCause::ExporterUpgrade
        } else {
            AskCause::ConcurrentEdit
        }
    }

    fn ask(&self, cause: AskCause, edit: Option<Box<EditProposal>>) -> PullbackOutcome {
        PullbackOutcome::Ask {
            cause,
            candidates: edit
                .map(Candidate::ReviewerVersion)
                .into_iter()
                .chain([Candidate::LocalVersion])
                .collect(),
        }
    }

    /// Asks about a comment, except when a tracked change in the same block
    /// is the answer to it.
    fn with_comment(&self, outcome: PullbackOutcome, block: &Prepared<'_>) -> PullbackOutcome {
        match outcome {
            PullbackOutcome::NoOp(_) => self.ask(AskCause::ReviewerComment, None),
            PullbackOutcome::Unique(edit) if !self.has_new_revision(block.block) => {
                self.ask(AskCause::ReviewerComment, Some(edit))
            }
            outcome => outcome,
        }
    }

    fn is_prior_revision(&self, id: u32) -> bool {
        self.record.prior_author_revision_ids.contains(&id)
    }

    fn has_new_revision(&self, block: &ReadBackBlock) -> bool {
        let mut ids = block.revision_ids.iter();
        ids.any(|id| !self.is_prior_revision(*id))
    }

    /// Returns why an edit of the reviewer needs a decision of the author.
    /// `blocks` are all known forms of the block, and `new` is its new form.
    fn edit_guard(
        &self,
        blocks: [Option<&ReadBackBlock>; 3],
        new: Option<&Prepared<'_>>,
    ) -> Option<AskCause> {
        let blocks = || blocks.into_iter().flatten();
        let mut revisions = blocks().flat_map(|block| &block.revision_ids);
        if revisions.any(|id| self.is_prior_revision(*id)) {
            return Some(AskCause::PriorAuthorRevision);
        }
        let new = new?.block;
        let citations: Vec<_> = blocks().flat_map(|block| &block.citations).collect();
        if !citations.is_empty() {
            let mut source_syntax: Vec<String> = Vec::new();
            for citation in citations {
                if let Some(syntax) = &citation.source_syntax
                    && !source_syntax.contains(syntax)
                {
                    source_syntax.push(syntax.clone());
                }
            }
            return Some(AskCause::Citation { source_syntax });
        }
        let has_math = blocks().any(|block| block.math != MathContent::None);
        (has_math && new.math != MathContent::Lossless).then_some(AskCause::Math)
    }

    /// Asks when the edit can remove formatting that the author added after
    /// the send, or when the returned block has no markup.
    fn formatting_guard(
        &self,
        at: usize,
        local: Option<&Prepared<'_>>,
        returned: Option<&Prepared<'_>>,
    ) -> Option<AskCause> {
        let has_markup = returned.is_none_or(|block| block.block.markup.is_some());
        if self.is_sent_formatting_known(at) && has_markup {
            return None;
        }
        loses_formatting(local?.block, returned.map(|block| block.block))
            .then_some(AskCause::Formatting)
    }

    /// Returns `true` when the author changed the text, and the reviewer could
    /// have changed the formatting. No document has the formatting of the send.
    fn may_hide_formatting_edit(
        &self,
        at: usize,
        local: Option<&Prepared<'_>>,
        returned: Option<&Prepared<'_>>,
    ) -> bool {
        let (Some(local), Some(returned)) = (local, returned) else {
            return false;
        };
        let (local, returned) = (local.block, returned.block);
        self.base[at].content.is_none()
            && local.markup.is_some()
            && returned.markup.is_some()
            && (loses_formatting(local, Some(returned)) || loses_formatting(returned, Some(local)))
    }

    /// Returns the blocks that the author removed and whose returned form has
    /// formatting. The reviewer could have added it.
    pub(super) fn removed_with_formatting(&self) -> Vec<BlockId> {
        let is_removed = |at: usize| {
            self.base[at].content.is_none()
                && self.local_of(at).is_none()
                && self.to_returned.to_other[at].is_some_and(|returned| {
                    let block = &self.returned[returned];
                    block.key == self.base[at].key && loses_formatting(block.block, None)
                })
        };
        (0..self.base.len())
            .filter(|at| is_removed(*at))
            .filter_map(|at| Some(self.base[at].entry?.block_id.clone()))
            .collect()
    }

    /// Returns the edit that gives a base block the form of the returned DOCX.
    fn reviewer_edit(&self, at: usize, places: &Places) -> Option<Box<EditProposal>> {
        let returned = self.to_returned.to_other[at];
        let target = self.local_of(at).map(|local| self.target(local));
        let op = match (target, returned) {
            (Some(target), Some(returned)) => EditOp::ReplaceBlock {
                target,
                content: self.content(self.returned[returned].block),
            },
            (Some(target), None) => EditOp::DeleteBlock { target },
            (None, Some(returned)) => EditOp::InsertBlock {
                position: self.place(returned, places).position,
                content: self.content(self.returned[returned].block),
            },
            (None, None) => return None,
        };
        Some(self.proposal(op, Some(at), returned))
    }

    fn proposal(
        &self,
        op: EditOp,
        base: Option<usize>,
        returned: Option<usize>,
    ) -> Box<EditProposal> {
        let base = base.map(|at| &self.base[at]);
        Box::new(EditProposal {
            op,
            base_tier: base.map_or(self.weakest_tier, |base| base.tier),
            base_digest: base.map(|base| base.key.digest),
            returned_digest: returned.map(|at| self.returned[at].key.digest),
        })
    }

    fn target(&self, local: usize) -> LocalTarget {
        LocalTarget {
            index: local,
            source_locator: self.local[local].block.source_locator.clone(),
            expected_digest: self.local[local].key.digest,
        }
    }

    fn content(&self, block: &ReadBackBlock) -> BlockContent {
        let format = self.record.source_format.block_format();
        let text = format.and(block.markup.as_ref()).unwrap_or(&block.text);
        BlockContent {
            kind: block.kind,
            format: format.unwrap_or(SourceBlockFormat::Plain),
            text: text.clone(),
        }
    }

    fn insert_outcome(
        &self,
        returned: usize,
        places: &Places,
        has_open_question: &[bool],
    ) -> PullbackOutcome {
        let block = &self.returned[returned];
        let place = self.place(returned, places);
        if !place.is_clean && self.has_same_local_block(&place, block, places) {
            let same = PullbackOutcome::NoOp(NoOpReason::SameEditOnBothSides);
            return if block.block.comments.is_empty() {
                same
            } else {
                self.with_comment(same, block)
            };
        }
        let cause = self
            .place_cause(&place, has_open_question)
            .or_else(|| self.edit_guard([None, None, Some(block.block)], Some(block)));
        let content = self.content(block.block);
        if content.text.is_empty() || self.local.is_empty() {
            return self.ask(AskCause::UnverifiedInsertion, None);
        }
        let op = EditOp::InsertBlock {
            position: place.position,
            content,
        };
        let edit = self.proposal(op, None, Some(returned));
        let outcome = match cause {
            Some(cause) => self.ask(cause, Some(edit)),
            None => PullbackOutcome::Unique(edit),
        };
        if block.block.comments.is_empty() {
            outcome
        } else {
            self.with_comment(outcome, block)
        }
    }

    fn move_edits(
        &self,
        at: usize,
        returned: usize,
        places: &Places,
        has_open_question: &[bool],
    ) -> Option<Result<[PullbackOutcome; 2], AskCause>> {
        let local = self.local_of(at)?;
        if !self.to_returned.is_moved[returned] || places.is_in_place[returned] {
            return None;
        }
        let place = self.place(returned, places);
        let current = &self.local[local];
        let new = &self.returned[returned];
        if self.to_local.is_moved[local] || self.change(at, Some(current)) != Change::Same {
            return Some(Err(self.conflict_cause()));
        }
        let blocks = [
            self.base[at].content.map(|b| b.block),
            Some(current.block),
            Some(new.block),
        ];
        if let Some(cause) = self
            .place_cause(&place, has_open_question)
            .or_else(|| self.edit_guard(blocks, Some(new)))
        {
            return Some(Err(cause));
        }
        let content = if self.change(at, Some(new)) == Change::Same {
            self.content(current.block)
        } else {
            self.content(new.block)
        };
        if content.text.is_empty() {
            return Some(Err(AskCause::UnverifiedInsertion));
        }
        let delete = EditOp::DeleteBlock {
            target: self.target(local),
        };
        let insert = EditOp::InsertBlock {
            position: place.position,
            content,
        };
        Some(Ok([
            PullbackOutcome::Unique(self.proposal(delete, Some(at), None)),
            PullbackOutcome::Unique(self.proposal(insert, Some(at), Some(returned))),
        ]))
    }

    fn place_cause(&self, place: &Place, has_open_question: &[bool]) -> Option<AskCause> {
        let mut neighbours = place.neighbours.iter().flatten();
        if !place.is_clean {
            Some(self.conflict_cause())
        } else if neighbours.any(|at| has_open_question[*at]) {
            Some(AskCause::BesideOpenQuestion)
        } else {
            None
        }
    }

    /// Returns `true` when the author added the same block at the same place.
    fn has_same_local_block(&self, place: &Place, block: &Prepared<'_>, places: &Places) -> bool {
        let first = place
            .position
            .after
            .as_ref()
            .map_or(0, |after| after.index + 1);
        let Some(index) = first.checked_add(place.position.sequence) else {
            return false;
        };
        places.local_insert_offset.get(index) == Some(&Some(place.position.sequence))
            && is_same_block(self.local.get(index), Some(block))
    }

    fn places(&self) -> Places {
        let is_in_order = |returned: usize| {
            self.to_returned.to_base[returned].filter(|_| !self.to_returned.is_moved[returned])
        };
        let is_local = |base: usize| {
            self.local_of(base)
                .is_some_and(|local| !self.to_local.is_moved[local])
        };
        let len = self.returned.len();
        let mut before = Vec::with_capacity(len);
        let mut anchor = Vec::with_capacity(len);
        let (mut last, mut last_local) = (None, None);
        for returned in 0..len {
            before.push(last);
            anchor.push(last_local);
            if let Some(base) = is_in_order(returned) {
                last = Some(returned);
                if is_local(base) {
                    last_local = last;
                }
            }
        }
        let mut after = vec![None; len];
        let mut next = None;
        for returned in (0..len).rev() {
            after[returned] = next;
            if is_in_order(returned).is_some() {
                next = Some(returned);
            }
        }
        let mut is_in_place: Vec<bool> = Vec::with_capacity(len);
        for returned in 0..len {
            let local = self.to_returned.to_base[returned].and_then(|base| self.local_of(base));
            is_in_place.push(match (local, returned.checked_sub(1)) {
                (None, _) => false,
                (Some(local), None) => local == 0,
                (Some(local), Some(previous)) => {
                    let base = self.to_returned.to_base[previous];
                    let is_settled = is_in_order(previous).is_some() || is_in_place[previous];
                    let local_previous = local.checked_sub(1);
                    is_settled
                        && local_previous.and_then(|at| self.to_local.to_base[at]) == base
                        && base.is_some()
                }
            });
        }
        let mut local_changes = vec![0];
        let mut local_insert_offset = Vec::with_capacity(self.local.len());
        let mut run = 0;
        let mut count = 0;
        for (base, is_moved) in self.to_local.to_base.iter().zip(&self.to_local.is_moved) {
            local_insert_offset.push(base.is_none().then_some(run));
            run = if base.is_none() { run + 1 } else { 0 };
            count += usize::from(base.is_none() || *is_moved);
            local_changes.push(count);
        }
        Places {
            before,
            anchor,
            after,
            local_changes,
            local_insert_offset,
            is_in_place,
            local_reordered: self.to_local.reordered(),
            returned_reordered: self.to_returned.reordered(),
        }
    }

    fn place(&self, returned: usize, places: &Places) -> Place {
        let base_of = |at: Option<usize>| at.and_then(|at| self.to_returned.to_base[at]);
        let local_of = |at: Option<usize>| base_of(at).and_then(|base| self.local_of(base));
        let anchor = places.anchor[returned];
        let after = places.after[returned];
        let start = local_of(anchor).map_or(0, |local| local + 1);
        let end = match after {
            None => Some(self.local.len()),
            Some(_) => local_of(after).filter(|local| !self.to_local.is_moved[*local]),
        };
        let is_untouched = end.is_some_and(|end| {
            start <= end && places.local_changes[start] == places.local_changes[end]
        });
        Place {
            position: Position {
                after: local_of(anchor).map(|local| self.target(local)),
                sequence: anchor.map_or(returned, |anchor| returned - anchor - 1),
            },
            is_clean: is_untouched && anchor == places.before[returned],
            neighbours: [base_of(places.before[returned]), base_of(after)],
        }
    }

    /// Returns the comments that the source and the base do not have.
    fn new_comments(&self, returned: Option<usize>, base: Option<usize>) -> Vec<&Comment> {
        let local = base.and_then(|at| self.local_of(at));
        let known: Vec<&Comment> = [
            base.filter(|at| self.base[*at].tier == BaseTier::Tier1)
                .and_then(|at| self.base[at].content),
            local.map(|at| &self.local[at]),
        ]
        .into_iter()
        .flatten()
        .flat_map(|block| &block.block.comments)
        .collect();
        returned
            .iter()
            .flat_map(|at| &self.returned[*at].block.comments)
            .filter(|comment| !known.contains(comment))
            .collect()
    }

    fn comments(&self) -> Vec<ReviewComment> {
        let blocks = self.to_returned.to_base.iter().enumerate();
        blocks
            .flat_map(|(returned, base)| {
                let entry = base.and_then(|at| self.base[at].entry);
                let local = base.and_then(|at| self.local_of(at));
                let source_locator =
                    local.and_then(|at| self.local[at].block.source_locator.as_ref());
                self.new_comments(Some(returned), *base)
                    .into_iter()
                    .map(move |comment| ReviewComment {
                        block_id: entry.map(|entry| entry.block_id.clone()),
                        source_locator: source_locator.cloned(),
                        comment: comment.clone(),
                    })
            })
            .collect()
    }
}

fn is_same_block(left: Option<&Prepared<'_>>, right: Option<&Prepared<'_>>) -> bool {
    let (Some(left), Some(right)) = (left, right) else {
        return false;
    };
    let has_same_markup = match (&left.block.markup, &right.block.markup) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    };
    left.key == right.key && has_same_markup
}

/// Returns `true` when the markup of the current block has a word with
/// formatting, for example `**net**`, that the new form does not have.
fn loses_formatting(current: &ReadBackBlock, new: Option<&ReadBackBlock>) -> bool {
    let Some(markup) = &current.markup else {
        return false;
    };
    let mut plain = word_counts(&current.text);
    let mut kept = word_counts(new.and_then(|new| new.markup.as_deref()).unwrap_or(""));
    markup
        .split_whitespace()
        .filter(|word| !take(&mut plain, word))
        .any(|word| !take(&mut kept, word))
}

fn word_counts(text: &str) -> Vec<(&str, usize)> {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    weavon_base::sort::sort_unstable(&mut words);
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for word in words {
        if let Some(last) = counts.last_mut()
            && last.0 == word
        {
            last.1 += 1;
        } else {
            counts.push((word, 1));
        }
    }
    counts
}

/// Removes one `word` from the counts. Returns `false` when there is none.
fn take(counts: &mut [(&str, usize)], word: &str) -> bool {
    if let Ok(at) = counts.binary_search_by(|(w, _)| (*w).cmp(word))
        && counts[at].1 > 0
    {
        counts[at].1 -= 1;
        return true;
    }
    false
}

/// Returns the edit that the author can accept in an open question.
fn open_edit(outcome: &PullbackOutcome) -> Option<&EditProposal> {
    let PullbackOutcome::Ask { candidates, .. } = outcome else {
        return None;
    };
    candidates.iter().find_map(|candidate| match candidate {
        Candidate::ReviewerVersion(edit) => Some(&**edit),
        Candidate::LocalVersion => None,
    })
}

/// Turns an edit beside an open question into a part of the question, when
/// one of the two blocks is gone. A reviewer who joins two paragraphs edits one
/// and removes the other, so the author must not accept only half of it.
fn join_open_questions(outcomes: &mut [PullbackOutcome]) {
    let count = outcomes.len();
    let mut join = |at: usize, neighbour: usize| {
        let Some(question) = open_edit(&outcomes[neighbour]) else {
            return;
        };
        if let PullbackOutcome::Unique(edit) = &outcomes[at]
            && (is_removal(edit) || is_removal(question))
        {
            outcomes[at] = PullbackOutcome::Ask {
                cause: AskCause::BesideOpenQuestion,
                candidates: vec![
                    Candidate::ReviewerVersion(edit.clone()),
                    Candidate::LocalVersion,
                ],
            };
        }
    };
    for at in 1..count {
        join(at, at - 1);
    }
    for at in (1..count).rev() {
        join(at - 1, at);
    }
}

fn is_removal(edit: &EditProposal) -> bool {
    matches!(edit.op, EditOp::DeleteBlock { .. })
}
