use std::f64::consts::SQRT_2;
use std::ops::Range;
use std::rc::Rc;

use weavon_core::SortCold as _;

use crate::content::Item;
use crate::error::Result;
use crate::font::{Font, StandardFont};
use crate::geometry::{Bounds, Matrix};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Name, ObjRef, Object};
use crate::overlay::Overlay;
use crate::sort::sorted_by;
use crate::syntax::is_one_of;
use crate::text;

pub(crate) struct Glyph {
    pub(crate) item: usize,
    pub(crate) part: usize,
    pub(crate) bytes: Range<usize>,
    pub(crate) text: String,
    pub(crate) bounds: Bounds,
    pub(crate) origin: (f64, f64),
    pub(crate) height: f64,
    pub(crate) tj_advance: f64,
    pub(crate) is_soft_hyphen: bool,
}

pub(crate) enum Mark {
    /// The painting operation of a path: the box of the path on the page
    /// and the index of its first operation.
    Path {
        first: usize,
        bounds: Bounds,
        clip: bool,
        fill_pattern: Option<Name>,
        stroke_pattern: Option<Name>,
    },
    PatternPaint {
        name: Name,
        bounds: Bounds,
        glyphs: Range<usize>,
    },
    /// An image XObject or an inline image, with the box of its unit
    /// square on the page.
    Image(Bounds),
    /// A form XObject with the matrix from its space to the page.
    Form {
        name: Name,
        r: ObjRef,
        ctm: Matrix,
    },
    Shading {
        clip: Bounds,
    },
    Marked {
        glyphs: Range<usize>,
        items: Range<usize>,
        actual_text: Option<String>,
    },
}

pub(crate) struct Walk {
    pub(crate) unmapped: usize,
    pub(crate) unmapped_fonts: CosSet<(Option<ObjRef>, Name)>,
    pub(crate) glyphs: Vec<Glyph>,
    pub(crate) marks: Vec<(usize, Mark)>,
}

/// The fonts and the XObjects that walks of one document read, by their
/// objects. An XObject is a form with its matrix, or `None` for an image.
#[derive(Default)]
pub(crate) struct Fonts {
    fonts: CosMap<ObjRef, Rc<Font>>,
    xobjects: CosMap<ObjRef, Option<Matrix>>,
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Option<Rc<Font>>,
    font_key: (Option<ObjRef>, Name),
    size: f64,
    char_spacing: f64,
    word_spacing: f64,
    scale: f64,
    leading: f64,
    rise: f64,
    line_width: f64,
    stroke: Stroke,
    clip: Clip,
    fill_pattern: Option<Name>,
    stroke_pattern: Option<Name>,
    text_render: i64,
}

#[derive(Clone, Copy)]
struct Stroke {
    cap: i64,
    join: i64,
    miter_limit: f64,
}

impl Stroke {
    /// The farthest point of the outline of a stroke from its path, in
    /// half line widths (ISO 32000-1, 8.4.3.3 to 8.4.3.5).
    fn reach(self, joins: bool) -> f64 {
        let cap = if self.cap == 2 { SQRT_2 } else { 1.0 };
        let join = if joins && self.join == 0 {
            self.miter_limit.max(1.0)
        } else {
            1.0
        };
        cap.max(join)
    }
}

#[derive(Clone, Copy)]
enum Clip {
    Page,
    Inside(Bounds),
    Nowhere,
}

struct Text {
    matrix: Matrix,
    line: Matrix,
}

