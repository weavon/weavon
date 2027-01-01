use crate::gather::Gather as _;
use std::rc::Rc;

use super::content::Walker;
use super::intent::{Target, target_of};
use super::{Check, Generation, PdfXRuleId, Place, dict_of, follow, list_of, show, value_of};
use crate::edit::rect_at;
use crate::error::{Result, skip_damage};
use crate::geometry::Bounds;
use crate::object::{Dict, Indirect, ObjRef, Object};
use crate::pages::Page;

/// In points. Writers round each side of a box on its own.
const TOLERANCE: f64 = 0.005;

const HIDDEN: i64 = 1 << 1;
const PRINT: i64 = 1 << 2;
const NO_VIEW: i64 = 1 << 5;

#[inline(never)]
pub(super) fn check(check: &mut Check<'_, '_>, catalog: &Dict) -> Result<()> {
    let document_target = target_of(check, catalog, None)?.map(Rc::new);
    let pages = check.doc.page_list()?;
    let has_page_intents = check.profile.generation() == Generation::Interactive;
    if document_target.is_none() && (!has_page_intents || pages.is_empty()) {
        let message = cold!("the catalog has no output intent with /S /GTS_PDFX");
        check.report(PdfXRuleId::OutputIntent, Place::DOCUMENT, message);
    }
    let unknown: Rc<Target> = Rc::default();
    let mut walker = Walker::new(check);
    for (index, page) in pages.iter().enumerate() {
        let number = index + 1;
        let place = Place::page(number, Some(page.r));
        let own_target = if has_page_intents {
            target_of(walker.check, &page.dict, Some(number))?.map(Rc::new)
        } else {
            None
        };
        if has_page_intents && own_target.is_none() && document_target.is_none() {
            let message = cold!("the page and the catalog have no output intent with /S /GTS_PDFX");
            walker
                .check
                .report(PdfXRuleId::OutputIntent, place, message);
        }
        let target = own_target.or_else(|| document_target.clone());
        walker.start_page(number, target.as_ref().unwrap_or(&unknown));
        if page.dict.get(b"SeparationInfo").is_some() {
            let message = cold!("the page is one separation of a separated page");
            walker
                .check
                .report(PdfXRuleId::Preseparated, place, message);
        }
        let areas = boxes(walker.check, page, place)?;
        walker.page(&page.dict, page.get(b"Resources"))?;
        for annotation in list_of(walker.check.doc, &page.dict, b"Annots")? {
            self::annotation(&mut walker, &annotation, number, areas)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Default)]
struct Areas {
    finished: Option<Bounds>,
    bleed: Option<Bounds>,
}

#[inline(never)]
fn boxes(check: &mut Check<'_, '_>, page: &Page, place: Place) -> Result<Areas> {
    let doc = check.doc;
    let mut bounds = |key: &[u8]| -> Result<Option<Bounds>> {
        let Some(value) = page.get(key) else {
            return Ok(None);
        };
        let rect = skip_damage(rect_at(doc, value))?.flatten();
        if rect.is_none() {
            let rule = if key == b"MediaBox" {
                PdfXRuleId::MediaBox
            } else {
                PdfXRuleId::BoxNesting
            };
            check.report(rule, place, say!("{} is not a rectangle", show(key)));
        }
        Ok(rect.map(Bounds::of_rect))
    };
    let media = bounds(b"MediaBox")?;
    let crop = bounds(b"CropBox")?;
    let bleed = bounds(b"BleedBox")?;
    let trim = bounds(b"TrimBox")?;
    let art = bounds(b"ArtBox")?;
    if page.get(b"MediaBox").is_none() {
        check.report(PdfXRuleId::MediaBox, place, "the page has no /MediaBox");
    }
    match (page.get(b"TrimBox"), page.get(b"ArtBox")) {
        (Some(_), Some(_)) => {
            let message = cold!("the page has both a /TrimBox and an /ArtBox");
            check.report(PdfXRuleId::TrimAndArtBox, place, message);
        }
        (None, None) => {
            let message = cold!("the page has no /TrimBox and no /ArtBox");
            check.report(PdfXRuleId::TrimOrArtBox, place, message);
        }
        _ => {}
    }
    let outer = [
        ("/MediaBox", media),
        ("/CropBox", crop),
        ("/BleedBox", bleed),
    ];
    let nested = [
        ("/TrimBox", trim, &outer[..]),
        ("/ArtBox", art, &outer[..]),
        ("/BleedBox", bleed, &outer[..1]),
    ];
    for (name, inner, outer) in nested {
        for (outer_name, outer) in outer {
            if let (Some(inner), Some(outer)) = (inner, *outer)
                && !is_inside(inner, outer)
            {
                let message = say!("{} is not inside {}", name, outer_name);
                check.report(PdfXRuleId::BoxNesting, place, message);
            }
        }
    }
    let finished = trim.or(art);
    Ok(Areas {
        finished,
        bleed: bleed.or(finished),
    })
}

fn is_inside(inner: Bounds, outer: Bounds) -> bool {
    inner.x0 >= outer.x0 - TOLERANCE
        && inner.y0 >= outer.y0 - TOLERANCE
        && inner.x1 <= outer.x1 + TOLERANCE
        && inner.y1 <= outer.y1 + TOLERANCE
}

fn shares_area(a: Bounds, b: Bounds) -> bool {
    a.x0 + TOLERANCE < b.x1
        && b.x0 + TOLERANCE < a.x1
        && a.y0 + TOLERANCE < b.y1
        && b.y0 + TOLERANCE < a.y1
}

#[inline(never)]
fn annotation(
    walker: &mut Walker<'_, '_, '_>,
    value: &Object,
    page: usize,
    areas: Areas,
) -> Result<()> {
    let doc = walker.check.doc;
    let Some((object, Indirect::Object(Object::Dict(annotation)))) = follow(doc, Some(value))?
    else {
        return Ok(());
    };
    let place = Place::page(page, object);
    let kind = match value_of(doc, &annotation, b"Subtype")? {
        Some(Object::Name(name)) => name,
        _ => "without a type".into(),
    };
    let kind = kind.as_bytes();
    if matches!(kind, b"Sound" | b"Movie" | b"Screen" | b"3D" | b"RichMedia") {
        let message = say!("the annotation type is {}", show(kind));
        walker
            .check
            .report(PdfXRuleId::AnnotationType, place, message);
    }
    let is_interactive = walker.check.profile.generation() == Generation::Interactive;
    if kind == b"TrapNet" {
        return appearance(walker, &annotation).map(|_| ());
    }
    let area = if kind == b"PrinterMark" {
        areas.finished
    } else {
        areas.bleed
    };
    let rect = match annotation.get(b"Rect") {
        Some(rect) => skip_damage(rect_at(doc, rect))?.flatten(),
        None => None,
    };
    let is_on_page = match (rect.map(Bounds::of_rect), area) {
        (Some(rect), Some(area)) => shares_area(rect, area),
        _ => false,
    };
    if !is_on_page {
        return Ok(());
    }
    if !is_interactive {
        let message = say!("the annotation {} is in the printed area", show(kind));
        walker
            .check
            .report(PdfXRuleId::AnnotationPlacement, place, message);
        return Ok(());
    }
    if kind == b"Popup" {
        return Ok(());
    }
    let flags = value_of(doc, &annotation, b"F")?
        .and_then(|flags| flags.as_int())
        .unwrap_or(0);
    if flags & (HIDDEN | NO_VIEW) != 0 || flags & PRINT == 0 {
        let message = say!("the annotation {} is hidden or does not print", show(kind));
        walker
            .check
            .report(PdfXRuleId::AnnotationAppearance, place, message);
    }
    if !appearance(walker, &annotation)? {
        let message = say!("the annotation {} has no appearance stream", show(kind));
        walker
            .check
            .report(PdfXRuleId::AnnotationAppearance, place, message);
    }
    Ok(())
}

/// Returns `false` when the annotation has no normal appearance.
fn appearance(walker: &mut Walker<'_, '_, '_>, annotation: &Dict) -> Result<bool> {
    let doc = walker.check.doc;
    let Some(appearances) = dict_of(doc, annotation, b"AP")? else {
        return Ok(false);
    };
    let forms: Vec<ObjRef> = match follow(doc, appearances.get(b"N"))? {
        Some((object, Indirect::Stream(_))) => object.into_iter().gather(),
        Some((_, Indirect::Object(Object::Dict(states)))) => states
            .iter()
            .filter_map(|(_, state)| state.as_reference())
            .gather(),
        _ => Vec::new(),
    };
    for &form in &forms {
        walker.form(form)?;
    }
    Ok(!forms.is_empty())
}
