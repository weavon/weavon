use std::io::Write;

use super::structure::{self, Lead};
use super::{NewPage, write_pages};
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::CosLimits;
use crate::object::{Dict, Indirect, ObjRef, Object};
use crate::output::{Layout, Trailer};
use crate::overlay::{Overlay, Stream};
use crate::page_edit::{content_refs, join_content};
use crate::pages::{Page, PageTree};
use crate::rewrite::{Copier, Destinations, Source, Unreadable};

/// The files that gave their pages to the PDF of [`merge_tags`].
pub struct TagSources<'a, 's> {
    /// The files whose pages are the first pages of the PDF, in order.
    pub before: &'a [CosDoc<'s>],
    /// The files whose pages are the last pages of the PDF, in order.
    pub after: &'a [CosDoc<'s>],
    /// The name of the form XObject that holds the content of a page with
    /// more content over it. It is a name in `/Resources /XObject`.
    pub form_name: &'a str,
    /// A new XMP packet for the PDF.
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
        let r = copier.reserve()?;
        let mut head = Dict::new();
        head.insert("Type", Object::Name("Metadata".into()));
        head.insert("Subtype", Object::Name("XML".into()));
        copier.put_stream(main, r, Stream::owned(head, metadata.to_vec()))?;
        dict.insert("Metadata", Object::Ref(r));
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

/// Gives each object of the pages of `source` its copy in the PDF, whose
/// pages from `at` are the copies. Returns the index of the page after them.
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
        copier.stand_in(source, page.r, main, form.unwrap_or(copy.r));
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

/// Returns the form that holds the content of `page` in `copy`. When the
/// page has a form with the same name of its own, the content tells whether
/// the copy has one more.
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

/// Walks a value of `source` and its copy in `main` together. Each
/// reference of the value gets the reference of the copy as its stand-in.
fn pair<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    main: Source<'a, 's>,
    value: Option<&Object>,
    copy: Option<&Object>,
) -> Result<()> {
    let mut stack: Vec<(Object, Object)> = value.cloned().into_iter().zip(copy.cloned()).collect();
    while let Some(next) = stack.pop() {
        copier.check()?;
        let next = match next {
            (Object::Ref(from), Object::Ref(to)) => {
                if copier.has_page(source, from) || !copier.stand_in(source, from, main, to) {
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

/// Returns an object, or the dictionary of a stream.
fn read(doc: &CosDoc<'_>, r: ObjRef) -> Result<Option<Object>> {
    Ok(skip_damage(doc.get_object(r))?.map(|found| match found {
        Indirect::Object(object) => object,
        Indirect::Stream(stream) => Object::Dict(stream.dict),
    }))
}
