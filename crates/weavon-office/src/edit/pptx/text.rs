use std::collections::BTreeMap;
use std::ops::Range;

use weavon_archive::ooxml::{Dialect, ReplaceError, extract_run_text};
use weavon_archive::xml::Splice;
use weavon_core::locator::{BlockNo, PageNo, Part};
use weavon_core::revision::EditChange;

use super::deck::{Deck, Holder, SlideText};
use crate::edit::fill::{self, Tally};
use crate::edit::markup;
use crate::edit::session::{Parts, Session, text_digest};
use crate::edit::tree::{Tree, Vocab};
use crate::edit::types::{EditResult, invalid_value, parse_error, unsupported, verify_failed};

pub(super) enum TextOp<'a> {
    Set(&'a str),
    Replace { find: &'a str, replace: &'a str },
    Fill(&'a BTreeMap<String, String>),
}

impl TextOp<'_> {
    pub(super) fn expected(&self, before: &str) -> String {
        match self {
            TextOp::Set(text) => (*text).to_owned(),
            TextOp::Replace { find, replace } => before.replace(find, replace),
            TextOp::Fill(values) => fill::substitute(before, &|key| values.get(key).cloned()),
        }
    }
}

pub(super) struct SlideChange {
    pub(super) page: PageNo,
    pub(super) expected: Vec<String>,
}

pub(super) fn edit_slide(
    session: &mut Session<'_>,
    deck: &Deck,
    page: PageNo,
    targets: &[usize],
    op: &TextOp<'_>,
) -> EditResult<SlideChange> {
    let text = SlideText::load(&mut session.parts, deck.slide(page)?)?;
    let before = text.texts()?;
    let mut expected = before.clone();
    for &idx in targets {
        if let (Some(slot), Some(old)) = (expected.get_mut(idx), before.get(idx)) {
            *slot = op.expected(old);
        }
    }
    for holder in [Holder::Slide, Holder::Notes] {
        let Some(part) = text.part(holder) else {
            continue;
        };
        let mut chosen: Vec<(Range<usize>, &str)> = text
            .paras
            .iter()
            .zip(&before)
            .enumerate()
            .filter(|(idx, (para, _))| para.holder == holder && targets.contains(idx))
            .map(|(_, (para, old))| (para.range.clone(), old.as_str()))
            .collect();
        if chosen.is_empty() {
            continue;
        }
        chosen.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        let tree = part.tree();
        let mut bytes = part.bytes.clone();
        for (range, old) in chosen {
            edit_paragraph(&tree, &mut bytes, range, old, op)?;
        }
        session.parts.replace(&part.name, bytes)?;
    }
    for (idx, (old, new)) in before.iter().zip(&expected).enumerate() {
        if old != new {
            let block = u32::try_from(idx + 1)
                .ok()
                .and_then(BlockNo::new)
                .ok_or_else(|| parse_error("The slide has too many paragraphs"))?;
            let locator = session.locator(Part::Block { page, block })?;
            session.changes.push(EditChange::Replaced {
                locator,
                before: text_digest(old),
                after: text_digest(new),
            });
        }
    }
    Ok(SlideChange { page, expected })
}

fn edit_paragraph(
    tree: &Tree<'_>,
    bytes: &mut Vec<u8>,
    mut range: Range<usize>,
    old: &str,
    op: &TextOp<'_>,
) -> EditResult<()> {
    match op {
        TextOp::Set(text) if old.is_empty() => {
            if !text.is_empty() {
                let splice = fill_empty(tree, range.start, text)?;
                *bytes = markup::apply(bytes, vec![splice])?;
            }
        }
        TextOp::Set(text) => {
            replace_in(bytes, &mut range, old, text)?;
        }
        TextOp::Replace { find, replace } => {
            replace_in(bytes, &mut range, find, replace)?;
        }
        TextOp::Fill(values) => {
            let found: Vec<(String, &String)> = {
                let mut found = Vec::new();
                for placeholder in fill::placeholders(old) {
                    let exact = old
                        .get(placeholder.range.clone())
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(value) = values.get(placeholder.key)
                        && !found.iter().any(|(known, _)| *known == exact)
                    {
                        found.push((exact, value));
                    }
                }
                found
            };
            if found.is_empty() {
                return Ok(());
            }
            let texts = std::iter::once(old).chain(found.iter().map(|(_, value)| value.as_str()));
            let ch = fill::marker_char(texts)?;
            for (idx, (exact, _)) in found.iter().enumerate() {
                replace_in(bytes, &mut range, exact, &fill::marker(ch, idx))?;
            }
            for (idx, (_, value)) in found.iter().enumerate() {
                replace_in(bytes, &mut range, &fill::marker(ch, idx), value)?;
            }
        }
    }
    Ok(())
}

