//! Reads a changed text again, and compares its tree with the tree that the
//! clause describes.

use crate::address::{Address, Step};
use crate::doc_tree::{Document, Doubt, KnownLevels, Node};
use crate::resolution::{Edit, Refusal, RefusalReason};

pub(crate) enum Part<'a> {
    Kept(&'a Node),
    Changed(&'a Node),
    Moved(&'a Node, Vec<Step>),
    New(Vec<Step>),
}

pub(crate) fn kept(document: &Document) -> Vec<Part<'_>> {
    document.nodes().iter().map(Part::Kept).collect()
}

pub(crate) fn reread(
    old: &Document,
    text: String,
    edits: &[Edit],
    labels: KnownLevels,
    expected: &[Part<'_>],
) -> Result<Document, Refusal> {
    let mut known = known_after(old, edits);
    known.extend(labels);
    let new = Document::with_known(old.source().clone(), text, &known);
    let mut at = 0;
    for part in expected {
        let Some(node) = new.nodes().get(at) else {
            return Err(differs(part.address(), None));
        };
        if !part.is(old, node, &new) {
            return Err(differs(part.address(), Some(node.address())));
        }
        if let Part::New(_) = part {
            let inside = &new.nodes()[at..node.subtree_end];
            if let Some(unclear) = inside.iter().find(|node| is_unclear(node)) {
                let message = format!(
                    "In the new text, the place of `{}` is uncertain, because its label fits more \
                     than one level of the numbering.",
                    unclear.address()
                );
                return Err(Refusal::new(RefusalReason::AmbiguousMatch, message));
            }
            at = node.subtree_end;
        } else {
            at += 1;
        }
    }
    match new.nodes().get(at) {
        None => Ok(new),
        Some(extra) => Err(differs("the end".to_owned(), Some(extra.address()))),
    }
}

impl Part<'_> {
    fn is(&self, old: &Document, node: &Node, new: &Document) -> bool {
        let steps = node.address().steps();
        let same_doubt =
            |old: &Node| node.address_doubt.is_none() || node.address_doubt == old.address_doubt;
        match self {
            Part::Kept(before) => {
                steps == before.address().steps()
                    && same_doubt(before)
                    && node.title() == before.title()
                    && new.text()[node.own_span()] == old.text()[before.own_span()]
            }
            Part::Changed(before) => steps == before.address().steps() && same_doubt(before),
            Part::Moved(before, to) => steps == to && same_doubt(before),
            Part::New(at) => steps == at,
        }
    }

    fn address(&self) -> String {
        match self {
            Part::Kept(node) | Part::Changed(node) => node.address().to_string(),
            Part::Moved(_, steps) | Part::New(steps) => address_of(steps),
        }
    }
}

pub(crate) fn address_of(steps: &[Step]) -> String {
    steps
        .iter()
        .fold(Address::document(), |address, step| {
            address.child(step.clone(), 1)
        })
        .to_string()
}

fn is_unclear(node: &Node) -> bool {
    matches!(node.address_doubt, Some(Doubt::Level | Doubt::Order))
}

fn differs(expected: String, found: Option<&Address>) -> Refusal {
    let found = found.map_or_else(|| "the end".to_owned(), |address| format!("`{address}`"));
    let message = format!(
        "The change does not give the structure that the clause describes. The text would have \
         {found} in the place of `{expected}`."
    );
    Refusal::new(RefusalReason::AmbiguousMatch, message)
}

fn known_after(old: &Document, edits: &[Edit]) -> KnownLevels {
    let mut known = KnownLevels::new();
    let mut before = edits.iter().peekable();
    let (mut added, mut removed) = (0, 0);
    for node in old.nodes() {
        let start = node.label_span.start;
        while let Some(edit) = before.next_if(|edit| edit.range.end <= start) {
            added += edit.with.len();
            removed += edit.range.len();
        }
        let changed = before
            .peek()
            .is_some_and(|edit| edit.range.start < node.label_span.end);
        if let Some(place) = node.place
            && !changed
            && node.address_doubt != Some(Doubt::Level)
        {
            known.insert(start + added - removed, (place.level, place.numbering));
        }
    }
    known
}
