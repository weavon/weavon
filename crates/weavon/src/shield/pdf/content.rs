//! The content stream interpreter (ISO 32000-1, clauses 8 and 9). A scanner
//! writes the text that it reads in render mode 3 on the picture of the
//! page, so a person sees that text in the picture.

use std::collections::HashMap;

use crate::shield::color::Rgb;
use crate::shield::markup::visible_paragraphs;
use crate::shield::rules;
use crate::shield::{Sink, Site};

use super::lex::{Dict, Lexer, Object, Token, get};
use super::{Document, Page, check, text_string};

type Matrix = [f64; 6];

const RENDER_STROKE: u8 = 1;
const RENDER_INVISIBLE: u8 = 3;
const RENDER_CLIP: u8 = 7;

const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn multiply(first: Matrix, second: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = first;
    let [a2, b2, c2, d2, e2, f2] = second;
    [
        a * a2 + b * c2,
        a * b2 + b * d2,
        c * a2 + d * c2,
        c * b2 + d * d2,
        e * a2 + f * c2 + e2,
        e * b2 + f * d2 + f2,
    ]
}

fn apply(matrix: Matrix, x: f64, y: f64) -> (f64, f64) {
    let [a, b, c, d, e, f] = matrix;
    (a * x + c * y + e, b * x + d * y + f)
}

type Area = [f64; 4];

fn contains(area: Area, (x, y): (f64, f64)) -> bool {
    x >= area[0] - 0.5 && x <= area[2] + 0.5 && y >= area[1] - 0.5 && y <= area[3] + 0.5
}

fn transform_area(matrix: Matrix, area: Area) -> Area {
    let corners = [
        apply(matrix, area[0], area[1]),
        apply(matrix, area[2], area[1]),
        apply(matrix, area[0], area[3]),
        apply(matrix, area[2], area[3]),
    ];
    corners
        .iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |out, &(x, y)| {
            [out[0].min(x), out[1].min(y), out[2].max(x), out[3].max(y)]
        })
}

#[derive(Debug, Clone, Default)]
struct Font {
    wide: bool,
    map: HashMap<u32, String>,
    unicode_codes: bool,
    readable: bool,
}