pub(crate) fn walk(
    overlay: &Overlay<'_, '_>,
    items: &[Item],
    resources: &Dict,
    ctm: Matrix,
    fonts: &mut Fonts,
) -> Result<Walk> {
    let mut walker = Walker {
        overlay,
        resources,
        fonts,
        state: State {
            ctm,
            font: None,
            font_key: (None, Name::default()),
            size: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            line_width: 1.0,
            stroke: Stroke {
                cap: 0,
                join: 0,
                miter_limit: 10.0,
            },
            clip: Clip::Page,
            fill_pattern: None,
            stroke_pattern: None,
            text_render: 0,
        },
        saved: Vec::new(),
        text: Text {
            matrix: Matrix::IDENTITY,
            line: Matrix::IDENTITY,
        },
        path: None,
        marked: Vec::new(),
        out: Walk {
            unmapped: 0,
            unmapped_fonts: CosSet::new(),
            glyphs: Vec::new(),
            marks: Vec::new(),
        },
    };
    for (index, item) in items.iter().enumerate() {
        if index % 1024 == 0 {
            overlay.limits().check()?;
        }
        match item {
            Item::Op { operands, operator } => walker.op(index, operator, operands)?,
            Item::Image { .. } => {
                let bounds = walker.state.ctm.bounds(Bounds::new(0.0, 0.0, 1.0, 1.0));
                walker.out.marks.push((index, Mark::Image(bounds)));
            }
        }
    }
    for open in std::mem::take(&mut walker.marked).into_iter().flatten() {
        walker.close_marked(&open, items.len());
    }
    walker.out.marks.sort_cold_by_key(|(idx, _)| *idx);
    Ok(walker.out)
}

struct Walker<'w, 'o, 'd, 's> {
    overlay: &'o Overlay<'d, 's>,
    resources: &'w Dict,
    fonts: &'w mut Fonts,
    state: State,
    saved: Vec<State>,
    text: Text,
    path: Option<OpenPath>,
    marked: Vec<Option<OpenMarked>>,
    out: Walk,
}

#[derive(Clone, Copy)]
struct OpenPath {
    first: usize,
    bounds: Bounds,
    clip: bool,
    drawn: bool,
    joins: bool,
}

struct OpenMarked {
    item: usize,
    first_glyph: usize,
    actual_text: Option<String>,
}

fn numbers<const N: usize>(operands: &[Object]) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    if operands.len() < N {
        return None;
    }
    for (slot, operand) in out.iter_mut().zip(&operands[operands.len() - N..]) {
        *slot = operand.as_number().filter(|value| value.is_finite())?;
    }
    Some(out)
}

