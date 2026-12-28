use std::borrow::Cow;
use std::collections::BTreeMap;

use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Work, add, can_sort, check_fuel, push};
use weavon_plugin_sdk::{Failure, fueled};

use super::add_warning;
use super::elements::{Element, Elements, id};
use crate::Budget;
use crate::rules::Segment;

const MAX_DELTAS: usize = 1 << 16;
/// The largest number of values that a rectangle or a matrix has.
const MAX_NUMBERS: usize = 6;

const UNITS_PER_PATH: u64 = 2_000;
const UNITS_PER_NUMBER: u64 = 400;
/// The measured fuel to count the numbers of a path and to read them, for each byte.
const UNITS_PER_PATH_BYTE: u64 = 100;
/// The measured fuel of one byte of a text that the output does not have, with
/// its distance, and of a distance that no glyph uses.
const UNITS_PER_HIDDEN_BYTE: u64 = 800;
const UNITS_PER_HIDDEN_DELTA: u64 = 600;

/// A run of text on one line, with lengths in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Piece {
    pub(crate) object: Option<u32>,
    pub(crate) text: String,
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) top: f32,
    pub(crate) baseline: f32,
    pub(crate) bottom: f32,
    pub(crate) size: f32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Drawing {
    pub(crate) pieces: Vec<Piece>,
    pub(crate) horizontal: Vec<Segment>,
    pub(crate) vertical: Vec<Segment>,
    pub(crate) has_image: bool,
    ids: Vec<u32>,
}

#[derive(Debug)]
pub(crate) struct Page<'t> {
    pub(crate) drawings: Vec<Cow<'t, Drawing>>,
    pub(crate) warnings: Vec<String>,
}

impl<'t> Page<'t> {
    pub(crate) fn read(
        elements: &mut Elements<'_>,
        templates: &'t BTreeMap<u32, Drawing>,
        budget: &mut Budget,
    ) -> Result<Self, Failure> {
        let mut drawing = Drawing::default();
        let ids = drawing.read(elements, budget)?;
        let mut warnings = Vec::new();
        let mut drawings = Vec::new();
        for id in fueled(ids) {
            match templates.get(&id) {
                Some(drawing) => {
                    let chars = drawing.pieces.iter().map(|piece| piece.text.len());
                    let lines = drawing.horizontal.len() + drawing.vertical.len();
                    budget.spend_text(chars.sum::<usize>() + lines)?;
                    push(&mut drawings, Cow::Borrowed(drawing))?;
                }
                None => {
                    let text = format!("names the template {id} that is missing.");
                    add_warning(&mut warnings, text);
                }
            }
        }
        if drawing.has_repeated_id() {
            warnings.push("has two objects with one ID.".into());
        }
        drawings.push(Cow::Owned(drawing));
        let has_text = drawings.iter().any(|drawing| !drawing.pieces.is_empty());
        if !has_text && drawings.iter().any(|drawing| drawing.has_image) {
            warnings.push("has an image and no text.".into());
        }
        Ok(Page { drawings, warnings })
    }
}

impl Drawing {
    /// The memory of a copy, without its texts.
    pub(super) fn bytes(&self) -> usize {
        let lines = self.horizontal.len() + self.vertical.len();
        self.pieces.len() * size_of::<Piece>() + lines * size_of::<Segment>()
    }

    pub(crate) fn read(
        &mut self,
        elements: &mut Elements<'_>,
        budget: &mut Budget,
    ) -> Result<Vec<u32>, Failure> {
        let mut templates = Vec::new();
        elements.child()?;
        while let Some(child) = elements.child()? {
            match child.name() {
                "Template" => {
                    let [template] = child.attributes(["TemplateID"])?;
                    templates.extend(id(template));
                    elements.skip()?;
                }
                "Content" => {
                    while let Some(child) = elements.child()? {
                        if child.name() == "Layer" {
                            self.objects(elements, budget)?;
                        } else {
                            elements.skip()?;
                        }
                    }
                }
                _ => elements.skip()?,
            }
        }
        Ok(templates)
    }

    fn objects(&mut self, elements: &mut Elements<'_>, budget: &mut Budget) -> Result<(), Failure> {
        while let Some(object) = elements.child()? {
            match object.name() {
                "TextObject" => self.text(object, elements, budget)?,
                "PathObject" => self.path(object, elements, &budget.work)?,
                "PageBlock" => self.objects(elements, budget)?,
                name => {
                    self.has_image |= name == "ImageObject";
                    let [object_id] = object.attributes(["ID"])?;
                    self.ids.extend(id(object_id));
                    elements.skip()?;
                }
            }
        }
        Ok(())
    }

    fn has_repeated_id(&mut self) -> bool {
        const UNITS_PER_COMPARISON: u64 = 12;
        if !can_sort(&self.ids, UNITS_PER_COMPARISON) {
            return false;
        }
        self.ids.sort_unstable();
        !self.ids.is_sorted_by(|id, next| id < next)
    }

