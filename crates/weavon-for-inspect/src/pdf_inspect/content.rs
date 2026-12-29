//! Runs the drawing operators of a page and records what they draw.

use std::rc::Rc;

use super::color::{self, ColorModel, Paint, Space};
use super::file::Pdf;
use super::font::Metrics;
use super::ledger::{Ledger, PageScope, Unread};
use super::page::{matrix, rect};
use super::value::{Dict, Lexer, Value};
use crate::geometry::{Matrix, Rect};
use crate::role::TextRole;

const MAX_SAVED_STATES: usize = 512;
const MAX_OPERANDS: usize = 64;

#[derive(Debug, Clone)]
struct State {
    ctm: Matrix,
    clip: Option<Rect>,
    fill: Paint,
    stroke: Paint,
    line_width: f64,
    font: Option<Rc<Metrics>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    stretch: f64,
    leading: f64,
    rise: f64,
    render_mode: i64,
}

impl State {
    fn new(ctm: Matrix, clip: Rect) -> Self {
        Self {
            ctm,
            clip: Some(clip),
            fill: Paint::new(ColorModel::Gray, vec![0.0]),
            stroke: Paint::new(ColorModel::Gray, vec![0.0]),
            line_width: 1.0,
            font: None,
            size: 0.0,
            char_space: 0.0,
            word_space: 0.0,
            stretch: 1.0,
            leading: 0.0,
            rise: 0.0,
            render_mode: 0,
        }
    }
}

/// The owner of marked content: its role, or a sequence that changes nothing.
type Mark = Option<TextRole>;

pub(super) struct Painter<'p, 'a, 'l> {
    pdf: &'p Pdf<'a>,
    ledger: &'l mut Ledger<'p>,
    page: &'l mut PageScope,
    to_view: Matrix,
}

/// One content stream and its surroundings.
struct Stream<'p> {
    resources: Option<&'p Dict>,
    parents: Option<i64>,
    depth: usize,
}

impl<'p, 'a, 'l> Painter<'p, 'a, 'l> {
    pub(super) fn new(
        pdf: &'p Pdf<'a>,
        ledger: &'l mut Ledger<'p>,
        page: &'l mut PageScope,
        to_view: Matrix,
    ) -> Self {
        Self {
            pdf,
            ledger,
            page,
            to_view,
        }
    }

    /// Runs the content of a page.
    pub(super) fn page(
        &mut self,
        dict: &'p Dict,
        resources: Option<&'p Dict>,
    ) -> Result<(), Unread> {
        self.ledger
            .see_resources(self.pdf, resources, self.page.number);
        let Some(contents) = dict.get("Contents") else {
            return Ok(());
        };
        let data = match self.pdf.resolve(contents) {
            Value::Array(parts) => {
                let mut joined = Vec::new();
                for part in parts {
                    let bytes = self.pdf.stream(part)?;
                    self.pdf.budget.scan(1)?;
                    joined.extend_from_slice(&bytes);
                    joined.push(b'\n');
                }
                std::borrow::Cow::Owned(joined)
            }
            _ => self.pdf.stream(contents)?,
        };
        let state = State::new(self.to_view, self.page.boxes.media);
        let stream = Stream {
            resources,
            parents: self.pdf.number(dict, "StructParents").map(|key| key as i64),
            depth: 0,
        };
        self.run(&data, &stream, state, None)
    }

    /// Runs the appearance of an annotation in the rectangle of the annotation.
    pub(super) fn appearance(&mut self, form: &'p Value, place: Rect) -> Result<(), Unread> {
        let Some(dict) = self.pdf.resolve(form).dict() else {
            return Ok(());
        };
        let bounds = rect(self.pdf, dict, "BBox").unwrap_or(place);
        let drawn = matrix(self.pdf, dict, "Matrix").map(bounds);
        let ratio = |to: f64, from: f64| if from > 0.0 { to / from } else { 1.0 };
        let (x, y) = (
            ratio(place.width(), drawn.width()),
            ratio(place.height(), drawn.height()),
        );
        let fit = Matrix([
            x,
            0.0,
            0.0,
            y,
            place.left - drawn.left * x,
            place.bottom - drawn.bottom * y,
        ]);
        let state = State::new(fit.then(self.to_view), self.page.boxes.media);
        self.form(form, None, state, 0, None)
    }

