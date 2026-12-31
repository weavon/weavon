use std::ops::Range;

use weavon_archive::opc::rels_part_for;
use weavon_archive::xml::Splice;
use weavon_ast::SortCold as _;
use weavon_core::locator::{BlockNo, PageNo, Part};
use weavon_core::revision::{AddressMove, EditChange};

use super::deck::{Deck, SlideRef, SlideText};
use super::new_slide;
use crate::charts::xml;
use crate::edit::markup::{self, Item};
use crate::edit::opc::{ContentTypes, Rels, is_rels_part, owner_of, relationship, retarget};
use crate::edit::session::{Parts, Session, text_digest};
use crate::edit::tree::{Tree, Vocab};
use crate::edit::types::EditResult;
use crate::gather::{Gather as _, Keep as _};
use crate::texts::list_has;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyRule {
    Share,
    CopyNotes,
    Refuse,
}

#[cold]
#[inline(never)]
fn copy_rule(kind: &str) -> CopyRule {
    let last = kind.rsplit('/').next().unwrap_or(kind);
    if last == "notesSlide" {
        CopyRule::CopyNotes
    } else if list_has(
        xml!(
            "chart|chartEx|chartUserShapes|diagramData|diagramLayout|diagramQuickStyle|diagramColors|diagramDrawing|oleObject|package|comments|control|ctrlProp|activeXControl|vmlDrawing|tags"
        ),
        last,
    ) {
        CopyRule::Refuse
    } else {
        CopyRule::Share
    }
}

pub(super) struct NewOrder {
    paths: Vec<String>,
}

#[cold]
#[inline(never)]
pub(super) fn check(
    output: &[u8],
    limits: &weavon_core::Limits,
    order: &NewOrder,
) -> EditResult<()> {
    let mut parts = Parts::open(output, limits)?;
    let deck = Deck::open(&mut parts)?;
    let paths: Vec<&str> = deck.slides.iter().map(|slide| slide.path.as_str()).gather();
    if paths != order.paths {
        return Err(edit_err!(
            VerifyFailed,
            "The slides are not in the expected order"
        ));
    }
    let mut ids: Vec<u32> = deck.slides.iter().map(|slide| slide.id).gather();
    ids.sort_cold();
    ids.keep_runs(|a, b| a == b);
    if ids.len() != deck.slides.len() {
        return Err(edit_err!(VerifyFailed, "Two slides have one id"));
    }
    for slide in &deck.slides {
        SlideText::load(&mut parts, slide)?;
    }
    Ok(())
}

fn page(number: usize) -> EditResult<PageNo> {
    u32::try_from(number)
        .ok()
        .and_then(PageNo::new)
        .ok_or_else(|| edit_err!(Parse, "The presentation has too many slides"))
}

fn position(page: PageNo) -> usize {
    usize::try_from(page.get()).unwrap_or(usize::MAX) - 1
}

#[cold]
#[inline(never)]
pub(super) fn duplicate(
    session: &mut Session<'_>,
    deck: &Deck,
    source: PageNo,
    to: PageNo,
) -> EditResult<NewOrder> {
    let slide = deck.slide(source)?.clone();
    let count = deck.slides.len();
    let at = position(to);
    if at > count {
        return Err(edit_err!(
            InvalidValue,
            "The copy can go at slide 1 to {}, not {}",
            count + 1,
            to
        ));
    }
    let parts = &mut session.parts;
    let rels = Rels::load(parts, &slide.path)?;
    refuse_own_parts(
        &rels,
        &weavon_data::prefix_u64("Slide ", u64::from(source.get())),
    )?;
    let new_path = fresh_name(parts, &slide.path, "slide")?;
    let types = ContentTypes::load(parts)?;
    let mut type_edits: Vec<Splice> = types.add_like(&slide.path, &new_path).into_iter().gather();
    let bytes = parts
        .read(&slide.path)?
        .ok_or_else(|| edit_err!(Parse, "The package has no part {}", slide.path))?;
    parts.add(&new_path, bytes)?;
    if let Some(rels_part) = &rels.part {
        let tree = &rels_part.tree;
        let mut edits = Vec::new();
        if let Some((notes_rel, notes_path)) = rels.first("notesSlide") {
            let new_notes = copy_notes(parts, &notes_path, &new_path)?;
            type_edits.extend(types.add_like(&notes_path, &new_notes));
            edits.push(markup::set_attr(
                tree,
                notes_rel.node,
                "Target",
                &retarget(&notes_rel.target, &new_notes),
            ));
        }
        let copied = markup::apply(&rels_part.tree.bytes, edits)?;
        parts.add(&rels_part_for(&new_path), copied)?;
    }
    replace_types(parts, &types, type_edits)?;
    let text = SlideText::load(&mut session.parts, &slide)?
        .texts()?
        .join("\n");
    list_slide(session, deck, &slide, new_path, to, &text)
}

