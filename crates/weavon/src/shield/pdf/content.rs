//! The content stream interpreter (ISO 32000-1, clauses 8 and 9). A scanner
//! writes the text that it reads in render mode 3 on the picture of the
//! page, so a person sees that text in the picture.

use std::rc::Rc;

use crate::shield::cache::Cache;
use crate::shield::color::Rgb;
use crate::shield::markup::visible_paragraphs;
use crate::shield::rules;
use crate::shield::{Sink, Site};

use super::font::{self, Font};
use super::geometry::{
    Area, IDENTITY, Matrix, Path, apply, contains, intersect, mostly_inside, mostly_outside,
    multiply, samples, transform_area,
};
use super::lex::{Dict, Lexer, MAX_ITEMS, Object, Token, get};
use super::space::{self, Base, Space};
use super::state::{BlendMode, Graphics, Paint};
use super::{Document, Page, check, text_string};

const RENDER_STROKE: u8 = 1;
const RENDER_INVISIBLE: u8 = 3;
const RENDER_CLIP: u8 = 7;

/// The count of area tests that one page may run to find the paint under
/// each text run and the paint over it.
const AREA_CHECKS: usize = 1 << 24;

/// The most paints, text runs, comments and replacement texts that one page
/// keeps. A long text counts as more than one.
const MAX_PAGE_ITEMS: usize = 1 << 19;

/// The most form XObjects that one page may draw.
const MAX_PAGE_FORMS: usize = 1 << 10;

/// The smallest image, in pixels on each side, that can be the picture of a
/// scanned page.
pub(super) const MIN_SCAN_PIXELS: f64 = 32.0;

/// The smallest height, in pixels, of readable text in an image.
const MIN_TEXT_PIXELS: f64 = 4.0;

/// A run of visible text.
struct Run {
    points: [(f64, f64); 5],
    /// The count of paints before the run.
    paints: usize,
    range: (usize, usize),
}

#[derive(Default)]
struct Text {
    visible: String,
    invisible: String,
    outside: String,
    replacement: Vec<String>,
    comments: Vec<String>,
    runs: Vec<Run>,
}

impl Text {
    fn separate(&mut self, separator: &str) {
        for buffer in [&mut self.visible, &mut self.invisible, &mut self.outside] {
            if !buffer.is_empty() && !buffer.ends_with(separator) {
                buffer.push_str(separator);
            }
        }
    }
}

/// The text of a form XObject, such as the appearance of an annotation.
pub(super) struct FormText {
    pub(super) visible: String,
    pub(super) hidden: String,
}

/// The fonts and the color spaces that one resource dictionary names. A
/// form with its own resources has its own scope, so its font `/F1` is not
/// the font `/F1` of the page.
#[derive(Default)]
struct Scope<'r> {
    resources: Option<&'r Dict>,
    /// The objects of each group of the resources, such as `Font`, by name.
    groups: Cache<Cache<&'r Object>>,
    fonts: Cache<Rc<Font>>,
    spaces: Cache<Space>,
}

impl<'r> Scope<'r> {
    fn object(
        &mut self,
        document: &'r Document<'_>,
        group: &str,
        name: &str,
    ) -> Option<&'r Object> {
        if self.groups.get(group).is_none() {
            let mut objects = Cache::default();
            let dict = document.resolve_dict(get(self.resources?, group));
            for (name, object) in dict.into_iter().flatten() {
                objects.insert(name, object);
            }
            self.groups.insert(group, objects);
        }
        self.groups.get(group)?.get(name).copied()
    }
}

struct Interpreter<'d, 'a, 's, 'o> {
    document: &'d Document<'a>,
    sink: &'s mut Sink<'o>,
    site: &'s Site,
    page: Area,
    text: Text,
    state: Graphics,
    stack: Vec<Graphics>,
    text_matrix: Matrix,
    line_matrix: Matrix,
    /// The text matrix at the end of the last text run of the text object,
    /// and whether the advance of that run is an estimate.
    last_end: Option<(Matrix, bool)>,
    paints: Vec<(Area, Paint)>,
    path: Option<Path>,
    plain: Rc<Font>,
    hidden: bool,
    forms: Vec<u32>,
    forms_drawn: usize,
    checks: usize,
    items_left: usize,
    noted: Notes,
}

