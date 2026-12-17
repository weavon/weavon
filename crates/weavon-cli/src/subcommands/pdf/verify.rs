use weavon::{Result, byte_source::SliceSource};
use weavon_cos::{CosDoc, Indirect, Object, Page, Rect};

use super::edit::{Edit, invalid, pdf};

pub(super) fn verify(
    op: &Edit<'_>,
    docs: &[CosDoc<'_>],
    output: &CosDoc<'_>,
    sources: &[SliceSource<Vec<u8>>],
    saved: &[u8],
) -> Result<()> {
    let pages = output.pages().map_err(pdf)?;
    let doc = &docs[0];
    if pages.is_empty() {
        return Err(invalid());
    }
    if matches!(
        op,
        Edit::Extract(_) | Edit::Reorder(_) | Edit::Merge | Edit::Repair
    ) {
        let mut written = pages.iter();
        for (doc, source) in docs.iter().zip(sources) {
            let input = doc.pages().map_err(pdf)?;
            let order = match op {
                Edit::Extract(range) | Edit::Reorder(range) => {
                    range.resolve(input.len()).map_err(pdf)?
                }
                _ => (0..input.len()).collect(),
            };
            for i in order {
                let page = written.next().ok_or_else(invalid)?;
                if streams(doc, &input[i], &source.0)? != streams(output, page, saved)? {
                    return Err(invalid());
                }
            }
        }
        return if written.next().is_none() {
            Ok(())
        } else {
            Err(invalid())
        };
    }
    let before = doc.pages().map_err(pdf)?;
    let count = before.len();
    if pages.len() != count
        || !saved.starts_with(&sources[0].0)
        || output.revisions().len() != doc.revisions().len() + 1
    {
        return Err(invalid());
    }
    match op {
        Edit::Rotate(range, rotation) => {
            for i in range.resolve(count).map_err(pdf)? {
                if pages[i].dict.get_int(b"Rotate") != Some(rotation.degrees()) {
                    return Err(invalid());
                }
            }
        }
        Edit::Crop(range, rect) => {
            for i in range.resolve(count).map_err(pdf)? {
                let wanted = rect
                    .intersect(box_of(doc, &before[i], b"MediaBox")?)
                    .ok_or_else(invalid)?;
                let found = box_of(output, &pages[i], b"CropBox")?;
                if wanted
                    .coords()
                    .iter()
                    .zip(found.coords())
                    .any(|(a, b)| (a - b).abs() > 0.000051)
                {
                    return Err(invalid());
                }
            }
        }
        Edit::Info(key, text) => {
            let info = output
                .get_object(output.info().ok_or_else(invalid)?)
                .map_err(pdf)?;
            let value = info
                .dict()
                .and_then(|d| d.get(key.name().as_bytes()))
                .and_then(Object::as_string)
                .ok_or_else(invalid)?;
            if value.to_text() != *text {
                return Err(invalid());
            }
        }
        _ => {}
    }
    Ok(())
}

fn streams<'a>(doc: &CosDoc<'_>, page: &Page, bytes: &'a [u8]) -> Result<Vec<&'a [u8]>> {
    let Some(contents) = page.get(b"Contents") else {
        return Ok(Vec::new());
    };
    let data = |stream: weavon_cos::StreamRef| {
        let start = usize::try_from(stream.data_offset).map_err(pdf)?;
        let len = usize::try_from(stream.data_len).map_err(pdf)?;
        bytes
            .get(start..start.saturating_add(len))
            .ok_or_else(invalid)
    };
    match doc.resolve(contents).map_err(pdf)? {
        Indirect::Stream(stream) => Ok(vec![data(stream)?]),
        Indirect::Object(Object::Null) => Ok(Vec::new()),
        Indirect::Object(Object::Array(items)) => {
            let mut streams = Vec::new();
            for item in items {
                let Indirect::Stream(stream) = doc.resolve(&item).map_err(pdf)? else {
                    return Err(invalid());
                };
                streams.push(data(stream)?);
            }
            Ok(streams)
        }
        _ => Err(invalid()),
    }
}

fn box_of(doc: &CosDoc<'_>, page: &Page, key: &[u8]) -> Result<Rect> {
    weavon_cos::rect_of(doc, page.get(key).ok_or_else(invalid)?)
        .map_err(pdf)?
        .ok_or_else(invalid)
}
