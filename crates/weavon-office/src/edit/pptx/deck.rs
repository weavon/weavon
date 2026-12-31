use std::ops::Range;

use weavon_archive::ooxml::{Dialect, extract_run_text_with_namespaces};
use weavon_core::locator::{BlockNo, PageNo, Part};

use crate::edit::opc::Rels;
use crate::edit::session::{Parts, Session};
use crate::edit::tree::{Tree, Vocab, XmlPart};
use crate::edit::types::EditResult;
use crate::gather::Gather as _;

/// The `p:sldSz` of a 4:3 slide, in EMU.
const DEFAULT_SLIDE_SIZE: (u64, u64) = (9_144_000, 6_858_000);

pub(super) struct Deck {
    pub(super) presentation: XmlPart,
    pub(super) rels: Rels,
    pub(super) slides: Vec<SlideRef>,
}

#[derive(Debug, Clone)]
pub(super) struct SlideRef {
    pub(super) id: u32,
    pub(super) rel_id: String,
    pub(super) path: String,
    pub(super) node: usize,
}

impl Deck {
    #[cold]
    #[inline(never)]
    pub(super) fn open(parts: &mut Parts<'_>) -> EditResult<Self> {
        let root = Rels::load(parts, "")?;
        let path = root
            .first("officeDocument")
            .map_or_else(|| "ppt/presentation.xml".to_owned(), |(_, path)| path);
        let presentation = parts.xml(&path)?;
        let rels = Rels::load(parts, &path)?;
        let tree = &presentation.tree;
        if !tree.is(0, Vocab::Presentation, "presentation") {
            return Err(edit_err!(
                Parse,
                "The part {} is not a PresentationML presentation",
                path
            ));
        }
        let mut slides = Vec::new();
        if let Some(list) = tree.child(0, Vocab::Presentation, "sldIdLst") {
            for node in tree.children(list) {
                if !tree.is(node, Vocab::Presentation, "sldId") {
                    continue;
                }
                let bad = || edit_err!(Parse, "A p:sldId entry of {} is not valid", path);
                let id = tree
                    .attr(node, "id")
                    .and_then(weavon_data::parse_u32)
                    .ok_or_else(bad)?;
                let rel_id = tree.rel_id(node).ok_or_else(bad)?.to_owned();
                let slide_path = rels
                    .get(&rel_id)
                    .and_then(|rel| rels.target(rel))
                    .ok_or_else(bad)?;
                slides.push(SlideRef {
                    id,
                    rel_id,
                    path: slide_path,
                    node,
                });
            }
        }
        Ok(Deck {
            presentation,
            rels,
            slides,
        })
    }

    pub(super) fn slide_size(&self) -> (u64, u64) {
        let tree = &self.presentation.tree;
        tree.child(0, Vocab::Presentation, "sldSz")
            .and_then(|node| {
                let read = |name| weavon_data::parse_u64(tree.attr(node, name)?.trim());
                Some((read("cx")?, read("cy")?))
            })
            .unwrap_or(DEFAULT_SLIDE_SIZE)
    }

