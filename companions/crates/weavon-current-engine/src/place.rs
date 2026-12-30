//! Finds where a new section, paragraph or attachment goes.

use std::cmp::Ordering;

use crate::address::{Reference, Scope, Step};
use crate::doc_tree::{Document, Doubt, Node};
use crate::label::{Numbering, ParagraphLabel, PartLabel, SectionNumber};
use crate::resolution::{InsertPosition, Refusal, RefusalReason, Selection};
use crate::verify::address_of;

pub(crate) struct Slot<'a> {
    pub(crate) anchor: &'a Node,
    pub(crate) position: InsertPosition,
    pub(crate) steps: Vec<Step>,
    pub(crate) level: Option<(usize, Numbering)>,
}

impl Slot<'_> {
    pub(crate) const fn index(&self) -> usize {
        match self.position {
            InsertPosition::Before => self.anchor.index,
            InsertPosition::After => self.anchor.subtree_end,
        }
    }

    pub(crate) fn id(&self) -> String {
        let side = match self.position {
            InsertPosition::Before => "before",
            InsertPosition::After => "after",
        };
        format!(
            "{} {side} {}",
            address_of(&self.steps),
            self.anchor.address()
        )
    }
}

pub(crate) fn slots<'a>(
    document: &'a Document,
    target: &Reference,
) -> Result<Vec<Slot<'a>>, Refusal> {
    match target {
        Reference::Document | Reference::Titled { .. } => Err(no_place(format!(
            "A new part needs a number or a label, and {target} has none."
        ))),
        Reference::Part(label) => part_slots(document, label),
        Reference::Numbered {
            scope,
            section,
            paragraphs,
        } => match (paragraphs.split_last(), section) {
            (Some((label, outer)), _) => {
                paragraph_slots(document, scope, section.as_ref(), outer, label)
            }
            (None, Some(number)) => section_slots(document, scope, number),
            (None, None) => Err(no_place("The new part has no label.".to_owned())),
        },
    }
}

fn no_place(message: String) -> Refusal {
    Refusal::new(RefusalReason::NoMatch, message)
}

fn unclear(message: String) -> Refusal {
    Refusal::new(RefusalReason::AmbiguousMatch, message)
}

fn is_attachment(node: &Node) -> bool {
    matches!(
        node.address().steps(),
        [Step::Part(label)] if label.kind().is_attachment()
    )
}

fn paragraph_slots<'a>(
    document: &'a Document,
    scope: &Scope,
    section: Option<&SectionNumber>,
    outer: &[ParagraphLabel],
    label: &ParagraphLabel,
) -> Result<Vec<Slot<'a>>, Refusal> {
    let parents: Vec<&Node> = if outer.is_empty() && section.is_none() {
        let has_list = |node: &&Node| {
            !node.address().is_paragraph()
                && scope.admits(node.address())
                && document
                    .children(node.index)
                    .any(|child| child.address().is_paragraph())
        };
        document.nodes().iter().filter(has_list).collect()
    } else {
        document.find(&Reference::Numbered {
            scope: scope.clone(),
            section: section.cloned(),
            paragraphs: outer.to_vec(),
        })
    };
    match parents[..] {
        [] => Err(no_place(format!(
            "The text has no part that can hold a new paragraph ({label}).",
            label = label.as_str()
        ))),
        [parent] => Ok(vec![paragraph_slot(document, parent, label)?]),
        _ => {
            let places: Vec<Slot<'_>> = parents
                .iter()
                .filter_map(|parent| paragraph_slot(document, parent, label).ok())
                .collect();
            if places.is_empty() {
                return Err(no_place(format!(
                    "None of the {} parts that match can take a new paragraph ({}).",
                    parents.len(),
                    label.as_str()
                )));
            }
            Ok(places)
        }
    }
}