/// The notes that the interpreter gives at most once for each page.
#[derive(Default)]
struct Notes {
    checks: bool,
    forms: bool,
    nesting: bool,
    items: bool,
}

pub(super) fn page(document: &Document<'_>, sink: &mut Sink<'_>, page: &Page<'_>, site: &Site) {
    let mut missing = false;
    let streams: &[Object] = match page.contents() {
        None => &[],
        Some(raw) => match document.resolve(raw) {
            Object::Array(items) => items.as_slice(),
            stream @ Object::Stream(..) => std::slice::from_ref(stream),
            Object::Null if !matches!(raw, Object::Ref(_)) => &[],
            _ => {
                missing = true;
                &[]
            }
        },
    };
    let mut data = Vec::new();
    for stream in streams {
        if let Some(decoded) = document.stream_data(sink, stream, site) {
            if data.is_empty() {
                data = decoded;
            } else if (data.len() + decoded.len()) as u64 > document.max_stream {
                sink.note(site, super::Message::StreamLimit);
                break;
            } else {
                data.extend_from_slice(&decoded);
            }
            data.push(b'\n');
        } else if !matches!(document.resolve(stream), Object::Stream(..)) {
            missing = true;
        }
    }
    if missing {
        sink.note(site, crate::shield::Message::MissingPageStream);
    }
    let mut interpreter = Interpreter::new(document, sink, site, page.visible_box);
    interpreter.run(&data, page.resources, 0);
    interpreter.occlude();
    let text = interpreter.text;
    sink.unicode(site, &text.visible);
    visible_paragraphs(sink, site, &text.visible);
    check(sink, rules::PDF_INVISIBLE, site, &text.invisible);
    check(sink, rules::PDF_OFFPAGE, site, &text.outside);
    for replacement in &text.replacement {
        check(sink, rules::PDF_ATTR, site, replacement);
    }
    for comment in &text.comments {
        check(sink, rules::PDF_COMMENT, site, comment);
    }
}

/// Interprets a stream with its own resources, or else with `resources`, and
/// with no page area.
fn form<'d, 'a, 's, 'o>(
    document: &'d Document<'a>,
    sink: &'s mut Sink<'o>,
    form: &'d Object,
    resources: Option<&'d Dict>,
    site: &'s Site,
) -> Option<Interpreter<'d, 'a, 's, 'o>> {
    let data = document.stream_data(sink, form, site)?;
    let dict = document.resolve(form).dict();
    let resources = dict
        .and_then(|dict| document.resolve_dict(get(dict, "Resources")))
        .or(resources);
    let area = [f64::MIN, f64::MIN, f64::MAX, f64::MAX];
    let mut interpreter = Interpreter::new(document, sink, site, area);
    interpreter.state.clip = dict.and_then(|dict| document.rect(dict, "BBox"));
    interpreter.run(&data, resources, 0);
    Some(interpreter)
}

/// Returns the text of a form with the resources of `page` as the default.
pub(super) fn form_text(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    stream: &Object,
    page: &Page<'_>,
    site: &Site,
) -> Option<FormText> {
    let mut interpreter = form(document, sink, stream, page.resources, site)?;
    interpreter.occlude();
    let text = interpreter.text;
    Some(FormText {
        visible: text.visible,
        hidden: [text.invisible, text.outside].join("\n"),
    })
}

/// Returns all the text of a content stream, read with the resources of the
/// stream itself and no page.
pub(super) fn loose_text(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    stream: &Object,
    site: &Site,
) -> Option<String> {
    let text = form(document, sink, stream, None, site)?.text;
    Some([text.visible, text.invisible, text.outside].join("\n"))
}