    pub(super) fn slide(&self, page: PageNo) -> EditResult<&SlideRef> {
        usize::try_from(page.get() - 1)
            .ok()
            .and_then(|idx| self.slides.get(idx))
            .ok_or_else(|| {
                edit_err!(
                    NotFound,
                    "The presentation has {} slides, so it has no slide {}",
                    self.slides.len(),
                    page
                )
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holder {
    Slide,
    Notes,
}

#[derive(Debug, Clone)]
pub(super) struct Para {
    pub(super) holder: Holder,
    pub(super) node: usize,
    pub(super) range: Range<usize>,
    pub(super) shape: Option<u32>,
}

pub(super) struct SlideText {
    pub(super) slide: XmlPart,
    pub(super) notes: Option<XmlPart>,
    pub(super) paras: Vec<Para>,
}

impl SlideText {
    #[cold]
    #[inline(never)]
    pub(super) fn load(parts: &mut Parts<'_>, slide: &SlideRef) -> EditResult<Self> {
        let part = parts.xml(&slide.path)?;
        let rels = Rels::load(parts, &slide.path)?;
        let notes = rels
            .first("notesSlide")
            .map(|(_, path)| parts.xml(&path))
            .transpose()?;
        let mut paras = paragraphs(&part.tree, Holder::Slide);
        if let Some(notes) = &notes {
            paras.extend(paragraphs(&notes.tree, Holder::Notes));
        }
        Ok(SlideText {
            slide: part,
            notes,
            paras,
        })
    }

    pub(super) fn part(&self, holder: Holder) -> Option<&XmlPart> {
        match holder {
            Holder::Slide => Some(&self.slide),
            Holder::Notes => self.notes.as_ref(),
        }
    }

    pub(super) fn texts(&self) -> EditResult<Vec<String>> {
        self.paras
            .iter()
            .map(|para| {
                let part = self
                    .part(para.holder)
                    .ok_or_else(|| edit_err!(Parse, "A paragraph has no part"))?;
                paragraph_text(&part.tree, para.node)
            })
            .try_gather()
    }

    #[cold]
    #[inline(never)]
    pub(super) fn shape_paragraph(
        &self,
        session: &Session<'_>,
        page: PageNo,
        holder: Holder,
        shape: u32,
        paragraph: Option<BlockNo>,
    ) -> EditResult<Vec<usize>> {
        let part = self
            .part(holder)
            .ok_or_else(|| edit_err!(NotFound, "The slide has no notes"))?;
        let shapes = shape_ids(&part.tree)
            .into_iter()
            .filter(|&id| id == shape)
            .count();
        let mut found = self
            .paras
            .iter()
            .enumerate()
            .filter(|(_, para)| para.holder == holder && para.shape == Some(shape))
            .map(|(idx, _)| idx);
        match shapes {
            0 => return Err(edit_err!(NotFound, "No shape has the id {}", shape)),
            1 => {}
            count => {
                let mut error =
                    edit_err!(AmbiguousLocator, "{} shapes have the id {}", count, shape);
                for idx in found {
                    error = error.with_secondary(
                        session.locate(block(page, idx))?,
                        say!("A shape with the id {} holds this block", shape),
                    );
                }
                if error.secondary().is_empty() {
                    error = error.with_secondary(
                        session.locator(Part::Page { page })?,
                        say!("The slide has {} shapes with the id {}", count, shape),
                    );
                }
                return Err(error);
            }
        }
        match paragraph {
            None => Ok(found.gather()),
            Some(number) => found
                .nth(usize::try_from(number.get() - 1).unwrap_or(usize::MAX))
                .map(|idx| vec![idx])
                .ok_or_else(|| {
                    edit_err!(NotFound, "The shape {} has no paragraph {}", shape, number)
                }),
        }
    }
}

pub(super) fn block(page: PageNo, idx: usize) -> EditResult<Part> {
    let block = idx
        .checked_add(1)
        .and_then(|number| u32::try_from(number).ok())
        .and_then(BlockNo::new)
        .ok_or_else(|| edit_err!(Parse, "The slide has too many paragraphs"))?;
    Ok(Part::Block { page, block })
}

pub(super) fn bindings(tree: &Tree, node: usize) -> Vec<(&str, &str)> {
    let mut bindings = Vec::new();
    for el in tree.ancestors(node).filter_map(|idx| tree.el(idx)) {
        bindings.extend(
            el.ns_decls
                .iter()
                .rev()
                .map(|(prefix, uri)| (prefix.as_deref().unwrap_or_default(), uri.as_ref())),
        );
    }
    bindings.reverse();
    bindings
}

fn paragraph_text(tree: &Tree, node: usize) -> EditResult<String> {
    extract_run_text_with_namespaces(
        &tree.bytes,
        tree.outer(node),
        Dialect::Drawing,
        &bindings(tree, node),
    )
    .map(|text| text.text().to_owned())
    .map_err(|error| edit_err!(Parse, "A paragraph is not valid: {}", error))
}

use crate::texts::list_has;

/// `mc:Fallback` holds a second form of the content of `mc:Choice` for a
/// reader that does not support the choice, so the edit skips its elements.
fn visible(tree: &Tree) -> Vec<usize> {
    let mut found = Vec::new();
    let mut idx = 0;
    while tree.node(idx).is_some() {
        if tree.is(idx, Vocab::Compatibility, "Fallback") {
            idx = tree.descendants(idx).end;
            continue;
        }
        found.push(idx);
        idx += 1;
    }
    found
}

fn is_shape(tree: &Tree, idx: usize) -> bool {
    tree.vocab(idx) == Vocab::Presentation && list_has("sp|graphicFrame|cxnSp|pic", tree.local(idx))
}

#[cold]
#[inline(never)]
fn paragraphs(tree: &Tree, holder: Holder) -> Vec<Para> {
    visible(tree)
        .into_iter()
        .filter(|&idx| {
            tree.is(idx, Vocab::Drawing, "p")
                && tree
                    .node(idx)
                    .and_then(|node| node.parent)
                    .is_some_and(|parent| tree.local(parent) == "txBody")
        })
        .map(|idx| Para {
            holder,
            node: idx,
            range: tree.outer(idx),
            shape: tree
                .ancestors(idx)
                .find(|&at| is_shape(tree, at))
                .and_then(|shape| shape_id(tree, shape)),
        })
        .gather()
}

fn shape_id(tree: &Tree, shape: usize) -> Option<u32> {
    let properties = tree.children(shape).find(|&child| {
        let local = tree.local(child);
        tree.vocab(child) == Vocab::Presentation && local.starts_with("nv") && local.ends_with("Pr")
    })?;
    let common = tree.child(properties, Vocab::Presentation, "cNvPr")?;
    weavon_data::parse_u32(tree.attr(common, "id")?)
}

fn shape_ids(tree: &Tree) -> Vec<u32> {
    visible(tree)
        .into_iter()
        .filter(|&idx| is_shape(tree, idx))
        .filter_map(|idx| shape_id(tree, idx))
        .gather()
}