#[cold]
#[inline(never)]
fn list_slide(
    session: &mut Session<'_>,
    deck: &Deck,
    like: &SlideRef,
    path: String,
    to: PageNo,
    receipt_text: &str,
) -> EditResult<NewOrder> {
    let count = deck.slides.len();
    let at = position(to);
    let parts = &mut session.parts;
    let rel_id = deck.rels.fresh_id()?;
    let like_rel = deck
        .rels
        .get(&like.rel_id)
        .ok_or_else(|| edit_err!(Parse, "The slide has no relationship"))?;
    deck.rels.edit(parts, |tree| {
        let at = tree.outer(like_rel.node).end;
        let target = retarget(&like_rel.target, &path);
        vec![markup::insert(
            at,
            relationship(tree, &rel_id, &like_rel.kind, &target),
        )]
    })?;

    let id = deck
        .slides
        .iter()
        .map(|slide| slide.id)
        .max()
        .unwrap_or(255)
        .max(255)
        .checked_add(1)
        .filter(|&id| id < 2_147_483_648)
        .ok_or_else(|| edit_err!(Unsupported, "The presentation has no free slide id"))?;
    let tree = &deck.presentation.tree;
    let element = markup::element_with(
        tree,
        like.node,
        &[
            ("id", id.to_string()),
            (
                &tree
                    .rel_id_name(like.node)
                    .unwrap_or_else(|| "r:id".to_owned()),
                rel_id,
            ),
        ],
    )?;
    let mut order: Vec<Item> = (0..count).map(Item::Existing).gather();
    order.insert(at, Item::New(element));
    let previous = at
        .checked_sub(1)
        .and_then(|idx| deck.slides.get(idx))
        .map(|slide| slide.id);
    let mut edits = vec![list_edit(tree, deck, order)];
    edits.extend(place_in_sections(tree, id, previous));
    session.parts.splice(&deck.presentation, edits)?;

    let mut paths: Vec<String> = deck.slides.iter().map(|slide| slide.path.clone()).gather();
    paths.insert(at, path);
    let locator = session.locator(Part::Page { page: to })?;
    session.changes.push(EditChange::Inserted {
        locator,
        after: text_digest(receipt_text),
    });
    let moves = (at..count).map(|from| (from, from + 1)).gather();
    record_moves(session, deck, moves)?;
    Ok(NewOrder { paths })
}

#[cold]
#[inline(never)]
pub(super) fn insert(
    session: &mut Session<'_>,
    deck: &Deck,
    to: PageNo,
    title: &str,
    body: &[String],
) -> EditResult<NewOrder> {
    let count = deck.slides.len();
    if position(to) > count {
        return Err(edit_err!(
            InvalidValue,
            "The new slide can go at slide 1 to {}, not {}",
            count + 1,
            to
        ));
    }
    let like = deck
        .slides
        .get(position(to).saturating_sub(1))
        .ok_or_else(|| {
            edit_err!(
                Unsupported,
                "The presentation has no slide, so a new slide has no layout to take"
            )
        })?
        .clone();
    let parts = &mut session.parts;
    let rels = Rels::load(parts, &like.path)?;
    let (layout_rel, layout_path) = rels
        .first("slideLayout")
        .ok_or_else(|| edit_err!(Unsupported, "The slide {} has no slide layout", like.path))?;
    let layout = parts.xml(&layout_path)?;
    let slide = new_slide::slide_xml(&layout.tree, deck.slide_size(), title, body)?;
    let new_path = fresh_name(parts, &like.path, "slide")?;
    parts.add(&new_path, slide.into_bytes())?;
    let new_rels = xml::rels(&[("rId1", &layout_rel.kind, &layout_rel.target)]);
    parts.add(&rels_part_for(&new_path), new_rels.into_bytes())?;
    let types = ContentTypes::load(parts)?;
    let type_edits = types.add_like(&like.path, &new_path).into_iter().gather();
    replace_types(parts, &types, type_edits)?;
    let text: Vec<&str> = std::iter::once(title)
        .chain(body.iter().map(String::as_str))
        .gather();
    list_slide(session, deck, &like, new_path, to, &text.join("\n"))
}