impl Walker<'_, '_, '_, '_> {
    fn op(&mut self, index: usize, operator: &[u8], operands: &[Object]) -> Result<()> {
        let state = &mut self.state;
        match operator {
            b"q" => self.saved.push(state.clone()),
            b"Q" => {
                if let Some(saved) = self.saved.pop() {
                    self.state = saved;
                }
            }
            b"cm" => {
                if let Some(values) = numbers::<6>(operands) {
                    state.ctm = Matrix(values).then(state.ctm);
                }
            }
            b"w" => state.line_width = numbers::<1>(operands).map_or(1.0, |[width]| width.abs()),
            b"J" => state.stroke.cap = numbers::<1>(operands).map_or(0, |[cap]| cap as i64),
            b"j" => state.stroke.join = numbers::<1>(operands).map_or(0, |[join]| join as i64),
            b"M" => {
                state.stroke.miter_limit = numbers::<1>(operands).map_or(10.0, |[limit]| limit);
            }
            b"cs" | b"g" | b"rg" | b"k" | b"sc" => state.fill_pattern = None,
            b"CS" | b"G" | b"RG" | b"K" | b"SC" => state.stroke_pattern = None,
            b"scn" => {
                state.fill_pattern = match operands.last() {
                    Some(Object::Name(name)) => Some(name.clone()),
                    _ => None,
                };
            }
            b"SCN" => {
                state.stroke_pattern = match operands.last() {
                    Some(Object::Name(name)) => Some(name.clone()),
                    _ => None,
                };
            }
            b"Tr" => state.text_render = numbers::<1>(operands).map_or(0, |[mode]| mode as i64),
            b"BT" => {
                self.text.matrix = Matrix::IDENTITY;
                self.text.line = Matrix::IDENTITY;
            }
            b"Tf" => {
                if let ([Object::Name(name), ..], Some([size])) = (operands, numbers::<1>(operands))
                {
                    state.size = size;
                    let name = name.clone();
                    self.state.font = Some(self.font(&name)?);
                }
            }
            b"Tc" => state.char_spacing = numbers::<1>(operands).map_or(0.0, |[value]| value),
            b"Tw" => state.word_spacing = numbers::<1>(operands).map_or(0.0, |[value]| value),
            b"Tz" => state.scale = numbers::<1>(operands).map_or(1.0, |[value]| value / 100.0),
            b"TL" => state.leading = numbers::<1>(operands).map_or(0.0, |[value]| value),
            b"Ts" => state.rise = numbers::<1>(operands).map_or(0.0, |[value]| value),
            b"Td" | b"TD" => {
                if let Some([x, y]) = numbers::<2>(operands) {
                    if operator == b"TD" {
                        state.leading = -y;
                    }
                    self.next_line(x, y);
                }
            }
            b"Tm" => {
                if let Some(values) = numbers::<6>(operands) {
                    self.text.matrix = Matrix(values);
                    self.text.line = Matrix(values);
                }
            }
            b"T*" => self.next_line(0.0, -self.state.leading),
            b"Tj" => {
                let first = self.out.glyphs.len();
                self.show_operand(index, operands, 0);
                self.record_text_patterns(index, first);
            }
            b"'" => {
                let first = self.out.glyphs.len();
                self.next_line(0.0, -self.state.leading);
                self.show_operand(index, operands, 0);
                self.record_text_patterns(index, first);
            }
            b"\"" => {
                let first = self.out.glyphs.len();
                if let Some([word, char_spacing]) = numbers::<2>(&operands[..operands.len().min(2)])
                {
                    self.state.word_spacing = word;
                    self.state.char_spacing = char_spacing;
                }
                self.next_line(0.0, -self.state.leading);
                self.show_operand(index, operands, 2);
                self.record_text_patterns(index, first);
            }
            b"TJ" => {
                let Some(Object::Array(parts)) = operands.first() else {
                    return Ok(());
                };
                let first = self.out.glyphs.len();
                for (part, value) in parts.iter().enumerate() {
                    match value {
                        Object::String(string) => self.show(index, part, &string.bytes),
                        number => {
                            if let Some(adjust) =
                                number.as_number().filter(|value| value.is_finite())
                            {
                                let shift = -adjust / 1000.0 * self.state.size * self.state.scale;
                                self.text.matrix =
                                    Matrix::translate(shift, 0.0).then(self.text.matrix);
                            }
                        }
                    }
                }
                self.record_text_patterns(index, first);
            }
            b"m" => self.extend_path(index, operands, 2, false),
            b"l" => self.extend_path(index, operands, 2, true),
            b"c" => self.extend_path(index, operands, 6, true),
            b"v" | b"y" => self.extend_path(index, operands, 4, true),
            b"re" => {
                if let Some([x, y, width, height]) = numbers::<4>(operands) {
                    let corners = [
                        (x, y),
                        (x + width, y),
                        (x, y + height),
                        (x + width, y + height),
                    ];
                    for (x, y) in corners {
                        self.add_point(index, x, y);
                    }
                    self.close_subpath(true);
                }
            }
            b"h" => self.close_subpath(false),
            b"W" | b"W*" => {
                if let Some(path) = &mut self.path {
                    path.clip = true;
                }
            }
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                self.finish_path(index, operator);
            }
            b"sh" => {
                let clip = match self.state.clip {
                    Clip::Page => Some(Bounds::new(
                        f64::NEG_INFINITY,
                        f64::NEG_INFINITY,
                        f64::INFINITY,
                        f64::INFINITY,
                    )),
                    Clip::Inside(clip) => Some(clip),
                    Clip::Nowhere => None,
                };
                if let Some(clip) = clip {
                    self.out.marks.push((index, Mark::Shading { clip }));
                }
            }
            b"Do" => {
                if let Some(Object::Name(name)) = operands.first() {
                    self.paint(index, name)?;
                }
            }
            b"BMC" => self.marked.push(None),
            b"BDC" => {
                let actual_text = self.actual_text_operand(operands)?;
                self.marked.push(Some(OpenMarked {
                    item: index,
                    first_glyph: self.out.glyphs.len(),
                    actual_text,
                }));
            }
            b"EMC" => {
                if let Some(Some(open)) = self.marked.pop() {
                    self.close_marked(&open, index);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn finish_path(&mut self, index: usize, operator: &[u8]) {
        if is_one_of(operator, "s b b*") {
            self.close_subpath(false);
        }
        let Some(OpenPath {
            first,
            bounds,
            clip,
            joins,
            ..
        }) = self.path.take()
        else {
            return;
        };
        if clip {
            self.state.clip = match self.state.clip {
                Clip::Page => Clip::Inside(bounds),
                Clip::Inside(old) => old.intersection(bounds).map_or(Clip::Nowhere, Clip::Inside),
                Clip::Nowhere => Clip::Nowhere,
            };
        }
        let [a, b, c, d, _, _] = self.state.ctm.0;
        let mut half = self.state.line_width / 2.0;
        if is_one_of(operator, "S s B B* b b*") {
            half *= self.state.stroke.reach(joins);
        }
        let (pad_x, pad_y) = (half * a.hypot(c), half * b.hypot(d));
        let bounds = Bounds::new(
            bounds.x0 - pad_x,
            bounds.y0 - pad_y,
            bounds.x1 + pad_x,
            bounds.y1 + pad_y,
        );
        let fills = is_one_of(operator, "f F f* B B* b b*");
        let strokes = is_one_of(operator, "S s B B* b b*");
        let fill_pattern = fills.then(|| self.state.fill_pattern.clone()).flatten();
        let stroke_pattern = strokes.then(|| self.state.stroke_pattern.clone()).flatten();
        self.out.marks.push((
            index,
            Mark::Path {
                first,
                bounds,
                clip,
                fill_pattern,
                stroke_pattern,
            },
        ));
    }

    fn close_marked(&mut self, open: &OpenMarked, end: usize) {
        let mark = Mark::Marked {
            glyphs: open.first_glyph..self.out.glyphs.len(),
            items: open.item + 1..end,
            actual_text: open.actual_text.clone(),
        };
        self.out.marks.push((open.item, mark));
    }

    fn actual_text_operand(&self, operands: &[Object]) -> Result<Option<String>> {
        let properties = match operands.get(1) {
            Some(Object::Dict(dict)) => Some(dict.clone()),
            Some(Object::Name(name)) => {
                let named = self
                    .overlay
                    .dict(self.resources.get(b"Properties"))?
                    .unwrap_or_default();
                self.overlay.dict(named.get(name.as_bytes()))?
            }
            _ => None,
        };
        let Some(dict) = properties else {
            return Ok(None);
        };
        let Some(Object::String(value)) = self.overlay.object(dict.get(b"ActualText"))? else {
            return Ok(None);
        };
        Ok(Some(text::decode(&value.bytes)))
    }

    fn next_line(&mut self, x: f64, y: f64) {
        self.text.line = Matrix::translate(x, y).then(self.text.line);
        self.text.matrix = self.text.line;
    }

    fn extend_path(&mut self, index: usize, operands: &[Object], count: usize, segment: bool) {
        let values: Vec<f64> = operands
            .iter()
            .rev()
            .take(count)
            .rev()
            .filter_map(Object::as_number)
            .collect();
        for &[x, y] in values.as_chunks::<2>().0 {
            self.add_point(index, x, y);
        }
        if let Some(path) = &mut self.path {
            path.joins |= segment && path.drawn;
            path.drawn = segment;
        }
    }

    fn close_subpath(&mut self, joins: bool) {
        if let Some(path) = &mut self.path {
            path.joins |= joins || path.drawn;
            path.drawn = false;
        }
    }

    fn add_point(&mut self, index: usize, x: f64, y: f64) {
        let (x, y) = self.state.ctm.apply(x, y);
        let point = Bounds::new(x, y, x, y);
        self.path = Some(match self.path {
            Some(path) => OpenPath {
                bounds: path.bounds.union(point),
                ..path
            },
            None => OpenPath {
                first: index,
                bounds: point,
                clip: false,
                drawn: false,
                joins: false,
            },
        });
    }

    fn font(&mut self, name: &Name) -> Result<Rc<Font>> {
        let overlay = self.overlay;
        let fonts = overlay
            .dict(self.resources.get(b"Font"))?
            .unwrap_or_default();
        let value = fonts.get(name.as_bytes());
        self.state.font_key = match value {
            Some(Object::Ref(r)) => (Some(*r), Name::default()),
            _ => (None, name.clone()),
        };
        if let Some(Object::Ref(r)) = value
            && let Some(font) = self.fonts.fonts.get(r)
        {
            return Ok(Rc::clone(font));
        }
        let font = match overlay.dict(value)? {
            Some(dict) => Rc::new(Font::load(overlay, &dict)?),
            None => Rc::new(Font::standard(StandardFont::Helvetica)),
        };
        if let Some(Object::Ref(r)) = value {
            self.fonts.fonts.insert(*r, Rc::clone(&font));
        }
        Ok(font)
    }

    fn show_operand(&mut self, index: usize, operands: &[Object], part: usize) {
        if let Some(Object::String(string)) = operands.get(part) {
            self.show(index, part, &string.bytes);
        }
    }

    fn record_text_patterns(&mut self, index: usize, first_glyph: usize) {
        let end_glyph = self.out.glyphs.len();
        if first_glyph == end_glyph {
            return;
        }
        let fills = matches!(self.state.text_render, 0 | 2 | 4 | 6);
        let strokes = matches!(self.state.text_render, 1 | 2 | 5 | 6);
        let fill = fills.then(|| self.state.fill_pattern.clone()).flatten();
        let stroke = strokes.then(|| self.state.stroke_pattern.clone()).flatten();
        if fill.is_none() && stroke.is_none() {
            return;
        }
        let Some(bounds) = self.out.glyphs[first_glyph..end_glyph]
            .iter()
            .map(|glyph| glyph.bounds)
            .reduce(Bounds::union)
        else {
            return;
        };
        for name in [fill, stroke].into_iter().flatten() {
            self.out.marks.push((
                index,
                Mark::PatternPaint {
                    name,
                    bounds,
                    glyphs: first_glyph..end_glyph,
                },
            ));
        }
    }

    fn show(&mut self, index: usize, part: usize, bytes: &[u8]) {
        let state = &self.state;
        let font = state
            .font
            .clone()
            .unwrap_or_else(|| Rc::new(Font::standard(StandardFont::Helvetica)));
        let size = state.size;
        let glyphs = font.glyphs(bytes);
        if !matches!(state.text_render, 3 | 7) && size != 0.0 && state.scale != 0.0 {
            let missing = glyphs
                .iter()
                .filter(|glyph| glyph.text.is_empty() || glyph.text == "\u{FFFD}")
                .count();
            let leader = missing == glyphs.len()
                && missing >= 4
                && glyphs
                    .windows(3)
                    .all(|w| bytes[w[0].bytes.clone()] == bytes[w[2].bytes.clone()]);
            if missing != 0 && !leader {
                self.out.unmapped += missing;
                self.out.unmapped_fonts.insert(state.font_key.clone());
            }
        }
        for glyph in glyphs {
            let state = &self.state;
            let render = Matrix([size * state.scale, 0.0, 0.0, size, 0.0, state.rise])
                .then(self.text.matrix)
                .then(state.ctm);
            let width = glyph.width / 1000.0;
            let shape = Bounds::new(0.0, font.descent / 1000.0, width, font.ascent / 1000.0);
            let spacing = state.char_spacing + if glyph.space { state.word_spacing } else { 0.0 };
            let tj_advance = if size == 0.0 {
                -glyph.width
            } else {
                -(glyph.width + spacing * 1000.0 / size)
            };
            let (x, y) = render.apply(0.0, 0.0);
            let (top_x, top_y) = render.apply(0.0, 1.0);
            let is_soft_hyphen = self
                .marked
                .iter()
                .flatten()
                .any(|open| open.actual_text.as_deref() == Some("\u{00AD}"));
            self.out.glyphs.push(Glyph {
                item: index,
                part,
                bytes: glyph.bytes,
                text: glyph.text,
                bounds: render.bounds(shape),
                origin: (x, y),
                height: (top_x - x).hypot(top_y - y),
                tj_advance,
                is_soft_hyphen,
            });
            let advance = (width * size + spacing) * state.scale;
            self.text.matrix = Matrix::translate(advance, 0.0).then(self.text.matrix);
        }
    }

    fn paint(&mut self, index: usize, name: &Name) -> Result<()> {
        let overlay = self.overlay;
        let xobjects = overlay
            .dict(self.resources.get(b"XObject"))?
            .unwrap_or_default();
        let value = xobjects.get(name.as_bytes());
        let known = value
            .and_then(Object::as_reference)
            .and_then(|r| Some((r, *self.fonts.xobjects.get(&r)?)));
        let Some((r, form)) = (match known {
            Some(known) => Some(known),
            None => self.xobject(value)?,
        }) else {
            return Ok(());
        };
        let mark = match form {
            Some(matrix) => Mark::Form {
                name: name.clone(),
                r,
                ctm: matrix.then(self.state.ctm),
            },
            None => Mark::Image(self.state.ctm.bounds(Bounds::new(0.0, 0.0, 1.0, 1.0))),
        };
        self.out.marks.push((index, mark));
        Ok(())
    }

    fn xobject(&mut self, value: Option<&Object>) -> Result<Option<(ObjRef, Option<Matrix>)>> {
        let overlay = self.overlay;
        let Some((r, stream)) = overlay.stream(value)? else {
            return Ok(None);
        };
        let form = match stream.dict.has_name(b"Subtype", b"Form") {
            true => Some(
                overlay
                    .array(stream.dict.get(b"Matrix"))?
                    .and_then(|values| Matrix::from_objects(&values))
                    .unwrap_or(Matrix::IDENTITY),
            ),
            false => None,
        };
        if let Some(Object::Ref(r)) = value {
            self.fonts.xobjects.insert(*r, form);
        }
        Ok(Some((r, form)))
    }
}

pub(crate) fn joined(glyphs: &[Glyph]) -> String {
    let mut text = String::new();
    let mut before: Option<&Glyph> = None;
    for glyph in glyphs {
        if let Some(before) = before {
            let height = before.height.max(glyph.height).max(1.0);
            let gap = glyph.origin.0 - before.bounds.x1;
            let is_new_line = (glyph.origin.1 - before.origin.1).abs() > 0.35 * height;
            if is_new_line || gap.abs() > height {
                text.push('\n');
            } else if gap > 0.18 * height {
                text.push(' ');
            }
        }
        text.push_str(&glyph.text);
        before = Some(glyph);
    }
    text
}

pub(crate) fn reading_order(glyphs: &[Glyph]) -> Vec<usize> {
    let line = |glyph: &Glyph| {
        let step = (glyph.height / 2.0).max(1.0);
        (-glyph.origin.1 / step).round()
    };
    sorted_by((0..glyphs.len()).collect(), |&a, &b| {
        let (a, b) = (&glyphs[a], &glyphs[b]);
        line(a)
            .total_cmp(&line(b))
            .then(a.origin.0.total_cmp(&b.origin.0))
    })
}

fn is_same_line(a: &Glyph, b: &Glyph) -> bool {
    let height = a.height.max(b.height).max(1.0);
    (a.origin.1 - b.origin.1).abs() <= 0.35 * height
}

fn is_word_gap(left: &Glyph, right: &Glyph) -> bool {
    let height = left.height.max(right.height).max(1.0);
    let gap = right.origin.0 - left.bounds.x1;
    gap > 0.18 * height || gap.abs() > height
}

pub(crate) fn line_end_hyphens(glyphs: &[Glyph], order: &[usize]) -> Vec<bool> {
    let mut skip = vec![false; order.len()];
    for (pos, &at) in order.iter().enumerate() {
        let glyph = &glyphs[at];
        if glyph.is_soft_hyphen || glyph.text == "\u{00AD}" {
            skip[pos] = true;
            continue;
        }
        if !matches!(glyph.text.as_str(), "-" | "\u{2010}") {
            continue;
        }
        let Some(prev_pos) = order[..pos]
            .iter()
            .rposition(|&i| !glyphs[i].text.trim().is_empty())
        else {
            continue;
        };
        let prev = &glyphs[order[prev_pos]];
        if !is_same_line(prev, glyph) || is_word_gap(prev, glyph) {
            continue;
        }
        let Some(rel_next) = order[pos + 1..]
            .iter()
            .position(|&i| !glyphs[i].text.trim().is_empty())
        else {
            continue;
        };
        let next_pos = pos + 1 + rel_next;
        let next = &glyphs[order[next_pos]];
        if is_same_line(glyph, next) {
            continue;
        }
        let mut stem_parts = Vec::new();
        let mut cur_pos = prev_pos;
        let mut right = glyph;
        loop {
            let cur = &glyphs[order[cur_pos]];
            if cur.text.trim().is_empty() || !is_same_line(cur, right) || is_word_gap(cur, right) {
                break;
            }
            stem_parts.push(cur.text.as_str());
            if stem_parts.len() >= 64 || cur_pos == 0 {
                break;
            }
            right = cur;
            cur_pos -= 1;
        }
        stem_parts.reverse();
        let stem: String = stem_parts.concat();

        let mut after = String::new();
        let mut left = next;
        after.push_str(&next.text);
        for &idx in order[next_pos + 1..].iter().take(63) {
            let cur = &glyphs[idx];
            if cur.text.trim().is_empty() || !is_same_line(left, cur) || is_word_gap(left, cur) {
                break;
            }
            after.push_str(&cur.text);
            left = cur;
        }
        if crate::hyphen::should_dehyphenate_line_break(&stem, &after) {
            skip[pos] = true;
        }
    }
    skip
}

pub(crate) fn extracted_text(
    glyphs: &[Glyph],
    actual_spans: &[(Range<usize>, String)],
    order: &[usize],
) -> String {
    let mut span_for: Vec<Option<usize>> = vec![None; glyphs.len()];
    for (span_idx, (range, _)) in actual_spans.iter().enumerate() {
        if range.is_empty() {
            continue;
        }
        let end = range.end.min(glyphs.len());
        for slot in &mut span_for[range.start.min(end)..end] {
            if slot.is_none() {
                *slot = Some(span_idx);
            }
        }
    }
    let mut emitted_span = vec![false; actual_spans.len()];
    let mut out = String::new();
    let mut before: Option<&Glyph> = None;
    for &at in order {
        let glyph = &glyphs[at];
        let text = match span_for[at] {
            Some(span_idx) => {
                if emitted_span[span_idx] {
                    continue;
                }
                emitted_span[span_idx] = true;
                actual_spans[span_idx].1.as_str()
            }
            None => glyph.text.as_str(),
        };
        if let Some(prev) = before {
            let height = prev.height.max(glyph.height).max(1.0);
            let gap = glyph.origin.0 - prev.bounds.x1;
            let is_new_line = (glyph.origin.1 - prev.origin.1).abs() > 0.35 * height;
            if is_new_line || gap.abs() > height {
                out.push('\n');
            } else if gap > 0.18 * height {
                out.push(' ');
            }
        }
        out.push_str(text);
        before = Some(glyph);
    }
    out
}

pub(crate) const MAX_PATTERN_TILES: usize = 256;

pub(crate) struct TilingPattern {
    pub(crate) bbox: Bounds,
    pub(crate) x_step: f64,
    pub(crate) y_step: f64,
    pub(crate) matrix: Matrix,
}

pub(crate) enum TileSpan {
    Tiles(Vec<Matrix>),
    TooMany,
}

impl TilingPattern {
    pub(crate) fn from_dict(overlay: &Overlay<'_, '_>, dict: &Dict) -> Result<Option<Self>> {
        if dict.get_int(b"PatternType") != Some(1) {
            return Ok(None);
        }
        let Some(bbox) = overlay
            .array(dict.get(b"BBox"))?
            .and_then(|values| Bounds::from_objects(&values))
        else {
            return Ok(None);
        };
        let x_step = overlay
            .object(dict.get(b"XStep"))?
            .and_then(|v| v.as_number())
            .filter(|v| v.is_finite() && *v != 0.0);
        let y_step = overlay
            .object(dict.get(b"YStep"))?
            .and_then(|v| v.as_number())
            .filter(|v| v.is_finite() && *v != 0.0);
        let (Some(x_step), Some(y_step)) = (x_step, y_step) else {
            return Ok(None);
        };
        let matrix = overlay
            .array(dict.get(b"Matrix"))?
            .and_then(|values| Matrix::from_objects(&values))
            .unwrap_or(Matrix::IDENTITY);
        Ok(Some(TilingPattern {
            bbox,
            x_step,
            y_step,
            matrix,
        }))
    }

    pub(crate) fn tile_matrices(&self, paint_bounds: Bounds, base_ctm: Matrix) -> TileSpan {
        if !paint_bounds.is_finite() {
            return TileSpan::TooMany;
        }
        let pattern_to_page = self.matrix.then(base_ctm);
        let Some(page_to_pattern) = pattern_to_page.invert() else {
            return TileSpan::TooMany;
        };
        let p_bounds = page_to_pattern.bounds(paint_bounds);
        if !p_bounds.is_finite() {
            return TileSpan::TooMany;
        }
        let sx = self.x_step.abs();
        let sy = self.y_step.abs();
        let kx_min = ((p_bounds.x0 - self.bbox.x1) / sx).ceil();
        let kx_max = ((p_bounds.x1 - self.bbox.x0) / sx).floor();
        let ky_min = ((p_bounds.y0 - self.bbox.y1) / sy).ceil();
        let ky_max = ((p_bounds.y1 - self.bbox.y0) / sy).floor();
        if !kx_min.is_finite() || !kx_max.is_finite() || !ky_min.is_finite() || !ky_max.is_finite()
        {
            return TileSpan::TooMany;
        }
        if kx_min > kx_max || ky_min > ky_max {
            return TileSpan::Tiles(Vec::new());
        }
        let nx = (kx_max - kx_min) + 1.0;
        let ny = (ky_max - ky_min) + 1.0;
        if nx * ny > MAX_PATTERN_TILES as f64 {
            return TileSpan::TooMany;
        }
        let (kx_min, kx_max) = (kx_min as i64, kx_max as i64);
        let (ky_min, ky_max) = (ky_min as i64, ky_max as i64);
        let mut out = Vec::with_capacity((nx * ny) as usize);
        for kx in kx_min..=kx_max {
            for ky in ky_min..=ky_max {
                let tile = Matrix::translate(kx as f64 * sx, ky as f64 * sy).then(pattern_to_page);
                out.push(tile);
            }
        }
        TileSpan::Tiles(out)
    }

    pub(crate) fn cell_regions(&self, bounds: Bounds, base_ctm: Matrix) -> Option<Vec<Bounds>> {
        let TileSpan::Tiles(matrices) = self.tile_matrices(bounds, base_ctm) else {
            return None;
        };
        let mut cells = Vec::with_capacity(matrices.len());
        for tile_ctm in matrices {
            let inv = tile_ctm.invert()?;
            if let Some(clipped) = inv.bounds(bounds).intersection(self.bbox) {
                cells.push(clipped);
            }
        }
        Some(cells)
    }
}
