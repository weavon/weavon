use std::rc::Rc;

use weavon_cos::{Dict, Indirect, Name, Object, Page, Rect, StreamRef};

use super::Source;
use super::font::Font;
use super::geometry::{Extent, IDENTITY, Matrix, Point, Side, apply, length, product, scale, turn};
use super::ink::{Blend, Color, Ink, Light, is_dark, most};
use super::path::Path;
use super::text::{Run, Text};
use super::thin::{ThinLine, WIDE_LINE};
use crate::budget::Budget;
use crate::error::{Result, TrustError};
use crate::lexer::{Lexer, Token, is_whitespace, string_bytes};

/// The looks of `/AP`. A reader draws the last two while the pointer is on
/// the annotation.
pub(super) const LOOKS: [&[u8]; 3] = [b"N", b"R", b"D"];
const MAX_FORM_DEPTH: usize = 8;
const MAX_SAVED_STATES: usize = 256;
const MAX_VEILS: usize = 1024;
const ROUND_SHAPE_CURVES: usize = 4;
const LEAST_SLANT: f64 = 0.1;
const LEAST_CONTRAST: f64 = 0.25;
const LEAST_FONT_SIZE: f64 = 2.0;
const LEAST_CHARACTER_WIDTH: f64 = 0.2;
const TYPICAL_CHARACTER_WIDTH: f64 = 0.5;
const MOST_CHARACTER_WIDTH: f64 = 0.8;
const LEAST_TJ_GAP: f64 = 500.0;
const VALUES_PER_PART: usize = 32;
const VALUES_PER_SIDE: usize = 8;

#[derive(Debug, Default)]
pub(super) struct Paint {
    pub(super) text: Text,
    pub(super) covers_all: bool,
    pub(super) veils: Vec<Veil>,
    pub(super) thin_lines: Vec<ThinLine>,
    is_opaque: bool,
    has_plain_text: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Veil {
    pub(super) extent: Extent,
    pub(super) light: Light,
}

impl Paint {
    pub(super) fn opaque() -> Self {
        Paint {
            is_opaque: true,
            ..Paint::default()
        }
    }

    pub(super) fn layers(veils: Vec<Veil>) -> Self {
        Paint {
            veils,
            ..Paint::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.is_opaque
            && !self.has_plain_text
            && self.veils.is_empty()
            && self.thin_lines.is_empty()
    }

    pub(super) fn hides(&self) -> bool {
        self.is_opaque || self.has_plain_text
    }

    pub(super) fn hides_more_than_text(&self) -> bool {
        self.is_opaque
    }
}

#[derive(Clone)]
struct State {
    matrix: Matrix,
    line_width: f64,
    fill: Ink,
    stroke: Ink,
    blend: Blend,
    is_partial: bool,
    known_view: Option<Extent>,
    font: Rc<Font>,
    text: TextState,
}

#[derive(Clone, Copy)]
struct TextState {
    matrix: Matrix,
    line: Matrix,
    size: f64,
    character_gap: f64,
    word_gap: f64,
    width: f64,
    leading: f64,
    rise: f64,
    mode: f64,
}

impl State {
    fn new(matrix: Matrix, known_view: Option<Extent>) -> Self {
        let black = Ink::new(Some(Color::BLACK), 1.0);
        State {
            matrix,
            line_width: 1.0,
            fill: black,
            stroke: black,
            blend: Blend::Normal,
            is_partial: false,
            known_view,
            font: Rc::new(Font::UNKNOWN),
            text: TextState {
                matrix: IDENTITY,
                line: IDENTITY,
                size: 0.0,
                character_gap: 0.0,
                word_gap: 0.0,
                width: 1.0,
                leading: 0.0,
                rise: 0.0,
                mode: 0.0,
            },
        }
    }

    fn keep_in_view(&mut self, area: Option<Extent>) {
        let both = self.known_view.zip(area);
        self.known_view = both.map(|(view, area)| view.common(area));
    }
}

impl TextState {
    fn move_line(&mut self, x: f64, y: f64) {
        self.line = product([1.0, 0.0, 0.0, 1.0, x, y], self.line);
        self.matrix = self.line;
    }

