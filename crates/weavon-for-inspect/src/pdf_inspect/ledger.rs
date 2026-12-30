//! What the pages of a PDF use.

use std::rc::Rc;

use weavon_cos::{Dict, ObjRef, Object};

use super::color::{self, ColorModel, ColorUse, Ink, Paint, Space};
use super::file::{Pdf, obj_items, obj_name, obj_size};
use super::filter::FilterError;
use super::font::{self, Metrics, PdfFont};
use super::page::PageBoxes;
use super::tags::Tags;
use crate::error::InspectError;
use crate::geometry::{POINTS_PER_INCH, Rect};
use crate::role::TextRole;

/// The reason that a page has content with no measurement.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unread {
    /// A content stream has a filter that this crate does not run.
    Filter(String),
    /// A content stream is damaged.
    Damaged,
    /// The content is over a limit of [`crate::Limits`].
    OverLimit,
    /// The file is encrypted.
    Encrypted,
}

impl From<InspectError> for Unread {
    fn from(_: InspectError) -> Self {
        Self::OverLimit
    }
}

impl From<FilterError> for Unread {
    fn from(error: FilterError) -> Self {
        match error {
            FilterError::Unsupported(name) => Self::Filter(name),
            FilterError::Damaged => Self::Damaged,
            FilterError::OverLimit => Self::OverLimit,
        }
    }
}

/// An image that a page draws.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedImage {
    /// The number of the first page that draws it at this size.
    pub page: u32,
    /// The width in pixels.
    pub width_px: u32,
    /// The height in pixels.
    pub height_px: u32,
    /// The printed width in points.
    pub width_pt: f64,
    /// The printed height in points.
    pub height_pt: f64,
    /// Bits in each color channel. A JPEG 2000 image can leave it out.
    pub bits: Option<u32>,
    /// The color space, or `None` when the image leaves it out.
    pub color: Option<ColorUse>,
}

impl PlacedImage {
    /// The resolution at the printed size, horizontal and vertical, in dots per inch.
    #[must_use]
    pub fn dpi(&self) -> (f64, f64) {
        (
            f64::from(self.width_px) * POINTS_PER_INCH / self.width_pt,
            f64::from(self.height_px) * POINTS_PER_INCH / self.height_pt,
        )
    }
}

/// Text with one font, one size, one role and one color.
#[derive(Debug, Clone, PartialEq)]
pub struct TextUse {
    /// The place of the font in [`crate::PdfFacts::fonts`].
    pub font: usize,
    /// The type size in points on the page, or `None` when a Type 3 font hides it.
    pub size: Option<f64>,
    /// The role from the structure tree or the marked content.
    pub role: TextRole,
    /// `black`, `white` or six hexadecimal digits. `None` is a spot color or a color that needs
    /// a profile.
    pub color: Option<String>,
    /// The number of the first page that has it.
    pub page: u32,
}

/// The marks of one page.
#[derive(Debug)]
pub(super) struct PageScope {
    pub(super) number: u32,
    pub(super) boxes: PageBoxes,
    pub(super) text_area: Option<Rect>,
    pub(super) body_area: Option<Rect>,
    pub(super) mark_area: Option<Rect>,
    pub(super) has_bleed_content: bool,
    pub(super) has_outside_marks: bool,
    pub(super) has_unknown_extent: bool,
    pub(super) is_in_pattern: bool,
}

impl PageScope {
    pub(super) fn new(number: u32, boxes: PageBoxes) -> Self {
        Self {
            number,
            boxes,
            text_area: None,
            body_area: None,
            mark_area: None,
            has_bleed_content: false,
            has_outside_marks: false,
            has_unknown_extent: false,
            is_in_pattern: false,
        }
    }

    pub(super) fn see_mark(&mut self, area: Rect) {
        if self.is_in_pattern {
            return;
        }
        let page = &self.boxes;
        let outer = if page.has_bleed_box {
            page.bleed
        } else {
            page.trim
        };
        let is_outside = area.left >= outer.right
            || area.right <= outer.left
            || area.bottom >= outer.top
            || area.top <= outer.bottom;
        if is_outside {
            self.has_outside_marks |= page.has_trim_box;
            return;
        }
        self.has_bleed_content |= area.reaches_edge_of(page.trim);
        self.mark_area = Some(self.mark_area.map_or(area, |old| old.union(area)));
    }

