//! Makes the edit for one clause at one place.

use std::ops::Range;
use std::slice;

use crate::address::{Reference, Step};
use crate::amendment::{Amendment, Extent, Instruction, Occurrences, Operation, Removal};
use crate::apply::Place;
use crate::attestation;
use crate::doc_tree::{Document, KnownLevels, Node};
use crate::label::{ParagraphLabel, PartLabel};
use crate::place::Slot;
use crate::quote::{find_words, has_omission_stars, occurrences};
use crate::resolution::{
    Edit, EditOp, Evidence, InsertPosition, ProvenEdit, Refusal, RefusalReason, Rule, Selection,
};
use crate::scan::leading_labels;
use crate::verify::{Part, address_of, kept, reread};

pub(crate) struct Request<'a> {
    pub(crate) document: &'a Document,
    pub(crate) amendment: &'a Amendment,
    pub(crate) instruction: &'a Instruction,
    pub(crate) tail: TailRule,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TailRule {
    Inside,
    Outside,
}

pub(crate) struct Change {
    pub(crate) edit: ProvenEdit,
    pub(crate) after: Document,
}

pub(crate) struct Done {
    pub(crate) op: EditOp,
    pub(crate) after: Document,
    pub(crate) summary: String,
}

pub(crate) fn is_reserved(document: &Document, node: &Node) -> bool {
    let text = document.text()[node.label_span.end..node.span.end].trim_matches([' ', '.', ':']);
    text.eq_ignore_ascii_case("[reserved]")
}

pub(crate) fn no_match(message: String) -> Refusal {
    Refusal::new(RefusalReason::NoMatch, message)
}

pub(crate) fn ambiguous(message: String) -> Refusal {
    Refusal::new(RefusalReason::AmbiguousMatch, message)
}

fn tail_of<'a>(document: &Document, node: &'a Node) -> Option<&'a Range<usize>> {
    let next = document.nodes().get(node.subtree_end);
    let is_last = |range: &&Range<usize>| next.is_none_or(|next| range.end <= next.span.start);
    match (&node.uncertain_end, &node.tail) {
        (Some(open), _) => Some(open).filter(is_last),
        (None, Some(tail)) => Some(&tail.range),
        (None, None) => None,
    }
}