    fn advance(&mut self, distance: f64) {
        let step = [1.0, 0.0, 0.0, 1.0, distance * self.width, 0.0];
        self.matrix = product(step, self.matrix);
    }

    fn character(&self, matrix: Matrix) -> Matrix {
        let size = [self.size * self.width, 0.0, 0.0, self.size, 0.0, self.rise];
        product(size, product(self.matrix, matrix))
    }
}

struct Ground {
    path: Path,
    is_even_odd: bool,
    extent: Extent,
    known_view: Option<Extent>,
    ink: Ink,
    blend: Blend,
}

pub(super) fn appearances(
    source: Source<'_, '_>,
    annotation: &Dict,
    look: &[u8],
    budget: &mut Budget,
) -> Result<Vec<StreamRef>> {
    let doc = source.doc;
    let looks = budget.dict(doc, annotation.get(b"AP"))?;
    let Some(look) = looks.as_ref().and_then(|looks| looks.get(look)) else {
        return Ok(Vec::new());
    };
    let look = budget.resolve(doc, look)?;
    if let Some(stream) = look.as_stream() {
        return Ok(vec![stream.clone()]);
    }
    let state = annotation.get_name(b"AS");
    let mut found = Vec::new();
    for (name, stream) in look.dict().into_iter().flat_map(Dict::iter) {
        if state.is_none_or(|state| state == name) {
            found.extend(budget.resolve(doc, stream)?.as_stream().cloned());
        }
    }
    Ok(found)
}

pub(super) fn paint(
    source: Source<'_, '_>,
    annotation: &Dict,
    look: &[u8],
    rect: Rect,
    budget: &mut Budget,
) -> Result<Paint> {
    let [x0, y0, x1, y1] = rect.coords();
    let streams = appearances(source, annotation, look, budget)?;
    let mut painter = Painter::new(source, budget, Target::Look(rect));
    for stream in streams {
        let matrix = painter.matrix_of(&stream.dict)?;
        let bounds = painter.box_of(&stream.dict)?;
        let bounds = bounds.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let Some(extent) = Extent::of_box(bounds, matrix) else {
            continue;
        };
        let [width, height] = extent.size();
        let [low_x, low_y] = extent.low;
        let (across, up) = ((x1 - x0) / width, (y1 - y0) / height);
        let to_rect = [across, 0.0, 0.0, up, x0 - low_x * across, y0 - low_y * up];
        let matrix = product(matrix, to_rect);
        let state = State {
            is_partial: annotation.get(b"OC").is_some(),
            ..State::new(matrix, Path::rectangle(bounds, matrix).as_rectangle())
        };
        painter.stream(&stream, &Dict::new(), state, 0)?;
    }
    Ok(painter.paint)
}

pub(super) fn paint_lines(
    source: Source<'_, '_>,
    area: Rect,
    path: &Path,
    width: f64,
    ink: Ink,
    budget: &mut Budget,
) -> Result<Paint> {
    let mut painter = Painter::new(source, budget, Target::Look(area));
    let state = State {
        line_width: width,
        stroke: ink,
        ..State::new(IDENTITY, None)
    };
    painter.stroke(path, &state)?;
    Ok(painter.paint)
}

pub(super) fn has_drawings(
    source: Source<'_, '_>,
    page: &Page,
    areas: &[Rect],
    budget: &mut Budget,
) -> Result<Vec<bool>> {
    let doc = source.doc;
    let contents = page.get(b"Contents");
    let mut parts = budget.array(doc, contents)?;
    if parts.is_empty() {
        parts.extend(contents.cloned());
    }
    let mut painter = Painter::new(source, budget, Target::Page(areas));
    let mut content = Vec::new();
    for part in parts {
        if let Some(stream) = painter.budget.resolve(doc, &part)?.as_stream() {
            content.extend(painter.decode(stream)?.unwrap_or_default());
            content.push(b'\n');
        }
    }
    let resources = painter.budget.dict(doc, page.get(b"Resources"))?;
    let resources = resources.unwrap_or_default();
    painter.content(&content, &resources, State::new(IDENTITY, None), 0)?;
    Ok(painter.has_drawing)
}

#[derive(Clone, Copy)]
enum Target<'d> {
    Look(Rect),
    Page(&'d [Rect]),
}

struct Painter<'d, 's> {
    source: Source<'d, 's>,
    budget: &'d mut Budget,
    target: Target<'d>,
    has_layers: bool,
    paint: Paint,
    grounds: Vec<Ground>,
    has_drawing: Vec<bool>,
}

#[derive(Default)]
struct Strings {
    items: Vec<PlacedString>,
    are_in_array: bool,
}

struct PlacedString {
    operands_before: usize,
    bytes: Vec<u8>,
}

impl<'d, 's> Painter<'d, 's> {
    fn new(source: Source<'d, 's>, budget: &'d mut Budget, target: Target<'d>) -> Self {
        let areas = match target {
            Target::Look(_) => 0,
            Target::Page(areas) => areas.len(),
        };
        Painter {
            source,
            budget,
            target,
            has_layers: false,
            paint: Paint::default(),
            grounds: Vec::new(),
            has_drawing: vec![false; areas],
        }
    }