    fn form(
        &mut self,
        form: &'p Value,
        outer: Option<&'p Dict>,
        mut state: State,
        depth: usize,
        mark: Mark,
    ) -> Result<(), Unread> {
        if depth > self.pdf.limits.depth.min(64) {
            return Err(Unread::OverLimit);
        }
        self.pdf.budget.item()?;
        let Some(dict) = self.pdf.resolve(form).dict() else {
            return Ok(());
        };
        if self.is_transparency_group(dict) {
            self.ledger.transparency.get_or_insert(self.page.number);
        }
        let resources = self.pdf.dict(dict, "Resources").or(outer);
        self.ledger
            .see_resources(self.pdf, resources, self.page.number);
        state.ctm = matrix(self.pdf, dict, "Matrix").then(state.ctm);
        if let Some(bounds) = rect(self.pdf, dict, "BBox") {
            let bounds = state.ctm.map(bounds);
            state.clip = state.clip.and_then(|clip| clip.intersection(bounds));
        }
        let data = self.pdf.stream(form)?;
        let stream = Stream {
            resources,
            parents: self.pdf.number(dict, "StructParents").map(|key| key as i64),
            depth: depth + 1,
        };
        self.run(&data, &stream, state, mark)
    }

    pub(super) fn see_transparency(&mut self, page: u32) {
        self.ledger.transparency.get_or_insert(page);
    }

    pub(super) fn is_transparency_group(&self, dict: &Dict) -> bool {
        self.pdf
            .dict(dict, "Group")
            .is_some_and(|group| self.pdf.name(group, "S") == Some("Transparency"))
    }

