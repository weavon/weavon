use std::collections::BTreeSet;
use std::io::Write;

use crate::doc::{CosDoc, resolved};
use crate::error::{CosError, Result};
use crate::form::acro_form;
use crate::layers::optional_content;
use crate::limits::CosLimits;
use crate::object::{Dict, Indirect, Name, ObjRef, Object};
use crate::page_range::{PageRange, PageRangeError};
use crate::pages::{Page, PageTree};
use crate::rewrite::{Copier, Links, Source, Trailer, Unreadable};
use crate::xref::Version;

/// Writes to `out` a new file with the pages of `pages` in the order of
/// the list. Use it to split a file, to change the order of its pages, or
/// to delete pages.
///
/// The new file holds only the objects that the selected pages reach, and
/// the document information dictionary. Each page keeps the `/Resources`,
/// `/MediaBox`, `/CropBox` and `/Rotate` that it inherits. A reference to
/// a page that the list does not select becomes `null`. The destination of
/// each link, `GoTo` action and outline item becomes an explicit
/// destination to the new page. A link or an outline item loses its
/// `/Dest`, or its `GoTo` action in `/A`, when the list does not select
/// the page or the destination is not valid (ISO 32000-1, 12.3.2). An
/// annotation that only pages outside the list have is left out, also from
/// the `/Kids` of its form field. The `/AcroForm` of the new file lists the
/// top-level fields that the selected pages reach, and its `/OCProperties`
/// lists the layers that they reach. Each layer keeps the state that the
/// default configuration of the source gives it, so a layer that is off by
/// default stays off. Each stream keeps its bytes, and its `/Length` is
/// their count.
///
/// # Errors
///
/// [`CosError::Pages`] when `pages` does not fit the document,
/// [`CosError::Limit`] when the new file passes
/// [`CosLimits::max_objects`] or [`CosLimits::max_output_len`] (then no
/// byte is written), and the errors of [`CosDoc::pages`] and of the
/// source.
pub fn extract_pages(doc: &CosDoc<'_>, pages: &PageRange, out: &mut dyn Write) -> Result<()> {
    let tree = doc.page_tree(doc.limits())?;
    let picked = pages.resolve(tree.pages.len())?;
    let part = Part { doc, tree, picked };
    assemble(&[part], doc.limits(), Outlines::Drop, out)
}