    fn matrix_of(&mut self, form: &Dict) -> Result<Matrix> {
        let numbers = self.budget.numbers(self.source.doc, form.get(b"Matrix"))?;
        Ok(numbers.try_into().unwrap_or(IDENTITY))
    }

    fn box_of(&mut self, form: &Dict) -> Result<Option<[f64; 4]>> {
        let numbers = self.budget.numbers(self.source.doc, form.get(b"BBox"))?;
        Ok(numbers.try_into().ok())
    }

    fn give_up(&mut self) {
        self.paint.is_opaque = true;
        self.paint.text.give_up();
    }

    /// Returns the last operands, as a reader does when there are more than
    /// the operator needs.
    fn last<const N: usize>(&mut self, operands: &[f64]) -> Option<[f64; N]> {
        let last = operands.last_chunk().copied();
        if last.is_none() {
            self.give_up();
        }
        last
    }

    fn decode(&mut self, stream: &StreamRef) -> Result<Option<Vec<u8>>> {
        match self
            .source
            .doc
            .decode_stream(stream)
            .map_err(TrustError::from)
        {
            Err(error) if error.is_damage() => Ok(None),
            content => {
                let content = content?;
                self.budget.take(content.len())?;
                Ok(Some(content))
            }
        }
    }

    fn stream(
        &mut self,
        stream: &StreamRef,
        outer: &Dict,
        state: State,
        depth: usize,
    ) -> Result<()> {
        let Some(content) = self.decode(stream)? else {
            self.give_up();
            return Ok(());
        };
        let own = self
            .budget
            .dict(self.source.doc, stream.dict.get(b"Resources"))?;
        self.content(&content, own.as_ref().unwrap_or(outer), state, depth)
    }

