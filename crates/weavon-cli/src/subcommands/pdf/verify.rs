use crate::Result;
use crate::lists::CollectVec as _;
use weavon::byte_source::SliceSource;
use weavon_cos::{CosDoc, Indirect, Object, Page, PageRange, Rect, StreamRef};

use super::edit::{Edit, failed, invalid};
use super::{forms, redact};

#[cold]
#[inline(never)]
pub(super) fn verify(
    op: &Edit<'_>,
    docs: &[CosDoc<'_>],
    output: &CosDoc<'_>,
    sources: &[SliceSource<Vec<u8>>],
    saved: &[u8],
    added_revisions: usize,
) -> Result<()> {
    let pages = output.pages().map_err(failed)?;
    let doc = &docs[0];
    if pages.is_empty() {
        return Err(invalid("it has no pages"));
    }
    match op {
        Edit::Extract(_) | Edit::Merge | Edit::Repair => {
            return copied(op, docs, output, &pages, sources, saved);
        }
        Edit::Optimize => return optimized(doc, output, &sources[0].0, saved),
        Edit::Redact(targets) => {
            if pages.len() != doc.pages().map_err(failed)?.len() {
                return Err(invalid(cold!("the number of pages is not correct")));
            }
            if let Some(lines) = redact::findings(&SliceSource(saved), targets).map_err(failed)? {
                return Err(failed(say!(
                    "The redacted PDF did not pass verification. Nothing was written.\n{}",
                    lines
                )));
            }
            return Ok(());
        }
        _ => {}
    }
    let before = doc.pages().map_err(failed)?;
    let count = before.len();
    if pages.len() != count {
        return Err(invalid(cold!("the number of pages is not correct")));
    }
    let rewritten = matches!(op, Edit::Fill { flatten: true, .. });
    if !rewritten
        && (!saved.starts_with(&sources[0].0)
            || output.revisions().len() != doc.revisions().len() + added_revisions)
    {
        return Err(invalid(cold!(
            "it is not the input with the added revisions"
        )));
    }
    match op {
        Edit::Rotate(range, rotation) => {
            for i in range.resolve(count).map_err(failed)? {
                if pages[i].dict.get_int(b"Rotate") != Some(rotation.degrees()) {
                    return Err(invalid(cold!("a page does not have the new rotation")));
                }
            }
        }
        Edit::Crop(range, rect) => {
            for i in range.resolve(count).map_err(failed)? {
                let wanted = rect
                    .intersect(box_of(doc, &before[i], b"MediaBox")?)
                    .ok_or_else(|| invalid(cold!("the crop box is outside a page")))?;
                let found = box_of(output, &pages[i], b"CropBox")?;
                if wanted
                    .coords()
                    .iter()
                    .zip(found.coords())
                    .any(|(a, b)| (a - b).abs() > 0.000051)
                {
                    return Err(invalid(cold!("a page does not have the new crop box")));
                }
            }
        }
        Edit::Info(key, text) => {
            let wrong = || {
                invalid(cold!(
                    "the document information does not have the new value"
                ))
            };
            let info = output
                .get_object(output.info().ok_or_else(wrong)?)
                .map_err(failed)?;
            let value = info
                .dict()
                .and_then(|d| d.get(key.name().as_bytes()))
                .and_then(Object::as_string)
                .ok_or_else(wrong)?;
            if value.to_text() != *text {
                return Err(wrong());
            }
        }
        Edit::Reorder(_) => copied(op, docs, output, &pages, sources, saved)?,
        Edit::Fill { values, flatten } => forms::confirm(doc, output, values, *flatten)?,
        Edit::Stamp(range, _) => stamped(doc, output, range, &sources[0].0, saved)?,
        _ => {}
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn copied(
    op: &Edit<'_>,
    docs: &[CosDoc<'_>],
    output: &CosDoc<'_>,
    pages: &[Page],
    sources: &[SliceSource<Vec<u8>>],
    saved: &[u8],
) -> Result<()> {
    let mut written = pages.iter();
    for (doc, source) in docs.iter().zip(sources) {
        let input = doc.pages().map_err(failed)?;
        let order = match op {
            Edit::Extract(range) | Edit::Reorder(range) => {
                range.resolve(input.len()).map_err(failed)?
            }
            _ => (0..input.len()).collect_vec(),
        };
        for i in order {
            let page = written
                .next()
                .ok_or_else(|| invalid(cold!("the number of pages is not correct")))?;
            if streams(doc, &input[i], &source.0)? != streams(output, page, saved)? {
                return Err(invalid(cold!("the contents of a page changed")));
            }
        }
    }
    if written.next().is_some() {
        return Err(invalid(cold!("the number of pages is not correct")));
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn stamped(
    doc: &CosDoc<'_>,
    output: &CosDoc<'_>,
    range: &PageRange,
    source: &[u8],
    saved: &[u8],
) -> Result<()> {
    let before = doc.pages().map_err(failed)?;
    let after = output.pages().map_err(failed)?;
    let selected = range.resolve(before.len()).map_err(failed)?;
    for (i, (old, new)) in before.iter().zip(&after).enumerate() {
        let old = streams(doc, old, source)?;
        let new = streams(output, new, saved)?;
        let kept = if selected.contains(&i) {
            new.len() > old.len() && (old.is_empty() || new.windows(old.len()).any(|w| w == old))
        } else {
            new == old
        };
        if !kept {
            return Err(invalid(cold!("the contents of a page changed")));
        }
    }
    let tree = |doc: &CosDoc<'_>| -> Result<Option<Object>> {
        let catalog = doc
            .get_object(
                doc.root()
                    .ok_or_else(|| invalid(cold!("it has no document catalog")))?,
            )
            .map_err(failed)?;
        Ok(catalog
            .dict()
            .and_then(|dict| dict.get(b"StructTreeRoot"))
            .cloned())
    };
    if tree(doc)? != tree(output)? {
        return Err(invalid(cold!("the structure tree changed")));
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn optimized(doc: &CosDoc<'_>, output: &CosDoc<'_>, source: &[u8], saved: &[u8]) -> Result<()> {
    let before = doc.pages().map_err(failed)?;
    let after = output.pages().map_err(failed)?;
    if before.len() != after.len() {
        return Err(invalid(cold!("the number of pages is not correct")));
    }
    for (old, new) in before.iter().zip(&after) {
        let old = contents(doc, old)?;
        let new = contents(output, new)?;
        if old.len() != new.len() {
            return Err(invalid(cold!("the contents of a page changed")));
        }
        for (a, b) in old.iter().zip(&new) {
            if raw(source, a)? != raw(saved, b)?
                && doc.decode_stream(a).map_err(failed)?
                    != output.decode_stream(b).map_err(failed)?
            {
                return Err(invalid(cold!("the contents of a page changed")));
            }
        }
    }
    Ok(())
}

fn streams<'a>(doc: &CosDoc<'_>, page: &Page, bytes: &'a [u8]) -> Result<Vec<&'a [u8]>> {
    contents(doc, page)?
        .iter()
        .map(|stream| raw(bytes, stream))
        .collect()
}

fn raw<'a>(bytes: &'a [u8], stream: &StreamRef) -> Result<&'a [u8]> {
    let start = usize::try_from(stream.data_offset).map_err(failed)?;
    let len = usize::try_from(stream.data_len).map_err(failed)?;
    bytes
        .get(start..start.saturating_add(len))
        .ok_or_else(|| invalid(cold!("a page has contents outside the file")))
}

#[cold]
#[inline(never)]
fn contents(doc: &CosDoc<'_>, page: &Page) -> Result<Vec<StreamRef>> {
    let wrong = || invalid(cold!("a page has a /Contents entry that is not a stream"));
    let Some(contents) = page.get(b"Contents") else {
        return Ok(Vec::new());
    };
    match doc.resolve(contents).map_err(failed)? {
        Indirect::Stream(stream) => Ok(vec![stream]),
        Indirect::Object(Object::Null) => Ok(Vec::new()),
        Indirect::Object(Object::Array(items)) => {
            let mut streams = Vec::new();
            for item in items {
                let Indirect::Stream(stream) = doc.resolve(&item).map_err(failed)? else {
                    return Err(wrong());
                };
                streams.push(stream);
            }
            Ok(streams)
        }
        _ => Err(wrong()),
    }
}

fn box_of(doc: &CosDoc<'_>, page: &Page, key: &[u8]) -> Result<Rect> {
    let wrong = || invalid(cold!("a page has no valid page box"));
    weavon_cos::rect_of(doc, page.get(key).ok_or_else(wrong)?)
        .map_err(failed)?
        .ok_or_else(wrong)
}