    pub(super) fn see_text(&mut self, area: Rect, role: TextRole) {
        if self.is_in_pattern {
            return;
        }
        let grow = |old: Option<Rect>| Some(old.map_or(area, |old| old.union(area)));
        self.text_area = grow(self.text_area);
        if role != TextRole::HeaderOrFooter {
            self.body_area = grow(self.body_area);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TextKey {
    font: usize,
    /// Hundredths of a point.
    size: Option<u64>,
    role: TextRole,
    color: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Ledger<'p> {
    pub(super) tags: Tags<'p>,
    pub(super) fonts: Vec<PdfFont>,
    pub(super) images: Vec<PlacedImage>,
    /// Each colour space with the first page that has it.
    pub(super) colors: Vec<(ColorUse, u32)>,
    pub(super) unknown_color: Option<u32>,
    pub(super) max_ink: f64,
    pub(super) unknown_ink: Option<u32>,
    pub(super) transparency: Option<u32>,
    pub(super) hidden_text: Option<u32>,
    text: Vec<(TextKey, u32)>,
    /// The fonts by the address of their dictionary.
    metrics: Vec<(usize, Rc<Metrics>)>,
    seen_images: Vec<(usize, u64, u64)>,
    image_ink: Vec<(u32, Ink)>,
}

impl<'p> Ledger<'p> {
    pub(super) fn new(tags: Tags<'p>) -> Self {
        Self {
            tags,
            ..Self::default()
        }
    }

    pub(super) fn see_resources(
        &mut self,
        pdf: &'p Pdf<'_>,
        resources: Option<&'p Dict>,
        page: u32,
    ) {
        if let Some(fonts) = resources.and_then(|resources| pdf.dict(resources, "Font")) {
            for (_, font) in fonts.iter() {
                self.font(pdf, font, page);
            }
        }
    }

    pub(super) fn font(&mut self, pdf: &Pdf<'_>, font: &Object, page: u32) -> Option<Rc<Metrics>> {
        let dict = pdf.resolve(font).as_dict()?;
        let address = std::ptr::from_ref(dict).addr();
        if let Some((_, known)) = self.metrics.iter().find(|(addr, _)| *addr == address) {
            return Some(Rc::clone(known));
        }
        let (facts, metrics) = font::read(pdf, dict, self.fonts.len(), page);
        self.fonts.push(facts);
        let metrics = Rc::new(metrics);
        self.metrics.push((address, Rc::clone(&metrics)));
        Some(metrics)
    }

    fn see_color(&mut self, color: Option<ColorUse>, page: u32) {
        match color {
            Some(color) => {
                if !self.colors.iter().any(|(c, _)| *c == color) {
                    self.colors.push((color, page));
                }
            }
            None => {
                self.unknown_color.get_or_insert(page);
            }
        }
    }

    fn see_ink(&mut self, ink: Ink, page: u32) {
        match ink {
            Some(ink) => self.max_ink = self.max_ink.max(ink),
            None => {
                self.unknown_ink.get_or_insert(page);
            }
        }
    }

    pub(super) fn see_paint(&mut self, paint: &Paint, page: u32) {
        // The operator that selects a pattern records the colours of the pattern.
        if paint.space != Space::Pattern {
            self.see_color(paint.color(), page);
            self.see_ink(paint.ink(), page);
        }
    }

    pub(super) fn see_shading(&mut self, space: Space, page: u32) {
        self.see_color(Paint::initial(space).color(), page);
        self.see_ink(None, page);
    }

    pub(super) fn see_text(
        &mut self,
        font: usize,
        size: Option<f64>,
        role: TextRole,
        paint: &Paint,
        page: u32,
    ) {
        let key = TextKey {
            font,
            size: size.map(f64::to_bits),
            role,
            color: paint.text_color(),
        };
        if let Err(pos) = self.text.binary_search_by(|(k, _)| k.cmp(&key)) {
            self.text.insert(pos, (key, page));
        }
    }

    pub(super) fn text_uses(&self) -> Vec<TextUse> {
        self.text
            .iter()
            .map(|(key, page)| TextUse {
                font: key.font,
                size: key.size.map(f64::from_bits),
                role: key.role,
                color: key.color.clone(),
                page: *page,
            })
            .collect()
    }

    pub(super) fn sorted_colors(mut self) -> Vec<(ColorUse, u32)> {
        weavon_base::sort::sort_unstable_by(&mut self.colors, |a, b| a.0.cmp(&b.0));
        self.colors
    }

    /// Records an image that covers `place`, its printed width and height in points.
    #[allow(
        clippy::too_many_arguments,
        reason = "an image depends on its dictionary, its place and the paint of a mask"
    )]
    pub(super) fn see_image(
        &mut self,
        pdf: &'p Pdf<'_>,
        dict: &Dict,
        number: Option<u32>,
        resources: Option<&Dict>,
        place: (f64, f64),
        fill: &Paint,
        page: u32,
    ) -> Result<(), Unread> {
        let address = std::ptr::from_ref(dict).addr();
        let key = (address, place.0.to_bits(), place.1.to_bits());
        if number.is_some() {
            match self.seen_images.binary_search(&key) {
                Ok(_) => return Ok(()),
                Err(pos) => self.seen_images.insert(pos, key),
            }
        }
        if pdf.get(dict, "SMask").is_some() {
            self.transparency.get_or_insert(page);
        }
        let either = |long: &str, short: &str| pdf.get(dict, long).or_else(|| pdf.get(dict, short));
        let size = |long, short| {
            either(long, short)
                .and_then(obj_size)
                .and_then(|size| u32::try_from(size).ok())
                .filter(|size| *size > 0)
        };
        let is_mask = either("ImageMask", "IM") == Some(&Object::Bool(true));
        let bits = if is_mask {
            Some(1)
        } else {
            size("BitsPerComponent", "BPC")
        };
        let paint = if is_mask {
            fill.clone()
        } else {
            let space = either("ColorSpace", "CS");
            Paint::initial(
                space.map_or(Space::Unknown, |space| color::space(pdf, space, resources)),
            )
        };
        let color = paint.color().map(|color| ColorUse {
            model: match color.model {
                ColorModel::Gray if bits == Some(1) => ColorModel::Monochrome,
                model => model,
            },
            ..color
        });
        self.see_color(color, page);
        let ink = if is_mask {
            paint.ink()
        } else {
            self.image_ink(pdf, dict, number, color)
        };
        self.see_ink(ink, page);
        let image = PlacedImage {
            page,
            width_px: size("Width", "W").ok_or(Unread::Damaged)?,
            height_px: size("Height", "H").ok_or(Unread::Damaged)?,
            width_pt: place.0,
            height_pt: place.1,
            bits,
            color,
        };
        let (x, y) = image.dpi();
        if ![x, y, place.0, place.1]
            .iter()
            .all(|n| *n > 0.0 && n.is_finite())
        {
            return Err(Unread::Damaged);
        }
        self.images.push(image);
        Ok(())
    }

    fn image_ink(
        &mut self,
        pdf: &'p Pdf<'_>,
        dict: &Dict,
        number: Option<u32>,
        color: Option<ColorUse>,
    ) -> Ink {
        match color?.model {
            // Gray never needs more than all of the black ink.
            ColorModel::Gray | ColorModel::Monochrome => return Some(100.0),
            ColorModel::Cmyk => {}
            _ => return None,
        }
        let number = number?;
        if let Some(&(_, known)) = self.image_ink.iter().find(|(n, _)| *n == number) {
            return known;
        }
        let ink = cmyk_ink(pdf, dict, number);
        self.image_ink.push((number, ink));
        ink
    }
}

/// The highest ink sum of the pixels, or of the colour table, of a CMYK image.
fn cmyk_ink(pdf: &Pdf<'_>, dict: &Dict, number: u32) -> Ink {
    let table = match pdf.get(dict, "ColorSpace").map(obj_items) {
        Some([kind, _, _, table]) if obj_name(pdf.resolve(kind)) == Some("Indexed") => Some(table),
        _ => None,
    };
    let is_inverted = pdf.numbers(dict, "Decode").first() == Some(&1.0);
    let data = match table.map(|table| pdf.resolve(table)) {
        Some(Object::String(text)) => text.bytes.as_slice().into(),
        Some(_) => pdf.stream(table?).ok()?,
        None if pdf.number(dict, "BitsPerComponent") == Some(8.0) => {
            pdf.stream(&Object::Ref(ObjRef::new(number, 0))).ok()?
        }
        None => return None,
    };
    let (pixels, _) = data.as_chunks::<4>();
    let sums = pixels
        .iter()
        .map(|pixel| pixel.iter().map(|ink| u32::from(*ink)).sum::<u32>());
    let highest = if is_inverted {
        4 * 255 - sums.min()?
    } else {
        sums.max()?
    };
    Some(f64::from(highest) / 2.55)
}