    fn run(
        &mut self,
        data: &[u8],
        stream: &Stream<'p>,
        mut state: State,
        outer_mark: Mark,
    ) -> Result<(), Unread> {
        let pdf = self.pdf;
        let mut lexer = Lexer::new(data, 0, &pdf.budget);
        let mut operands: Vec<Value> = Vec::new();
        let (mut saved, mut marks) = (Vec::<State>::new(), Vec::<Mark>::new());
        let mut path: Option<Rect> = None;
        let mut clips_next = false;
        let (mut text, mut line) = (Matrix::IDENTITY, Matrix::IDENTITY);
        loop {
            lexer.space();
            if lexer.peek().is_none() {
                return Ok(());
            }
            let operator = match lexer.value() {
                Some(Value::Word(operator)) => operator,
                Some(value) => {
                    if operands.len() == MAX_OPERANDS {
                        return Err(Unread::OverLimit);
                    }
                    operands.push(value);
                    continue;
                }
                None => {
                    pdf.budget.item()?;
                    return Err(Unread::Damaged);
                }
            };
            let numbers: Vec<f64> = operands.iter().filter_map(Value::number).collect();
            let number = numbers.first().copied();
            match operator.as_str() {
                "q" => {
                    if saved.len() == MAX_SAVED_STATES {
                        return Err(Unread::OverLimit);
                    }
                    saved.push(state.clone());
                }
                "Q" => state = saved.pop().unwrap_or(state),
                "cm" => {
                    if let Ok(change) = <[f64; 6]>::try_from(numbers) {
                        state.ctm = Matrix(change).then(state.ctm);
                    }
                }
                "w" => state.line_width = number.unwrap_or(1.0),
                "gs" => self.graphics_state(&operands, stream, &mut state),

                "m" | "l" | "c" | "v" | "y" => {
                    let (points, _) = numbers.as_chunks::<2>();
                    for [x, y] in points {
                        let point = Rect::around(&[state.ctm.apply(*x, *y)]);
                        path = Some(path.map_or(point, |path| path.union(point)));
                    }
                }
                "re" => {
                    if let [x, y, width, height] = numbers.as_slice() {
                        let corners = Rect::around(&[(*x, *y), (x + width, y + height)]);
                        let corners = state.ctm.map(corners);
                        path = Some(path.map_or(corners, |path| path.union(corners)));
                    }
                }
                "W" | "W*" => clips_next = true,
                "f" | "F" | "f*" | "S" | "s" | "B" | "B*" | "b" | "b*" | "n" => {
                    if let Some(path) = path {
                        if matches!(
                            operator.as_str(),
                            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*"
                        ) {
                            self.paint(path, &state, &state.fill);
                        }
                        if matches!(operator.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*") {
                            let scale = state.ctm.x_scale().max(state.ctm.y_scale());
                            let area = path.grown(state.line_width * scale / 2.0);
                            self.paint(area, &state, &state.stroke);
                        }
                    }
                    if clips_next {
                        state.clip = state
                            .clip
                            .zip(path)
                            .and_then(|(clip, path)| clip.intersection(path));
                    }
                    clips_next = false;
                    path = None;
                }
                "sh" => {
                    if let Some(name) = operands.first().and_then(Value::name)
                        && let Some(shading) = self.resource(stream, "Shading", name)
                    {
                        self.shading(shading, stream);
                    }
                    if let Some(clip) = state.clip {
                        self.page.see_mark(clip);
                    }
                }

                "g" => state.fill = Paint::new(ColorModel::Gray, numbers),
                "G" => state.stroke = Paint::new(ColorModel::Gray, numbers),
                "rg" => state.fill = Paint::new(ColorModel::Rgb, numbers),
                "RG" => state.stroke = Paint::new(ColorModel::Rgb, numbers),
                "k" => state.fill = Paint::new(ColorModel::Cmyk, numbers),
                "K" => state.stroke = Paint::new(ColorModel::Cmyk, numbers),
                "cs" | "CS" => {
                    let space = operands.first().map_or(Space::Unknown, |name| {
                        color::space(pdf, name, stream.resources)
                    });
                    let paint = Paint::initial(space);
                    if operator == "cs" {
                        state.fill = paint;
                    } else {
                        state.stroke = paint;
                    }
                }
                "sc" | "scn" | "SC" | "SCN" => {
                    let paint = if operator.starts_with('s') {
                        &mut state.fill
                    } else {
                        &mut state.stroke
                    };
                    paint.values = numbers;
                    if let Some(name) = operands.last().and_then(Value::name).map(str::to_owned) {
                        self.pattern(&name, stream, &state)?;
                    }
                }

                "BT" => (text, line) = (Matrix::IDENTITY, Matrix::IDENTITY),
                "Tc" => state.char_space = number.unwrap_or_default(),
                "Tw" => state.word_space = number.unwrap_or_default(),
                "Tz" => state.stretch = number.unwrap_or(100.0) / 100.0,
                "TL" => state.leading = number.unwrap_or_default(),
                "Ts" => state.rise = number.unwrap_or_default(),
                "Tr" => state.render_mode = number.unwrap_or_default() as i64,
                "Tf" => {
                    state.size = number.unwrap_or_default();
                    let font = operands.first().and_then(Value::name);
                    let font = font.and_then(|name| self.resource(stream, "Font", name));
                    state.font =
                        font.and_then(|font| self.ledger.font(pdf, font, self.page.number));
                }
                "Td" | "TD" | "Tm" | "T*" | "'" | "\"" => {
                    let next = match (operator.as_str(), numbers.as_slice()) {
                        ("Td" | "TD", [x, y]) => Matrix([1.0, 0.0, 0.0, 1.0, *x, *y]).then(line),
                        ("Tm", [a, b, c, d, e, f]) => Matrix([*a, *b, *c, *d, *e, *f]),
                        ("Td" | "TD" | "Tm", _) => line,
                        _ => Matrix([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading]).then(line),
                    };
                    (text, line) = (next, next);
                    match (operator.as_str(), numbers.as_slice()) {
                        ("TD", [_, y]) => state.leading = -y,
                        ("\"", [word_space, char_space]) => {
                            (state.word_space, state.char_space) = (*word_space, *char_space);
                        }
                        _ => {}
                    }
                    if matches!(operator.as_str(), "'" | "\"")
                        && let Some(string) = operands.last()
                    {
                        let role = current(&marks, outer_mark);
                        self.show(std::slice::from_ref(string), &state, &mut text, role)?;
                    }
                }
                "Tj" => {
                    let role = current(&marks, outer_mark);
                    self.show(&operands, &state, &mut text, role)?;
                }
                "TJ" => {
                    let role = current(&marks, outer_mark);
                    let items = operands.first().map(Value::items).unwrap_or_default();
                    self.show(items, &state, &mut text, role)?;
                }

                "BMC" | "BDC" => {
                    if marks.len() >= pdf.limits.depth.min(MAX_SAVED_STATES) {
                        return Err(Unread::OverLimit);
                    }
                    marks.push(self.marked(&operands, stream));
                }
                "EMC" => {
                    marks.pop();
                }
                "Do" => {
                    let name = operands.first().and_then(Value::name);
                    let object = name
                        .and_then(|name| self.resource(stream, "XObject", name))
                        .ok_or(Unread::Damaged)?;
                    self.object(object, stream, &state, current(&marks, outer_mark))?;
                }
                "BI" => self.inline_image(&mut lexer, data, stream, &state)?,
                _ => {}
            }
            if !state.ctm.0.iter().chain(&text.0).all(|n| n.is_finite()) {
                return Err(Unread::Damaged);
            }
            operands.clear();
        }
    }