impl Request<'_> {
    pub(crate) fn readings(&self, place: &Place<'_>) -> &'static [TailRule] {
        const BOTH: &[TailRule] = &[TailRule::Inside, TailRule::Outside];
        let node = match place {
            Place::Part(node) => *node,
            Place::Slot(slot) => slot.anchor,
        };
        let is_open = node.uncertain_end.is_some();
        let is_note = node.tail.as_ref().is_some_and(|tail| tail.is_note);
        let has_two = tail_of(self.document, node).is_some_and(|tail| {
            match (&self.instruction.operation, place) {
                (_, Place::Slot(slot)) => {
                    (is_open || is_note) && slot.position == InsertPosition::After
                }
                (
                    Operation::ReviseParagraph {
                        extent: Extent::Whole,
                        content,
                        ..
                    }
                    | Operation::AddParagraph { content, .. }
                    | Operation::ReplaceExhibitOrSchedule { content, .. },
                    _,
                ) => !self.document.text()[tail.start..node.span.end]
                    .lines()
                    .any(|line| !line.trim().is_empty() && find_words(content, line).is_some()),
                (Operation::RemoveParagraph { .. } | Operation::RedesignateParagraph { .. }, _) => {
                    is_open || is_note
                }
                (Operation::ReviseParagraph { .. } | Operation::ReplaceQuotedSpan { .. }, _) => {
                    is_open
                }
            }
        });
        if has_two { BOTH } else { &BOTH[..1] }
    }

    pub(crate) fn end_of(&self, node: &Node) -> (usize, Option<usize>) {
        match tail_of(self.document, node) {
            Some(tail) if self.tail == TailRule::Outside => {
                let before = &self.document.text()[node.span.start..tail.start];
                (node.span.start + before.trim_end().len(), Some(tail.start))
            }
            _ => (node.span.end, None),
        }
    }

    pub(crate) fn change(
        &self,
        place: &Place<'_>,
        clause: &Evidence,
    ) -> Result<(Change, String), Refusal> {
        let (node, done) = match place {
            Place::Part(node) => (*node, self.change_part(node)),
            Place::Slot(slot) => (slot.anchor, self.add(slot)),
        };
        let done = done.map_err(|refusal| refusal.at(self.select(node)))?;
        let (rule, quote) = match (&self.instruction.operation, place) {
            (Operation::ReplaceQuotedSpan { find, .. }, _) => (Rule::QuotedText, find.as_str()),
            (
                Operation::ReviseParagraph {
                    target: Reference::Titled { .. },
                    ..
                },
                _,
            ) => (Rule::HeadingTitle, own_text(self.document, node)),
            _ => (Rule::StructuralPath, own_text(self.document, node)),
        };
        let note = format!("{}.", done.summary);
        let change = Change {
            edit: ProvenEdit {
                target: Evidence::new(done.op.target().clone(), rule, quote, note),
                clause: clause.clone(),
                op: done.op,
            },
            after: done.after,
        };
        if matches!(change.edit.op, EditOp::ReplaceText { .. })
            && (attestation::protected(&change.edit.target.quote)
                || attestation::protected(&clause.quote))
        {
            return Err(attestation::forbidden().at(self.select(node)));
        }
        Ok((change, done.summary))
    }

    fn change_part(&self, node: &Node) -> Result<Done, Refusal> {
        match &self.instruction.operation {
            Operation::AddParagraph { content, .. } => self.replace(node, content, "Add"),
            Operation::ReviseParagraph {
                extent, content, ..
            } => match extent {
                Extent::Whole => self.replace(node, content, "Revise"),
                Extent::IntroductoryText => self.revise_introduction(node, content),
                Extent::Heading => self.revise_heading(node, content),
            },
            Operation::RemoveParagraph { removal, .. } => match removal {
                Removal::Delete => self.delete(node),
                Removal::Reserve => self.reserve(node),
            },
            Operation::RedesignateParagraph { to, .. } => self.redesignate(node, to),
            Operation::ReplaceExhibitOrSchedule { content, .. } => {
                self.replace_attachment(node, content)
            }
            Operation::ReplaceQuotedSpan {
                extent,
                find,
                replace,
                occurrences,
                ..
            } => self.replace_quote(node, *extent, find, replace, *occurrences),
        }
    }

    fn new_text(&self, content: &str, to: &[Step]) -> Result<String, Refusal> {
        let source = &self.amendment.document;
        if find_words(source.text(), content).is_none() {
            let message = format!("The new text is not in the text of {}.", source.source());
            return Err(Refusal::new(RefusalReason::MissingRequiredSource, message));
        }
        if has_omission_stars(content) {
            let message = "The new text has asterisks in the place of text that does not change.";
            return Err(no_match(message.to_owned())
                .fix("Give one instruction for each paragraph that the clause prints in full."));
        }
        let lines: Vec<&str> = content
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let text = lines.join(self.document.separator());
        let path: Vec<&ParagraphLabel> = to
            .iter()
            .filter_map(|step| match step {
                Step::Paragraph(label) => Some(label),
                _ => None,
            })
            .collect();
        if path.is_empty() {
            return Ok(text);
        }
        let labels = leading_labels(&text);
        let own = (0..path.len()).find_map(|outer| {
            let given = labels.get(..path.len() - outer)?;
            let same = given.iter().zip(&path[outer..]).all(|((_, a), b)| a == *b);
            given.last().filter(|_| same).map(|(start, _)| *start)
        });
        own.map(|start| text[start..].to_owned()).ok_or_else(|| {
            let line = lines.first().map_or("", |line| *line);
            let start: String = line.chars().take(40).collect();
            no_match(format!(
                "The new text starts with \"{start}\", and not with the label of `{}`.",
                address_of(to)
            ))
        })
    }

    pub(crate) fn check_extent(&self, node: &Node) -> Result<(), Refusal> {
        let is_split = node.address_doubt.is_none() && tail_of(self.document, node).is_some();
        node.doubt().filter(|_| !is_split).map_or(Ok(()), |doubt| {
            let message = format!(
                "The extent of `{}` is uncertain, because {doubt}.",
                node.address()
            );
            Err(ambiguous(message).at(self.select(node)))
        })
    }

    fn check_address(&self, node: &Node) -> Result<(), Refusal> {
        node.address_doubt.map_or(Ok(()), |doubt| {
            let message = format!(
                "The place of `{}` is uncertain, because {doubt}.",
                node.address()
            );
            Err(ambiguous(message).at(self.select(node)))
        })
    }

    pub(crate) fn run(
        &self,
        op: EditOp,
        edits: &[Edit],
        labels: KnownLevels,
        expected: &[Part<'_>],
        summary: String,
    ) -> Result<Done, Refusal> {
        let old = self.document.text();
        let removed = edits
            .iter()
            .map(|edit| &edit.range)
            .filter(|range| !range.is_empty());
        if edits
            .iter()
            .map(|edit| edit.with.as_str())
            .chain(attestation::touched_lines(old, removed))
            .any(attestation::has_signature_mark)
        {
            return Err(attestation::forbidden());
        }
        let text = op.apply(self.document)?;
        let after = reread(self.document, text, edits, labels, expected)?;
        Ok(Done { op, after, summary })
    }

    fn replace(&self, node: &Node, content: &str, verb: &str) -> Result<Done, Refusal> {
        let steps = node.address().steps();
        let content = self.new_text(content, steps)?;
        self.replace_block(
            node,
            content,
            steps.to_vec(),
            format!("{verb} {}", node.address()),
        )
    }

    fn replace_block(
        &self,
        node: &Node,
        content: String,
        steps: Vec<Step>,
        summary: String,
    ) -> Result<Done, Refusal> {
        self.check_extent(node)?;
        let mut expected = kept(self.document);
        expected.splice(node.index..node.subtree_end, [Part::New(steps)]);
        let (end, _) = self.end_of(node);
        let edits = [Edit::new(node.span.start..end, content.clone())];
        let labels = label_of(node, node.span.start);
        let content = content + &self.document.text()[end..node.span.end];
        let op = EditOp::ReplaceBlock {
            at: self.select(node),
            content,
        };
        self.run(op, &edits, labels, &expected, summary)
    }

    fn replace_attachment(&self, node: &Node, content: &str) -> Result<Done, Refusal> {
        let content = self.new_text(content, &[])?;
        let Some((label, _)) =
            PartLabel::at_start(&content).filter(|(label, _)| label.kind().is_attachment())
        else {
            let message = "The new attachment does not start with a heading such as `Exhibit A`.";
            return Err(no_match(message.to_owned()));
        };
        let step = Step::Part(label.clone());
        if node.address().steps() != [step.clone()] {
            let target = Reference::Part(label);
            let found = self.document.find(&target);
            if !found.is_empty() {
                return Err(self.already_there(&target, &found));
            }
        }
        let summary = format!(
            "Replace {} with {}",
            node.address(),
            address_of(slice::from_ref(&step))
        );
        self.replace_block(node, content, vec![step], summary)
    }

    fn revise_introduction(&self, node: &Node, content: &str) -> Result<Done, Refusal> {
        self.check_address(node)?;
        if node.subtree_end == node.index + 1 {
            return Err(has_no_introduction(node));
        }
        let content = self.new_text(content, node.address().steps())?;
        let edits = vec![Edit::new(node.own_span(), content)];
        let labels = label_of(node, node.span.start);
        let summary = format!("Revise the introductory text of {}", node.address());
        self.edit_text(node, edits, labels, summary)
    }

    fn revise_heading(&self, node: &Node, content: &str) -> Result<Done, Refusal> {
        self.check_address(node)?;
        let Some(heading) = node.heading.clone() else {
            return Err(has_no_heading(node));
        };
        let content = self.new_text(content, &[])?;
        let summary = format!("Revise the heading of {}", node.address());
        self.edit_text(
            node,
            vec![Edit::new(heading, content)],
            KnownLevels::new(),
            summary,
        )
    }

    fn edit_text(
        &self,
        node: &Node,
        edits: Vec<Edit>,
        labels: KnownLevels,
        summary: String,
    ) -> Result<Done, Refusal> {
        let expected: Vec<Part<'_>> = self
            .document
            .nodes()
            .iter()
            .map(|part| {
                let own = part.own_span();
                let first = edits.partition_point(|edit| edit.range.end <= own.start);
                if edits
                    .get(first)
                    .is_some_and(|edit| edit.range.start < own.end)
                {
                    Part::Changed(part)
                } else {
                    Part::Kept(part)
                }
            })
            .collect();
        let op = self.smallest_op(node, &edits);
        self.run(op, &edits, labels, &expected, summary)
    }

    pub(crate) fn smallest_op(&self, node: &Node, edits: &[Edit]) -> EditOp {
        let text = self.document.text();
        if let [edit] = edits {
            let find = &text[edit.range.clone()];
            let block = self.document.text_of(node);
            let is_quote = matches!(
                self.instruction.operation,
                Operation::ReplaceQuotedSpan { .. }
            );
            let can_be_text = is_quote
                || ![
                    &self.select(node).locator(),
                    find,
                    &edit.with,
                    own_text(self.document, node),
                    &self.instruction.clause,
                ]
                .into_iter()
                .any(attestation::protected);
            if can_be_text && !find.is_empty() && block.find(find) == block.rfind(find) {
                return EditOp::ReplaceText {
                    at: self.select(node),
                    find: find.to_owned(),
                    replace: edit.with.clone(),
                };
            }
        }
        self.replaced_block(node, edits)
    }

    fn replaced_block(&self, node: &Node, edits: &[Edit]) -> EditOp {
        let text = self.document.text();
        let mut content = String::new();
        let mut from = node.span.start;
        for edit in edits {
            content.push_str(&text[from..edit.range.start]);
            content.push_str(&edit.with);
            from = edit.range.end;
        }
        content.push_str(&text[from..node.span.end]);
        EditOp::ReplaceBlock {
            at: self.select(node),
            content,
        }
    }

    fn add(&self, slot: &Slot<'_>) -> Result<Done, Refusal> {
        let Operation::AddParagraph { content, .. } = &self.instruction.operation else {
            return Err(no_match(
                "Only a new part can go between two parts.".to_owned(),
            ));
        };
        let content = self.new_text(content, &slot.steps)?;
        let labels = slot.level.map(|level| (0, level)).into_iter().collect();
        self.insert(slot, &content, labels)
    }

    pub(crate) fn insert(
        &self,
        slot: &Slot<'_>,
        content: &str,
        labels: KnownLevels,
    ) -> Result<Done, Refusal> {
        let anchor = slot.anchor;
        let at = self.select(anchor);
        let separator = self.document.separator();
        let mut expected = kept(self.document);
        let (edit, start, op) = if slot.position == InsertPosition::Before {
            self.check_address(anchor)?;
            let start = anchor.span.start;
            let edit = Edit::insert(self.document, anchor, slot.position, content);
            let op = insert_block(at, slot.position, content);
            (edit, start, op)
        } else {
            self.check_extent(anchor)?;
            let (end, tail) = self.end_of(anchor);
            let edit = Edit::new(end..end, format!("{separator}{content}"));
            let op = if tail.is_some() {
                expected[anchor.subtree_end - 1] =
                    Part::Changed(&self.document.nodes()[anchor.subtree_end - 1]);
                self.replaced_block(anchor, slice::from_ref(&edit))
            } else {
                insert_block(at, slot.position, content)
            };
            (edit, end + separator.len(), op)
        };
        expected.insert(slot.index(), Part::New(slot.steps.clone()));
        let labels = labels
            .into_iter()
            .map(|(at, level)| (start + at, level))
            .collect();
        self.run(op, &[edit], labels, &expected, format!("Add {}", slot.id()))
    }

    pub(crate) fn delete(&self, node: &Node) -> Result<Done, Refusal> {
        self.check_extent(node)?;
        let summary = format!("Remove {}", node.address());
        let mut expected = kept(self.document);
        let before = &self.document.nodes()[node.index.saturating_sub(1)];
        let at = self.select(node);
        let mut left = None;
        let mut labels = KnownLevels::new();
        let (edit, op) = match self.end_of(node) {
            (_, Some(tail)) => {
                if let Some((steps, place)) = self.document.hidden_at(tail) {
                    let level = place.map(|place| (place.level, place.numbering));
                    labels.extend(level.map(|level| (node.span.start, level)));
                    left = Some(Part::New(steps));
                } else {
                    expected[before.index] = Part::Changed(before);
                }
                let content = self.document.text()[tail..node.span.end].to_owned();
                let edit = Edit::new(node.span.start..tail, String::new());
                (edit, EditOp::ReplaceBlock { at, content })
            }
            (_, None) => (
                Edit::delete(self.document, node),
                EditOp::DeleteBlock { at },
            ),
        };
        expected.splice(node.index..node.subtree_end, left);
        self.run(op, &[edit], labels, &expected, summary)
    }

    fn reserve(&self, node: &Node) -> Result<Done, Refusal> {
        let label = &self.document.text()[node.span.start..node.label_span.end];
        let summary = format!("Remove and reserve {}", node.address());
        let steps = node.address().steps().to_vec();
        self.replace_block(node, format!("{label} [Reserved]"), steps, summary)
    }

    fn replace_quote(
        &self,
        node: &Node,
        extent: Extent,
        find: &str,
        replace: &str,
        expected: Occurrences,
    ) -> Result<Done, Refusal> {
        self.check_address(node)?;
        let text = self.document.text();
        let (end, _) = self.end_of(node);
        let place = match (extent, &node.heading) {
            (Extent::Whole, _) => match &node.uncertain_end {
                Some(open) if self.tail == TailRule::Inside => {
                    let document_end = self.document.nodes()[0].span.end;
                    node.span.start..node.span.end.max(open.end).min(document_end)
                }
                _ => node.span.start..end,
            },
            (Extent::IntroductoryText, _) if node.subtree_end == node.index + 1 => {
                return Err(has_no_introduction(node));
            }
            (Extent::IntroductoryText, _) => node.own_span(),
            (Extent::Heading, Some(heading)) => heading.clone(),
            (Extent::Heading, None) => return Err(has_no_heading(node)),
        };
        let found: Vec<_> = occurrences(&text[place.clone()], find)
            .into_iter()
            .map(|range| place.start + range.start..place.start + range.end)
            .collect();
        let (Some(first), Some(last)) = (found.first(), found.last()) else {
            let message = format!("`{}` does not have the text \"{find}\".", node.address());
            return Err(no_match(message));
        };
        let holders = || {
            found
                .iter()
                .take(crate::apply::MOST_CANDIDATES)
                .map(|range| self.select(self.document.innermost(range)))
                .collect()
        };
        let outside = node
            .uncertain_end
            .as_ref()
            .filter(|_| tail_of(self.document, node).is_none());
        let is_open = |range: &Range<usize>| {
            outside.is_some_and(|open| range.start < open.end && open.start < range.end)
        };
        if found.iter().any(is_open) {
            let message = format!(
                "\"{find}\" is in a text that can be outside `{}`, because the document does not \
                 show where it ends.",
                node.address()
            );
            return Err(ambiguous(message).related(holders()));
        }
        let overlap = found.windows(2).any(|pair| pair[1].start < pair[0].end);
        if overlap || (expected == Occurrences::One && found.len() > 1) {
            let message = format!(
                "\"{find}\" occurs {} times in `{}`.",
                found.len(),
                node.address()
            );
            return Err(ambiguous(message)
                .related(holders())
                .fix("Name the paragraph, or quote more of the text around the change."));
        }
        if attestation::protected_targets(self.document, &found)
            || attestation::protected(find)
            || attestation::protected(replace)
        {
            return Err(attestation::forbidden());
        }
        let block = self.document.innermost(&(first.start..last.end));
        let mut before = block.span.start;
        let edits: Vec<Edit> = found
            .iter()
            .map(|range| {
                let start =
                    range.start - usize::from(replace.is_empty() && leaves_two_spaces(text, range));
                let start = start.max(before);
                before = range.end;
                Edit::new(start..range.end, replace.to_owned())
            })
            .collect();
        let summary = format!("Replace the quoted text in {}", node.address());
        self.edit_text(block, edits, KnownLevels::new(), summary)
    }
}

fn has_no_introduction(node: &Node) -> Refusal {
    no_match(format!(
        "`{}` has no paragraphs after an introduction.",
        node.address()
    ))
}

fn has_no_heading(node: &Node) -> Refusal {
    no_match(format!(
        "`{}` has no heading on a line of its own.",
        node.address()
    ))
}

fn insert_block(at: Selection, position: InsertPosition, content: &str) -> EditOp {
    EditOp::InsertBlock {
        at,
        position,
        content: content.to_owned(),
    }
}

pub(crate) fn label_of(node: &Node, start: usize) -> KnownLevels {
    node.place
        .map(|place| (start, (place.level, place.numbering)))
        .into_iter()
        .collect()
}

fn own_text<'a>(document: &'a Document, node: &Node) -> &'a str {
    let own = &document.text()[node.own_span()];
    if own.trim().is_empty() {
        document.text_of(node)
    } else {
        own
    }
}

fn leaves_two_spaces(text: &str, words: &Range<usize>) -> bool {
    let after = text[words.end..].chars().next();
    text[..words.start].ends_with(' ')
        && after.is_none_or(|c| c.is_whitespace() || matches!(c, '.' | ',' | ';' | ':' | ')'))
}