    fn content(
        &mut self,
        content: &[u8],
        resources: &Dict,
        mut state: State,
        depth: usize,
    ) -> Result<()> {
        let mut saved: Vec<State> = Vec::new();
        let mut operands: Vec<f64> = Vec::new();
        let mut names: Vec<Vec<u8>> = Vec::new();
        let mut strings = Strings::default();
        let mut path = Path::default();
        let mut lexer = Lexer::new(content, 0);
        while let Some((place, token)) = lexer.next() {
            let operator = match token {
                Token::Name(name) => {
                    names.push(name);
                    continue;
                }
                Token::HexString | Token::LiteralString => {
                    if !strings.are_in_array {
                        strings.items.clear();
                    }
                    strings.items.push(PlacedString {
                        operands_before: operands.len(),
                        bytes: string_bytes(&content[place]),
                    });
                    continue;
                }
                Token::ArrayStart => {
                    operands.clear();
                    strings = Strings {
                        are_in_array: true,
                        ..Strings::default()
                    };
                    continue;
                }
                Token::Word(word) if is_number(word) => {
                    operands.push(number(word).unwrap_or_else(|| {
                        self.give_up();
                        0.0
                    }));
                    continue;
                }
                Token::Word(word) => word,
                _ => continue,
            };
            let name = names.last().map(Vec::as_slice).unwrap_or_default();
            match operator {
                b"q" if saved.len() == MAX_SAVED_STATES => {
                    self.give_up();
                    return Ok(());
                }
                b"q" => saved.push(state.clone()),
                b"Q" => state = saved.pop().unwrap_or(state),
                b"cm" => {
                    if let Some(matrix) = self.last(&operands) {
                        state.matrix = product(matrix, state.matrix);
                    }
                }
                b"w" => state.line_width = operands.last().map_or(1.0, |width| width.abs()),
                b"gs" => {
                    let entry = self.resource(resources, b"ExtGState", name)?;
                    self.graphics_state(&entry.unwrap_or_default(), &mut state)?;
                }
                b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re" => {
                    self.budget.take(VALUES_PER_SIDE)?;
                    self.extend(&mut path, operator, &operands, state.matrix);
                }
                b"W" | b"W*" => {
                    path.end();
                    state.is_partial = true;
                    state.keep_in_view(path.as_rectangle());
                }
                b"BDC" => self.has_layers = true,
                b"g" | b"rg" | b"k" => state.fill.set_device_color(&operands),
                b"G" | b"RG" | b"K" => state.stroke.set_device_color(&operands),
                b"cs" => state.fill.set_space(is_device(name)),
                b"CS" => state.stroke.set_space(is_device(name)),
                b"sc" | b"scn" => state.fill.set_color(&operands),
                b"SC" | b"SCN" => state.stroke.set_color(&operands),
                b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"S" | b"s" | b"n" => {
                    if matches!(operator, b"b" | b"b*" | b"s") {
                        path.close();
                    }
                    if matches!(operator[0], b'f' | b'F' | b'B' | b'b') {
                        path.end();
                        self.fill(&path, operator.ends_with(b"*"), &state)?;
                    }
                    if matches!(operator[0], b'B' | b'b' | b'S' | b's') {
                        self.stroke(&path, &state)?;
                    }
                    path = Path::default();
                }
                b"Tf" => {
                    let font = self.resource(resources, b"Font", name)?;
                    state.font = Rc::new(match &font {
                        Some(font) => Font::read(self.source, font, self.budget)?,
                        None => Font::UNKNOWN,
                    });
                    state.text.size = operands.last().copied().unwrap_or_default();
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    self.show(operator, &strings, &operands, &mut state)?;
                }
                b"BT" | b"Tm" | b"Td" | b"TD" | b"T*" | b"Tc" | b"Tw" | b"Tz" | b"TL" | b"Ts"
                | b"Tr" => self.text_state(operator, &operands, &mut state.text),
                b"sh" => self.image(&state)?,
                b"BI" => {
                    self.give_up();
                    let Some(end) = end_of_image(content, lexer.at()) else {
                        return Ok(());
                    };
                    lexer.seek(end);
                }
                b"Do" => self.object(resources, name, state.clone(), depth)?,
                _ => {}
            }
            operands.clear();
            names.clear();
            strings = Strings::default();
        }
        Ok(())
    }

    fn extend(&mut self, path: &mut Path, operator: &[u8], operands: &[f64], matrix: Matrix) {
        let points = match operator {
            b"h" => return path.close(),
            b"re" => {
                if let Some([x, y, width, height]) = self.last(operands) {
                    path.add_rectangle([x, y, x + width, y + height], matrix);
                }
                return;
            }
            b"m" | b"l" => 1,
            b"c" => 3,
            _ => 2,
        };
        let Some(first) = operands.len().checked_sub(2 * points) else {
            return self.give_up();
        };
        let (points, _) = operands[first..].as_chunks::<2>();
        let points: Vec<Point> = points.iter().map(|&point| apply(matrix, point)).collect();
        match operator {
            b"m" => path.move_to(points[0]),
            b"l" => path.line_to(points[0]),
            _ => path.curve_to(&points),
        }
    }