    fn text(
        &mut self,
        object: Element<'_>,
        elements: &mut Elements<'_>,
        budget: &mut Budget,
    ) -> Result<(), Failure> {
        let [object_id, boundary, matrix, size, scale] =
            object.attributes(["ID", "Boundary", "CTM", "Size", "HScale"])?;
        let object_id = id(object_id);
        self.ids.extend(object_id);
        let space = Space::new(boundary, matrix);
        let size = number(size).unwrap_or(1.0);
        let scale = number(scale).unwrap_or(1.0);
        let (mut x, mut y) = (0.0, 0.0);
        while let Some(child) = elements.child()? {
            if child.name() != "TextCode" {
                elements.skip()?;
                continue;
            }
            let [left, top, x_steps, y_steps] = child.attributes(["X", "Y", "DeltaX", "DeltaY"])?;
            let text = elements.text()?;
            budget.spend_text(text.len())?;
            budget.work.spend(text.len(), UNITS_PER_HIDDEN_BYTE)?;
            x = number(left).unwrap_or(x);
            y = number(top).unwrap_or(y);
            let chars = text.chars().count();
            let run = Run {
                object: object_id,
                text: &text,
                x,
                y,
                x_steps: deltas(x_steps, chars, &budget.work)?,
                y_steps: deltas(y_steps, chars, &budget.work)?,
                size,
                scale,
            };
            let known = self.pieces.len();
            run.pieces(&space, &mut self.pieces);
            let new = self.pieces.get(known..).unwrap_or_default();
            let shown: usize = new.iter().map(|piece| piece.text.len()).sum();
            budget.work.give_back(shown as u64 * UNITS_PER_HIDDEN_BYTE);
        }
        Ok(())
    }

    fn path(
        &mut self,
        object: Element<'_>,
        elements: &mut Elements<'_>,
        work: &Work,
    ) -> Result<(), Failure> {
        work.spend(1, UNITS_PER_PATH)?;
        let [object_id, boundary, matrix, visible] =
            object.attributes(["ID", "Boundary", "CTM", "Visible"])?;
        self.ids.extend(id(object_id));
        while let Some(child) = elements.child()? {
            if child.name() == "AbbreviatedData" && visible != Some("false") {
                let path = elements.text()?;
                check_fuel(path.len() as u64 * UNITS_PER_PATH_BYTE)?;
                let words = path.split_ascii_whitespace().count();
                work.spend(words, UNITS_PER_NUMBER)?;
                self.lines(&path, &Space::new(boundary, matrix));
            } else {
                elements.skip()?;
            }
        }
        Ok(())
    }

    fn lines(&mut self, path: &str, space: &Space) {
        let mut words = path.split_ascii_whitespace();
        let (mut start, mut last) = ((0.0, 0.0), (0.0, 0.0));
        while let Some(word) = words.next() {
            let count = match word {
                "M" | "S" | "L" => 2,
                "Q" => 4,
                "B" => 6,
                "A" => 7,
                "C" => 0,
                _ => return,
            };
            let mut values = [0.0; 7];
            for value in values.iter_mut().take(count) {
                let Some(number) = words.next().and_then(parse_number::<f32>) else {
                    return;
                };
                *value = number;
            }
            let end = match (word, values) {
                ("C", _) => start,
                ("Q", [_, _, x, y, ..])
                | ("B", [_, _, _, _, x, y, _])
                | ("A", [_, _, _, _, _, x, y]) => {
                    last = (x, y);
                    continue;
                }
                (_, [x, y, ..]) => (x, y),
            };
            if matches!(word, "M" | "S") {
                start = end;
            } else {
                self.line(space.point(last), space.point(end));
            }
            last = end;
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32)) {
        const TOLERANCE: f32 = 0.2;
        const MIN_LENGTH: f32 = 2.0;
        let (width, height) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        if height <= TOLERANCE && width >= MIN_LENGTH {
            let line = Segment {
                at: a.1,
                from: a.0.min(b.0),
                to: a.0.max(b.0),
            };
            add(&mut self.horizontal, line);
        } else if width <= TOLERANCE && height >= MIN_LENGTH {
            let line = Segment {
                at: a.0,
                from: a.1.min(b.1),
                to: a.1.max(b.1),
            };
            add(&mut self.vertical, line);
        }
    }
}

fn numbers(text: Option<&str>) -> Vec<f32> {
    let words = text.unwrap_or_default().split_ascii_whitespace();
    words
        .map_while(parse_number::<f32>)
        .take(MAX_NUMBERS + 1)
        .filter(|number: &f32| number.is_finite())
        .collect()
}

fn number(text: Option<&str>) -> Option<f32> {
    let number: f32 = parse_number(text?.trim())?;
    number.is_finite().then_some(number)
}