impl<'d, 'a, 's, 'o> Interpreter<'d, 'a, 's, 'o> {
    fn new(document: &'d Document<'a>, sink: &'s mut Sink<'o>, site: &'s Site, page: Area) -> Self {
        Interpreter {
            document,
            sink,
            site,
            page,
            text: Text::default(),
            state: Graphics::default(),
            stack: Vec::new(),
            text_matrix: IDENTITY,
            line_matrix: IDENTITY,
            last_end: None,
            paints: Vec::new(),
            path: None,
            plain: Rc::new(Font::plain()),
            hidden: false,
            forms: Vec::new(),
            forms_drawn: 0,
            checks: AREA_CHECKS,
            items_left: MAX_PAGE_ITEMS,
            noted: Notes::default(),
        }
    }

    fn run(&mut self, data: &[u8], resources: Option<&'d Dict>, depth: usize) {
        let mut lexer = Lexer::new(data, 0, self.document.max_depth);
        let mut operands: Vec<Object> = Vec::new();
        let inherited = self.hidden;
        let mut layers = super::layers::MarkedContent::default();
        let mut scope = Scope {
            resources,
            ..Scope::default()
        };
        while let Some(token) = lexer.token() {
            match token {
                Token::Object(object) => {
                    if operands.len() < 64 {
                        operands.push(object);
                    }
                }
                Token::Keyword(operator) => {
                    self.hidden =
                        inherited || layers.hidden(self.document, operator, &operands, resources);
                    if operator == "BI" {
                        self.inline_image(&mut lexer);
                    } else {
                        self.operator(operator, &operands, &mut scope, depth);
                    }
                    operands.clear();
                    self.read_comments(&mut lexer);
                    lexer.items_left = MAX_ITEMS;
                }
            }
        }
        self.hidden = inherited;
        if lexer.too_deep && !self.noted.nesting {
            self.noted.nesting = true;
            self.sink.note(self.site, super::Message::ContentDepth);
        }
        self.read_comments(&mut lexer);
        if lexer.full {
            self.note_items();
        }
    }

    fn read_comments(&mut self, lexer: &mut Lexer<'_>) {
        for (_, comment) in lexer.comments.drain(..) {
            if self.take_item(comment.len()) {
                let comment = String::from_utf8_lossy(comment).into_owned();
                self.text.comments.push(comment);
            }
        }
    }

    fn note_items(&mut self) {
        if !self.noted.items {
            self.noted.items = true;
            self.sink.note(self.site, super::Message::PdfLimit);
        }
    }

    fn take_item(&mut self, bytes: usize) -> bool {
        let left = self.items_left.checked_sub(1 + bytes / 32);
        if left.is_none() {
            self.note_items();
        }
        self.items_left = left.unwrap_or(0);
        left.is_some()
    }

    fn paint(&mut self, area: Area, paint: Paint) {
        let area = self.state.clip.map_or(area, |clip| intersect(clip, area));
        let empty = area[0] >= area[2] || area[1] >= area[3];
        if !self.hidden && !empty && self.take_item(0) {
            self.paints.push((area, paint));
        }
    }

    /// Spends `checked` area tests. When `stopped` is true, the budget ran
    /// out before a test found its answer.
    fn spend(&mut self, checked: usize, stopped: bool) {
        self.checks = self.checks.saturating_sub(checked);
        if stopped && !self.noted.checks {
            self.noted.checks = true;
            self.sink.note(self.site, super::Message::PaintLimit);
        }
    }