    fn text_state(&mut self, operator: &[u8], operands: &[f64], text: &mut TextState) {
        match operator {
            b"BT" => (text.matrix, text.line) = (IDENTITY, IDENTITY),
            b"T*" => text.move_line(0.0, -text.leading),
            b"Tm" => {
                if let Some(matrix) = self.last(operands) {
                    (text.matrix, text.line) = (matrix, matrix);
                }
            }
            b"Td" | b"TD" => {
                if let Some([x, y]) = self.last(operands) {
                    if operator == b"TD" {
                        text.leading = -y;
                    }
                    text.move_line(x, y);
                }
            }
            _ => {
                let Some([number]) = self.last(operands) else {
                    return;
                };
                match operator {
                    b"Tc" => text.character_gap = number,
                    b"Tw" => text.word_gap = number,
                    b"Tz" => text.width = number / 100.0,
                    b"TL" => text.leading = number,
                    b"Ts" => text.rise = number,
                    _ => text.mode = number,
                }
            }
        }
    }

    fn value(&mut self, object: Option<&Object>) -> Result<Option<Object>> {
        let Some(object) = object else {
            return Ok(None);
        };
        let value = self.budget.resolve(self.source.doc, object)?;
        let value = value.as_object().filter(|value| **value != Object::Null);
        Ok(value.cloned())
    }

    fn resource(&mut self, resources: &Dict, category: &[u8], name: &[u8]) -> Result<Option<Dict>> {
        let doc = self.source.doc;
        let entries = self.budget.dict(doc, resources.get(category))?;
        let entry = entries.as_ref().and_then(|entries| entries.get(name));
        self.budget.dict(doc, entry)
    }

    fn object(
        &mut self,
        resources: &Dict,
        name: &[u8],
        mut state: State,
        depth: usize,
    ) -> Result<()> {
        let doc = self.source.doc;
        let objects = self.budget.dict(doc, resources.get(b"XObject"))?;
        let object = objects.as_ref().and_then(|objects| objects.get(name));
        let object = object.map(|object| self.budget.resolve(doc, object));
        let object = object.transpose()?;
        match object.as_ref().and_then(Indirect::as_stream) {
            Some(form) if form.dict.has_name(b"Subtype", b"Form") => {
                if depth == MAX_FORM_DEPTH {
                    self.give_up();
                    return Ok(());
                }
                state.matrix = product(self.matrix_of(&form.dict)?, state.matrix);
                state.is_partial = true;
                let bounds = self.box_of(&form.dict)?;
                let is_shown = form.dict.get(b"OC").is_none();
                state.keep_in_view(
                    bounds
                        .filter(|_| is_shown)
                        .and_then(|bounds| Path::rectangle(bounds, state.matrix).as_rectangle()),
                );
                self.stream(form, resources, state, depth + 1)
            }
            // A reader can find a missing object in the resources of the page.
            _ => self.image(&state),
        }
    }

    fn graphics_state(&mut self, entry: &Dict, state: &mut State) -> Result<()> {
        if let Some(blend) = entry.get(b"BM") {
            let modes = self.budget.array(self.source.doc, Some(blend))?;
            let first = self.value(Some(modes.first().unwrap_or(blend)))?;
            let first = first.as_ref().and_then(Object::as_name).map(Name::as_bytes);
            state.blend = match first {
                Some(b"Normal" | b"Compatible") => Blend::Normal,
                Some(b"Multiply" | b"Darken") => Blend::Multiply,
                _ => Blend::Other,
            };
        }
        for (key, ink) in [(b"ca", &mut state.fill), (b"CA", &mut state.stroke)] {
            if let Some(opacity) = self.value(entry.get(key))? {
                ink.opacity = opacity.as_number().unwrap_or(1.0).clamp(0.0, 1.0);
            }
        }
        if let Some(width) = self.value(entry.get(b"LW"))? {
            state.line_width = width.as_number().unwrap_or(f64::INFINITY).abs();
        }
        if let Some(mask) = entry.get(b"SMask") {
            let mask = self.budget.resolve(self.source.doc, mask)?;
            let mask = mask.as_object().and_then(Object::as_name);
            if mask.is_none_or(|name| name.as_bytes() != b"None") {
                state.is_partial = true;
                state.known_view = None;
            }
        }
        if entry.get(b"Font").is_some() {
            state.font = Rc::new(Font::UNKNOWN);
        }
        Ok(())
    }

