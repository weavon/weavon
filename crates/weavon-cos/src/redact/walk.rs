//! The first pass over a content stream: the glyphs that it shows, with
//! their text and their boxes on the page, and the paths, images and forms
//! that it paints (ISO 32000-1, 8.4, 9.3 and 9.4).

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::rc::Rc;

use crate::content::Item;
use crate::error::Result;
use crate::font::{Font, StandardFont};
use crate::geometry::{Bounds, Matrix};
use crate::object::{Dict, Name, ObjRef, Object};
use crate::overlay::Overlay;

/// One glyph that a text operation shows.
pub(crate) struct Glyph {
    /// The index of the operation.
    pub(crate) item: usize,
    /// The index of the string in the operands of `Tj`, `'` and `"`, or in
    /// the array of `TJ`.
    pub(crate) part: usize,
    /// The bytes of the code in the string.
    pub(crate) bytes: Range<usize>,
    pub(crate) text: String,
    /// The box on the page, from the descent to the ascent of the font.
    pub(crate) bounds: Bounds,
    /// The start of the glyph on the baseline, on the page.
    pub(crate) origin: (f64, f64),
    /// The height of the text on the page, which groups glyphs into lines.
    pub(crate) height: f64,
    /// The `TJ` number whose displacement is the advance of the glyph.
    pub(crate) adjust: f64,
}

/// What an operation paints, other than text.
pub(crate) enum Mark {
    /// The painting operation of a path: the box of the path on the page
    /// and the index of its first operation.
    Path {
        first: usize,
        bounds: Bounds,
        clip: bool,
    },
    /// An image XObject or an inline image, with the box of its unit
    /// square on the page.
    Image(Bounds),
    /// A form XObject with the matrix from its space to the page.
    Form { name: Name, r: ObjRef, ctm: Matrix },
    /// A `BDC` operation and the glyphs before its `EMC`.
    Marked(Range<usize>),
}

pub(crate) struct Walk {
    pub(crate) glyphs: Vec<Glyph>,
    pub(crate) marks: BTreeMap<usize, Mark>,
}

/// The fonts that a run has read, by reference.
#[derive(Default)]
pub(crate) struct Fonts(HashMap<ObjRef, Rc<Font>>);

#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Option<Rc<Font>>,
    size: f64,
    char_spacing: f64,
    word_spacing: f64,
    scale: f64,
    leading: f64,
    rise: f64,
    line_width: f64,
}

struct Text {
    matrix: Matrix,
    line: Matrix,
}

/// Walks `items`, which use the resources `resources`, with the matrix
/// `ctm` from their space to the page.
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
            size: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            line_width: 1.0,
        },
        saved: Vec::new(),
        text: Text {
            matrix: Matrix::IDENTITY,
            line: Matrix::IDENTITY,
        },
        path: None,
        marked: Vec::new(),
        out: Walk {
            glyphs: Vec::new(),
            marks: BTreeMap::new(),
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
                walker.out.marks.insert(index, Mark::Image(bounds));
            }
        }
    }
    Ok(walker.out)
}

