use crate::Result;
use weavon::Diagnostic;
use weavon::ast::SortCold as _;
use weavon_pages::{Color, Page, PageItem, Rect};

use super::{Conversion, Finding, UNSUPPORTED, limit};

fn bounds(page: &Page) -> Result<Rect> {
    let (w, h) = page.boxes.display_size();
    Rect::new(0., 0., w, h).ok_or_else(limit)
}

pub(super) fn whole(page: &Page, diagnostic: Diagnostic, out: &mut Vec<Finding>) -> Result<()> {
    out.push(Finding::new(
        page,
        bounds(page)?,
        weavon::ast::join_text!("#p", page.number.get()),
        diagnostic,
    )?);
    Ok(())
}

#[cold]
#[inline(never)]
pub(super) fn mark(
    page: &Page,
    index: usize,
    rect: Rect,
    code: &str,
    message: &str,
    out: &mut Vec<Finding>,
) -> Result<()> {
    if out.len() >= 100_000 {
        return Err(limit());
    }
    let address = match page.items.get(index).and_then(PageItem::node_id) {
        Some(id) => weavon::ast::join_text!("NodeId ", id),
        None => weavon::ast::join_text!("#p", page.number.get(), "/b", index + 1),
    };
    out.push(Finding::new(
        page,
        rect,
        address,
        Diagnostic::warning(code, message),
    )?);
    Ok(())
}

#[cold]
#[inline(never)]
fn white(color: Color) -> bool {
    matches!(
        color,
        Color::Gray { level: 255 }
            | Color::Rgba {
                r: 255,
                g: 255,
                b: 255,
                ..
            }
            | Color::Cmyk {
                c: 0,
                m: 0,
                y: 0,
                k: 0
            }
    )
}

/// How a page item paints its box. An outline paints only the edge of its
/// box, so an outline on the box of another item is a border.
#[derive(Clone, Copy, PartialEq)]
enum Paint {
    Text,
    Outline,
    Area,
}

#[cold]
#[inline(never)]
fn overlap(a: Rect, a_paint: Paint, b: Rect, b_paint: Paint) -> Option<Rect> {
    let shared = a.intersect(b)?;
    let area = shared.area();
    if area <= 0.15 * a.area().min(b.area()) {
        return None;
    }
    let collides = match (a_paint == Paint::Text, b_paint == Paint::Text) {
        (true, true) => {
            let em = a.height().min(b.height()).min(a.width().max(b.width()));
            a.contains_rect(b)
                || b.contains_rect(a)
                || shared.width().min(shared.height()) > 0.2 * em
        }
        (false, false) => {
            a == b && a_paint == b_paint || !a.contains_rect(b) && !b.contains_rect(a)
        }
        (true, false) => area < a.area() * 0.9,
        (false, true) => area < b.area() * 0.9,
    };
    collides.then_some(shared)
}