    /// Returns the paint on top at `point`, and the color under the text. An
    /// image does not change the color under the text, so white text over an
    /// image on a white page stays invisible.
    fn under(&mut self, point: (f64, f64)) -> (Option<Paint>, Option<Rgb>) {
        let mut top = None;
        let mut background = Some(Rgb::WHITE);
        let mut layers = Vec::new();
        let mut checked = 0;
        let mut done = false;
        for &(area, paint) in self.paints.iter().rev().take(self.checks) {
            checked += 1;
            if !contains(area, point) {
                continue;
            }
            top.get_or_insert(paint);
            match paint {
                Paint::Image { .. } => {}
                Paint::Color(color, BlendMode::Normal) if paint.covers() => {
                    background = Some(color.with_alpha(1.0));
                    done = true;
                    break;
                }
                Paint::Color(color, mode) => layers.push((color, mode)),
                Paint::Unknown => {
                    background = None;
                    done = true;
                    break;
                }
            }
        }
        self.spend(checked, !done && checked < self.paints.len());
        for (color, mode) in layers.into_iter().rev() {
            background = background.map(|under| {
                let blended = mode.blend(under, color);
                blended.with_alpha(color.alpha).over(under)
            });
        }
        (top, background)
    }

    /// Moves each visible run that a later opaque paint mostly covers to the
    /// invisible text.
    fn occlude(&mut self) {
        let runs = std::mem::take(&mut self.text.runs);
        let mut covered = Vec::new();
        for run in &runs {
            let later = self.paints.get(run.paints..).unwrap_or(&[]);
            let mut checked = 0;
            let hit = later.iter().take(self.checks).any(|&(area, paint)| {
                checked += 1;
                paint.covers() && mostly_inside(area, &run.points)
            });
            self.spend(checked, !hit && checked < later.len());
            if hit {
                covered.push(run.range);
            }
        }
        if covered.is_empty() {
            return;
        }
        let visible = std::mem::take(&mut self.text.visible);
        let mut at = 0;
        for (start, end) in covered {
            self.text
                .visible
                .push_str(visible.get(at..start).unwrap_or(""));
            if !self.text.invisible.is_empty() {
                self.text.invisible.push(' ');
            }
            self.text
                .invisible
                .push_str(visible.get(start..end).unwrap_or(""));
            at = end;
        }
        self.text.visible.push_str(visible.get(at..).unwrap_or(""));
    }

    /// A density of 0 marks an image that cannot be the picture of a page.
    fn draw_image(&mut self, number: u32, pixels: Option<(f64, f64)>) {
        let area = transform_area(self.state.ctm, [0.0, 0.0, 1.0, 1.0]);
        let (across, up) = (area[2] - area[0], area[3] - area[1]);
        let density = pixels
            .filter(|&(width, height)| {
                width.min(height) >= MIN_SCAN_PIXELS && across.min(up) >= MIN_SCAN_PIXELS / 2.0
            })
            .map_or(0.0, |(width, height)| {
                (width * height / (across * up)).sqrt()
            });
        let density = density as f32;
        self.paint(area, Paint::Image { number, density });
    }

    fn inline_image(&mut self, lexer: &mut Lexer<'_>) {
        loop {
            match lexer.token() {
                Some(Token::Keyword("ID")) | None => break,
                Some(_) => {}
            }
        }
        let mut at = lexer.at + 1;
        loop {
            let Some(found) = super::find_from(lexer.bytes, at, b"EI") else {
                lexer.at = lexer.bytes.len();
                break;
            };
            let before = found
                .checked_sub(1)
                .and_then(|index| lexer.bytes.get(index))
                .copied();
            let after = lexer.bytes.get(found + 2).copied();
            if before.is_some_and(super::lex::is_white)
                && after
                    .is_none_or(|byte| super::lex::is_white(byte) || super::lex::is_delimiter(byte))
            {
                lexer.at = found + 2;
                break;
            }
            at = found + 2;
        }
        self.draw_image(0, None);
    }