fn replace_in(
    bytes: &mut Vec<u8>,
    range: &mut Range<usize>,
    old: &str,
    new: &str,
) -> EditResult<()> {
    let text = extract_run_text(bytes, range.clone(), Dialect::Drawing)
        .map_err(|error| parse_error(format!("A paragraph is not valid: {error}")))?;
    let plan = match text.plan_replace(bytes, old, new, true) {
        Ok(plan) => plan,
        Err(ReplaceError::NoMatch) => return Ok(()),
        Err(error @ (ReplaceError::EmptyOld | ReplaceError::InvalidChar { .. })) => {
            return Err(invalid_value(format!(
                "The text cannot be written: {error}"
            )));
        }
        Err(error @ ReplaceError::Conflict(_)) => {
            return Err(unsupported(format!(
                "The paragraph has a structure that the edit cannot change: {error}"
            )));
        }
        Err(error) => return Err(parse_error(format!("The paragraph cannot change: {error}"))),
    };
    let before = bytes.len();
    *bytes = plan
        .splices
        .apply(bytes)
        .map_err(|error| parse_error(error.to_string()))?;
    range.end = (range.end + bytes.len())
        .checked_sub(before)
        .ok_or_else(|| parse_error("A paragraph lost its end"))?;
    Ok(())
}

fn fill_empty(tree: &Tree<'_>, start: usize, text: &str) -> EditResult<Splice> {
    markup::check_text(text)?;
    if text.contains('\r') {
        return Err(invalid_value("The text has a carriage return"));
    }
    let node = (0..)
        .map_while(|idx| tree.node(idx).map(|_| idx))
        .find(|&idx| tree.is(idx, Vocab::Drawing, "p") && tree.outer(idx).start == start)
        .ok_or_else(|| parse_error("The paragraph is not in its part"))?;
    let end_props = tree.child(node, Vocab::Drawing, "endParaRPr");
    let props = end_props.map(|props| {
        let from = tree.sibling_name(props, "endParaRPr");
        let to = tree.sibling_name(props, "rPr");
        String::from_utf8_lossy(tree.slice(tree.outer(props)))
            .replacen(&format!("<{from}"), &format!("<{to}"), 1)
            .replace(&format!("</{from}>"), &format!("</{to}>"))
    });
    let name = |local: &str| tree.sibling_name(node, local);
    let mut runs = String::new();
    for (idx, line) in text.split('\n').enumerate() {
        if idx > 0 {
            runs.push_str(&format!("<{}/>", name("br")));
        }
        if !line.is_empty() {
            runs.push_str(&format!(
                "<{r}>{props}<{t}>{text}</{t}></{r}>",
                r = name("r"),
                t = name("t"),
                props = props.as_deref().unwrap_or_default(),
                text = markup::text(line),
            ));
        }
    }
    Ok(match end_props {
        Some(props) => {
            let at = tree.outer(props).start;
            Splice {
                range: at..at,
                bytes: runs.into_bytes(),
            }
        }
        None => markup::append_child(tree, node, runs.as_bytes()),
    })
}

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
            return Err(verify_failed(format!(
                "The text of slide {} is not the expected text",
                change.page
            )));
        }
    }
    Ok(())
}

pub(super) fn fill_deck(
    session: &mut Session<'_>,
    deck: &Deck,
    values: &BTreeMap<String, String>,
    tally: &mut Tally<'_, String>,
) -> EditResult<Vec<SlideChange>> {
    let mut changes = Vec::new();
    for number in 1..=deck.slides.len() {
        let page = u32::try_from(number)
            .ok()
            .and_then(PageNo::new)
            .ok_or_else(|| parse_error("The presentation has too many slides"))?;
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
            .collect();
        if !targets.is_empty() {
            changes.push(edit_slide(
                session,
                deck,
                page,
                &targets,
                &TextOp::Fill(values),
            )?);
        }
    }
    Ok(changes)
}