#[cold]
#[inline(never)]
pub(super) fn page(page: &Page, substitutes: &[usize], out: &mut Vec<Finding>) -> Result<()> {
    let visible = bounds(page)?;
    let mut regions = Vec::new();
    let mut ink = false;
    for (index, item) in page.items.iter().enumerate() {
        let rect = item.bbox();
        if let PageItem::GlyphRun(run) = item {
            if run.text.trim().is_empty() || !run.render_mode.is_painted() {
                continue;
            }
            if run.font_size < 5. {
                mark(
                    page,
                    index,
                    rect,
                    "W_LAYOUT_TINY_FONT",
                    cold!("The type size is below 5 points."),
                    out,
                )?;
            }
            if substitutes.binary_search(&index).is_ok() {
                mark(
                    page,
                    index,
                    rect,
                    "W_PDF_FONT_UNAVAILABLE",
                    cold!("The font is missing or requires a substitute."),
                    out,
                )?;
            }
        }
        if !visible.contains_rect(rect)
            || matches!(item, PageItem::GlyphRun(run) if run.clipped_out)
        {
            mark(
                page,
                index,
                rect,
                "W_LAYOUT_CLIPPED",
                cold!("The page or a clip path cuts off this item."),
                out,
            )?;
        }
        if matches!(item, PageItem::Image(image) if image.width == 0 || image.height == 0) {
            mark(
                page,
                index,
                rect,
                "W_PDF_IMAGE_FALLBACK",
                cold!("The image is missing or has no size."),
                out,
            )?;
            continue;
        }
        if !item.is_ink()
            || matches!(item, PageItem::Path(path) if path.stroke.is_none() && path.fill.is_some_and(|fill| white(fill.color)))
            || matches!(item, PageItem::GlyphRun(run) if white(run.color))
        {
            continue;
        }
        let Some(rect) = visible.intersect(super::raster::ink_bounds(item)) else {
            continue;
        };
        ink |= rect.area() > 0. || matches!(item,PageItem::Path(path) if path.stroke.is_some());
        if rect.area() > 0. && rect != visible {
            let paint = match item {
                PageItem::GlyphRun(_) => Paint::Text,
                PageItem::Path(path) if path.fill.is_none() => Paint::Outline,
                _ => Paint::Area,
            };
            regions.push((rect, index, paint));
        }
    }
    if !ink {
        whole(
            page,
            Diagnostic::warning(
                "W_LAYOUT_BLANK_PAGE",
                cold!("The page has no visible content."),
            ),
            out,
        )?;
    }
    regions.sort_cold_by(|a, b| a.0.y0().total_cmp(&b.0.y0()));
    let mut masks = super::raster::Ink::new();
    let mut comparisons = 0;
    for (i, &(rect, index, paint)) in regions.iter().enumerate() {
        for &(other, other_index, other_paint) in &regions[i + 1..] {
            if other.y0() >= rect.y1() {
                break;
            }
            comparisons += 1;
            if comparisons > 4_000_000 {
                return Err(limit());
            }
            if let Some(shared) = overlap(rect, paint, other, other_paint)
                && masks.intersects(&page.items[index], &page.items[other_index], shared)?
            {
                mark(
                    page,
                    index,
                    shared,
                    "W_LAYOUT_OVERLAP",
                    cold!("Two page items overlap."),
                    out,
                )?;
            }
        }
    }
    Ok(())
}

#[cold]
#[inline(never)]
pub(super) fn source(
    page: &Page,
    conversion: &mut Conversion,
    last: bool,
    out: &mut Vec<Finding>,
) -> Result<()> {
    let mut pending = Vec::new();
    for mut diagnostic in conversion.diagnostics.drain(..) {
        if weavon::ast::is_name!(
            diagnostic.code.as_str(),
            "W_PDF_RAW_HTML_IGNORED"
                | "W_PDF_UNSUPPORTED_RAW_LATEX"
                | "W_PDF_MATH_FALLBACK"
                | "W_PDF_LATEX_PACKAGE_UNSUPPORTED"
                | "W_PDF_SCRIPT_NEEDS_SHAPER"
        ) {
            diagnostic.code = UNSUPPORTED.to_owned();
        }
        if matches!(
            diagnostic.code.as_str(),
            UNSUPPORTED | "W_PDF_IMAGE_FALLBACK"
        ) && let Some(span) = diagnostic.primary
        {
            let source = &conversion.sources;
            let text = source
                .file_content(span.file)
                .and_then(|source| source.get(span.start as usize..span.end as usize))
                .unwrap_or_default()
                .trim();
            let rect = locate(page, text);
            if rect.is_none() && !last {
                pending.push(diagnostic);
                continue;
            }
            let address = source.file_name(span.file).unwrap_or_default().to_owned();
            out.push(Finding::new(
                page,
                rect.unwrap_or(bounds(page)?),
                address,
                diagnostic,
            )?);
        } else if diagnostic.code.contains("FONT")
            || diagnostic.code.contains("IMAGE")
            || diagnostic.code.contains("GLYPH")
            || diagnostic.code.contains("LAYOUT")
            || diagnostic.code == "W_PDF_TABLE_OVERFLOW"
        {
            whole(page, diagnostic, out)?;
        }
    }
    conversion.diagnostics = pending;
    Ok(())
}

#[cold]
#[inline(never)]
fn locate(page: &Page, text: &str) -> Option<Rect> {
    let mut remaining = text;
    let mut found: Option<Rect> = None;
    for item in &page.items {
        let PageItem::GlyphRun(run) = item else {
            continue;
        };
        let fragment = run.text.trim();
        if fragment.is_empty() {
            continue;
        }
        if !remaining.starts_with(fragment) {
            remaining = text;
            found = None;
        }
        if let Some(rest) = remaining.strip_prefix(fragment) {
            found = Some(match found {
                Some(rect) => rect.union(run.bbox)?,
                None => run.bbox,
            });
            remaining = rest.trim_start();
            if remaining.is_empty() {
                return found;
            }
        }
    }
    None
}