    fn operator(
        &mut self,
        operator: &str,
        operands: &[Object],
        scope: &mut Scope<'d>,
        depth: usize,
    ) {
        let mut matrix = [0.0; 6];
        let mut count = 0;
        for n in operands.iter().filter_map(Object::number) {
            if let Some(slot) = matrix.get_mut(count) {
                *slot = n;
            }
            count += 1;
        }
        let numbers = matrix.get(..count).unwrap_or(&matrix);
        let stroke = operator
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_uppercase);
        weavon_ast::match_name! { operator,
            "g" | "G" => self.set_color(stroke, Space::Device(Base::Gray), numbers),
            "rg" | "RG" => self.set_color(stroke, Space::Device(Base::Rgb), numbers),
            "k" | "K" => self.set_color(stroke, Space::Device(Base::Cmyk), numbers),
            "sc" | "scn" | "SC" | "SCN" => {
                let (space, color) = self.color_state(stroke);
                *color = if operands.iter().any(|operand| matches!(operand, Object::Name(_))) {
                    None
                } else {
                    space.color(numbers)
                };
            },
            "cs" | "CS" => {
                let new_space = operands.first().and_then(Object::name)
                    .map_or(Space::Other, |name| self.space(name, scope));
                let (space, color) = self.color_state(stroke);
                *color = new_space.initial();
                *space = new_space;
            },
            "q" => {
                if self.stack.len() < 256 {
                    self.stack.push(self.state.clone());
                }
            },
            "Q" => {
                if let Some(state) = self.stack.pop() {
                    self.state = state;
                }
            },
            "cm" => {
                if count == 6 {
                    self.state.ctm = multiply(matrix, self.state.ctm);
                }
            },
            "re" => {
                let [x, y, width, height, ..] = matrix;
                self.move_to(x, y);
                self.lines_to(&[x + width, y, x + width, y + height, x, y + height]);
            },
            "m" => self.move_to(matrix[0], matrix[1]),
            "l" | "c" | "v" | "y" => self.lines_to(numbers),
            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                if let Some(area) = self.path.take().and_then(|path| path.area()) {
                    let paint = self.state.fill.map_or(Paint::Unknown, |color| {
                        let alpha = color.alpha * self.state.fill_alpha as f32;
                        Paint::Color(color.with_alpha(alpha), self.state.blend)
                    });
                    self.paint(area, paint);
                }
            },
            "S" | "s" | "n" => self.path = None,
            "W" | "W*" => {
                if let Some(path) = self.path {
                    self.clip(path.area().unwrap_or_default());
                }
            },
            "gs" => self.ext_state(operands, scope),
            "BT" => {
                self.text_matrix = IDENTITY;
                self.line_matrix = IDENTITY;
                self.last_end = None;
            },
            "ET" => self.text.separate("\n"),
            "Tf" => {
                self.state.size = matrix[0];
                self.state.font = operands
                    .first()
                    .and_then(Object::name)
                    .map(|name| self.font(name, scope));
            },
            "Tr" => {
                self.state.render =
                    u8::try_from(super::lex::whole(matrix[0]).unwrap_or(0).min(7)).unwrap_or(0)
            },
            "Tc" => self.state.char_space = matrix[0],
            "Tw" => self.state.word_space = matrix[0],
            "Tz" => self.state.scale = matrix[0] / 100.0,
            "TL" => self.state.leading = matrix[0],
            "Ts" => self.state.rise = matrix[0],
            "Td" => self.next_line(matrix[0], matrix[1]),
            "TD" => {
                self.state.leading = -matrix[1];
                self.next_line(matrix[0], matrix[1]);
            },
            "T*" => self.next_line(0.0, -self.state.leading),
            "Tm" => {
                if count == 6 {
                    self.text_matrix = matrix;
                    self.line_matrix = matrix;
                    self.reposition();
                }
            },
            "Tj" => self.show_operand(operands.first()),
            "'" => {
                self.next_line(0.0, -self.state.leading);
                self.show_operand(operands.first());
            },
            "\"" => {
                self.state.word_space = matrix[0];
                self.state.char_space = matrix[1];
                self.next_line(0.0, -self.state.leading);
                self.show_operand(operands.get(2));
            },
            "TJ" => {
                for item in operands.first().and_then(Object::array).unwrap_or(&[]) {
                    match item {
                        Object::String(bytes) => self.show(bytes),
                        Object::Number(adjust) => {
                            if *adjust < -200.0 {
                                self.text.separate(" ");
                            }
                            let shift = -adjust / 1000.0 * self.state.size * self.state.scale;
                            self.text_matrix =
                                multiply([1.0, 0.0, 0.0, 1.0, shift, 0.0], self.text_matrix);
                        }
                        _ => {}
                    }
                }
            },
            "Do" => self.draw(operands, scope, depth),
            "BDC" | "DP" => self.marked(operands, scope.resources),
            _ => {}
        }
    }

    fn clip(&mut self, area: Area) {
        self.state.clip = Some(self.state.clip.map_or(area, |clip| intersect(clip, area)));
    }

    fn move_to(&mut self, x: f64, y: f64) {
        let point = apply(self.state.ctm, x, y);
        match &mut self.path {
            Some(path) => path.move_to(point),
            None => self.path = Some(Path::start(point)),
        }
    }

    /// The control points of a curve stand for the curve.
    fn lines_to(&mut self, numbers: &[f64]) {
        for &[x, y] in numbers.as_chunks::<2>().0 {
            let point = apply(self.state.ctm, x, y);
            self.path
                .get_or_insert_with(|| Path::start(point))
                .line_to(point);
        }
    }

    fn ext_state(&mut self, operands: &[Object], scope: &mut Scope<'d>) {
        let Some(name) = operands.first().and_then(Object::name) else {
            return;
        };
        let state = scope.object(self.document, "ExtGState", name);
        let Some(state) = self.document.resolve_dict(state) else {
            return;
        };
        if let Some(alpha) = self.document.value(state, "ca").and_then(Object::number) {
            self.state.fill_alpha = alpha;
        }
        if let Some(alpha) = self.document.value(state, "CA").and_then(Object::number) {
            self.state.stroke_alpha = alpha;
        }
        if let Some(bm) = self.document.value(state, "BM") {
            let mode = match bm {
                Object::Name(name) => BlendMode::named(name),
                Object::Array(items) => items.iter().find_map(|item| {
                    self.document
                        .resolve(item)
                        .name()
                        .and_then(BlendMode::named)
                }),
                _ => None,
            };
            if let Some(mode) = mode {
                self.state.blend = mode;
            }
        }
    }

    fn next_line(&mut self, x: f64, y: f64) {
        self.line_matrix = multiply([1.0, 0.0, 0.0, 1.0, x, y], self.line_matrix);
        self.text_matrix = self.line_matrix;
        self.reposition();
    }

    /// Separates the next text run from the last one by the move between
    /// them. A run on the same line gets a space only when the gap is wider
    /// than the error of the glyph widths, so text that a document writes
    /// one glyph at a time stays one word.
    fn reposition(&mut self) {
        let Some((end, estimated)) = self.last_end else {
            return;
        };
        let old = multiply(end, self.state.ctm);
        let new = multiply(self.text_matrix, self.state.ctm);
        let length = old[0].hypot(old[1]);
        let em = self.state.size.abs() * length;
        let height = self.state.size.abs() * old[2].hypot(old[3]);
        let separator = if em <= 0.0 || height <= 0.0 {
            " "
        } else {
            let (dx, dy) = (new[4] - old[4], new[5] - old[5]);
            let (ux, uy) = (old[0] / length, old[1] / length);
            let along = dx * ux + dy * uy;
            let across = (dy * ux - dx * uy).abs();
            let threshold = if estimated { 0.3 } else { 0.15 };
            if across > height * 1.8 {
                "\n\n"
            } else if across > height * 0.5 {
                "\n"
            } else if along.abs() > em * threshold {
                " "
            } else {
                ""
            }
        };
        if !separator.is_empty() {
            self.text.separate(separator);
        }
    }

    fn show_operand(&mut self, operand: Option<&Object>) {
        if let Some(Object::String(bytes)) = operand {
            self.show(bytes);
        }
    }

    fn color_state(&mut self, stroke: bool) -> (&mut Space, &mut Option<Rgb>) {
        if stroke {
            (&mut self.state.stroke_space, &mut self.state.stroke)
        } else {
            (&mut self.state.fill_space, &mut self.state.fill)
        }
    }

    fn set_color(&mut self, stroke: bool, new_space: Space, numbers: &[f64]) {
        let (space, color) = self.color_state(stroke);
        *color = new_space.color(numbers);
        *space = new_space;
    }

    fn space(&mut self, name: &str, scope: &mut Scope<'d>) -> Space {
        if let Some(space) = scope.spaces.get(name) {
            return space.clone();
        }
        let space = space::family(name).or_else(|| {
            let object = scope.object(self.document, "ColorSpace", name)?;
            Some(space::parse(self.document, self.sink, self.site, object))
        });
        if let Some(space) = &space {
            scope.spaces.insert(name, space.clone());
        }
        space.unwrap_or(Space::Other)
    }

    fn show(&mut self, bytes: &[u8]) {
        let font = self
            .state
            .font
            .clone()
            .unwrap_or_else(|| Rc::clone(&self.plain));
        if !font.readable {
            return;
        }
        let mut entries = self.document.entries.borrow_mut();
        let (decoded, widths) = font.decode(bytes, &mut entries);
        entries.report(self.sink, self.site);
        drop(entries);
        let matrix = multiply(self.text_matrix, self.state.ctm);
        let origin = apply(matrix, 0.0, self.state.rise);
        let glyphs = (if font.wide {
            bytes.len().div_ceil(2)
        } else {
            bytes.len()
        }) as f64;
        let spaces = bytes.iter().filter(|&&byte| byte == b' ').count() as f64;
        let estimated = widths.is_none();
        let advance = (widths.unwrap_or(glyphs * 0.5) * self.state.size
            + glyphs * self.state.char_space
            + spaces * self.state.word_space)
            * self.state.scale;
        let after = multiply([1.0, 0.0, 0.0, 1.0, advance, 0.0], self.text_matrix);
        let end = apply(multiply(after, self.state.ctm), 0.0, self.state.rise);
        let points = samples(origin, end);
        let height = self.state.size.abs() * matrix[2].hypot(matrix[3]);
        let width = self.state.size.abs() * matrix[0].hypot(matrix[1]) * self.state.scale.abs();
        let (color, alpha) = if self.state.render == RENDER_STROKE {
            (self.state.stroke, self.state.stroke_alpha)
        } else {
            (self.state.fill, self.state.fill_alpha)
        };
        let (top, background) = self.under(origin);
        let blends = match (color, background) {
            (Some(color), Some(background)) => self
                .state
                .blend
                .blend(background, color)
                .with_alpha(alpha as f32)
                .hides_on(background),
            _ => false,
        };
        let scanned = self.state.render == RENDER_INVISIBLE
            && matches!(top, Some(Paint::Image { number, density })
                if height * f64::from(density) >= MIN_TEXT_PIXELS
                    && !self.document.is_blank_image(self.sink, number, self.site));
        let clipped = self.state.clip.is_some_and(|clip| {
            clip[2] - clip[0] < 0.5 || clip[3] - clip[1] < 0.5 || mostly_outside(clip, &points)
        });
        let invisible = self.hidden
            || (matches!(self.state.render, RENDER_INVISIBLE | RENDER_CLIP) && !scanned)
            || alpha < 0.1
            || height.min(width) < 3.0
            || blends
            || clipped;
        self.text_matrix = after;
        self.last_end = Some((after, estimated));
        if decoded.is_empty() || !self.take_item(decoded.len()) {
            return;
        }
        if invisible {
            self.text.invisible.push_str(&decoded);
        } else if mostly_outside(self.page, &points) {
            self.text.outside.push_str(&decoded);
        } else {
            let start = self.text.visible.len();
            self.text.visible.push_str(&decoded);
            self.text.runs.push(Run {
                points,
                paints: self.paints.len(),
                range: (start, self.text.visible.len()),
            });
        }
    }

    /// Returns the font that `name` names in the resources. A font object
    /// gets one load for the whole document, and a font that the resources
    /// hold directly gets one load for each content stream.
    fn font(&mut self, name: &str, scope: &mut Scope<'d>) -> Rc<Font> {
        if let Some(font) = scope.fonts.get(name) {
            return Rc::clone(font);
        }
        let entry = scope.object(self.document, "Font", name);
        let number = match entry {
            Some(Object::Ref(number)) => Some(number.to_string()),
            _ => None,
        };
        let cached = number
            .as_deref()
            .and_then(|number| self.document.fonts.borrow().get(number).cloned());
        let font = match (cached, entry.map(|entry| self.document.resolve(entry))) {
            (Some(font), _) => font,
            (None, Some(Object::Dict(dict) | Object::Stream(dict, _, _))) => {
                let mut entries = self.document.entries.borrow_mut();
                let font = Rc::new(font::load(
                    self.document,
                    self.sink,
                    self.site,
                    dict,
                    &mut entries,
                ));
                drop(entries);
                if !font.readable {
                    self.sink.incomplete(
                        self.site,
                        weavon_ast::join_text!(
                            "The font ",
                            name,
                            " has no map to Unicode, so the scan could not read its text."
                        ),
                    );
                }
                if let Some(number) = number {
                    self.document
                        .fonts
                        .borrow_mut()
                        .insert(&number, Rc::clone(&font));
                }
                font
            }
            (None, _) => return Rc::clone(&self.plain),
        };
        scope.fonts.insert(name, Rc::clone(&font));
        font
    }

    fn draw(&mut self, operands: &[Object], scope: &mut Scope<'d>, depth: usize) {
        let Some(name) = operands.first().and_then(Object::name) else {
            return;
        };
        let Some(reference) = scope.object(self.document, "XObject", name) else {
            return;
        };
        let number = match reference {
            Object::Ref(number) => *number,
            _ => 0,
        };
        let object = self.document.resolve(reference);
        let Some(dict) = object.dict() else {
            return;
        };
        let hidden = self.hidden || self.document.hidden_layer(get(dict, "OC"));
        let subtype = self.document.name(dict, "Subtype");
        if subtype != Some("Form") {
            if hidden || subtype != Some("Image") {
                return;
            }
            self.draw_image(number, self.document.image_pixels(number));
            return;
        }
        if depth >= self.document.max_depth || self.forms.contains(&number) {
            self.sink.note(self.site, super::Message::FormDepth);
            return;
        }
        let left = self.document.forms_left.get();
        if self.forms_drawn >= MAX_PAGE_FORMS || left == 0 {
            if !self.noted.forms {
                self.noted.forms = true;
                self.sink.note(self.site, super::Message::FormLimit);
            }
            return;
        }
        self.forms_drawn += 1;
        self.document.forms_left.set(left - 1);
        let Some(data) = self.document.stream_data(self.sink, object, self.site) else {
            return;
        };
        let matrix = self
            .document
            .numbers(dict, "Matrix")
            .try_into()
            .unwrap_or(IDENTITY);
        let inner = self
            .document
            .resolve_dict(get(dict, "Resources"))
            .or(scope.resources);
        let saved = (
            self.state.clone(),
            self.text_matrix,
            self.line_matrix,
            self.last_end,
        );
        self.state.ctm = multiply(matrix, self.state.ctm);
        if let Some(area) = self.document.rect(dict, "BBox") {
            self.clip(transform_area(self.state.ctm, area));
        }
        let previous = std::mem::replace(&mut self.hidden, hidden);
        self.forms.push(number);
        self.run(&data, inner, depth + 1);
        self.forms.pop();
        self.hidden = previous;
        (
            self.state,
            self.text_matrix,
            self.line_matrix,
            self.last_end,
        ) = saved;
    }

    fn marked(&mut self, operands: &[Object], resources: Option<&Dict>) {
        let properties = self
            .document
            .resolve_dict(self.document.properties(resources, operands));
        for key in ["ActualText", "Alt", "E"] {
            if let Some(Object::String(value)) =
                properties.and_then(|dict| self.document.value(dict, key))
                && self.take_item(value.len())
            {
                self.text.replacement.push(text_string(value));
            }
        }
    }
}
