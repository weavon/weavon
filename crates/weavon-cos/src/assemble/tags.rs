use std::io::Write;

use super::structure::{self, Lead};
use super::{NewPage, write_pages};
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::CosLimits;
use crate::object::{Dict, Indirect, ObjRef, Object};
use crate::output::{Layout, Trailer};
use crate::overlay::Overlay;
use crate::page_edit::{content_refs, join_content};
use crate::pages::{Page, PageTree};
use crate::rewrite::{Copier, Destinations, Source, Unreadable};

/// The files that gave their pages to the PDF of [`merge_tags`].
pub struct TagSources<'a, 's> {
    /// The files whose pages are the first pages of the PDF, in order.
    pub before: &'a [CosDoc<'s>],
    /// The files whose pages are the last pages of the PDF, in order.
    pub after: &'a [CosDoc<'s>],
    /// The name in `/Resources /XObject` of the form that holds the content
    /// of a page when the PDF draws more content over it.
    pub form_name: &'a str,
    /// The new XMP packet of the PDF. With `None`, the PDF keeps its packet.
    pub metadata: Option<&'a [u8]>,
}

/// Writes `pdf` to `out` with the structure tags of the files whose pages
/// it has.
///
/// `pdf` has copies of the pages of `sources` before and after its own
/// pages, without their tags. Each copy keeps the marked content, the
/// resources and the annotations of its page. The new file has one
/// structure tree with the tags of each source around the tags of `pdf`, so
/// its reading order is the page order. `/MarkInfo` has `/Marked true` only
/// when each source is a tagged file. The structure tree of `pdf` must
/// cover its own pages. The rest of `pdf` stays the same.
///
/// # Errors
///
/// [`CosError::Malformed`] when `pdf` has fewer pages than its sources or
/// when a structure tree is not valid, and the other errors of
/// [`merge_documents`](crate::merge_documents).
pub fn merge_tags<'s>(
    pdf: &CosDoc<'s>,
    sources: &TagSources<'_, 's>,
    limits: &CosLimits,
    out: &mut dyn Write,
) -> Result<()> {
    let tree = pdf.page_tree(limits)?;
    let mut copier = Copier::new(limits, Unreadable::Error, Destinations::Rewrite);
    let catalog = copier.reserve()?;
    let pages_root = copier.reserve()?;
    let main = Source::plain(sources.before.len(), pdf);
    copier.lend_from(main);
    let mut pages: Vec<NewPage<'_, '_, '_>> = Vec::with_capacity(tree.pages.len());
    for page in &tree.pages {
        let to = copier.reserve()?;
        copier.map_page(main, page.r, Some(to));
        pages.push((main, page, to));
    }
    let trees = |docs: &[CosDoc<'s>]| {
        let read = |doc: &CosDoc<'s>| doc.page_tree(limits);
        docs.iter().map(read).collect::<Result<Vec<PageTree>>>()
    };
    let (before, after) = (trees(sources.before)?, trees(sources.after)?);
    let count = |trees: &[PageTree]| trees.iter().map(|tree| tree.pages.len()).sum::<usize>();
    let last = pages
        .len()
        .checked_sub(count(&after))
        .filter(|&last| last >= count(&before))
        .ok_or_else(|| CosError::malformed(0, "the PDF has fewer pages than its sources"))?;
    let mut order = Vec::with_capacity(before.len() + 1 + after.len());
    let mut at = 0;
    for (doc, tree) in sources.before.iter().zip(&before) {
        let source = Source::plain(order.len(), doc);
        at = adopt(&mut copier, source, tree, &pages, at, sources.form_name)?;
        order.push(source);
    }
    order.push(main);
    at = last;
    for (doc, tree) in sources.after.iter().zip(&after) {
        let source = Source::plain(order.len(), doc);
        at = adopt(&mut copier, source, tree, &pages, at, sources.form_name)?;
        order.push(source);
    }
    for source in &order {
        if let Some(root) = source.doc.root() {
            copier.redirect(*source, root, Object::Ref(catalog));
        }
    }

    let mut dict = Dict::new();
    dict.insert("Pages", Object::Ref(pages_root));
    if let Some(metadata) = sources.metadata {
        dict.insert("Metadata", copier.add_metadata(main, metadata.to_vec())?);
    }
    structure::assemble(
        &mut copier,
        &order,
        Lead::Main(main.index),
        &mut dict,
        limits,
    )?;
    write_pages(&mut copier, &pages, pages_root)?;
    for (key, value) in pdf.catalog()?.iter() {
        let merged = [&b"MarkInfo"[..], b"StructTreeRoot"].contains(&key.as_bytes());
        if !merged && dict.get(key.as_bytes()).is_none() {
            dict.insert(key.clone(), copier.remap(main, value)?);
        }
    }
    copier.put(catalog, &Object::Dict(dict))?;
    let trailer = Trailer {
        root: catalog,
        info: copier.copy_info(main, pdf.trailer().get(b"Info"))?,
        first_id: pdf.id().map(|(first, _)| first.clone()),
    };
    copier.write(pdf.version(), &trailer, Layout::Plain, out)?;
    Ok(())
}

