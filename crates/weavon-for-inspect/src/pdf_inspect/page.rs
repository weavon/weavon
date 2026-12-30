//! The page tree and the page boxes.

use weavon_cos::{Dict, Object};

use super::file::{Pdf, obj_integer, obj_items, obj_ref};
use crate::error::InspectError;
use crate::geometry::{Matrix, Rect};

/// The boxes of a page as a viewer shows it, after `/Rotate` and `/UserUnit`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBoxes {
    /// The sheet.
    pub media: Rect,
    /// The part that a viewer shows.
    pub crop: Rect,
    /// The trimmed page with its bleed. A page with no `/BleedBox` has the crop box here.
    pub bleed: Rect,
    /// The trimmed page. A page with no `/TrimBox` has the crop box here.
    pub trim: Rect,
    /// Whether the page has a `/BleedBox`.
    pub has_bleed_box: bool,
    /// Whether the page has a `/TrimBox`.
    pub has_trim_box: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Inherited<'p> {
    resources: Option<&'p Dict>,
    media: Option<Rect>,
    crop: Option<Rect>,
    rotate: i64,
}

#[derive(Debug)]
pub(super) struct PageNode<'p> {
    pub(super) dict: &'p Dict,
    pub(super) resources: Option<&'p Dict>,
    /// From page space to the space of [`PageBoxes`].
    pub(super) to_view: Matrix,
    pub(super) boxes: PageBoxes,
}

/// The pages in reading order.
pub(super) fn pages<'p>(pdf: &'p Pdf<'_>) -> Result<Vec<PageNode<'p>>, InspectError> {
    let mut out = Vec::new();
    if let Some(root) = pdf.catalog().and_then(|catalog| catalog.get(b"Pages")) {
        collect(pdf, root, Inherited::default(), &mut Vec::new(), &mut out)?;
    }
    Ok(out)
}

fn collect<'p>(
    pdf: &'p Pdf<'_>,
    node: &'p Object,
    inherited: Inherited<'p>,
    path: &mut Vec<Option<u32>>,
    out: &mut Vec<PageNode<'p>>,
) -> Result<(), InspectError> {
    pdf.budget.item()?;
    if path.len() > pdf.limits.depth.min(128) {
        return Err(InspectError::OverLimit("the depth of the page tree"));
    }
    let number = obj_ref(node);
    if number.is_some() && path.contains(&number) {
        return Err(InspectError::Damaged("the page tree has a loop"));
    }
    let dict = pdf
        .resolve(node)
        .as_dict()
        .ok_or(InspectError::Damaged("a page tree entry"))?;
    let rotate = match dict.get(b"Rotate") {
        None => inherited.rotate,
        Some(value) => obj_integer(pdf.resolve(value))
            .filter(|angle| angle % 90 == 0)
            .ok_or(InspectError::Damaged("the page rotation"))?,
    };
    let own = Inherited {
        resources: pdf.dict(dict, "Resources").or(inherited.resources),
        media: page_box(pdf, dict, "MediaBox")?.or(inherited.media),
        crop: page_box(pdf, dict, "CropBox")?.or(inherited.crop),
        rotate,
    };
    let Some(kids) = pdf.get(dict, "Kids") else {
        if pdf.name(dict, "Type") == Some("Pages") {
            return Err(InspectError::Damaged("a page tree branch has no children"));
        }
        out.push(page(pdf, dict, own)?);
        return Ok(());
    };
    path.push(number);
    for kid in obj_items(kids) {
        collect(pdf, kid, own, path, out)?;
    }
    path.pop();
    Ok(())
}

fn page_box(pdf: &Pdf<'_>, dict: &Dict, key: &str) -> Result<Option<Rect>, InspectError> {
    dict.get(key.as_bytes())
        .map(|_| rect(pdf, dict, key).ok_or(InspectError::Damaged("a page box")))
        .transpose()
}

fn page<'p>(
    pdf: &'p Pdf<'_>,
    dict: &'p Dict,
    inherited: Inherited<'p>,
) -> Result<PageNode<'p>, InspectError> {
    let media = inherited
        .media
        .ok_or(InspectError::Damaged("the page has no media box"))?;
    let within = |found: Option<Rect>, default: Rect| {
        media
            .intersection(found.unwrap_or(default))
            .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
            .ok_or(InspectError::Damaged("a page box is outside the media box"))
    };
    let crop = within(inherited.crop, media)?;
    let bleed = page_box(pdf, dict, "BleedBox")?;
    let trim = page_box(pdf, dict, "TrimBox")?;
    let unit = match dict.get(b"UserUnit") {
        None => 1.0,
        Some(value) => pdf
            .resolve(value)
            .as_number()
            .filter(|unit| *unit > 0.0)
            .ok_or(InspectError::Damaged("the page scale"))?,
    };
    let to_view = match inherited.rotate.rem_euclid(360) {
        90 => Matrix([0.0, -unit, unit, 0.0, 0.0, 0.0]),
        180 => Matrix([-unit, 0.0, 0.0, -unit, 0.0, 0.0]),
        270 => Matrix([0.0, unit, -unit, 0.0, 0.0, 0.0]),
        _ => Matrix([unit, 0.0, 0.0, unit, 0.0, 0.0]),
    };
    let mapped = |area| {
        let area = to_view.map(area);
        if area.width() > 0.0
            && area.height() > 0.0
            && area.width().is_finite()
            && area.height().is_finite()
        {
            Ok(area)
        } else {
            Err(InspectError::Damaged("the scaled page box"))
        }
    };
    Ok(PageNode {
        dict,
        resources: inherited.resources,
        to_view,
        boxes: PageBoxes {
            media: mapped(media)?,
            crop: mapped(crop)?,
            bleed: mapped(within(bleed, crop)?)?,
            trim: mapped(within(trim, crop)?)?,
            has_bleed_box: bleed.is_some(),
            has_trim_box: trim.is_some(),
        },
    })
}

pub(super) fn rect(pdf: &Pdf<'_>, dict: &Dict, key: &str) -> Option<Rect> {
    let [a, b, c, d] = obj_items(pdf.get(dict, key)?) else {
        return None;
    };
    let n = |value| pdf.resolve(value).as_number();
    let rect = Rect::around(&[(n(a)?, n(b)?), (n(c)?, n(d)?)]);
    (rect.width() > 0.0
        && rect.height() > 0.0
        && rect.width().is_finite()
        && rect.height().is_finite())
    .then_some(rect)
}

pub(super) fn matrix(pdf: &Pdf<'_>, dict: &Dict, key: &str) -> Matrix {
    <[f64; 6]>::try_from(pdf.numbers(dict, key)).map_or(Matrix::IDENTITY, Matrix)
}
