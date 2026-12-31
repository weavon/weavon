//! Gives a new label to a part, and moves the part when its place changes.

use std::cmp::Ordering;

use crate::address::{Reference, Step};
use crate::change::{Done, Request, TailRule, ambiguous, is_reserved, label_of, no_match};
use crate::doc_tree::{Document, KnownLevels, Node};
use crate::place::slots;
use crate::resolution::{Edit, EditOp, Refusal};
use crate::verify::{Part, kept};

struct NewLabel {
    text: String,
    step: Step,
}

impl Request<'_> {
    pub(crate) fn redesignate(&self, node: &Node, to: &Reference) -> Result<Done, Refusal> {
        self.check_extent(node)?;
        if let Some(done) = self.wrap(node, to)? {
            return Ok(done);
        }
        let label = self.new_label(node, to)?;
        let summary = format!("Redesignate {} as {to}", node.address());
        let there = self.document.find(to);
        let mut cleared = None;
        match there[..] {
            [] => {}
            [placeholder]
                if placeholder.index != node.index && is_reserved(self.document, placeholder) =>
            {
                let after = self.delete(placeholder)?.after;
                let before = usize::from(placeholder.index < node.index);
                cleared = Some((after, node.index - before));
            }
            _ => return Err(self.already_there(to, &there)),
        }
        let Some((document, index)) = &cleared else {
            if let Some(done) = self.relabel(node, to, &label, &summary)? {
                return Ok(done);
            }
            let after = self.relocate(node, to, &label)?;
            return self.as_one_op(node, after, summary);
        };
        let request = Request { document, ..*self };
        let moved = &document.nodes()[*index];
        let after = match request.relabel(moved, to, &label, &summary)? {
            Some(done) => done.after,
            None => request.relocate(moved, to, &label)?,
        };
        self.as_one_op(node, after, summary)
    }

    fn wrap(&self, node: &Node, to: &Reference) -> Result<Option<Done>, Refusal> {
        let Some((outer, label)) = to.split_last_label() else {
            return Ok(None);
        };
        let (true, Some(place)) = (outer.matches(node.address(), None), node.place) else {
            return Ok(None);
        };
        let numbering = label
            .readings()
            .find(|(numbering, position)| *position == 1 && *numbering != place.numbering)
            .map(|(numbering, _)| numbering);
        let (Some(numbering), 1) = (numbering, node.subtree_end - node.index) else {
            let message = format!("`{}` cannot become its own part {to}.", node.address());
            return Err(no_match(message));
        };
        let old = &self.document.text()[node.span.start..node.label_span.end];
        let new = format!("{old}({})", label.as_str());
        let mut labels = label_of(node, node.span.start);
        labels.insert(node.label_span.end, (place.level + 1, numbering));
        let mut steps = node.address().steps().to_vec();
        steps.push(Step::Paragraph(label));
        let mut expected = kept(self.document);
        expected.splice(
            node.index..node.subtree_end,
            [Part::Changed(node), Part::New(steps)],
        );
        let edits = [Edit::new(node.span.start..node.label_span.end, new)];
        let op = self.smallest_op(node, &edits);
        let summary = format!("Redesignate {} as {to}", node.address());
        self.run(op, &edits, labels, &expected, summary).map(Some)
    }

    fn new_label(&self, node: &Node, to: &Reference) -> Result<NewLabel, Refusal> {
        let old = &self.document.text()[node.span.start..node.label_span.end];
        let mixed = || {
            let message = format!(
                "`{}` cannot become {to}, which is a part of a different type.",
                node.address()
            );
            Err(no_match(message))
        };
        match (node.address().steps().last(), to) {
            (Some(Step::Paragraph(_)), Reference::Numbered { paragraphs, .. }) => {
                match paragraphs.last() {
                    Some(label) => Ok(NewLabel {
                        text: format!("({})", label.as_str()),
                        step: Step::Paragraph(label.clone()),
                    }),
                    None => mixed(),
                }
            }
            (
                Some(Step::Section(number)),
                Reference::Numbered {
                    section: Some(new),
                    paragraphs,
                    ..
                },
            ) if paragraphs.is_empty() => {
                let has_sections = self.document.nodes()[node.index + 1..node.subtree_end]
                    .iter()
                    .any(|child| matches!(child.address().steps().last(), Some(Step::Section(_))));
                if has_sections {
                    let message =
                        format!("The sections inside `{}` have its number.", node.address());
                    return Err(no_match(message).fix("Redesignate the inner sections first."));
                }
                Ok(NewLabel {
                    text: old.replacen(number.as_str(), new.as_str(), 1),
                    step: Step::Section(new.clone()),
                })
            }
            (Some(Step::Part(_)), Reference::Part(new)) => {
                let word = new.kind().word();
                let is_upper = old.chars().take(2).all(char::is_uppercase);
                let word = if is_upper {
                    word.to_uppercase()
                } else {
                    word[..1].to_uppercase() + &word[1..]
                };
                Ok(NewLabel {
                    text: format!("{word} {}", new.id()),
                    step: Step::Part(new.clone()),
                })
            }
            _ => mixed(),
        }
    }

    fn relabel(
        &self,
        node: &Node,
        to: &Reference,
        label: &NewLabel,
        summary: &str,
    ) -> Result<Option<Done>, Refusal> {
        let steps = node
            .address()
            .with_last_step(label.step.clone())
            .steps()
            .to_vec();
        let mut levels = KnownLevels::new();
        if let (Some(place), Step::Paragraph(new)) = (node.place, &label.step) {
            let same_parent = to
                .with_last_label(node.address().steps().last())
                .is_some_and(|old| old.matches(node.address(), node.title()));
            let Some(position) = new.position_in(place.numbering).filter(|_| same_parent) else {
                return Ok(None);
            };
            let places = || {
                self.document
                    .children(node.parent)
                    .filter_map(|child| child.place.map(|place| (child.index, place)))
            };
            let fits = places().all(|(index, place)| match index.cmp(&node.index) {
                Ordering::Less => place.until < position,
                Ordering::Equal => true,
                Ordering::Greater => place.position > position,
            });
            if !fits {
                return Ok(None);
            }
            levels.insert(node.span.start, (place.level, place.numbering));
        } else {
            let without = self.delete(node)?.after;
            let places = slots(&without, to)?;
            if !places.iter().any(|slot| slot.index() == node.index) {
                return Ok(None);
            }
        }
        let mut expected = kept(self.document);
        for (part, moved) in expected[node.index..node.subtree_end]
            .iter_mut()
            .zip(node.index..)
        {
            let moved = &self.document.nodes()[moved];
            let mut to = moved.address().steps().to_vec();
            if to.starts_with(node.address().steps()) {
                to.splice(..steps.len(), steps.iter().cloned());
            }
            *part = Part::Moved(moved, to);
        }
        let edits = [Edit::new(
            node.span.start..node.label_span.end,
            label.text.clone(),
        )];
        let op = self.smallest_op(node, &edits);
        self.run(op, &edits, levels, &expected, summary.to_owned())
            .map(Some)
    }

    fn relocate(&self, node: &Node, to: &Reference, label: &NewLabel) -> Result<Document, Refusal> {
        let without = self.delete(node)?.after;
        let request = Request {
            document: &without,
            tail: TailRule::Inside,
            ..*self
        };
        let places = slots(&without, to)?;
        let [slot] = &places[..] else {
            return Err(ambiguous(format!("More than one place is right for {to}.")));
        };
        let has_children = node.subtree_end > node.index + 1;
        if has_children && node.place.map(|p| p.level) != slot.level.map(|(level, _)| level) {
            return Err(ambiguous(format!(
                "`{}` has paragraphs, and their labels do not fit the level of {to}.",
                node.address()
            )));
        }
        let old_label = node.label_span.end - node.span.start;
        let (end, _) = self.end_of(node);
        let rest = &self.document.text()[node.label_span.end..end];
        let content = format!("{}{rest}", label.text);
        let mut levels: KnownLevels = slot.level.map(|level| (0, level)).into_iter().collect();
        for child in &self.document.nodes()[node.index + 1..node.subtree_end] {
            if let Some(place) = child.place {
                let at = child.span.start - node.span.start - old_label + label.text.len();
                levels.insert(at, (place.level, place.numbering));
            }
        }
        if slot.anchor.uncertain_end.is_some() {
            let message = format!("The end of `{}` is uncertain.", slot.anchor.address());
            return Err(ambiguous(message));
        }
        request
            .insert(slot, &content, levels)
            .map(|done| done.after)
    }

    fn as_one_op(&self, node: &Node, after: Document, summary: String) -> Result<Done, Refusal> {
        let mut block = node.index;
        loop {
            let old = &self.document.nodes()[block];
            if let Some(new) = after.nodes().get(block) {
                let op = EditOp::ReplaceBlock {
                    at: self.select(old),
                    content: after.text_of(new).to_owned(),
                };
                if op.apply(self.document)? == after.text() {
                    return Ok(Done { op, after, summary });
                }
            }
            if block == 0 {
                return Err(ambiguous("The change is outside each block.".to_owned()));
            }
            block = old.parent;
        }
    }
}