/// Writes to `out` a new file with the pages of each file of `docs`, in
/// order.
///
/// The objects of each source get new numbers, so two sources can use the
/// same object numbers. The top-level outline items of the sources follow
/// one another in the outline of the new file, and so do the form fields
/// in its `/AcroForm` and the layers in its `/OCProperties`. The document
/// information
/// dictionary is that of the first source. `limits` applies to the new
/// file and to the sum of the work for all sources, and the limits of each
/// source apply to its reads.
///
/// # Errors
///
/// [`CosError::Pages`] when the sources have no page,
/// [`CosError::Cycle`] when the top-level outline items form a loop, and
/// the errors of [`extract_pages`].
pub fn merge_documents(
    docs: &[&CosDoc<'_>],
    limits: &CosLimits,
    out: &mut dyn Write,
) -> Result<()> {
    let mut parts = Vec::with_capacity(docs.len());
    for &doc in docs {
        limits.check()?;
        let tree = doc.page_tree(limits)?;
        let picked = (0..tree.pages.len()).collect();
        parts.push(Part { doc, tree, picked });
    }
    assemble(&parts, limits, Outlines::Merge, out)
}

/// Writes to `out` a new file with the catalog of `doc`, its document
/// information dictionary and each object that they reach.
///
/// Open a damaged file with a repair scan (see [`CosDoc::open`]) and write
/// it again with this function. The new file has one cross-reference
/// table with an entry for each object, a `/Size` that counts them, and
/// the exact `/Length` of each stream, so a reader needs no repair scan.
/// An object that cannot be read becomes `null`.
///
/// # Errors
///
/// [`CosError::Limit`] when the new file passes
/// [`CosLimits::max_objects`] or [`CosLimits::max_output_len`], and the
/// errors of the source.
pub fn repair_document(doc: &CosDoc<'_>, out: &mut dyn Write) -> Result<()> {
    let source = Source { index: 0, doc };
    let mut copier = Copier::new(doc.limits(), Unreadable::Null, Links::Keep);
    let root = doc
        .root()
        .ok_or_else(|| CosError::malformed(0, "the trailer names no catalog dictionary"))?;
    let root = copier.enqueue(source, root)?;
    let info = copier.copy_info(source)?;
    copier.drain()?;
    let first_id = doc.id().map(|(first, _)| first.clone());
    let trailer = Trailer {
        root,
        info,
        first_id,
    };
    copier.write(doc.version(), &trailer, out)
}

struct Part<'a, 's> {
    doc: &'a CosDoc<'s>,
    tree: PageTree,
    picked: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outlines {
    Drop,
    Merge,
}

fn assemble(
    parts: &[Part<'_, '_>],
    limits: &CosLimits,
    outlines: Outlines,
    out: &mut dyn Write,
) -> Result<()> {
    let mut copier = Copier::new(limits, Unreadable::Error, Links::Rewrite);
    let catalog = copier.reserve()?;
    let pages_root = copier.reserve()?;
    let sources: Vec<Source<'_, '_>> = parts
        .iter()
        .enumerate()
        .map(|(index, part)| Source {
            index,
            doc: part.doc,
        })
        .collect();
    let mut kids: Vec<(Source<'_, '_>, &Page, ObjRef)> = Vec::new();
    for (&source, part) in sources.iter().zip(parts) {
        if let Some(root) = part.doc.root() {
            copier.redirect(source, root, Object::Ref(catalog));
        }
        let tree = &part.tree;
        for node in tree.nodes.iter() {
            copier.redirect(source, node.r, Object::Null);
        }
        for page in &tree.pages {
            copier.page(source, page.r, None);
        }
        for page in part.picked.iter().filter_map(|&at| tree.pages.get(at)) {
            let to = copier.reserve()?;
            copier.page(source, page.r, Some(to));
            kids.push((source, page, to));
        }
        drop_omitted_annotations(&mut copier, source, part, limits)?;
    }
    if kids.is_empty() {
        return Err(CosError::Pages(PageRangeError::Empty));
    }
    let outline = match outlines {
        Outlines::Merge => Outline::plan(&mut copier, parts, limits)?,
        Outlines::Drop => None,
    };
    for &(source, page, to) in &kids {
        let mut dict = page.materialized();
        dict.remove(b"Parent");
        let mut dict = copier.remap_dict(source, &dict)?;
        dict.insert("Parent", Object::Ref(pages_root));
        copier.put(to, &Object::Dict(dict))?;
    }
    let outline = outline
        .map(|outline| outline.write(&mut copier))
        .transpose()?;
    let count = kids.len() as i64;
    let kids = kids.into_iter().map(|(_, _, to)| Object::Ref(to)).collect();
    let mut pages_dict = Dict::new();
    pages_dict.insert("Type", Object::Name(Name::from("Pages")));
    pages_dict.insert("Kids", Object::Array(kids));
    pages_dict.insert("Count", Object::Int(count));
    copier.put(pages_root, &Object::Dict(pages_dict))?;
    let info = match sources.first() {
        Some(&source) => copier.copy_info(source)?,
        None => None,
    };
    copier.drain()?;
    let form = acro_form(&mut copier, &sources)?;
    copier.drain()?;
    let layers = optional_content(&copier, &sources, limits)?;
    let mut catalog_dict = Dict::new();
    catalog_dict.insert("Type", Object::Name(Name::from("Catalog")));
    catalog_dict.insert("Pages", Object::Ref(pages_root));
    if let Some(outline) = outline {
        catalog_dict.insert("Outlines", Object::Ref(outline));
    }
    if let Some(form) = form {
        catalog_dict.insert("AcroForm", form);
    }
    if let Some(layers) = layers {
        catalog_dict.insert("OCProperties", layers);
    }
    copier.put(catalog, &Object::Dict(catalog_dict))?;
    let mut version = Version { major: 1, minor: 0 };
    for part in parts {
        version = version.max(version_of(part.doc)?);
    }
    let trailer = Trailer {
        root: catalog,
        info,
        first_id: None,
    };
    copier.write(version, &trailer, out)
}

/// Leaves out each annotation that only the pages that `part` does not
/// pick list in `/Annots`. A widget has no `/P` entry in many files, so the
/// `/Annots` arrays are the record of the page of each annotation (ISO
/// 32000-1, Table 30 and Table 164).
fn drop_omitted_annotations<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    part: &Part<'a, 's>,
    limits: &CosLimits,
) -> Result<()> {
    if part.picked.len() == part.tree.pages.len() {
        return Ok(());
    }
    let picked: BTreeSet<usize> = part.picked.iter().copied().collect();
    let mut kept = BTreeSet::new();
    let mut omitted = BTreeSet::new();
    for (at, page) in part.tree.pages.iter().enumerate() {
        limits.check()?;
        let owners = if picked.contains(&at) {
            &mut kept
        } else {
            &mut omitted
        };
        if let Some(Object::Array(annots)) = resolved(part.doc, page.dict.get(b"Annots"))? {
            owners.extend(annots.iter().filter_map(Object::as_reference));
        }
    }
    for &annot in omitted.difference(&kept) {
        copier.drop_annotation(source, annot);
    }
    Ok(())
}

struct Outline<'a, 's> {
    root: ObjRef,
    items: Vec<Item<'a, 's>>,
}

struct Item<'a, 's> {
    source: Source<'a, 's>,
    dict: Dict,
    to: ObjRef,
}

impl<'a, 's> Outline<'a, 's> {
    fn plan(
        copier: &mut Copier<'a, 's>,
        parts: &[Part<'a, 's>],
        limits: &CosLimits,
    ) -> Result<Option<Self>> {
        let mut found = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let source = Source {
                index,
                doc: part.doc,
            };
            let Some(old_root) = part.doc.catalog()?.get(b"Outlines").cloned() else {
                continue;
            };
            let items = top_level_items(part.doc, &old_root, limits)?;
            found.push((source, old_root, items));
        }
        if found.iter().all(|(_, _, items)| items.is_empty()) {
            return Ok(None);
        }
        let root = copier.reserve()?;
        let mut items = Vec::new();
        for (source, old_root, found_items) in found {
            if let Object::Ref(old_root) = old_root {
                copier.redirect(source, old_root, Object::Ref(root));
            }
            for (from, dict) in found_items {
                let to = copier.reserve()?;
                copier.redirect(source, from, Object::Ref(to));
                items.push(Item { source, dict, to });
            }
        }
        Ok(Some(Outline { root, items }))
    }

    fn write(self, copier: &mut Copier<'a, 's>) -> Result<ObjRef> {
        let mut visible: i64 = 0;
        for (at, item) in self.items.iter().enumerate() {
            let mut dict = item.dict.clone();
            for key in ["Parent", "Prev", "Next"] {
                dict.remove(key.as_bytes());
            }
            let open = item.dict.get_int(b"Count").unwrap_or(0).max(0);
            visible = visible.saturating_add(open).saturating_add(1);
            let mut dict = copier.remap_dict(item.source, &dict)?;
            dict.insert("Parent", Object::Ref(self.root));
            let prev = at.checked_sub(1).and_then(|prev| self.items.get(prev));
            if let Some(prev) = prev {
                dict.insert("Prev", Object::Ref(prev.to));
            }
            let next = at.checked_add(1).and_then(|next| self.items.get(next));
            if let Some(next) = next {
                dict.insert("Next", Object::Ref(next.to));
            }
            copier.put(item.to, &Object::Dict(dict))?;
        }
        let mut root = Dict::new();
        root.insert("Type", Object::Name(Name::from("Outlines")));
        if let (Some(first), Some(last)) = (self.items.first(), self.items.last()) {
            root.insert("First", Object::Ref(first.to));
            root.insert("Last", Object::Ref(last.to));
        }
        root.insert("Count", Object::Int(visible));
        copier.put(self.root, &Object::Dict(root))?;
        Ok(self.root)
    }
}

fn top_level_items(
    doc: &CosDoc<'_>,
    root: &Object,
    limits: &CosLimits,
) -> Result<Vec<(ObjRef, Dict)>> {
    let Indirect::Object(Object::Dict(root)) = doc.resolve(root)? else {
        return Ok(Vec::new());
    };
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    let mut next = root.get_ref(b"First");
    while let Some(r) = next {
        limits.check()?;
        if !seen.insert(r) {
            return Err(CosError::Cycle(r));
        }
        let Indirect::Object(Object::Dict(item)) = doc.get_object(r)? else {
            return Err(CosError::malformed(
                0,
                "an outline item is not a dictionary",
            ));
        };
        next = item.get_ref(b"Next");
        items.push((r, item));
    }
    Ok(items)
}

fn version_of(doc: &CosDoc<'_>) -> Result<Version> {
    let catalog = doc.catalog()?;
    let declared = catalog.get_name(b"Version").and_then(|name| {
        let text = std::str::from_utf8(name.as_bytes()).ok()?;
        let (major, minor) = text.split_once('.')?;
        Some(Version {
            major: major.parse().ok()?,
            minor: minor.parse().ok()?,
        })
    });
    Ok(declared.map_or(doc.version(), |declared| declared.max(doc.version())))
}
