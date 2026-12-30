//! The pages of a scene while they are drawn.
//!
//! The coordinates start at the top left corner of the page, in points. The
//! display list has its origin at the bottom left corner, and [`Stage`]
//! converts each position one time.

use weavon_core::Context;
use weavon_font::Direction;
use weavon_scene::{
    Baseline, BasicBorder, Border, Color, ColorRef, FontId, Fraction, Length, Paint, RunFormat,
    SceneDoc, SignedLength, Strike, ThemeColors,
};

use crate::cold_tables::{self, message};
use crate::css::FamilyName;
use crate::display::{
    Artifact, Canvas, Cap, DisplayList, DrawOp, Join, PaintOp, Path, Pen, Rect, Saved, Segment,
    Shape,
};
use crate::font::office::Metrics;
use crate::font::{Font, Fonts, Rgb};
use crate::graphics::Graphics;
use crate::layout::{Action, Annot, MAX_PAGE_LIMIT, Outline, Rendered};
use crate::tags::{Mark, Tagger};
use crate::text::push_parts;
use crate::{PdfResult as Result, pdf_err};

pub(crate) const BLACK: Rgb = [0.0; 3];
pub(crate) const WHITE: Rgb = [1.0; 3];

const HALF_EMU_PER_POINT: f64 = 25_400.0;
const MAX_FONT_SIZE: f64 = 4000.0;
const SCRIPT_SIZE: f64 = 0.66;

#[inline(never)]
pub(crate) fn points(length: Length) -> f64 {
    length.half_emu() as f64 / HALF_EMU_PER_POINT
}

pub(crate) fn signed_points(length: SignedLength) -> f64 {
    length.half_emu() as f64 / HALF_EMU_PER_POINT
}

pub(crate) fn part(fraction: Fraction) -> f64 {
    f64::from(fraction.get()) / f64::from(Fraction::FULL.get())
}

pub(crate) fn color_rgb(color: Color) -> Rgb {
    [color.r, color.g, color.b].map(|channel| f64::from(channel) / 255.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Area {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
}

impl Area {
    pub(crate) fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub(crate) fn right(&self) -> f64 {
        self.x + self.w
    }

    pub(crate) fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub(crate) fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub(crate) fn intersect(&self, other: &Self) -> Option<Self> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let w = self.right().min(other.right()) - x;
        let h = self.bottom().min(other.bottom()) - y;
        (w > 0.0 && h > 0.0).then(|| Self::new(x, y, w, h))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) font: Font,
    pub(crate) size: f64,
    pub(crate) line: (f64, f64),
    pub(crate) color: Rgb,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) highlight: Option<Rgb>,
    pub(crate) rise: f64,
    pub(crate) spacing: f64,
    pub(crate) link: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct Substitute {
    font: Font,
    line: (f64, f64),
}

pub(crate) struct Stage<'a> {
    pub(crate) scene: &'a SceneDoc,
    pub(crate) context: &'a mut Context,
    pub(crate) graphics: &'a mut dyn Graphics,
    pub(crate) fonts: Fonts,
    pub(crate) tags: Tagger,
    pub(crate) theme: Option<ThemeColors>,
    pub(crate) page_number: u64,
    pub(crate) page_count: u64,
    pub(crate) links: Vec<String>,
    running: bool,
    /// More than 0 while a rotation is active, so a link area has no place on
    /// the axes of the page.
    rotation_depth: usize,
    canvas: Canvas,
    max_pages: usize,
    output_limit: usize,
    output: usize,
    sizes: Vec<(f64, f64)>,
    pages: Vec<DisplayList>,
    annots: Vec<Annot>,
    outlines: Vec<Outline>,
    out: DisplayList,
    substitutes: Vec<(SubstituteKey, Substitute)>,
}

type SubstituteKey = (Option<FontId>, bool, bool);