impl Font {
    fn decode(&self, bytes: &[u8]) -> String {
        let mut out = String::new();
        if self.wide {
            for pair in bytes.chunks(2) {
                let code = pair
                    .iter()
                    .fold(0u32, |code, &byte| code << 8 | u32::from(byte));
                match self.map.get(&code) {
                    Some(text) => out.push_str(text),
                    None if self.unicode_codes => out.extend(char::from_u32(code)),
                    None => {}
                }
            }
        } else {
            for &byte in bytes {
                match self.map.get(&u32::from(byte)) {
                    Some(text) => out.push_str(text),
                    None => out.push(crate::shield::windows_1252(byte)),
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
struct Graphics {
    ctm: Matrix,
    fill: Option<Rgb>,
    stroke: Option<Rgb>,
    fill_alpha: f64,
    stroke_alpha: f64,
    clip: Option<Area>,
    font: Option<String>,
    size: f64,
    render: u8,
    char_space: f64,
    word_space: f64,
    scale: f64,
    leading: f64,
    rise: f64,
}

impl Default for Graphics {
    fn default() -> Self {
        Graphics {
            ctm: IDENTITY,
            fill: Some(Rgb::new(0.0, 0.0, 0.0)),
            stroke: Some(Rgb::new(0.0, 0.0, 0.0)),
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            clip: None,
            font: None,
            size: 0.0,
            render: 0,
            char_space: 0.0,
            word_space: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
        }
    }
}

#[derive(Default)]
struct Text {
    visible: String,
    invisible: String,
    outside: String,
    replacement: Vec<String>,
    comments: Vec<Vec<u8>>,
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

#[derive(Clone, Copy)]
enum Paint {
    Color(Rgb),
    Unknown,
    Image,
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
    paints: Vec<(Area, Paint)>,
    path: Option<Area>,
    fonts: HashMap<String, Font>,
    forms: Vec<u32>,
}

pub(super) fn page(document: &Document<'_>, sink: &mut Sink<'_>, page: &Page, site: &Site) {
    let streams: Vec<&Object> = match page.contents().map(|contents| document.resolve(contents)) {
        Some(Object::Array(items)) => items.iter().collect(),
        Some(stream @ Object::Stream(..)) => vec![stream],
        _ => Vec::new(),
    };
    let mut data = Vec::new();
    for stream in streams {
        let Some(decoded) = document.stream_data(sink, stream, site) else {
            continue;
        };
        data.extend_from_slice(&decoded);
        data.push(b'\n');
    }
    let mut interpreter = Interpreter::new(document, sink, site, page.visible_box);
    interpreter.run(&data, page.resources.as_ref(), 0);
    let text = interpreter.text;
    sink.unicode(site, &text.visible);
    visible_paragraphs(sink, site, &text.visible);
    check(sink, &rules::PDF_INVISIBLE, site, &text.invisible);
    check(sink, &rules::PDF_OFFPAGE, site, &text.outside);
    for replacement in &text.replacement {
        check(sink, &rules::PDF_ATTR, site, replacement);
    }
    for comment in &text.comments {
        check(
            sink,
            &rules::PDF_COMMENT,
            site,
            &String::from_utf8_lossy(comment),
        );
    }
}

pub(super) fn form_text(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    form: &Object,
    page: &Page,
    site: &Site,
) -> String {
    let Some(data) = document.stream_data(sink, form, site) else {
        return String::new();
    };
    let resources = form
        .dict()
        .and_then(|dict| document.resolve_dict(get(dict, "Resources")))
        .or(page.resources.as_ref());
    let mut interpreter = Interpreter::new(
        document,
        sink,
        site,
        [f64::MIN, f64::MIN, f64::MAX, f64::MAX],
    );
    interpreter.run(&data, resources, 0);
    let text = interpreter.text;
    [text.visible, text.invisible, text.outside].join("\n")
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
            paints: Vec::new(),
            path: None,
            fonts: HashMap::new(),
            forms: Vec::new(),
        }
    }

    fn run(&mut self, data: &[u8], resources: Option<&Dict>, depth: usize) {
        let mut lexer = Lexer::new(data, 0, self.document.max_depth);
        let mut operands: Vec<Object> = Vec::new();
        while let Some(token) = lexer.token() {
            match token {
                Token::Object(object) => {
                    if operands.len() < 64 {
                        operands.push(object);
                    }
                }
                Token::Keyword(operator) => {
                    if operator == "BI" {
                        self.inline_image(&mut lexer);
                    } else {
                        self.operator(&operator, &operands, resources, depth);
                    }
                    operands.clear();
                }
            }
        }
        self.text.comments.append(&mut lexer.comments);
    }

    fn inline_image(&mut self, lexer: &mut Lexer<'_>) {
        let start = super::find_from(lexer.bytes, lexer.at, b"ID").unwrap_or(lexer.bytes.len());
        let mut at = start + 2;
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
            if before.is_some_and(super::lex::is_white) && after.is_none_or(super::lex::is_white) {
                lexer.at = found + 2;
                break;
            }
            at = found + 2;
        }
        let area = transform_area(self.state.ctm, [0.0, 0.0, 1.0, 1.0]);
        self.paints.push((area, Paint::Image));
    }

    fn operator(
        &mut self,
        operator: &str,
        operands: &[Object],
        resources: Option<&Dict>,
        depth: usize,
    ) {
        let numbers: Vec<f64> = operands.iter().filter_map(Object::number).collect();
        if self.set_color(operator, operands, &numbers) {
            return;
        }
        let number = |index: usize| numbers.get(index).copied().unwrap_or(0.0);
        match operator {
            "q" => {
                if self.stack.len() < 256 {
                    self.stack.push(self.state.clone());
                }
            }
            "Q" => {
                if let Some(state) = self.stack.pop() {
                    self.state = state;
                }
            }
            "cm" if numbers.len() == 6 => {
                self.state.ctm = multiply(
                    [
                        number(0),
                        number(1),
                        number(2),
                        number(3),
                        number(4),
                        number(5),
                    ],
                    self.state.ctm,
                );
            }
            "re" => {
                let area = [
                    number(0),
                    number(1),
                    number(0) + number(2),
                    number(1) + number(3),
                ];
                let area = [
                    area[0].min(area[2]),
                    area[1].min(area[3]),
                    area[0].max(area[2]),
                    area[1].max(area[3]),
                ];
                self.extend_path(transform_area(self.state.ctm, area));
            }
            "m" | "l" => self.extend_path(transform_area(
                self.state.ctm,
                [number(0), number(1), number(0), number(1)],
            )),
            "c" => {
                for pair in [(0, 1), (2, 3), (4, 5)] {
                    self.extend_path(transform_area(
                        self.state.ctm,
                        [
                            number(pair.0),
                            number(pair.1),
                            number(pair.0),
                            number(pair.1),
                        ],
                    ));
                }
            }
            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                if let Some(area) = self.path.take() {
                    let paint = match self.state.fill {
                        Some(color) if self.state.fill_alpha >= 0.9 => Paint::Color(color),
                        _ => Paint::Unknown,
                    };
                    self.paints.push((area, paint));
                }
            }
            "S" | "s" | "n" => self.path = None,
            "W" | "W*" => {
                if let Some(area) = self.path {
                    self.state.clip = Some(match self.state.clip {
                        Some(clip) => [
                            clip[0].max(area[0]),
                            clip[1].max(area[1]),
                            clip[2].min(area[2]),
                            clip[3].min(area[3]),
                        ],
                        None => area,
                    });
                }
            }
            "gs" => self.ext_state(operands, resources),
            "BT" => {
                self.text_matrix = IDENTITY;
                self.line_matrix = IDENTITY;
            }
            "ET" => self.text.separate("\n"),
            "Tf" => {
                self.state.font = operands.first().and_then(Object::name).map(str::to_owned);
                self.state.size = number(0);
                if let Some(name) = self.state.font.clone() {
                    self.load_font(&name, resources);
                }
            }
            "Tr" => {
                self.state.render =
                    u8::try_from(super::lex::whole(number(0)).unwrap_or(0).min(7)).unwrap_or(0)
            }
            "Tc" => self.state.char_space = number(0),
            "Tw" => self.state.word_space = number(0),
            "Tz" => self.state.scale = number(0) / 100.0,
            "TL" => self.state.leading = number(0),
            "Ts" => self.state.rise = number(0),
            "Td" => self.next_line(number(0), number(1)),
            "TD" => {
                self.state.leading = -number(1);
                self.next_line(number(0), number(1));
            }
            "T*" => self.next_line(0.0, -self.state.leading),
            "Tm" if numbers.len() == 6 => {
                let matrix = [
                    number(0),
                    number(1),
                    number(2),
                    number(3),
                    number(4),
                    number(5),
                ];
                let moved = (matrix[5] - self.line_matrix[5]).abs() > 0.01;
                self.text.separate(if moved { "\n" } else { " " });
                self.text_matrix = matrix;
                self.line_matrix = matrix;
            }
            "Tj" => self.show_operand(operands.first()),
            "'" => {
                self.next_line(0.0, -self.state.leading);
                self.show_operand(operands.first());
            }
            "\"" => {
                self.state.word_space = number(0);
                self.state.char_space = number(1);
                self.next_line(0.0, -self.state.leading);
                self.show_operand(operands.get(2));
            }
            "TJ" => {
                for item in operands.first().and_then(Object::array).unwrap_or(&[]) {
                    match item {
                        Object::String(bytes) => self.show(bytes),
                        Object::Number(adjust) => {
                            if *adjust < -200.0 {
                                self.push_separator(" ");
                            }
                            let shift = -adjust / 1000.0 * self.state.size * self.state.scale;
                            self.text_matrix =
                                multiply([1.0, 0.0, 0.0, 1.0, shift, 0.0], self.text_matrix);
                        }
                        _ => {}
                    }
                }
            }
            "Do" => self.draw(operands, resources, depth),
            "BDC" | "DP" => self.marked(operands, resources),
            _ => {}
        }
    }

    fn extend_path(&mut self, area: Area) {
        self.path = Some(match self.path {
            Some(path) => [
                path[0].min(area[0]),
                path[1].min(area[1]),
                path[2].max(area[2]),
                path[3].max(area[3]),
            ],
            None => area,
        });
    }

    fn ext_state(&mut self, operands: &[Object], resources: Option<&Dict>) {
        let Some(name) = operands.first().and_then(Object::name) else {
            return;
        };
        let Some(state) = self
            .resource(resources, "ExtGState", name)
            .and_then(|state| state.dict().cloned())
        else {
            return;
        };
        if let Some(alpha) = get(&state, "ca").and_then(Object::number) {
            self.state.fill_alpha = alpha;
        }
        if let Some(alpha) = get(&state, "CA").and_then(Object::number) {
            self.state.stroke_alpha = alpha;
        }
    }

    fn resource(&self, resources: Option<&Dict>, kind: &str, name: &str) -> Option<Object> {
        let group = self.document.resolve_dict(get(resources?, kind))?;
        get(group, name).map(|value| self.document.resolve(value).clone())
    }

    fn next_line(&mut self, x: f64, y: f64) {
        let size = self.vertical_scale() * self.state.size.abs();
        let gap = (y * self.vertical_scale()).abs();
        let separator = if y == 0.0 {
            " "
        } else if size > 0.0 && gap > size * 1.8 {
            "\n\n"
        } else {
            "\n"
        };
        self.push_separator(separator);
        self.line_matrix = multiply([1.0, 0.0, 0.0, 1.0, x, y], self.line_matrix);
        self.text_matrix = self.line_matrix;
    }

    fn push_separator(&mut self, separator: &str) {
        self.text.separate(separator);
    }

    fn vertical_scale(&self) -> f64 {
        let matrix = multiply(self.text_matrix, self.state.ctm);
        (matrix[2] * matrix[2] + matrix[3] * matrix[3]).sqrt()
    }

    fn show_operand(&mut self, operand: Option<&Object>) {
        if let Some(Object::String(bytes)) = operand {
            self.show(bytes);
        }
    }

    /// Sets the color of a color operator, or returns `false` for another
    /// operator. An operator in lowercase sets the fill color, and the same
    /// operator in uppercase sets the stroke color (ISO 32000-1, clause 8.6.8).
    fn set_color(&mut self, operator: &str, operands: &[Object], numbers: &[f64]) -> bool {
        let number = |index: usize| numbers.get(index).copied().unwrap_or(0.0) as f32;
        let color = match operator {
            "g" | "G" => Some(Rgb::new(number(0), number(0), number(0))),
            "rg" | "RG" => Some(Rgb::new(number(0), number(1), number(2))),
            "k" | "K" => Some(cmyk(numbers)),
            "sc" | "scn" | "SC" | "SCN" => components(operands, numbers),
            "cs" | "CS" => match operands.first().and_then(Object::name) {
                Some("DeviceGray" | "DeviceRGB" | "DeviceCMYK" | "CalGray" | "CalRGB" | "Lab") => {
                    Some(Rgb::new(0.0, 0.0, 0.0))
                }
                _ => None,
            },
            _ => return false,
        };
        if operator.starts_with(|c: char| c.is_ascii_uppercase()) {
            self.state.stroke = color;
        } else {
            self.state.fill = color;
        }
        true
    }

    fn show(&mut self, bytes: &[u8]) {
        let font = self
            .state
            .font
            .as_ref()
            .and_then(|name| self.fonts.get(name))
            .cloned()
            .unwrap_or(Font {
                readable: true,
                ..Font::default()
            });
        if !font.readable {
            return;
        }
        let decoded = font.decode(bytes);
        let matrix = multiply(self.text_matrix, self.state.ctm);
        let origin = apply(matrix, 0.0, self.state.rise);
        let size = self.state.size.abs() * self.vertical_scale();
        let (color, alpha) = if self.state.render == RENDER_STROKE {
            (self.state.stroke, self.state.stroke_alpha)
        } else {
            (self.state.fill, self.state.fill_alpha)
        };
        let under = self
            .paints
            .iter()
            .rev()
            .find(|(area, _)| contains(*area, origin))
            .map_or(Paint::Color(Rgb::WHITE), |(_, paint)| *paint);
        let blends = match (color, under) {
            (Some(color), Paint::Color(background)) => color.hides_on(background),
            _ => false,
        };
        let scanned = self.state.render == RENDER_INVISIBLE && matches!(under, Paint::Image);
        let clipped = self.state.clip.is_some_and(|clip| {
            !contains(clip, origin) || clip[2] - clip[0] < 0.5 || clip[3] - clip[1] < 0.5
        });
        let invisible = (matches!(self.state.render, RENDER_INVISIBLE | RENDER_CLIP) && !scanned)
            || alpha < 0.1
            || size <= 1.5
            || self.state.scale.abs() <= 0.01
            || blends
            || clipped;
        let buffer = if invisible {
            &mut self.text.invisible
        } else if !contains(self.page, origin) {
            &mut self.text.outside
        } else {
            &mut self.text.visible
        };
        buffer.push_str(&decoded);
        let glyphs = (if font.wide {
            bytes.len() / 2
        } else {
            bytes.len()
        }) as f64;
        let spaces = bytes.iter().filter(|&&byte| byte == b' ').count() as f64;
        let advance = (glyphs * (self.state.size * 0.5 + self.state.char_space)
            + spaces * self.state.word_space)
            * self.state.scale;
        self.text_matrix = multiply([1.0, 0.0, 0.0, 1.0, advance, 0.0], self.text_matrix);
    }

    fn load_font(&mut self, name: &str, resources: Option<&Dict>) {
        if self.fonts.contains_key(name) {
            return;
        }
        let font = match self
            .resource(resources, "Font", name)
            .and_then(|font| font.dict().cloned())
        {
            Some(dict) => self.read_font(&dict),
            None => Font {
                readable: true,
                ..Font::default()
            },
        };
        if !font.readable {
            self.sink.incomplete(
                self.site,
                format!(
                    "The font {name} has no map to Unicode, so the scan could not read its text."
                ),
            );
        }
        self.fonts.insert(name.to_owned(), font);
    }

    fn read_font(&mut self, dict: &Dict) -> Font {
        let composite = get(dict, "Subtype").and_then(Object::name) == Some("Type0");
        let encoding = get(dict, "Encoding").map(|encoding| self.document.resolve(encoding));
        let unicode_codes = composite
            && encoding
                .and_then(Object::name)
                .is_some_and(|name| name.contains("UCS2") || name.contains("UTF16"));
        let mut font = Font {
            wide: composite,
            map: HashMap::new(),
            unicode_codes,
            readable: true,
        };
        if let Some(Object::Dict(encoding)) = encoding {
            differences(encoding, &mut font.map);
        }
        let to_unicode = get(dict, "ToUnicode").map(|map| self.document.resolve(map));
        match to_unicode {
            Some(stream @ Object::Stream(..)) => {
                if let Some(data) = self.document.stream_data(self.sink, stream, self.site) {
                    cmap(&data, &mut font.map);
                }
            }
            _ if composite && !unicode_codes => font.readable = false,
            _ => {}
        }
        font
    }

    fn draw(&mut self, operands: &[Object], resources: Option<&Dict>, depth: usize) {
        let Some(name) = operands.first().and_then(Object::name) else {
            return;
        };
        let Some(resources_dict) = resources else {
            return;
        };
        let Some(group) = self.document.resolve_dict(get(resources_dict, "XObject")) else {
            return;
        };
        let Some(reference) = get(group, name) else {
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
        if get(dict, "Subtype").and_then(Object::name) != Some("Form") {
            let area = transform_area(self.state.ctm, [0.0, 0.0, 1.0, 1.0]);
            self.paints.push((area, Paint::Image));
            return;
        }
        if depth >= self.document.max_depth || self.forms.contains(&number) {
            self.sink.incomplete(
                self.site,
                "The forms of the page nest too deep, so the scan did not read the deepest form."
                    .to_owned(),
            );
            return;
        }
        let Some(data) = self.document.stream_data(self.sink, object, self.site) else {
            return;
        };
        let matrix = get(dict, "Matrix")
            .and_then(Object::array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Object::number)
                    .collect::<Vec<f64>>()
            })
            .and_then(|values| <[f64; 6]>::try_from(values).ok())
            .unwrap_or(IDENTITY);
        let inner = self
            .document
            .resolve_dict(get(dict, "Resources"))
            .or(resources);
        let saved = (self.state.clone(), self.text_matrix, self.line_matrix);
        self.state.ctm = multiply(matrix, self.state.ctm);
        self.forms.push(number);
        self.run(&data, inner, depth + 1);
        self.forms.pop();
        (self.state, self.text_matrix, self.line_matrix) = saved;
    }

    fn marked(&mut self, operands: &[Object], resources: Option<&Dict>) {
        let properties = match operands.get(1) {
            Some(Object::Dict(dict)) => Some(dict.clone()),
            Some(Object::Name(name)) => self
                .resource(resources, "Properties", name)
                .and_then(|properties| properties.dict().cloned()),
            _ => None,
        };
        for key in ["ActualText", "Alt", "E"] {
            if let Some(Object::String(value)) = properties.as_ref().and_then(|dict| get(dict, key))
            {
                self.text.replacement.push(text_string(value));
            }
        }
    }
}

fn cmyk(numbers: &[f64]) -> Rgb {
    let value = |index: usize| numbers.get(index).copied().unwrap_or(0.0) as f32;
    let black = value(3);
    Rgb::new(
        (1.0 - value(0)) * (1.0 - black),
        (1.0 - value(1)) * (1.0 - black),
        (1.0 - value(2)) * (1.0 - black),
    )
}

fn components(operands: &[Object], numbers: &[f64]) -> Option<Rgb> {
    if operands
        .iter()
        .any(|operand| matches!(operand, Object::Name(_)))
    {
        return None;
    }
    let value = |index: usize| numbers.get(index).copied().unwrap_or(0.0) as f32;
    match numbers.len() {
        1 => Some(Rgb::new(value(0), value(0), value(0))),
        3 => Some(Rgb::new(value(0), value(1), value(2))),
        4 => Some(cmyk(numbers)),
        _ => None,
    }
}

fn differences(encoding: &Dict, map: &mut HashMap<u32, String>) {
    let Some(items) = get(encoding, "Differences").and_then(Object::array) else {
        return;
    };
    let mut code = 0u32;
    for item in items {
        match item {
            Object::Number(value) => {
                code = super::lex::whole(*value)
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or(0)
            }
            Object::Name(name) => {
                if let Some(text) = glyph(name) {
                    map.insert(code, text);
                }
                code += 1;
            }
            _ => {}
        }
    }
}

fn glyph(name: &str) -> Option<String> {
    if let Some(hex) = name.strip_prefix("uni").or_else(|| name.strip_prefix('u'))
        && let Ok(value) = u32::from_str_radix(hex.get(..hex.len().min(6))?, 16)
    {
        return char::from_u32(value).map(String::from);
    }
    let mut chars = name.chars();
    if let (Some(single), None) = (chars.next(), chars.next()) {
        return Some(single.to_string());
    }
    let text = match name {
        "space" => " ",
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "period" => ".",
        "comma" => ",",
        "colon" => ":",
        "semicolon" => ";",
        "hyphen" | "minus" => "-",
        "exclam" => "!",
        "question" => "?",
        "quotedbl" => "\"",
        "quotesingle" | "quoteright" => "'",
        "quoteleft" => "\u{2018}",
        "parenleft" => "(",
        "parenright" => ")",
        "slash" => "/",
        "at" => "@",
        "underscore" => "_",
        "endash" => "\u{2013}",
        "emdash" => "\u{2014}",
        "bullet" => "\u{2022}",
        "fi" => "fi",
        "fl" => "fl",
        _ => return None,
    };
    Some(text.to_owned())
}

fn cmap(data: &[u8], map: &mut HashMap<u32, String>) {
    let mut lexer = Lexer::new(data, 0, 8);
    let mut section = "";
    let mut values: Vec<Object> = Vec::new();
    while let Some(token) = lexer.token() {
        match token {
            Token::Keyword(word) if word == "beginbfchar" || word == "beginbfrange" => {
                section = if word == "beginbfchar" {
                    "char"
                } else {
                    "range"
                };
                values.clear();
            }
            Token::Keyword(word) if word == "endbfchar" || word == "endbfrange" => {
                apply_cmap(section, &values, map);
                section = "";
                values.clear();
            }
            Token::Object(object) if !section.is_empty() && values.len() < 1 << 20 => {
                values.push(object);
            }
            _ => {}
        }
    }
}

fn apply_cmap(section: &str, values: &[Object], map: &mut HashMap<u32, String>) {
    let code = |object: &Object| match object {
        Object::String(bytes) => Some(
            bytes
                .iter()
                .fold(0u32, |code, &byte| code << 8 | u32::from(byte)),
        ),
        _ => None,
    };
    let unicode = |bytes: &[u8]| -> String {
        let units = bytes.chunks(2).map(|pair| {
            pair.iter()
                .fold(0u16, |unit, &byte| unit << 8 | u16::from(byte))
        });
        char::decode_utf16(units)
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    if section == "char" {
        for pair in values.chunks(2) {
            if let [source, Object::String(target)] = pair
                && let Some(source) = code(source)
            {
                map.insert(source, unicode(target));
            }
        }
        return;
    }
    for triple in values.chunks(3) {
        let [low, high, target] = triple else {
            continue;
        };
        let (Some(low), Some(high)) = (code(low), code(high)) else {
            continue;
        };
        for (offset, source) in (low..=high.min(low.saturating_add(0xFFFF))).enumerate() {
            let text = match target {
                Object::String(bytes) => {
                    let mut bytes = bytes.clone();
                    if let Some(last) = bytes.last_mut() {
                        *last = last.wrapping_add(u8::try_from(offset & 0xFF).unwrap_or(0));
                    }
                    unicode(&bytes)
                }
                Object::Array(items) => match items.get(offset) {
                    Some(Object::String(bytes)) => unicode(bytes),
                    _ => continue,
                },
                _ => continue,
            };
            map.insert(source, text);
        }
    }
}