/// Pairs each object of the pages of `source` with its copy in the pages
/// from `at`. Returns the index of the page after the copies.
fn adopt<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    tree: &PageTree,
    pages: &[NewPage<'_, 'a, 's>],
    at: usize,
    form_name: &str,
) -> Result<usize> {
    let copies = || tree.pages.iter().zip(pages.iter().skip(at));
    for (page, &(_, _, to)) in copies() {
        copier.map_page(source, page.r, Some(to));
    }
    let is_tagged = source.doc.catalog()?.get(b"StructTreeRoot").is_some();
    for (page, &(main, copy, _)) in copies().filter(|_| is_tagged) {
        let form = content_form((source.doc, page), (main.doc, copy), form_name)?;
        copier.stand_in(source, page.r, form.unwrap_or(copy.r));
        let holder = match form {
            Some(form) => read(main.doc, form)?,
            None => Some(Object::Dict(copy.materialized())),
        };
        let resources = holder
            .as_ref()
            .and_then(Object::as_dict)
            .and_then(|holder| holder.get(b"Resources"));
        pair(copier, source, main, page.get(b"Resources"), resources)?;
        let (annots, copies) = (page.dict.get(b"Annots"), copy.dict.get(b"Annots"));
        pair(copier, source, main, annots, copies)?;
    }
    Ok(at + tree.pages.len())
}

/// Returns the form of `copy` that holds the content of `page`. A source can
/// already have a form with this name. Then equal page content means that
/// the copy got no new form.
fn content_form(
    page: (&CosDoc<'_>, &Page),
    copy: (&CosDoc<'_>, &Page),
    name: &str,
) -> Result<Option<ObjRef>> {
    let form = |(doc, page): (&CosDoc<'_>, &Page)| -> Result<Option<ObjRef>> {
        let overlay = Overlay::new(doc);
        let resources = overlay.dict(page.get(b"Resources"))?.unwrap_or_default();
        let forms = overlay.dict(resources.get(b"XObject"))?;
        Ok(forms.and_then(|forms| forms.get_ref(name.as_bytes())))
    };
    let content = |(doc, page): (&CosDoc<'_>, &Page)| -> Result<Vec<u8>> {
        let overlay = Overlay::new(doc);
        let mut data = Vec::new();
        for r in content_refs(&overlay, page.dict.get(b"Contents"))? {
            if let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))? {
                join_content(&mut data, &overlay.decode(&stream)?, overlay.limits())?;
            }
        }
        Ok(data.trim_ascii_end().to_vec())
    };
    let Some(found) = form(copy)? else {
        return Ok(None);
    };
    let is_own = form(page)?.is_some() && content(page)? == content(copy)?;
    Ok((!is_own).then_some(found))
}

/// Makes each reference in `copy` the stand-in of the reference at the same
/// place in `value`. One of the two can be a reference to a value that the
/// other holds.
fn pair<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    main: Source<'a, 's>,
    value: Option<&Object>,
    copy: Option<&Object>,
) -> Result<()> {
    let resolved = |doc: &CosDoc<'_>, one: &Object, other: &Object| match (one, other) {
        (Object::Ref(r), Object::Array(_) | Object::Dict(_)) => read(doc, *r),
        _ => Ok(Some(one.clone())),
    };
    let (Some(value), Some(copy)) = (value, copy) else {
        return Ok(());
    };
    let value_and_copy = resolved(source.doc, value, copy)?.zip(resolved(main.doc, copy, value)?);
    let mut stack = Vec::from_iter(value_and_copy);
    while let Some(next) = stack.pop() {
        copier.check()?;
        let next = match next {
            (Object::Ref(from), Object::Ref(to)) => {
                if copier.has_page(source, from) || !copier.stand_in(source, from, to) {
                    continue;
                }
                match (read(source.doc, from)?, read(main.doc, to)?) {
                    (Some(value), Some(copy)) => (value, copy),
                    _ => continue,
                }
            }
            other => other,
        };
        match next {
            (Object::Array(items), Object::Array(copies)) => {
                stack.extend(items.into_iter().zip(copies));
            }
            (Object::Dict(dict), Object::Dict(copies)) => {
                for (key, value) in dict.iter() {
                    if let Some(copy) = copies.get(key.as_bytes()) {
                        stack.push((value.clone(), copy.clone()));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn read(doc: &CosDoc<'_>, r: ObjRef) -> Result<Option<Object>> {
    Ok(skip_damage(doc.get_object(r))?.map(|found| match found {
        Indirect::Object(object) => object,
        Indirect::Stream(stream) => Object::Dict(stream.dict),
    }))
}