impl<'a> Stage<'a> {
    pub(crate) fn new(
        scene: &'a SceneDoc,
        fonts: Fonts,
        canvas: Canvas,
        graphics: &'a mut dyn Graphics,
        max_pages: usize,
        context: &'a mut Context,
    ) -> Self {
        Self {
            scene,
            output_limit: usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX),
            context,
            graphics,
            fonts,
            tags: Tagger::default(),
            theme: None,
            page_number: 1,
            page_count: 1,
            links: Vec::new(),
            running: false,
            rotation_depth: 0,
            canvas,
            max_pages,
            output: 0,
            sizes: Vec::new(),
            pages: Vec::new(),
            annots: Vec::new(),
            outlines: Vec::new(),
            out: DisplayList::new(canvas),
            substitutes: Vec::new(),
        }
    }

    pub(crate) fn check_pages(&self, pages: usize) -> Result<()> {
        if pages <= self.max_pages {
            return Ok(());
        }
        Err(pdf_err(message(
            cold_tables::SCENE_MAX_PAGES,
            &[&self.max_pages.to_string(), &MAX_PAGE_LIMIT.to_string()],
        )))
    }

    pub(crate) fn open_page(&mut self, width: f64, height: f64) -> Result<()> {
        self.context.check_deadline()?;
        self.check_pages(self.pages.len() + 1)?;
        self.sizes.push((width, height));
        Ok(())
    }

    pub(crate) fn close_page(&mut self) -> Result<()> {
        self.tags.close(&mut self.out);
        let page = std::mem::replace(&mut self.out, DisplayList::new(self.canvas));
        self.output = self.output.saturating_add(page.byte_len());
        self.pages.push(page);
        if self.output > self.output_limit {
            return Err(pdf_err(cold_tables::text(cold_tables::SCENE_OUTPUT_LIMIT)));
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Rendered {
        let (width, height) = self.sizes.first().copied().unwrap_or((612.0, 792.0));
        Rendered {
            width,
            height,
            tree: self.tags.finish(&mut self.pages),
            page_sizes: self.sizes,
            pages: self.pages,
            annots: self.annots,
            outlines: self.outlines,
            named_dests: Vec::new(),
            fonts: self.fonts,
        }
    }

    fn page(&self) -> usize {
        self.pages.len()
    }

    #[inline(never)]
    fn page_height(&self) -> f64 {
        self.sizes.last().map_or(792.0, |(_, height)| *height)
    }

    pub(crate) fn outline(&mut self, title: &str) {
        let title = crate::text::collapse_ws(title);
        if !title.is_empty() {
            self.outlines.push(Outline {
                level: 1,
                title,
                page: self.page(),
                x: 0.0,
                y: self.page_height(),
            });
        }
    }

    pub(crate) fn mark(&mut self, mark: Mark) {
        if !self.running {
            let page = self.page();
            self.tags.mark(&mut self.out, page, mark);
        }
    }

    pub(crate) fn running(
        &mut self,
        artifact: Artifact,
        body: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.tags.close(&mut self.out);
        self.out.push(DrawOp::BeginArtifact(artifact));
        self.running = true;
        let result = body(self);
        self.running = false;
        self.out.push(DrawOp::End);
        result
    }

    pub(crate) fn record(&mut self, body: impl FnOnce(&mut Self)) -> DisplayList {
        let page = std::mem::replace(&mut self.out, DisplayList::new(self.canvas));
        body(self);
        std::mem::replace(&mut self.out, page)
    }

    pub(crate) fn place(&mut self, drawn: DisplayList) {
        self.out.append(drawn);
    }

    fn rect(&self, area: Area) -> Rect {
        [area.x, self.page_height() - area.bottom(), area.w, area.h].into()
    }

    #[inline(never)]
    fn scoped(
        &mut self,
        saved: Saved,
        matrix: Option<[f64; 6]>,
        body: &mut dyn FnMut(&mut Self) -> Result<()>,
    ) -> Result<()> {
        // A marked-content sequence and a graphics state nest completely.
        self.tags.close(&mut self.out);
        self.out.push(DrawOp::Save(saved));
        if let Some(matrix) = matrix {
            self.out.push(DrawOp::PaperTransform(matrix));
        }
        let result = body(self);
        self.tags.close(&mut self.out);
        self.out.push(DrawOp::Restore);
        result
    }

    pub(crate) fn clipped(
        &mut self,
        area: Area,
        body: &mut dyn FnMut(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.scoped(Saved::Clip(self.rect(area)), None, body)
    }

    #[inline(never)]
    pub(crate) fn turned(
        &mut self,
        degrees: f64,
        center: (f64, f64),
        body: &mut dyn FnMut(&mut Self) -> Result<()>,
    ) -> Result<()> {
        if degrees.rem_euclid(360.0) == 0.0 {
            return body(self);
        }
        let (x, y) = (center.0, self.page_height() - center.1);
        let (sin, cos) = (-degrees).to_radians().sin_cos();
        let matrix = [
            cos,
            sin,
            -sin,
            cos,
            x - x * cos + y * sin,
            y - x * sin - y * cos,
        ];
        self.rotation_depth += 1;
        let result = self.scoped(Saved::Unchanged, Some(matrix), body);
        self.rotation_depth -= 1;
        result
    }

    pub(crate) fn fill(&mut self, area: Area, color: Rgb) {
        let shape = Shape::Rect(self.rect(area));
        self.path(Pen::fill(color), shape, PaintOp::Fill);
    }

    pub(crate) fn lines(&mut self, pen: Pen, lines: &[[f64; 4]]) {
        let height = self.page_height();
        let segments = lines.iter().flat_map(|&[x1, y1, x2, y2]| {
            [
                Segment::Move((x1, height - y1).into()),
                Segment::Line((x2, height - y2).into()),
            ]
        });
        let shape = Shape::Segments(segments.collect());
        self.path(pen, shape, PaintOp::Stroke);
    }

    fn path(&mut self, pen: Pen, shape: Shape, paint: PaintOp) {
        self.out.push(DrawOp::Path(Path { pen, shape, paint }));
    }

    pub(crate) fn segments(&mut self, pen: Pen, segments: Vec<Segment>, paint: PaintOp) {
        self.path(pen, Shape::Segments(segments), paint);
    }

    pub(crate) fn point(&self, x: f64, y: f64) -> crate::display::Point {
        (x, self.page_height() - y).into()
    }

    pub(crate) fn border(&mut self, border: &Border, [x1, y1, x2, y2]: [f64; 4], scale: f64) {
        let color = self.color(border.color, BLACK);
        let width = (points(border.width) * scale).clamp(0.2, 12.0);
        let across = if y1 == y2 { (0.0, 1.0) } else { (1.0, 0.0) };
        let shifted = |by: f64| {
            let (dx, dy) = (across.0 * by, across.1 * by);
            [x1 + dx, y1 + dy, x2 + dx, y2 + dy]
        };
        let pen = Pen::stroke(color, width).with_ends(Cap::Butt, Join::Miter);
        match border.style.basic() {
            BasicBorder::Double => {
                let thin = (width / 3.0).max(0.2);
                let pen = Pen::stroke(color, thin).with_ends(Cap::Butt, Join::Miter);
                self.lines(pen, &[shifted(-thin), shifted(thin)]);
            }
            BasicBorder::Dotted => {
                self.lines(pen, &dashes([x1, y1, x2, y2], width, width));
            }
            BasicBorder::Dashed => {
                let long = (3.0 * width).max(2.0 * scale);
                self.lines(pen, &dashes([x1, y1, x2, y2], long, long * 0.6));
            }
            BasicBorder::Solid => {
                let square = Pen::stroke(color, width).with_ends(Cap::Square, Join::Miter);
                self.lines(square, &[[x1, y1, x2, y2]]);
            }
        }
    }

    pub(crate) fn color(&self, color: ColorRef, auto: Rgb) -> Rgb {
        match color {
            ColorRef::Rgb { color } | ColorRef::ThemedRgb { color, .. } => color_rgb(color),
            ColorRef::Theme { theme, tint, shade } => {
                let Some(colors) = &self.theme else {
                    return auto;
                };
                let (tint, shade) = (f64::from(tint) / 255.0, f64::from(shade) / 255.0);
                color_rgb(colors.get(theme)).map(|c| (c * shade).mul_add(tint, 1.0 - tint))
            }
            _ => auto,
        }
    }

    pub(crate) fn paint(&self, paint: &Paint, auto: Rgb) -> (Rgb, f64) {
        (self.color(paint.color, auto), part(paint.opacity))
    }

    pub(crate) fn image(&mut self, url: &str, area: Area) -> Result<bool> {
        let graphic = self.graphics.image(self.context, url, "")?;
        if let Some(graphic) = graphic {
            let rect = self.rect(area);
            self.out.push(DrawOp::Image {
                index: graphic.index,
                rect,
            });
        }
        Ok(graphic.is_some())
    }

    pub(crate) fn image_size(&mut self, url: &str) -> Result<Option<(f64, f64)>> {
        let graphic = self.graphics.image(self.context, url, "")?;
        Ok(graphic.map(|graphic| graphic.natural))
    }

    pub(crate) fn svg(&mut self, body: &str, area: Area) -> Result<bool> {
        let (w, h) = (area.w.max(0.01).to_string(), area.h.max(0.01).to_string());
        let mut head = String::new();
        push_parts(
            &mut head,
            &[
                r#"<svg xmlns="http://www.w3.org/2000/svg" width=""#,
                &w,
                r#"" height=""#,
                &h,
                r#"" viewBox="0 0 "#,
                &w,
                " ",
                &h,
                r#"">"#,
            ],
        );
        let mut url = String::from("data:image/svg+xml,");
        for part in [head.as_str(), body, "</svg>"] {
            for c in part.chars() {
                match c {
                    '%' => url.push_str("%25"),
                    '#' => url.push_str("%23"),
                    _ => url.push(c),
                }
            }
        }
        self.image(&url, area)
    }

    pub(crate) fn look(&mut self, format: &RunFormat, scale: f64) -> Result<Look> {
        let fonts = &format.fonts;
        let face = fonts.ascii.or(fonts.h_ansi).or(fonts.east_asia);
        let substitute = self.substitute(face, format.bold, format.italic)?;
        let full = points(format.size.get()).clamp(1.0, MAX_FONT_SIZE) * scale;
        let (size, rise) = match format.baseline {
            Baseline::Super => (full * SCRIPT_SIZE, full * 0.33),
            Baseline::Sub => (full * SCRIPT_SIZE, full * -0.14),
            _ => (full, 0.0),
        };
        Ok(Look {
            font: substitute.font,
            size,
            line: substitute.line,
            color: self.color(format.color, BLACK),
            underline: format.underline.is_some(),
            strike: format.strike != Strike::None,
            highlight: format.highlight.map(color_rgb),
            rise: rise + signed_points(format.position) * scale,
            spacing: signed_points(format.spacing) * scale,
            link: None,
        })
    }

    fn substitute(&mut self, face: Option<FontId>, bold: bool, italic: bool) -> Result<Substitute> {
        let key = (face, bold, italic);
        if let Some((_, found)) = self.substitutes.iter().find(|(k, _)| *k == key) {
            return Ok(*found);
        }
        let mut found = Substitute {
            font: Font::pick(bold, italic, false),
            line: Metrics::of("").line(),
        };
        if let Some(face) = face {
            let name = &self.scene.font(face).name;
            let family = self
                .fonts
                .resolve_family(&[FamilyName::Literal(name.to_string())]);
            let mono = family.is_some_and(|id| self.fonts.family_mono(id));
            found.font = Font::pick(bold, italic, mono).with_family(family);
            found.line = Metrics::of(name).line();
            self.fonts.prepare_stack(found.font)?;
        }
        self.substitutes.push((key, found));
        Ok(found)
    }

    pub(crate) fn text(
        &mut self,
        text: &str,
        look: &Look,
        (x, y): (f64, f64),
        width: f64,
        dir: Direction,
    ) {
        let y = y - look.rise;
        if let Some(color) = look.highlight {
            let area = Area::new(x, y - look.size * 0.9, width, look.size * 1.15);
            self.fill(area, color);
        }
        let at = (x, self.page_height() - y);
        let object = self
            .fonts
            .text_object(text, look.font, look.size, look.color, at, dir, 1.0, false);
        if let Some(mut object) = object {
            if look.spacing != 0.0 {
                for run in &mut object.runs {
                    run.letter_spacing = Some(look.spacing);
                }
            }
            self.out.push(DrawOp::Text(object));
        }
        let thickness = (look.size * 0.05).max(0.25);
        let rules = [(look.underline, 0.12), (look.strike, -0.28)];
        for (_, offset) in rules.into_iter().filter(|(on, _)| *on) {
            let y = y + look.size * offset;
            self.lines(Pen::stroke(look.color, thickness), &[[x, y, x + width, y]]);
        }
    }

    /// Makes `area` a link of the structure element `elem`. A turned area
    /// has no place on the axes of the page, so it gets no link.
    pub(crate) fn link(&mut self, elem: usize, link: usize, contents: &str, area: Area) {
        let Some(url) = self.links.get(link).filter(|_| self.rotation_depth == 0) else {
            return;
        };
        let rect = self.rect(area);
        self.tags.add_annot(elem, self.annots.len());
        self.annots.push(Annot {
            page: self.page(),
            rect: [
                area.x,
                rect.origin.block_from_end,
                area.right(),
                rect.origin.block_from_end + area.h,
            ],
            contents: contents.trim().to_owned(),
            action: Action::Uri(url.clone()),
            elem: Some(elem),
        });
    }

    pub(crate) fn takes_links(&self) -> bool {
        self.rotation_depth == 0 && !self.running
    }
}

fn dashes([x1, y1, x2, y2]: [f64; 4], on: f64, off: f64) -> Vec<[f64; 4]> {
    const MAX_DASHES: f64 = 2000.0;
    let length = (x2 - x1).hypot(y2 - y1);
    let step = (on + off).max(length / MAX_DASHES);
    if step <= 0.0 {
        return Vec::new();
    }
    let on = on / (on + off) * step;
    let (dx, dy) = ((x2 - x1) / length, (y2 - y1) / length);
    let count = (length / step).ceil() as usize;
    (0..count)
        .map(|index| {
            let from = index as f64 * step;
            let to = (from + on).min(length);
            [x1 + dx * from, y1 + dy * from, x1 + dx * to, y1 + dy * to]
        })
        .collect()
}