    fn mark_drawings(&mut self, path: &Path, ink: Ink, state: &State) -> Result<()> {
        let (Target::Page(areas), Some(extent)) = (self.target, path.extent()) else {
            return Ok(());
        };
        let is_white = state.blend == Blend::Normal && ink.known_color.is_some_and(Color::is_white);
        for (index, &area) in areas.iter().enumerate() {
            let part = Extent::from(area);
            if self.has_drawing[index] || !extent.touches(part) {
                continue;
            }
            self.budget.take(path.len())?;
            let is_background = path.curves <= ROUND_SHAPE_CURVES && extent.covers(area);
            let mut lines = path.lines.iter();
            let is_line_in_area = |&line: &Side| is_slanted(line) && part.part_of(line).is_some();
            let is_wide = extent.size().iter().all(|&side| side >= WIDE_LINE);
            self.has_drawing[index] = path.curves > 0 && !is_background
                || !is_white && lines.any(is_line_in_area)
                || !is_white && is_wide && part.holds_all(extent);
        }
        Ok(())
    }

    fn fill(&mut self, path: &Path, is_even_odd: bool, state: &State) -> Result<()> {
        self.mark_drawings(path, state.fill, state)?;
        let (Target::Look(rect), Some(extent)) = (self.target, path.extent()) else {
            return Ok(());
        };
        let light = state.fill.light(state.blend);
        self.budget.take(self.paint.text.runs() * path.len())?;
        let touches = |area: Extent| path.touches(area, is_even_odd);
        self.paint.text.cover(light, touches);

        let [width, height] = extent.size();
        let Extent { low, high } = extent;
        let [x, y] = extent.center();
        if width.min(height) < WIDE_LINE {
            let side = match width >= height {
                true => [[low[0], y], [high[0], y]],
                false => [[x, low[1]], [x, high[1]]],
            };
            self.thin(&[side], width.min(height), state.fill, state)?;
        } else {
            self.shape(extent, light);
            self.paint.covers_all |= is_dark(light)
                && path.as_rectangle().is_some_and(|area| area.covers(rect))
                && !state.is_partial
                && !self.has_layers
                && state.fill.known_color.is_some()
                && state.fill.opacity >= 1.0;
        }
        self.budget.take(path.len() * VALUES_PER_SIDE)?;
        self.grounds.push(Ground {
            path: path.clone(),
            is_even_odd,
            extent,
            known_view: state.known_view,
            ink: state.fill,
            blend: state.blend,
        });
        Ok(())
    }

    fn stroke(&mut self, path: &Path, state: &State) -> Result<()> {
        self.mark_drawings(path, state.stroke, state)?;
        let (Target::Look(_), Some(extent)) = (self.target, path.extent()) else {
            return Ok(());
        };
        let width = state.line_width * scale(state.matrix);
        let light = state.stroke.light(state.blend);
        self.budget.take(self.paint.text.runs() * path.len())?;
        self.paint.text.cover(light, |area| {
            let area = area.grown(width / 2.0);
            path.drawn().any(|line| area.part_of(line).is_some())
        });
        if width < WIDE_LINE {
            let lines: Vec<Side> = path.drawn().collect();
            self.thin(&lines, width, state.stroke, state)
        } else {
            self.shape(extent.grown(width), light);
            Ok(())
        }
    }

    fn shape(&mut self, extent: Extent, light: Light) {
        if light.iter().all(|&part| part >= 1.0) {
            return;
        }
        if !is_dark(light) && self.paint.veils.len() < MAX_VEILS {
            self.paint.veils.push(Veil { extent, light });
        } else {
            self.paint.is_opaque = true;
        }
    }

