use std::collections::BTreeMap;

use weavon_archive::ooxml::{Dialect, ReplaceError, extract_run_text_with_namespaces};
use weavon_archive::xml::Splice;
use weavon_core::locator::PageNo;

use super::deck::{Deck, Holder, SlideText, block};
use crate::edit::fill::{self, Tally};
use crate::edit::markup;
use crate::edit::session::{Parts, Session};
use crate::edit::tree::{Tree, Vocab};
use crate::edit::types::{Budget, EditResult};
use crate::gather::Gather as _;

pub(super) enum TextOp<'a> {
    Set(&'a str),
    Replace { find: &'a str, replace: &'a str },
    Fill(&'a BTreeMap<String, String>),
}

impl TextOp<'_> {
    #[cold]
    #[inline(never)]
    pub(super) fn expected(&self, before: &str, budget: &mut Budget) -> EditResult<String> {
        match self {
            TextOp::Set(text) => {
                budget.take(text.len())?;
                Ok((*text).to_owned())
            }
            TextOp::Replace { find, replace } => {
                let count = before.matches(find).count();
                let len = (before.len() - count * find.len())
                    .saturating_add(count.saturating_mul(replace.len()));
                budget.take(len)?;
                Ok(before.replace(find, replace))
            }
            TextOp::Fill(values) => {
                let text = fill::substitute(
                    before,
                    &|key| values.get(key).map(String::as_str),
                    budget.left(),
                )
                .ok_or_else(|| budget.exceeded())?;
                budget.take(text.len())?;
                Ok(text)
            }
        }
    }
}

pub(super) struct SlideChange {
    pub(super) page: PageNo,
    pub(super) expected: Vec<String>,
}

#[cold]
#[inline(never)]
pub(super) fn edit_slide(
    session: &mut Session<'_>,
    deck: &Deck,
    page: PageNo,
    targets: &[usize],
    op: &TextOp<'_>,
    budget: &mut Budget,
) -> EditResult<SlideChange> {
    let text = SlideText::load(&mut session.parts, deck.slide(page)?)?;
    let before = text.texts()?;
    let mut expected = before.clone();
    for &idx in targets {
        if let (Some(slot), Some(old)) = (expected.get_mut(idx), before.get(idx)) {
            *slot = op.expected(old, budget)?;
        }
    }
    for holder in [Holder::Slide, Holder::Notes] {
        let Some(part) = text.part(holder) else {
            continue;
        };
        let chosen: Vec<usize> = targets
            .iter()
            .copied()
            .filter(|&idx| {
                text.paras
                    .get(idx)
                    .is_some_and(|para| para.holder == holder)
            })
            .gather();
        if chosen.is_empty() {
            continue;
        }
        let tree = &part.tree;
        let mut splices = Vec::new();
        for idx in chosen {
            let (Some(para), Some(old), Some(new)) =
                (text.paras.get(idx), before.get(idx), expected.get(idx))
            else {
                continue;
            };
            if let Some(bytes) = edit_paragraph(tree, para.node, old, new, op)? {
                splices.push(Splice {
                    range: para.range.clone(),
                    bytes,
                });
            }
        }
        if !splices.is_empty() {
            session.parts.splice(part, splices)?;
        }
    }
    for (idx, (old, new)) in before.iter().zip(&expected).enumerate() {
        if old != new {
            let locator = session.locate(block(page, idx))?;
            session.replaced(locator, old, new);
        }
    }
    Ok(SlideChange { page, expected })
}

#[cold]
#[inline(never)]
fn edit_paragraph(
    tree: &Tree,
    node: usize,
    old: &str,
    new: &str,
    op: &TextOp<'_>,
) -> EditResult<Option<Vec<u8>>> {
    let outer = tree.outer(node);
    let bindings = super::deck::bindings(tree, node);
    let fields: Vec<usize> = match op {
        TextOp::Set(_) => tree
            .children(node)
            .filter(|&child| tree.is(child, Vocab::Drawing, "fld"))
            .gather(),
        TextOp::Replace { .. } | TextOp::Fill(_) => Vec::new(),
    };
    if old == new && fields.is_empty() {
        return Ok(None);
    }
    let mut bytes = match op {
        TextOp::Set(text) => {
            let mut edits: Vec<Splice> = fields
                .into_iter()
                .map(|field| markup::remove(tree, field))
                .gather();
            if old.is_empty() && !text.is_empty() {
                edits.push(fill_empty(tree, node, text)?);
            }
            markup::apply_within(tree, outer, edits)?
        }
        TextOp::Replace { .. } | TextOp::Fill(_) => tree.slice(outer).to_vec(),
    };
    match op {
        TextOp::Set(text) => {
            if !old.is_empty() {
                replace_in(&mut bytes, &bindings, old, text)?;
            }
        }
        TextOp::Replace { find, replace } => {
            replace_in(&mut bytes, &bindings, find, replace)?;
        }
        TextOp::Fill(values) => {
            let mut found: Vec<(&str, &String)> = Vec::new();
            for placeholder in fill::placeholders(old) {
                let exact = old.get(placeholder.range.clone()).unwrap_or_default();
                if let Some(value) = values.get(placeholder.key)
                    && !found.iter().any(|(known, _)| *known == exact)
                {
                    found.push((exact, value));
                }
            }
            let texts = std::iter::once(old).chain(found.iter().map(|(_, value)| value.as_str()));
            let ch = fill::marker_char(texts)?;
            for (idx, (exact, _)) in found.iter().enumerate() {
                replace_in(&mut bytes, &bindings, exact, &fill::marker(ch, idx))?;
            }
            for (idx, (_, value)) in found.iter().enumerate() {
                replace_in(&mut bytes, &bindings, &fill::marker(ch, idx), value)?;
            }
        }
    }
    Ok(Some(bytes))
}