#[cold]
#[inline(never)]
pub(super) fn delete(session: &mut Session<'_>, deck: &Deck, page: PageNo) -> EditResult<NewOrder> {
    let slide = deck.slide(page)?.clone();
    let parts = &mut session.parts;
    let rels = Rels::load(parts, &slide.path)?;
    let notes = rels.first("notesSlide").map(|(_, path)| path);
    let own: Vec<String> = [Some(slide.path.clone()), notes.clone()]
        .into_iter()
        .flatten()
        .map(|path| rels_part_for(&path))
        .chain([deck.rels.path()])
        .gather();
    let others: Vec<String> = parts
        .names()
        .iter()
        .filter(|name| is_rels_part(name) && !own.contains(name))
        .cloned()
        .gather();
    for name in others {
        let links = Rels::load_part(parts, &name)?;
        if let Some(target) = links
            .list
            .iter()
            .filter_map(|rel| links.target(rel))
            .find(|target| *target == slide.path || notes.as_ref() == Some(target))
        {
            return Err(edit_err!(
                Unsupported,
                "The part {} links to {}, which goes with slide {}",
                links.owner,
                target,
                page
            ));
        }
    }
    let text = SlideText::load(parts, &slide)?.texts()?;
    let types = ContentTypes::load(parts)?;
    let mut type_edits = Vec::new();
    for path in [Some(slide.path.clone()), notes].into_iter().flatten() {
        type_edits.extend(types.remove(&path));
        let rels_path = rels_part_for(&path);
        if parts.has(&rels_path) {
            parts.remove(&rels_path)?;
        }
        parts.remove(&path)?;
    }
    replace_types(parts, &types, type_edits)?;

    let rel = deck
        .rels
        .get(&slide.rel_id)
        .ok_or_else(|| edit_err!(Parse, "The slide has no relationship"))?;
    deck.rels
        .edit(parts, |tree| vec![markup::remove(tree, rel.node)])?;

    let tree = &deck.presentation.tree;
    let at = position(page);
    let order: Vec<Item> = (0..deck.slides.len())
        .filter(|&idx| idx != at)
        .map(Item::Existing)
        .gather();
    let mut edits = vec![list_edit(tree, deck, order)];
    edits.extend(section_edits(tree, &mut |section| {
        section.keep(|&known| known != slide.id);
    }));
    edits.extend(custom_show_edits(tree, &slide.rel_id));
    session.parts.splice(&deck.presentation, edits)?;

    let locator = session.locator(Part::Page { page })?;
    session.changes.push(EditChange::Removed {
        locator,
        before: text_digest(&text.join("\n")),
    });
    let moves = (at + 1..deck.slides.len())
        .map(|from| (from, from - 1))
        .gather();
    record_moves(session, deck, moves)?;
    let paths = deck
        .slides
        .iter()
        .enumerate()
        .filter(|(idx, _)| *idx != at)
        .map(|(_, slide)| slide.path.clone())
        .gather();
    Ok(NewOrder { paths })
}