    fn thin(&mut self, lines: &[Side], width: f64, ink: Ink, state: &State) -> Result<()> {
        let strength = 1.0 - most(ink.light(state.blend));
        if strength <= 0.0 {
            return Ok(());
        }
        let erases_letters = ink.known_color.is_none_or(Color::is_white);
        self.paint.is_opaque |= erases_letters;
        self.budget.take(lines.len() * VALUES_PER_PART)?;
        let seen = |&line: &Side| match state.known_view {
            Some(view) => view.part_of(line),
            None => Some(line),
        };
        let lines = lines.iter().filter_map(seen);
        let lines = lines.map(|line| ThinLine::new(line, width, strength));
        self.paint.thin_lines.extend(lines);
        Ok(())
    }

    fn image(&mut self, state: &State) -> Result<()> {
        if let Target::Look(rect) = self.target {
            let ink = Ink::new(None, state.fill.opacity);
            let light = ink.light(state.blend);
            self.shape(rect.into(), light);
            self.paint.text.cover(light, |_| true);
            self.grounds.push(Ground {
                path: Path::rectangle(rect.coords(), IDENTITY),
                is_even_odd: false,
                extent: rect.into(),
                known_view: Some(rect.into()),
                ink,
                blend: state.blend,
            });
            self.budget.take(VALUES_PER_PART)?;
        }
        Ok(())
    }

    fn show(
        &mut self,
        operator: &[u8],
        strings: &Strings,
        operands: &[f64],
        state: &mut State,
    ) -> Result<()> {
        if strings.are_in_array != (operator == b"TJ") {
            self.give_up();
            return Ok(());
        }
        if operator != b"TJ" {
            if operator == b"\""
                && let Some([word_gap, character_gap]) = self.last(operands)
            {
                state.text.word_gap = word_gap;
                state.text.character_gap = character_gap;
            }
            if operator != b"Tj" {
                state.text.move_line(0.0, -state.text.leading);
            }
            return match strings.items.last() {
                Some(string) => self.string(&string.bytes, state),
                None => Ok(()),
            };
        }
        let mut read = 0;
        for string in &strings.items {
            let gap: f64 = operands[read..string.operands_before].iter().sum();
            read = string.operands_before;
            if gap.abs() >= LEAST_TJ_GAP {
                state.text.advance(-gap / 1000.0 * state.text.size);
            }
            self.string(&string.bytes, state)?;
        }
        Ok(())
    }

    fn string(&mut self, bytes: &[u8], state: &mut State) -> Result<()> {
        let Target::Look(rect) = self.target else {
            return Ok(());
        };
        let text = state.text;
        let character = text.character(state.matrix);
        if !bytes.is_empty() {
            let [_, y0, _, y1] = rect.coords();
            let is_plain = state.font.is_plain(bytes)
                && state.fill.known_color.is_some_and(Color::is_dark)
                && text.mode == 0.0
                && scale(character) <= y1 - y0;
            match is_plain {
                true => self.paint.has_plain_text = true,
                false => self.paint.is_opaque = true,
            }
        }
        let count = bytes.len() as f64;
        let spaces = bytes.iter().filter(|&&byte| byte == b' ').count() as f64;
        let gaps = text.character_gap * (count - 1.0).max(0.0) + text.word_gap * spaces;
        self.add_visible_text(bytes, character, gaps * text.width, state)?;
        state
            .text
            .advance(gaps + text.character_gap + count * LEAST_CHARACTER_WIDTH * text.size);
        Ok(())
    }