fn paragraph_slot<'a>(
    document: &'a Document,
    parent: &'a Node,
    label: &ParagraphLabel,
) -> Result<Slot<'a>, Refusal> {
    let refuse = |refusal: Refusal| refusal.at(Selection::new(document, parent));
    if let Some(doubt @ (Doubt::Level | Doubt::Order | Doubt::ReservedRange)) = parent.address_doubt
    {
        return Err(refuse(unclear(format!(
            "The place of `{}` is uncertain, because {doubt}.",
            parent.address()
        ))));
    }
    let level = parent.place.map_or(0, |place| place.level + 1);
    let mut steps = parent.address().steps().to_vec();
    steps.push(Step::Paragraph(label.clone()));
    let new = address_of(&steps);
    let siblings: Vec<_> = document
        .children(parent.index)
        .filter_map(|child| child.place.map(|place| (child, place)))
        .collect();
    let slot = |anchor, position, numbering| Slot {
        anchor,
        position,
        steps: steps.clone(),
        level: Some((level, numbering)),
    };
    let Some((first, first_place)) = siblings.first() else {
        if let Some(inline) = &parent.inline_label {
            return Err(refuse(unclear(format!(
                "`{}` has ({}) inside its text, which can be its first paragraph.",
                parent.address(),
                inline.as_str()
            ))));
        }
        let outer = parent.place.map(|place| place.numbering);
        let numbering = label
            .readings()
            .find(|(numbering, position)| *position == 1 && Some(*numbering) != outer)
            .map(|(numbering, _)| numbering)
            .ok_or_else(|| {
                refuse(no_place(format!(
                    "`{new}` cannot be the first paragraph of `{}`, which has no paragraphs.",
                    parent.address()
                )))
            })?;
        return Ok(match document.children(parent.index).next() {
            Some(child) => slot(child, InsertPosition::Before, numbering),
            None => slot(parent, InsertPosition::After, numbering),
        });
    };
    let numbering = first_place.numbering;
    let in_order = siblings.windows(2).all(|pair| {
        pair[0].1.numbering == pair[1].1.numbering && pair[0].1.until < pair[1].1.position
    });
    if !in_order {
        return Err(refuse(unclear(format!(
            "The paragraphs of `{}` are not in order, so the place of `{new}` is uncertain.",
            parent.address()
        ))));
    }
    let Some(position) = label.position_in(numbering) else {
        return Err(refuse(no_place(format!(
            "`{new}` does not continue the numbering of `{}`.",
            first.address()
        ))));
    };
    if let Some((range, _)) = siblings
        .iter()
        .find(|(_, place)| (place.position..=place.until).contains(&position))
    {
        return Err(unclear(format!(
            "`{new}` is inside the reserved range at `{}`.",
            range.address()
        ))
        .at(Selection::new(document, range))
        .fix("Revise the reserved range first, so that each label has its own line."));
    }
    if let Some(before) = document.holder_of(parent, label) {
        return Err(unclear(format!(
            "`{new}` is perhaps already in the text, inside a line of `{}`.",
            before.address()
        ))
        .at(Selection::new(document, before))
        .fix("Start each paragraph on its own line."));
    }
    if position < first_place.position {
        return Ok(slot(first, InsertPosition::Before, numbering));
    }
    match siblings
        .iter()
        .find(|(_, place)| place.until + 1 == position)
    {
        Some((before, _)) => Ok(slot(before, InsertPosition::After, numbering)),
        None => Err(refuse(no_place(format!(
            "The text does not have the paragraph that comes directly before `{new}`."
        )))),
    }
}

fn section_slots<'a>(
    document: &'a Document,
    scope: &Scope,
    number: &SectionNumber,
) -> Result<Vec<Slot<'a>>, Refusal> {
    let mut places = Vec::new();
    let bases = document
        .nodes()
        .iter()
        .filter(|node| node.index == 0 || is_attachment(node))
        .filter(|node| scope.admits(node.address()));
    for base in bases {
        let depth = base.address().steps().len();
        let sections: Vec<(&Node, &SectionNumber)> = document
            .nodes()
            .iter()
            .filter(|node| node.address().steps().starts_with(base.address().steps()))
            .filter_map(|node| match &node.address().steps()[depth..] {
                [Step::Section(number)] => Some((node, number)),
                _ => None,
            })
            .collect();
        let siblings: Vec<_> = sections
            .iter()
            .filter(|(_, other)| number.is_sibling_of(other))
            .collect();
        let after = siblings.partition_point(|(_, other)| *other < number);
        let (lower, higher) = siblings.split_at(after);
        let mut steps = base.address().steps().to_vec();
        steps.push(Step::Section(number.clone()));
        let in_order = siblings.windows(2).all(|pair| pair[0].1 < pair[1].1);
        if !in_order {
            return Err(unclear(format!(
                "The sections next to `{}` are not in order, so its place is uncertain.",
                address_of(&steps)
            )));
        }
        let outer = || {
            sections
                .iter()
                .filter(|(_, other)| number.is_inside(other))
                .max_by_key(|(_, other)| other.groups())
        };
        let (anchor, position) = match (lower.last(), higher.first()) {
            (Some((before, _)), _) => (*before, InsertPosition::After),
            (None, Some((next, _))) => (*next, InsertPosition::Before),
            (None, None) => match outer() {
                Some((outer, _)) => (*outer, InsertPosition::After),
                None => continue,
            },
        };
        places.push(Slot {
            anchor,
            position,
            steps,
            level: None,
        });
    }
    if places.is_empty() {
        return Err(no_place(format!(
            "The text has no section next to which section {number} can go."
        )));
    }
    Ok(places)
}