struct Walker<'w, 'o, 'd, 's> {
    overlay: &'o Overlay<'d, 's>,
    resources: &'w Dict,
    fonts: &'w mut Fonts,
    state: State,
    saved: Vec<State>,
    text: Text,
    /// The first operation and the box of the path in construction, and
    /// whether a `W` clips with it.
    path: Option<(usize, Bounds, bool)>,
    /// The open `BDC` operations, with the number of glyphs before each.
    marked: Vec<Option<(usize, usize)>>,
    out: Walk,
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
            b"Tj" => self.show_operand(index, operands, 0),
            b"'" => {
                self.next_line(0.0, -self.state.leading);
                self.show_operand(index, operands, 0);
            }
            b"\"" => {
                if let Some([word, char_spacing]) = numbers::<2>(&operands[..operands.len().min(2)])
                {
                    self.state.word_spacing = word;
                    self.state.char_spacing = char_spacing;
                }
                self.next_line(0.0, -self.state.leading);
                self.show_operand(index, operands, 2);
            }
            b"TJ" => {
                let Some(Object::Array(parts)) = operands.first() else {
                    return Ok(());
                };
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
            }
            b"m" | b"l" => self.extend_path(index, operands, 2),
            b"c" => self.extend_path(index, operands, 6),
            b"v" | b"y" => self.extend_path(index, operands, 4),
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
                }
            }
            b"h" => {}
            b"W" | b"W*" => {
                if let Some(path) = &mut self.path {
                    path.2 = true;
                }
            }
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                if let Some((first, bounds, clip)) = self.path.take() {
                    let ctm = self.state.ctm.0;
                    let scale = (ctm[0] * ctm[3] - ctm[1] * ctm[2]).abs().sqrt();
                    let pad = self.state.line_width * scale / 2.0;
                    let bounds = Bounds::new(
                        bounds.x0 - pad,
                        bounds.y0 - pad,
                        bounds.x1 + pad,
                        bounds.y1 + pad,
                    );
                    self.out.marks.insert(
                        index,
                        Mark::Path {
                            first,
                            bounds,
                            clip,
                        },
                    );
                }
            }
            b"Do" => {
                if let Some(Object::Name(name)) = operands.first() {
                    self.paint(index, name)?;
                }
            }
            b"BMC" => self.marked.push(None),
            b"BDC" => self.marked.push(Some((index, self.out.glyphs.len()))),
            b"EMC" => {
                if let Some(Some((start, glyphs))) = self.marked.pop() {
                    let range = glyphs..self.out.glyphs.len();
                    self.out.marks.insert(start, Mark::Marked(range));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn next_line(&mut self, x: f64, y: f64) {
        self.text.line = Matrix::translate(x, y).then(self.text.line);
        self.text.matrix = self.text.line;
    }

    fn extend_path(&mut self, index: usize, operands: &[Object], count: usize) {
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
    }

    fn add_point(&mut self, index: usize, x: f64, y: f64) {
        let (x, y) = self.state.ctm.apply(x, y);
        let point = Bounds::new(x, y, x, y);
        self.path = Some(match self.path {
            Some((first, bounds, clip)) => (first, bounds.union(point), clip),
            None => (index, point, false),
        });
    }

    fn font(&mut self, name: &Name) -> Result<Rc<Font>> {
        let overlay = self.overlay;
        let fonts = overlay
            .dict(self.resources.get(b"Font"))?
            .unwrap_or_default();
        let value = fonts.get(name.as_bytes());
        if let Some(Object::Ref(r)) = value
            && let Some(font) = self.fonts.0.get(r)
        {
            return Ok(Rc::clone(font));
        }
        let font = match overlay.dict(value)? {
            Some(dict) => Rc::new(Font::load(overlay, &dict)?),
            None => Rc::new(Font::standard(StandardFont::Helvetica)),
        };
        if let Some(Object::Ref(r)) = value {
            self.fonts.0.insert(*r, Rc::clone(&font));
        }
        Ok(font)
    }

    fn show_operand(&mut self, index: usize, operands: &[Object], part: usize) {
        if let Some(Object::String(string)) = operands.get(part) {
            self.show(index, part, &string.bytes);
        }
    }

    fn show(&mut self, index: usize, part: usize, bytes: &[u8]) {
        let state = &self.state;
        let font = state
            .font
            .clone()
            .unwrap_or_else(|| Rc::new(Font::standard(StandardFont::Helvetica)));
        let size = state.size;
        for glyph in font.glyphs(bytes) {
            let state = &self.state;
            let render = Matrix([size * state.scale, 0.0, 0.0, size, 0.0, state.rise])
                .then(self.text.matrix)
                .then(state.ctm);
            let width = glyph.width / 1000.0;
            let shape = Bounds::new(0.0, font.descent / 1000.0, width, font.ascent / 1000.0);
            let spacing = state.char_spacing + if glyph.space { state.word_spacing } else { 0.0 };
            let adjust = if size == 0.0 {
                -glyph.width
            } else {
                -(glyph.width + spacing * 1000.0 / size)
            };
            let (x, y) = render.apply(0.0, 0.0);
            let (top_x, top_y) = render.apply(0.0, 1.0);
            self.out.glyphs.push(Glyph {
                item: index,
                part,
                bytes: glyph.bytes,
                text: glyph.text,
                bounds: render.bounds(shape),
                origin: (x, y),
                height: (top_x - x).hypot(top_y - y),
                adjust,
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
        let Some((r, stream)) = overlay.stream(xobjects.get(name.as_bytes()))? else {
            return Ok(());
        };
        let mark = if stream.dict.has_name(b"Subtype", b"Form") {
            let matrix = overlay
                .array(stream.dict.get(b"Matrix"))?
                .and_then(|values| Matrix::from_objects(&values))
                .unwrap_or(Matrix::IDENTITY);
            Mark::Form {
                name: name.clone(),
                r,
                ctm: matrix.then(self.state.ctm),
            }
        } else {
            Mark::Image(self.state.ctm.bounds(Bounds::new(0.0, 0.0, 1.0, 1.0)))
        };
        self.out.marks.insert(index, mark);
        Ok(())
    }
}

/// Returns the glyph indices in reading order: by line from the top of the
/// page, then from left to right.
pub(crate) fn reading_order(glyphs: &[Glyph]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..glyphs.len()).collect();
    let line = |glyph: &Glyph| {
        let step = (glyph.height / 2.0).max(1.0);
        (-glyph.origin.1 / step).round()
    };
    order.sort_by(|&a, &b| {
        let (a, b) = (&glyphs[a], &glyphs[b]);
        line(a)
            .total_cmp(&line(b))
            .then(a.origin.0.total_cmp(&b.origin.0))
    });
    order
}