/// The distances between the glyphs of a text. `g 3 2.5` is three times the
/// distance 2.5.
fn deltas(text: Option<&str>, chars: usize, work: &Work) -> Result<Vec<f32>, Failure> {
    let chars = chars.min(MAX_DELTAS);
    let mut deltas = Vec::new();
    let mut words = text.unwrap_or_default().split_ascii_whitespace();
    while deltas.len() < chars
        && let Some(word) = words.next()
    {
        let count = if word == "g" {
            words.next().and_then(parse_number)
        } else {
            Some(1)
        };
        let value = if word == "g" {
            words.next()
        } else {
            Some(word)
        };
        let value = value.and_then(parse_number::<f32>);
        let (Some(count), Some(value)) = (count, value.filter(|value| value.is_finite())) else {
            break;
        };
        let count: usize = count;
        if count == 0 {
            work.spend(1, UNITS_PER_HIDDEN_DELTA)?;
        }
        deltas.extend(std::iter::repeat_n(value, count.min(chars - deltas.len())));
    }
    Ok(deltas)
}

#[derive(Debug, Clone, Copy)]
struct Space {
    origin: (f32, f32),
    matrix: [f32; 6],
}

impl Space {
    fn new(boundary: Option<&str>, matrix: Option<&str>) -> Self {
        let origin = match numbers(boundary).as_slice() {
            &[x, y, ..] => (x, y),
            _ => (0.0, 0.0),
        };
        let matrix = numbers(matrix);
        Space {
            origin,
            matrix: matrix.try_into().unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        }
    }

    fn point(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.matrix;
        (
            self.origin.0 + a * x + c * y + e,
            self.origin.1 + b * x + d * y + f,
        )
    }

    fn scale(&self) -> f32 {
        let [_, _, c, d, ..] = self.matrix;
        c.hypot(d)
    }
}

pub(crate) fn is_wide(ch: char) -> bool {
    matches!(ch, '\u{1100}'..='\u{115F}' | '\u{2E80}'..='\u{D7A3}' | '\u{F900}'..='\u{FAFF}'
        | '\u{FE30}'..='\u{FE4F}' | '\u{FF00}'..='\u{FF60}' | '\u{20000}'..='\u{3FFFF}')
}

struct Run<'a> {
    object: Option<u32>,
    text: &'a str,
    x: f32,
    y: f32,
    x_steps: Vec<f32>,
    y_steps: Vec<f32>,
    size: f32,
    scale: f32,
}

impl Run<'_> {
    fn advance(&self, ch: char) -> f32 {
        let width = if is_wide(ch) { 1.0 } else { 0.5 };
        width * self.size * self.scale
    }

    fn pieces(&self, space: &Space, pieces: &mut Vec<Piece>) {
        let (mut x, mut y) = (self.x, self.y);
        let mut start = (x, y);
        let mut rest = self.text;
        let mut len = 0;
        let mut chars = self.text.chars().peekable();
        let mut index = 0;
        while let Some(ch) = chars.next() {
            len += ch.len_utf8();
            let end = (x + self.advance(ch), y);
            let step = match (self.x_steps.get(index), self.y_steps.get(index)) {
                (Some(&right), below) => (right, below.copied().unwrap_or(0.0)),
                // A text with only vertical distances is a column.
                (None, Some(&below)) if self.x_steps.is_empty() => (0.0, below),
                _ => (self.advance(ch), 0.0),
            };
            index += 1;
            x += step.0;
            y += step.1;
            let changes_line = step.1.abs() > self.size * 0.3;
            let is_column = changes_line && step.0.abs() < self.size * 0.1;
            let gap = x - end.0;
            let is_far = gap > self.size * 1.5 || gap < -self.size;
            if chars.peek().is_none() || (!is_column && (changes_line || is_far)) {
                let (text, after) = rest.split_at_checked(len).unwrap_or_default();
                self.push(space, start, end, text.trim(), pieces);
                (rest, len) = (after, 0);
                start = (x, y);
            }
        }
    }

    fn push(
        &self,
        space: &Space,
        start: (f32, f32),
        end: (f32, f32),
        text: &str,
        pieces: &mut Vec<Piece>,
    ) {
        if text.is_empty() {
            return;
        }
        let size = self.size * space.scale();
        let (start, end) = (space.point(start), space.point(end));
        let piece = Piece {
            object: self.object,
            text: copy(text),
            left: start.0.min(end.0),
            right: start.0.max(end.0),
            top: start.1.min(end.1) - size,
            baseline: start.1,
            bottom: start.1.max(end.1),
            size,
        };
        let edges = [piece.left, piece.right, piece.top, piece.bottom];
        if size > 0.0 && edges.iter().all(|edge| edge.is_finite()) {
            add(pieces, piece);
        }
    }
}