    fn add_visible_text(
        &mut self,
        bytes: &[u8],
        character: Matrix,
        gaps: f64,
        state: &State,
    ) -> Result<()> {
        self.budget.take(VALUES_PER_PART)?;
        let ink = match state.text.mode {
            0.0 | 2.0 => state.fill,
            1.0 => state.stroke,
            3.0 => return Ok(()),
            _ => {
                self.paint.text.give_up();
                return Ok(());
            }
        };
        let (Some(text), Some(view), false) =
            (state.font.decode(bytes), state.known_view, self.has_layers)
        else {
            self.paint.text.give_up();
            return Ok(());
        };
        let start = apply(character, [TYPICAL_CHARACTER_WIDTH / 2.0, 0.35]);
        let Some((ground, has_background)) = self.ground(start)? else {
            self.paint.text.give_up();
            return Ok(());
        };
        let Some(color) = ink.over(ground, state.blend) else {
            self.paint.text.give_up();
            return Ok(());
        };
        let (across, up) = (turn(character, [1.0, 0.0]), turn(character, [0.0, 1.0]));
        let size = (across[0] * up[1] - across[1] * up[0]).abs() / length(across).max(length(up));
        let is_legible = size >= LEAST_FONT_SIZE && color.contrast(ground) >= LEAST_CONTRAST;
        let area = |width: f64| {
            let width = bytes.len() as f64 * width;
            Extent::of_box([0.0, 0.0, width, 0.5], character)
        };
        let (Some(area), Some(widest)) =
            (area(TYPICAL_CHARACTER_WIDTH), area(MOST_CHARACTER_WIDTH))
        else {
            return Ok(());
        };
        if !is_legible && !bytes.is_empty() {
            return Ok(());
        }
        let gaps = turn(product(state.text.matrix, state.matrix), [gaps, 0.0]);
        let end = [start[0] + gaps[0], start[1] + gaps[1]];
        let is_in_view = view.holds(start) && view.holds(end) || spans_view(view, widest, across);
        self.paint.text.add(Run {
            text,
            start,
            across,
            up,
            area,
            light: [1.0; 3],
            is_in_view,
            has_background,
        });
        Ok(())
    }

    fn ground(&mut self, point: Point) -> Result<Option<(Color, bool)>> {
        let Target::Look(rect) = self.target else {
            return Ok(None);
        };
        let mut color = Color::WHITE;
        let mut has_background = false;
        self.budget.take(self.grounds.len())?;
        for ground in &self.grounds {
            if !ground.extent.holds(point) {
                continue;
            }
            self.budget.take(ground.path.len())?;
            if !ground.path.holds(point, ground.is_even_odd) {
                continue;
            }
            let Some(view) = ground.known_view else {
                return Ok(None);
            };
            if view.holds(point) {
                let Some(next) = ground.ink.over(color, ground.blend) else {
                    return Ok(None);
                };
                color = next;
                has_background = !ground.extent.covers(rect);
            }
        }
        Ok(Some((color, has_background)))
    }
}

fn spans_view(view: Extent, text: Extent, across: Point) -> bool {
    let axis = usize::from(across[1].abs() > across[0].abs());
    let mut middle = text.center();
    middle[axis] = view.center()[axis];
    view.holds(middle) && text.low[axis] <= view.low[axis] && view.high[axis] <= text.high[axis]
}

fn is_device(space: &[u8]) -> bool {
    matches!(space, b"DeviceGray" | b"DeviceRGB" | b"DeviceCMYK")
}

fn is_slanted([from, to]: Side) -> bool {
    let way = [0, 1].map(|axis| (to[axis] - from[axis]).abs());
    way[0].min(way[1]) > LEAST_SLANT * way[0].max(way[1])
}

fn end_of_image(content: &[u8], start: usize) -> Option<usize> {
    let is_end = |window: &[u8]| {
        is_whitespace(window[0]) && window[1..3] == *b"EI" && is_whitespace(window[3])
    };
    let at = content[start..].windows(4).position(is_end)?;
    Some(start + at + 3)
}

fn is_number(word: &[u8]) -> bool {
    matches!(word.first(), Some(b'0'..=b'9' | b'+' | b'-' | b'.'))
}

fn number(word: &[u8]) -> Option<f64> {
    let number: f64 = std::str::from_utf8(word).ok()?.parse().ok()?;
    number.is_finite().then_some(number)
}
