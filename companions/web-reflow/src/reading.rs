use super::{Error, Result};
use weavon_pdf_decompile::{
    Block, Fuel, Kind, RecoveredDoc,
    cos::{Objects, Value},
};

/// Check the sizes. `true` says that a font has the math extension encoding.
pub fn preflight(input: &[u8]) -> Result<bool> {
    let f = &mut Fuel::new(96 << 20, 200_000_000, 96);
    let (objects, _) = Objects::parse(input, f).map_err(super::recover::problem)?;
    let mut forms = std::collections::BTreeSet::new();
    for value in objects.values() {
        check_forms(&objects, value, &mut forms, f)?;
    }
    let mut pages = 0;
    for page in objects.values().filter(|v| v.is("Type", "Page")) {
        pages += 1;
        if pages > 1024 {
            return Err(Error::Size);
        }
        let Some(reference) = page.get("Contents") else {
            continue;
        };
        let streams = match objects
            .resolve(reference)
            .map_err(super::recover::problem)?
        {
            Value::Array(a) => a.as_slice(),
            _ => std::slice::from_ref(reference),
        };
        let mut page_bytes = 0usize;
        for stream in streams {
            let size = stream_size(&objects, stream, f)?;
            page_bytes = page_bytes.checked_add(size).ok_or(Error::Size)?;
            if page_bytes > 16 << 20 {
                return Err(Error::Size);
            }
        }
    }
    Ok(objects
        .values()
        .any(|v| v.is("Type", "Font") && super::glyphs::extends(v)))
}

fn stream_size(objects: &Objects<'_>, stream: &Value, f: &mut Fuel) -> Result<usize> {
    let raw = objects
        .object(stream)
        .map_err(super::recover::problem)?
        .stream
        .ok_or(Error::Data)?;
    let size = if objects
        .get(stream, "Filter")
        .map_err(super::recover::problem)?
        .is_some()
    {
        let mut budget = Fuel::new(16 << 20, f.steps_left(), 96);
        let decoded = objects
            .stream(stream, &mut budget)
            .map_err(super::recover::problem)?;
        f.step(f.steps_left() - budget.steps_left())
            .map_err(|_| Error::Budget)?;
        decoded.len()
    } else {
        raw.len()
    };
    Ok(size)
}

fn check_forms(
    objects: &Objects<'_>,
    value: &Value,
    seen: &mut std::collections::BTreeSet<(u32, u32)>,
    f: &mut Fuel,
) -> Result<()> {
    f.step(1).map_err(|_| Error::Budget)?;
    match value {
        Value::Dict(fields) => {
            for v in fields.values() {
                check_forms(objects, v, seen, f)?
            }
        }
        Value::Array(items) => {
            for v in items {
                check_forms(objects, v, seen, f)?
            }
        }
        Value::Ref(id, g)
            if !seen.contains(&(*id, *g))
                && objects
                    .resolve(value)
                    .is_ok_and(|v| v.is("Subtype", "Form")) =>
        {
            f.reserve(64).map_err(|_| Error::Budget)?;
            seen.insert((*id, *g));
            if stream_size(objects, value, f)? > 16 << 20 {
                return Err(Error::Size);
            }
        }
        _ => {}
    }
    Ok(())
}

/// The paragraphs that fill the left and the right half of a page.
fn halves(blocks: &[Block], width: i32) -> [usize; 2] {
    let mut count = [0; 2];
    for b in blocks {
        if matches!(b.kind, Kind::Paragraph) && b.bounds.w > width / 3 && !spans(b, width) {
            count[usize::from(b.bounds.x >= width / 2)] += 1;
        }
    }
    count
}
fn spans(b: &Block, width: i32) -> bool {
    b.bounds.x < width / 2 && b.bounds.right() > width / 2
}

/// Read two columns one after the other. `true` says that a page has them. One
/// page with a clear pair of columns is evidence for the other pages.
pub fn columns(doc: &mut RecoveredDoc) -> bool {
    let pages = &doc.pages;
    let mut parts = doc
        .blocks
        .chunk_by_mut(|a, b| a.page == b.page)
        .map(|blocks| {
            let width = pages[blocks[0].page].0;
            let count = halves(blocks, width).into_iter().min().unwrap_or(0);
            (blocks, width, count)
        })
        .collect::<Vec<_>>();
    let clear = parts.iter().any(|p| p.2 >= 4);
    for (blocks, width, count) in &mut parts {
        let width = *width;
        if !clear || *count == 0 {
            continue;
        }
        let tall = |b: &Block| b.bounds.h > width / 2;
        blocks.sort_by_key(|b| tall(b) && b.bounds.w < width / 16);
        for band in blocks.split_mut(|b| spans(b, width) || tall(b)) {
            band.sort_by_key(|b| b.bounds.x >= width / 2);
            for b in band {
                b.column = 1 + usize::from(b.bounds.x >= width / 2)
            }
        }
    }
    clear
}