#[cold]
#[inline(never)]
pub(super) fn move_slide(
    session: &mut Session<'_>,
    deck: &Deck,
    page: PageNo,
    to: PageNo,
) -> EditResult<NewOrder> {
    let slide = deck.slide(page)?.clone();
    let from = position(page);
    let at = position(to);
    if at >= deck.slides.len() {
        return Err(edit_err!(
            InvalidValue,
            "The slide can go at slide 1 to {}, not {}",
            deck.slides.len(),
            to
        ));
    }
    let mut indices: Vec<usize> = (0..deck.slides.len()).gather();
    let taken = indices.remove(from);
    indices.insert(at, taken);
    if from != at {
        let previous = at
            .checked_sub(1)
            .and_then(|idx| indices.get(idx))
            .and_then(|&idx| deck.slides.get(idx))
            .map(|slide| slide.id);
        let tree = &deck.presentation.tree;
        let order: Vec<Item> = indices.iter().copied().map(Item::Existing).gather();
        let mut edits = vec![list_edit(tree, deck, order)];
        edits.extend(place_in_sections(tree, slide.id, previous));
        session.parts.splice(&deck.presentation, edits)?;
    }
    let moves = indices
        .iter()
        .enumerate()
        .filter(|&(to, &from)| from != to)
        .map(|(to, &from)| (from, to))
        .gather();
    record_moves(session, deck, moves)?;
    Ok(NewOrder {
        paths: indices
            .iter()
            .filter_map(|&idx| deck.slides.get(idx))
            .map(|slide| slide.path.clone())
            .gather(),
    })
}

/// Records the new address of each slide of `moves` and of its blocks. A move
/// has the position of the slide before and after the edit, counted from 0.
#[cold]
#[inline(never)]
fn record_moves(
    session: &mut Session<'_>,
    deck: &Deck,
    moves: Vec<(usize, usize)>,
) -> EditResult<()> {
    for (from, to) in moves {
        let (old, new) = (page(from + 1)?, page(to + 1)?);
        let slide = deck
            .slides
            .get(from)
            .ok_or_else(|| edit_err!(Parse, "A moved slide is not in the presentation"))?;
        let blocks = SlideText::load(&mut session.parts, slide)?.paras.len();
        for number in 0..=blocks {
            let block = u32::try_from(number).ok().and_then(BlockNo::new);
            let part = |page| match block {
                Some(block) => Part::Block { page, block },
                None => Part::Page { page },
            };
            let movement =
                AddressMove::new(session.locator(part(old))?, session.locator(part(new))?);
            session.moves.push(movement);
        }
    }
    Ok(())
}

fn list_edit(tree: &Tree, deck: &Deck, order: Vec<Item>) -> Splice {
    let items: Vec<Range<usize>> = deck
        .slides
        .iter()
        .map(|slide| tree.outer(slide.node))
        .gather();
    let list = tree.child(0, Vocab::Presentation, "sldIdLst").unwrap_or(0);
    markup::rewrite_list(tree, list, &items, order)
}

fn section_lists(tree: &Tree) -> Vec<(usize, Vec<u32>)> {
    tree.find(Vocab::PowerPoint2010, "section")
        .filter_map(|section| tree.child(section, Vocab::PowerPoint2010, "sldIdLst"))
        .map(|list| {
            let ids = tree
                .children(list)
                .filter(|&entry| tree.is(entry, Vocab::PowerPoint2010, "sldId"))
                .filter_map(|entry| weavon_data::parse_u32(tree.attr(entry, "id")?))
                .gather();
            (list, ids)
        })
        .gather()
}

#[cold]
#[inline(never)]
fn place_in_sections(tree: &Tree, id: u32, previous: Option<u32>) -> Vec<Splice> {
    let mut first = true;
    section_edits(tree, &mut |section| {
        section.keep(|&known| known != id);
        match previous {
            Some(previous) => {
                if let Some(found) = section.iter().position(|&known| known == previous) {
                    section.insert(found + 1, id);
                }
            }
            None if first => section.insert(0, id),
            None => {}
        }
        first = false;
    })
}

