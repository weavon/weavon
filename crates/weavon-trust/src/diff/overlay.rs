use weavon_core::SortColdFn as _;
use weavon_cos::{Dict, Name, ObjRef, Object, Rect};

use super::Diff;
use super::geometry::{Extent, IDENTITY, Point, inner, overlap};
use super::ink::{Blend, Color, Ink, Light, NO_LIGHT, is_dark, through};
use super::paint::{LOOKS, Paint, Veil, appearances, paint, paint_lines};
use super::path::Path;
use super::thin::{PlacedLine, hidden_areas};
use crate::budget::Step;

/// The bit of `/F` that hides an annotation on the screen and on paper.
const HIDDEN: i64 = 1 << 1;
/// The width of a border that sets no width (ISO 32000-2, Table 168).
const DEFAULT_BORDER: f64 = 1.0;
/// Minimum icon box size viewers render for `/Text` and `/FileAttachment`
/// annotations when `/AP` is absent.
const DEFAULT_ICON_SIZE: f64 = 20.0;
/// The entries with the points of a drawing, which can be outside its
/// rectangle.
const POINTS: [&[u8]; 3] = [b"L", b"Vertices", b"InkList"];

#[derive(Debug, Clone, Copy)]
pub(super) struct Overlay {
    pub(super) object: Option<ObjRef>,
    pub(super) reply_to: Option<ObjRef>,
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
    ) -> Step<()> {
        if is_hidden(annotation) {
            return Ok(());
        }
        let source = self.updated();
        let rect = self.rect(self.after, annotation)?;
        let mut paints = Vec::new();
        let mut has_normal_look = false;
        for look in LOOKS {
            let has_look = !appearances(source, annotation, look, &mut self.budget)?.is_empty();
            if look == LOOKS[0] {
                has_normal_look = has_look;
            }
            if let Some(rect) = rect.filter(|_| has_look) {
                paints.push((
                    rect,
                    paint(source, annotation, look, rect, &mut self.budget)?,
                ));
            } else if look == LOOKS[0] {
                paints.extend(self.default_look(annotation, rect)?);
            }
        }
        let reply_to = if !has_normal_look
            && annotation.has_name(b"Subtype", b"Text")
            && annotation
                .get_name(b"RT")
                .is_none_or(|rt| rt.as_bytes() == b"R")
            && let Some(target) = annotation.get_ref(b"IRT")
        {
            let target_dict = self.budget.dict(self.before, Some(&Object::Ref(target)))?;
            target_dict
                .is_some_and(|dict| dict.has_name(b"Subtype", b"Text"))
                .then_some(target)
        } else {
            None
        };
        let changes_meaning = annotation.has_name(b"Subtype", b"StrikeOut");
        for (rect, paint) in paints {
            let hides = changes_meaning || paint.hides();
            self.overlay(page, object, reply_to, rect, paint, hides);
        }
        Ok(())
    }

    fn overlay(
        &mut self,
        page: usize,
        object: Option<ObjRef>,
        reply_to: Option<ObjRef>,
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
                reply_to,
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
    ) -> Step<()> {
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
            self.overlay(page, object, None, rect, paint, hides);
        }
        Ok(())
    }

    fn default_look(
        &mut self,
        annotation: &Dict,
        rect: Option<Rect>,
    ) -> Step<Option<(Rect, Paint)>> {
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
        let mut area = if matches!(subtype, b"Text" | b"FileAttachment") {
            self.icon_rect(annotation, rect)?.map(Extent::from)
        } else {
            rect.map(Extent::from)
        };
        for points in [&marks].into_iter().chain(&lines) {
            area = Extent::around(area, points);
        }
        let Some(area) = area.and_then(|area| area.rect()) else {
            return Ok(None);
        };
        let paint = match subtype {
            // A popup window is separate, and underline or squiggly draws below text.
            b"Popup" | b"Underline" | b"Squiggly" => Paint::default(),
            b"Highlight" => {
                let light = self.ink(annotation)?.light(Blend::Multiply);
                let mut veils = Vec::new();
                for part in marks.chunks(4) {
                    let part = Extent::around(None, part);
                    veils.extend(part.map(|extent| Veil { extent, light }));
                }
                if veils.is_empty() {
                    let extent = area.into();
                    veils.push(Veil { extent, light });
                }
                Paint::layers(veils)
            }
            b"Square" | b"Circle" | b"Line" | b"Polygon" | b"PolyLine" | b"Ink" | b"Link"
            | b"Widget" => self.default_lines(annotation, area, &lines)?,
            _ => Paint::opaque(),
        };
        Ok(Some((area, paint)))
    }

    fn icon_rect(&mut self, annotation: &Dict, rect: Option<Rect>) -> Step<Option<Rect>> {
        let [left, bottom, right, top] = if let Some(rect) = rect {
            rect.coords()
        } else {
            let numbers = self.budget.numbers(self.after, annotation.get(b"Rect"))?;
            let [x0, y0, x1, y1] = numbers[..] else {
                return Ok(None);
            };
            if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
                return Ok(None);
            }
            [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
        };
        let pad_x = (DEFAULT_ICON_SIZE - (right - left)).max(0.0);
        let pad_y = (DEFAULT_ICON_SIZE - (top - bottom)).max(0.0);
        Ok(Rect::new(
            left - pad_x,
            bottom - pad_y,
            right + pad_x,
            top + pad_y,
        ))
    }

    fn default_lines(
        &mut self,
        annotation: &Dict,
        area: Rect,
        lines: &[Vec<Point>],
    ) -> Step<Paint> {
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

    fn ink(&mut self, annotation: &Dict) -> Step<Ink> {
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

    fn border_width(&mut self, annotation: &Dict) -> Step<f64> {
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

    fn points(&mut self, annotation: &Dict) -> Step<Vec<Vec<Point>>> {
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

    pub(super) fn opaque_overlays(&mut self) -> Step<Vec<Overlay>> {
        self.thin_lines.sort_cold_fn(|a, b| a.page.cmp(&b.page));
        for lines in self.thin_lines.chunk_by(|a, b| a.page == b.page) {
            let page = lines[0].page;
            let areas = hidden_areas(lines, &mut self.budget)?;
            self.overlays
                .extend(areas.into_iter().filter_map(|(object, area)| {
                    Some(Overlay {
                        object,
                        reply_to: None,
                        page,
                        rect: area.rect()?,
                        light: NO_LIGHT,
                    })
                }));
        }
        let mut overlays = std::mem::take(&mut self.overlays);
        overlays.sort_cold_fn(|a, b| a.page.cmp(&b.page));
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