#[cold]
#[inline(never)]
fn replace_in(
    bytes: &mut Vec<u8>,
    bindings: &[(&str, &str)],
    old: &str,
    new: &str,
) -> EditResult<()> {
    let text = extract_run_text_with_namespaces(bytes, 0..bytes.len(), Dialect::Drawing, bindings)
        .map_err(|error| edit_err!(Parse, "A paragraph is not valid: {}", error))?;
    let plan = match text.plan_replace(bytes, old, new, true) {
        Ok(plan) => plan,
        Err(ReplaceError::NoMatch) => return Ok(()),
        Err(error @ (ReplaceError::EmptyOld | ReplaceError::InvalidChar { .. })) => {
            return Err(edit_err!(
                InvalidValue,
                "The text cannot be written: {}",
                error
            ));
        }
        Err(error @ ReplaceError::Conflict(_)) => {
            return Err(edit_err!(
                Unsupported,
                "The paragraph has a structure that the edit cannot change: {}",
                error
            ));
        }
        Err(error) => return Err(edit_err!(Parse, "The paragraph cannot change: {}", error)),
    };
    *bytes = plan
        .splices
        .apply(bytes)
        .map_err(|error| edit_err!(Parse, "{}", error))?;
    Ok(())
}

#[cold]
#[inline(never)]
fn fill_empty(tree: &Tree, node: usize, text: &str) -> EditResult<Splice> {
    markup::check_text(text)?;
    if text.contains('\r') {
        return Err(edit_err!(InvalidValue, "The text has a carriage return"));
    }
    let run = tree.child(node, Vocab::Drawing, "r");
    let end_props = tree.child(node, Vocab::Drawing, "endParaRPr");
    let props = match (run, end_props) {
        (Some(run), _) => tree
            .child(run, Vocab::Drawing, "rPr")
            .map(|props| tree.slice(tree.outer(props)).to_vec())
            .unwrap_or_default(),
        (None, Some(props)) => run_properties(tree, props),
        (None, None) => Vec::new(),
    };
    let name = |local: &str| tree.sibling_name(node, local);
    let mut runs = Vec::new();
    for (idx, line) in text.split('\n').enumerate() {
        if idx > 0 {
            let br = name("br");
            runs.push(b'<');
            runs.extend_from_slice(br.as_bytes());
            runs.extend_from_slice(b"/>");
        }
        if !line.is_empty() {
            let (r, t) = (name("r"), name("t"));
            runs.push(b'<');
            runs.extend_from_slice(r.as_bytes());
            runs.push(b'>');
            runs.extend_from_slice(&props);
            runs.extend_from_slice(
                weavon_data::concat_slices(&[
                    "<",
                    &t,
                    ">",
                    &markup::text(line),
                    "</",
                    &t,
                    "></",
                    &r,
                    ">",
                ])
                .as_bytes(),
            );
        }
    }
    Ok(match (run, end_props) {
        (Some(run), _) => Splice {
            range: tree.outer(run),
            bytes: runs,
        },
        (None, Some(props)) => {
            let at = tree.outer(props).start;
            markup::insert(at, runs)
        }
        (None, None) => markup::append_child(tree, node, &runs),
    })
}

/// `a:endParaRPr` and `a:rPr` have one schema type, so the end properties
/// with the element name `a:rPr` are run properties.
fn run_properties(tree: &Tree, props: usize) -> Vec<u8> {
    let from = tree.sibling_name(props, "endParaRPr");
    let to = tree.sibling_name(props, "rPr");
    let tag = tree.slice(tree.start_tag(props));
    let mut out = weavon_data::concat2("<", &to).into_bytes();
    out.extend_from_slice(tag.get(1 + from.len()..).unwrap_or_default());
    if let Some(inner) = tree.inner(props) {
        out.extend_from_slice(tree.slice(inner));
        out.extend_from_slice(b"</");
        out.extend_from_slice(to.as_bytes());
        out.push(b'>');
    }
    out
}

#[cold]
#[inline(never)]
pub(super) fn check(
    output: &[u8],
    limits: &weavon_core::Limits,
    slides: &[SlideChange],
) -> EditResult<()> {
    let mut parts = Parts::open(output, limits)?;
    let deck = Deck::open(&mut parts)?;
    for change in slides {
        let texts = SlideText::load(&mut parts, deck.slide(change.page)?)?.texts()?;
        if texts != change.expected {
            return Err(edit_err!(
                VerifyFailed,
                "The text of slide {} is not the expected text",
                change.page
            ));
        }
    }
    Ok(())
}

#[cold]
#[inline(never)]
pub(super) fn fill_deck(
    session: &mut Session<'_>,
    deck: &Deck,
    values: &BTreeMap<String, String>,
    tally: &mut Tally<'_, String>,
    budget: &mut Budget,
) -> EditResult<Vec<SlideChange>> {
    let mut changes = Vec::new();
    for number in 1..=deck.slides.len() {
        let page = u32::try_from(number)
            .ok()
            .and_then(PageNo::new)
            .ok_or_else(|| edit_err!(Parse, "The presentation has too many slides"))?;
        let text = SlideText::load(&mut session.parts, deck.slide(page)?)?;
        let targets: Vec<usize> = text
            .texts()?
            .iter()
            .enumerate()
            .filter(|(_, text)| {
                let known = fill::placeholders(text)
                    .iter()
                    .filter(|found| tally.take(found.key).is_some())
                    .count();
                known > 0
            })
            .map(|(idx, _)| idx)
            .gather();
        if !targets.is_empty() {
            changes.push(edit_slide(
                session,
                deck,
                page,
                &targets,
                &TextOp::Fill(values),
                budget,
            )?);
        }
    }
    Ok(changes)
}