fn part_slots<'a>(document: &'a Document, label: &PartLabel) -> Result<Vec<Slot<'a>>, Refusal> {
    if !label.kind().is_attachment() {
        return Err(no_place(format!(
            "`{label}` is not an exhibit, a schedule, an annex, an appendix or an attachment."
        )));
    }
    let slot = |anchor, position| Slot {
        anchor,
        position,
        steps: vec![Step::Part(label.clone())],
        level: None,
    };
    let parts: Vec<(&Node, &PartLabel)> = document
        .children(0)
        .filter_map(|node| match node.address().steps() {
            [Step::Part(part)] if part.kind().is_attachment() => Some((node, part)),
            _ => None,
        })
        .collect();
    let Some((first, _)) = parts.first() else {
        return Ok(vec![slot(&document.nodes()[0], InsertPosition::After)]);
    };
    let same_kind = |i: usize| {
        parts
            .get(i)
            .is_some_and(|(_, part)| part.kind() == label.kind())
    };
    let any_same = (0..parts.len()).any(same_kind);
    let can_go_at = |i: &usize| {
        let before = i.checked_sub(1);
        let in_order = parts.iter().enumerate().all(|(j, (_, part))| {
            let wrong = if j < *i {
                Ordering::Greater
            } else {
                Ordering::Less
            };
            part.kind() != label.kind() || order(part, label) != Some(wrong)
        });
        let splits_a_kind = before.is_some_and(|before| {
            parts
                .get(*i)
                .is_some_and(|(_, next)| next.kind() == parts[before].1.kind())
        });
        in_order
            && if any_same {
                same_kind(*i) || before.is_some_and(same_kind)
            } else {
                !splits_a_kind
            }
    };
    let places: Vec<Slot<'_>> = (0..=parts.len())
        .filter(can_go_at)
        .map(|i| match i.checked_sub(1) {
            Some(before) => slot(parts[before].0, InsertPosition::After),
            None => slot(first, InsertPosition::Before),
        })
        .collect();
    if places.is_empty() {
        return Err(unclear(format!(
            "The attachments are not in order, so the place of `{label}` is uncertain."
        )));
    }
    Ok(places)
}

/// Compares two labels of one kind. The order of `B` and `AA` depends on the
/// drafter, so it is `None`.
fn order(a: &PartLabel, b: &PartLabel) -> Option<Ordering> {
    let groups = |label: &PartLabel| -> Vec<String> {
        label.id().split(['.', '-']).map(str::to_owned).collect()
    };
    let (a, b) = (groups(a), groups(b));
    for (x, y) in a.iter().zip(&b) {
        let order = match (x.parse::<u32>(), y.parse::<u32>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ if x.len() == y.len() || x.starts_with(y.as_str()) || y.starts_with(x.as_str()) => {
                x.cmp(y)
            }
            _ => return None,
        };
        if order != Ordering::Equal {
            return Some(order);
        }
    }
    Some(a.len().cmp(&b.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_sort_by_group() -> Result<(), crate::InvalidName> {
        let order = |a: &str, b: &str| -> Result<_, crate::InvalidName> {
            let label = |id: &str| PartLabel::new(&format!("Exhibit {id}"));
            Ok(order(&label(a)?, &label(b)?))
        };
        assert_eq!(order("A", "B")?, Some(Ordering::Less));
        assert_eq!(order("D", "D-1")?, Some(Ordering::Less));
        assert_eq!(order("2.10", "2.9")?, Some(Ordering::Greater));
        assert_eq!(order("A-5", "AA-1")?, Some(Ordering::Less));
        assert_eq!(order("B-1", "AA-1")?, None);
        Ok(())
    }
}