    fn resource(&self, stream: &Stream<'p>, kind: &str, name: &str) -> Option<&'p Value> {
        self.pdf.dict(stream.resources?, kind)?.get(name)
    }

    fn graphics_state(&mut self, operands: &[Value], stream: &Stream<'p>, state: &mut State) {
        let pdf = self.pdf;
        let Some(settings) = operands
            .first()
            .and_then(Value::name)
            .and_then(|name| self.resource(stream, "ExtGState", name))
            .and_then(|settings| pdf.resolve(settings).dict())
        else {
            return;
        };
        let is_faint = |key: &str| {
            pdf.number(settings, key)
                .is_some_and(|opacity| opacity < 0.9995)
        };
        let has_mask = pdf
            .get(settings, "SMask")
            .is_some_and(|mask| mask.name() != Some("None"));
        let blend = pdf.get(settings, "BM").and_then(|mode| match mode {
            Value::Array(modes) => modes.first().and_then(|mode| pdf.resolve(mode).name()),
            mode => mode.name(),
        });
        let is_blended = blend.is_some_and(|mode| !matches!(mode, "Normal" | "Compatible"));
        if is_faint("ca") || is_faint("CA") || has_mask || is_blended {
            self.ledger.transparency.get_or_insert(self.page.number);
        }
        if let Some(width) = pdf.number(settings, "LW") {
            state.line_width = width;
        }
        if let Some([font, size]) = pdf.get(settings, "Font").map(Value::items) {
            state.font = self.ledger.font(pdf, font, self.page.number);
            state.size = size.number().unwrap_or(state.size);
        }
    }

    fn paint(&mut self, area: Rect, state: &State, paint: &Paint) {
        if let Some(visible) = state.clip.and_then(|clip| clip.intersection(area)) {
            self.ledger.see_paint(paint, self.page.number);
            if !paint.is_white() {
                self.page.see_mark(visible);
            }
        }
    }

    fn shading(&mut self, shading: &'p Value, stream: &Stream<'p>) {
        let space = self
            .pdf
            .resolve(shading)
            .dict()
            .and_then(|shading| shading.get("ColorSpace"))
            .map_or(Space::Unknown, |space| {
                color::space(self.pdf, space, stream.resources)
            });
        self.ledger.see_shading(space, self.page.number);
    }

    fn pattern(&mut self, name: &str, stream: &Stream<'p>, state: &State) -> Result<(), Unread> {
        let Some(pattern) = self.resource(stream, "Pattern", name) else {
            return Ok(());
        };
        let Some(dict) = self.pdf.resolve(pattern).dict() else {
            return Ok(());
        };
        if let Some(shading) = dict.get("Shading") {
            self.shading(shading, stream);
            return Ok(());
        }
        let cell = State {
            fill: state.fill.clone(),
            ..State::new(self.to_view, self.page.boxes.media)
        };
        let was_in_pattern = std::mem::replace(&mut self.page.is_in_pattern, true);
        let done = self.form(pattern, stream.resources, cell, stream.depth, None);
        self.page.is_in_pattern = was_in_pattern;
        done
    }

    /// The role of a marked-content sequence.
    fn marked(&self, operands: &[Value], stream: &Stream<'p>) -> Mark {
        if operands.first().and_then(Value::name) == Some("Artifact") {
            return Some(TextRole::HeaderOrFooter);
        }
        let properties = match operands.get(1) {
            Some(Value::Dict(dict)) => Some(dict),
            Some(Value::Name(name)) => self
                .resource(stream, "Properties", name)
                .and_then(|dict| self.pdf.resolve(dict).dict()),
            _ => None,
        };
        let content = properties
            .and_then(|dict| dict.get("MCID"))
            .and_then(Value::size);
        content
            .and_then(|content| self.ledger.tags.role(self.pdf, stream.parents, content))
            .or_else(|| super::tags::standard_role(operands.first()?.name()?))
    }

    fn show(
        &mut self,
        items: &[Value],
        state: &State,
        text: &mut Matrix,
        role: TextRole,
    ) -> Result<(), Unread> {
        let font = state.font.as_ref().ok_or(Unread::Damaged)?;
        let to_view = text.then(state.ctm);
        let mut at = 0.0;
        let mut inked: Option<(f64, f64)> = None;
        for item in items {
            if let Some(kern) = item.number() {
                at -= kern / 1000.0 * state.size * state.stretch;
            }
            for glyph in font.glyphs(item.text().unwrap_or_default()) {
                self.page.has_unknown_extent |= glyph.width.is_none();
                let end = at + glyph.width.unwrap_or_default() * state.size * state.stretch;
                if !glyph.is_space {
                    let (first, last) = inked.unwrap_or((at, at));
                    inked = Some((first.min(at).min(end), last.max(at).max(end)));
                }
                let word_space = if glyph.is_word_space {
                    state.word_space
                } else {
                    0.0
                };
                at = end + (state.char_space + word_space) * state.stretch;
            }
        }
        *text = Matrix([1.0, 0.0, 0.0, 1.0, at, 0.0]).then(*text);
        let Some((first, last)) = inked else {
            return Ok(());
        };
        if matches!(state.render_mode, 3 | 7) {
            self.ledger.hidden_text.get_or_insert(self.page.number);
            return Ok(());
        }
        let area = to_view.map(Rect::around(&[
            (first, font.descent * state.size + state.rise),
            (last, font.ascent * state.size + state.rise),
        ]));
        let Some(visible) = state.clip.and_then(|clip| clip.intersection(area)) else {
            return Ok(());
        };
        let paint = match state.render_mode {
            1 | 5 => &state.stroke,
            _ => &state.fill,
        };
        let size = font
            .has_true_size
            .then(|| state.size.abs() * to_view.y_scale());
        if size.is_some_and(|s| !s.is_finite()) {
            return Err(Unread::Damaged);
        }
        self.paint(area, state, paint);
        self.page.see_text(visible, role);
        self.ledger
            .see_text(font.index, size, role, paint, self.page.number);
        Ok(())
    }

    fn object(
        &mut self,
        object: &'p Value,
        stream: &Stream<'p>,
        state: &State,
        mark: TextRole,
    ) -> Result<(), Unread> {
        let dict = self.pdf.resolve(object).dict().ok_or(Unread::Damaged)?;
        match self.pdf.name(dict, "Subtype") {
            Some("Form") => {
                let mark = (mark != TextRole::Body).then_some(mark);
                self.form(object, stream.resources, state.clone(), stream.depth, mark)
            }
            Some("Image") => self.image(dict, object.reference(), stream, state),
            _ => Ok(()),
        }
    }

    fn image(
        &mut self,
        dict: &Dict,
        number: Option<u32>,
        stream: &Stream<'p>,
        state: &State,
    ) -> Result<(), Unread> {
        let area = state.ctm.map(Rect::around(&[(0.0, 0.0), (1.0, 1.0)]));
        let Some(visible) = state.clip.and_then(|clip| clip.intersection(area)) else {
            return Ok(());
        };
        self.page.see_mark(visible);
        let place = (state.ctm.x_scale(), state.ctm.y_scale());
        self.ledger.see_image(
            self.pdf,
            dict,
            number,
            stream.resources,
            place,
            &state.fill,
            self.page.number,
        )
    }

    fn inline_image(
        &mut self,
        lexer: &mut Lexer<'_, '_>,
        data: &[u8],
        stream: &Stream<'p>,
        state: &State,
    ) -> Result<(), Unread> {
        let dict = lexer.entries(b"ID", 0).ok_or(Unread::Damaged)?;
        let rest = data.get(lexer.at..).unwrap_or_default();
        let is_end = |window: &[u8]| {
            matches!(window, [before, b'E', b'I', after]
                if before.is_ascii_whitespace() && (after.is_ascii_whitespace() || *after == b'Q'))
        };
        let len = rest.windows(4).position(is_end);
        let len = len.or_else(|| rest.strip_suffix(b"EI")?.len().checked_sub(1));
        lexer.at += len.ok_or(Unread::Damaged)? + 3;
        self.image(&dict, None, stream, state)
    }
}

fn current(marks: &[Mark], outer: Mark) -> TextRole {
    marks
        .iter()
        .rev()
        .find_map(|mark| *mark)
        .or(outer)
        .unwrap_or(TextRole::Body)
}