#[cold]
#[inline(never)]
fn section_edits(tree: &Tree, change: &mut dyn FnMut(&mut Vec<u32>)) -> Vec<Splice> {
    let mut edits = Vec::new();
    for (list, old) in section_lists(tree) {
        let mut new = old.clone();
        change(&mut new);
        if new == old {
            continue;
        }
        let entries: Vec<usize> = tree
            .children(list)
            .filter(|&entry| tree.is(entry, Vocab::PowerPoint2010, "sldId"))
            .gather();
        let name = tree.sibling_name(entries.first().copied().unwrap_or(list), "sldId");
        let element = |id: u32| markup::element(&name, &[("id", &id.to_string())]);
        let items: Vec<Range<usize>> = entries.iter().map(|&entry| tree.outer(entry)).gather();
        let order: Vec<Item> = new
            .iter()
            .map(|id| match old.iter().position(|known| known == id) {
                Some(at) => Item::Existing(at),
                None => Item::New(element(*id)),
            })
            .gather();
        edits.push(markup::rewrite_list(tree, list, &items, order));
    }
    edits
}

fn custom_show_edits(tree: &Tree, rel_id: &str) -> Vec<Splice> {
    tree.find(Vocab::Presentation, "sld")
        .filter(|&entry| {
            tree.node(entry)
                .and_then(|node| node.parent)
                .is_some_and(|list| tree.is(list, Vocab::Presentation, "sldLst"))
                && tree.rel_id(entry) == Some(rel_id)
        })
        .map(|entry| markup::remove(tree, entry))
        .gather()
}

#[cold]
#[inline(never)]
fn refuse_own_parts(rels: &Rels, what: &str) -> EditResult<()> {
    match rels
        .list
        .iter()
        .find(|rel| copy_rule(&rel.kind) == CopyRule::Refuse)
    {
        Some(rel) => Err(edit_err!(
            Unsupported,
            "{} has a part of the type {} that belongs to one slide",
            what,
            rel.kind
        )),
        None => Ok(()),
    }
}

#[cold]
#[inline(never)]
fn copy_notes(parts: &mut Parts<'_>, notes: &str, slide: &str) -> EditResult<String> {
    let rels = Rels::load(parts, notes)?;
    refuse_own_parts(&rels, &weavon_data::concat2("The notes slide ", notes))?;
    let path = fresh_name(parts, notes, "notesSlide")?;
    let bytes = parts
        .read(notes)?
        .ok_or_else(|| edit_err!(Parse, "The package has no part {}", notes))?;
    parts.add(&path, bytes)?;
    if let Some(rels_part) = &rels.part {
        let tree = &rels_part.tree;
        let edits = rels
            .list
            .iter()
            .filter(|rel| rel.is("slide"))
            .map(|rel| markup::set_attr(tree, rel.node, "Target", &retarget(&rel.target, slide)))
            .gather();
        let copied = markup::apply(&rels_part.tree.bytes, edits)?;
        parts.add(&rels_part_for(&path), copied)?;
    }
    Ok(path)
}

fn replace_types(
    parts: &mut Parts<'_>,
    types: &ContentTypes,
    edits: Vec<Splice>,
) -> EditResult<()> {
    if edits.is_empty() {
        return Ok(());
    }
    parts.splice(&types.part, edits)
}

/// OPC part names do not differ only in the case of ASCII letters, so the
/// comparison ignores it.
#[cold]
#[inline(never)]
fn fresh_name(parts: &Parts<'_>, like: &str, stem: &str) -> EditResult<String> {
    let folder = like.rsplit_once('/').map_or("", |(folder, _)| folder);
    let prefix = if folder.is_empty() {
        stem.to_owned()
    } else {
        weavon_data::concat3(folder, "/", stem)
    };
    let lower = prefix.to_ascii_lowercase();
    let number = |name: &String| {
        let name = name.to_ascii_lowercase();
        let owner = match name.strip_suffix(".rels") {
            Some(_) => owner_of(&name),
            None => name,
        };
        weavon_data::parse_u64(owner.strip_prefix(&lower)?.strip_suffix(".xml")?)
    };
    let next = parts
        .names()
        .iter()
        .filter_map(number)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| edit_err!(Unsupported, "The package has no free part name"))?;
    Ok(weavon_data::concat3(
        &prefix,
        &weavon_data::prefix_u64("", next),
        ".xml",
    ))
}
