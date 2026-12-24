use weavon_core::SortCold as _;
use weavon_cos::{Dict, Name, ObjRef, Object, Rect};

use super::Diff;
use super::geometry::{Extent, IDENTITY, Point, inner, overlap};
use super::ink::{Blend, Color, Ink, Light, NO_LIGHT, is_dark, through};
use super::paint::{LOOKS, Paint, Veil, appearances, paint, paint_lines};
use super::path::Path;
use super::thin::{PlacedLine, hidden_areas};
use crate::error::Result;

/// The bit of `/F` that hides an annotation on the screen and on paper.
const HIDDEN: i64 = 1 << 1;
/// The width of a border that sets no width (ISO 32000-2, Table 168).
const DEFAULT_BORDER: f64 = 1.0;
/// The entries with the points of a drawing, which can be outside its
/// rectangle.
const POINTS: [&[u8]; 3] = [b"L", b"Vertices", b"InkList"];

#[derive(Debug, Clone, Copy)]
pub(super) struct Overlay {
    pub(super) object: Option<ObjRef>,
    pub(super) page: usize,
    pub(super) rect: Rect,
    light: Light,
}

impl Diff<'_> {
    pub(super) fn annotation_overlay(
        &mut self,
        page: usize,
        object: Option<ObjRef>,
        annotation: &Dict,
    ) -> Result<()> {
        if is_hidden(annotation) {
            return Ok(());
        }
        let source = self.updated();
        let rect = self.rect(self.after, annotation)?;
        let mut paints = Vec::new();
        for look in LOOKS {
            let has_look = !appearances(source, annotation, look, &mut self.budget)?.is_empty();
            if let Some(rect) = rect.filter(|_| has_look) {
                paints.push((
                    rect,
                    paint(source, annotation, look, rect, &mut self.budget)?,
                ));
            } else if look == LOOKS[0] {
                paints.extend(self.default_look(annotation, rect)?);
            }
        }
        let changes_meaning = annotation.has_name(b"Subtype", b"StrikeOut");
        for (rect, paint) in paints {
            let hides = changes_meaning || paint.hides();
            self.overlay(page, object, rect, paint, hides);
        }
        Ok(())
    }

    fn overlay(
        &mut self,
        page: usize,
        object: Option<ObjRef>,
        rect: Rect,
        paint: Paint,
        hides: bool,
    ) {
        let whole = hides.then_some(Veil {
            extent: rect.into(),
            light: NO_LIGHT,
        });
        for Veil { extent, light } in paint.veils.into_iter().chain(whole) {
            self.overlays.push(Overlay {
                object,
                page,
                rect: extent.rect().unwrap_or(rect),
                light,
            });
        }
        let lines = paint.thin_lines.into_iter();
        self.thin_lines
            .extend(lines.map(|line| PlacedLine { page, object, line }));
    }

    pub(super) fn field_overlay(
        &mut self,
        page: usize,
        object: Option<ObjRef>,
        old: &Dict,
        new: &Dict,
    ) -> Result<()> {
        let Some(rect) = self.rect(self.after, new)?.filter(|_| !is_hidden(new)) else {
            return Ok(());
        };
        let same_place =
            self.rect(self.before, old)? == Some(rect) && old.get(b"F") == new.get(b"F");
        let (signed, updated) = (self.signed(), self.updated());
        if same_place && paint(signed, old, LOOKS[0], rect, &mut self.budget)?.covers_all {
            return Ok(());
        }
        for look in LOOKS {
            let paint = paint(updated, new, look, rect, &mut self.budget)?;
            let hides = paint.hides_more_than_text();
            self.overlay(page, object, rect, paint, hides);
        }
        Ok(())
    }

    fn default_look(
        &mut self,
        annotation: &Dict,
        rect: Option<Rect>,
    ) -> Result<Option<(Rect, Paint)>> {
        let subtype = annotation.get_name(b"Subtype").map(Name::as_bytes);
        let subtype = subtype.unwrap_or_default();
        let marks = match subtype {
            b"Highlight" | b"Underline" | b"Squiggly" | b"StrikeOut" => {
                let numbers = self
                    .budget
                    .numbers(self.after, annotation.get(b"QuadPoints"))?;
                numbers.as_chunks::<2>().0.to_vec()
            }
            _ => Vec::new(),
        };
        let lines = self.points(annotation)?;
        let corners = rect
            .map(Extent::from)
            .map(|Extent { low, high }| [low, high]);
        let points = corners.into_iter().flatten().chain(marks.iter().copied());
        let area = Extent::of(points.chain(lines.iter().flatten().copied()));
        let Some(area) = area.and_then(|area| area.rect()) else {
            return Ok(None);
        };
        let paint = match subtype {
            // The reader draws an icon of its own, or a line below the text.
            b"Text" | b"Popup" | b"FileAttachment" | b"Underline" | b"Squiggly" => Paint::default(),
            b"Highlight" => {
                let light = self.ink(annotation)?.light(Blend::Multiply);
                let mut parts: Vec<Extent> = marks
                    .chunks(4)
                    .filter_map(|part| Extent::of(part.iter().copied()))
                    .collect();
                if parts.is_empty() {
                    parts.push(area.into());
                }
                let veils = parts.into_iter().map(|extent| Veil { extent, light });
                Paint::layers(veils.collect())
            }
            b"Square" | b"Circle" | b"Line" | b"Polygon" | b"PolyLine" | b"Ink" | b"Link"
            | b"Widget" => self.default_lines(annotation, area, &lines)?,
            _ => Paint::opaque(),
        };
        Ok(Some((area, paint)))
    }

    fn default_lines(
        &mut self,
        annotation: &Dict,
        area: Rect,
        lines: &[Vec<Point>],
    ) -> Result<Paint> {
        let looks = self.budget.dict(self.after, annotation.get(b"MK"))?;
        let background = looks.as_ref().and_then(|looks| looks.get(b"BG"));
        for color in [annotation.get(b"IC"), background] {
            if !self.budget.array(self.after, color)?.is_empty() {
                return Ok(Paint::opaque());
            }
        }
        let width = self.border_width(annotation)?.abs();
        if width == 0.0 {
            return Ok(Paint::default());
        }
        let mut path = Path::default();
        for line in lines {
            for (index, &point) in line.iter().enumerate() {
                match index {
                    0 => path.move_to(point),
                    _ => path.line_to(point),
                }
            }
        }
        if path.len() == 0 {
            path = Path::rectangle(area.coords(), IDENTITY);
        } else if annotation.has_name(b"Subtype", b"Polygon") {
            path.close();
        }
        let ink = self.ink(annotation)?;
        paint_lines(self.updated(), area, &path, width, ink, &mut self.budget)
    }

    fn ink(&mut self, annotation: &Dict) -> Result<Ink> {
        let color = self.budget.numbers(self.after, annotation.get(b"C"))?;
        let color = match color.is_empty() {
            true => Some(Color::BLACK),
            false => Color::from_components(&color),
        };
        let opacity = annotation.get(b"CA");
        let opacity = opacity.map(|opacity| self.budget.resolve(self.after, opacity));
        let opacity = opacity.transpose()?;
        let opacity = opacity
            .as_ref()
            .and_then(|opacity| opacity.as_object()?.as_number());
        Ok(Ink::new(color, opacity.unwrap_or(1.0).clamp(0.0, 1.0)))
    }

    fn border_width(&mut self, annotation: &Dict) -> Result<f64> {
        let style = self.budget.dict(self.after, annotation.get(b"BS"))?;
        let width = style.as_ref().and_then(|style| style.get(b"W"));
        if let Some(width) = width {
            let width = self.budget.resolve(self.after, width)?;
            return Ok(width
                .as_object()
                .and_then(Object::as_number)
                .unwrap_or(f64::INFINITY));
        }
        let border = self.budget.numbers(self.after, annotation.get(b"Border"))?;
        Ok(border.get(2).copied().unwrap_or(DEFAULT_BORDER))
    }

    fn points(&mut self, annotation: &Dict) -> Result<Vec<Vec<Point>>> {
        let mut lines = Vec::new();
        for key in POINTS {
            let mut numbers: Vec<f64> = Vec::new();
            for item in self.budget.array(self.after, annotation.get(key))? {
                let item = self.budget.resolve(self.after, &item)?;
                match item.as_object() {
                    Some(Object::Array(_)) => {
                        let line = self.budget.numbers(self.after, item.as_object())?;
                        lines.push(line.as_chunks::<2>().0.to_vec());
                    }
                    item => numbers.extend(item.and_then(Object::as_number)),
                }
            }
            lines.push(numbers.as_chunks::<2>().0.to_vec());
        }
        Ok(lines)
    }

    pub(super) fn opaque_overlays(&mut self) -> Result<Vec<Overlay>> {
        self.thin_lines.sort_cold_by_key(|line| line.page);
        for lines in self.thin_lines.chunk_by(|a, b| a.page == b.page) {
            let page = lines[0].page;
            let areas = hidden_areas(lines, &mut self.budget)?;
            self.overlays
                .extend(areas.into_iter().filter_map(|(object, area)| {
                    Some(Overlay {
                        object,
                        page,
                        rect: area.rect()?,
                        light: NO_LIGHT,
                    })
                }));
        }
        let mut overlays = std::mem::take(&mut self.overlays);
        overlays.sort_cold_by_key(|overlay| overlay.page);
        let (mut opaque, see_through): (Vec<Overlay>, Vec<Overlay>) = overlays
            .into_iter()
            .partition(|overlay| is_dark(overlay.light));
        for overlays in see_through.chunk_by(|a, b| a.page == b.page) {
            for overlay in overlays {
                self.budget.take(overlays.len())?;
                let area = inner(overlay.rect);
                let light = overlays
                    .iter()
                    .filter(|other| overlap(area, other.rect))
                    .map(|other| other.light)
                    .fold([1.0; 3], through);
                if is_dark(light) {
                    opaque.push(*overlay);
                }
            }
        }
        Ok(opaque)
    }
}

pub(super) fn is_hidden(annotation: &Dict) -> bool {
    annotation.get_int(b"F").unwrap_or(0) & HIDDEN != 0
}
