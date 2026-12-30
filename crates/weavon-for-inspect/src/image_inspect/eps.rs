//! EPS header comments, fonts and color operators.
//!
//! An EPS file is a program. This reader does not run it. It follows the names that the program
//! can call, so it finds each color operator and each font name that the drawing can reach.

use super::{ImageFacts, ImageFormat, ImagePage};
use crate::error::{Budget, InspectError};
use crate::pdf_inspect::ColorModel;
use crate::typeface;

const DOS_SIGNATURE: &[u8] = b"\xc5\xd0\xd3\xc6";

/// A font that an EPS file uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpsFont {
    /// The PostScript name, for example `Helvetica-Bold`.
    pub name: String,
    /// The family, for example `Helvetica`.
    pub family: String,
    /// Whether the file has the font program.
    pub is_embedded: bool,
}

/// The PostScript part of a file. A DOS file has a header and a preview around it.
fn postscript(bytes: &[u8]) -> Option<&[u8]> {
    if !bytes.starts_with(DOS_SIGNATURE) {
        return Some(bytes);
    }
    let field = |at: usize| {
        let field = bytes.get(at..)?.first_chunk::<4>()?;
        usize::try_from(u32::from_le_bytes(*field)).ok()
    };
    bytes.get(field(4)?..)?.get(..field(8)?)
}

pub(super) fn inspect(bytes: &[u8], budget: &Budget) -> Result<ImageFacts, InspectError> {
    let program = postscript(bytes).ok_or(InspectError::Damaged(
        "the PostScript part is outside the file",
    ))?;
    let first = lines(program).next().unwrap_or_default();
    if !(first.starts_with(b"%!PS-Adobe-") && contains(first, b"EPSF-")) {
        return Err(InspectError::UnknownFormat);
    }
    let comments = Comments::read(program, budget)?;
    let (left, bottom, right, top) = comments
        .exact_box
        .or(comments.whole_box)
        .ok_or(InspectError::Damaged("the EPS file has no %%BoundingBox"))?;
    if !(right > left && top > bottom && (right - left).is_finite() && (top - bottom).is_finite()) {
        return Err(InspectError::Damaged("the %%BoundingBox is empty"));
    }
    let drawing = Drawing::read(program, budget)?;
    Ok(ImageFacts {
        format: ImageFormat::Eps,
        byte_len: 0,
        pages: vec![ImagePage {
            print_size: Some((right - left, top - bottom)),
            colors: drawing.colors(budget)?,
            ..ImagePage::default()
        }],
        image_count: 1,
        fonts: drawing.fonts(&comments),
        software: comments.creator,
    })
}

fn contains(line: &[u8], part: &[u8]) -> bool {
    line.windows(part.len()).any(|window| window == part)
}

/// The lines of a program that has the line ends of any system.
fn lines(program: &[u8]) -> impl Iterator<Item = &[u8]> {
    program.split(|byte| matches!(byte, b'\r' | b'\n'))
}

type Corners = (f64, f64, f64, f64);

/// The structure comments of the program.
#[derive(Debug, Default)]
struct Comments {
    whole_box: Option<Corners>,
    exact_box: Option<Corners>,
    creator: Option<String>,
    /// The fonts that the program names in its comments.
    named: Vec<String>,
    /// The fonts whose programs are in the file.
    supplied: Vec<String>,
}

impl Comments {
    fn read(program: &[u8], budget: &Budget) -> Result<Self, InspectError> {
        let mut comments = Self::default();
        let mut depth = 0_usize;
        let mut previous = String::new();
        for line in lines(program) {
            let Some(comment) = line.strip_prefix(b"%%") else {
                continue;
            };
            budget.item()?;
            let comment = String::from_utf8_lossy(comment.get(..1024).unwrap_or(comment));
            let (key, value) = match comment.strip_prefix('+') {
                Some(more) => (previous.as_str(), more),
                None => comment.split_once(':').unwrap_or((&comment, "")),
            };
            match key.trim() {
                "BeginDocument" => depth += 1,
                "EndDocument" => depth = depth.saturating_sub(1),
                "BoundingBox" if depth == 0 => {
                    comments.whole_box = comments.whole_box.or_else(|| corners(value));
                }
                "HiResBoundingBox" if depth == 0 => {
                    comments.exact_box = comments.exact_box.or_else(|| corners(value));
                }
                "Creator" if depth == 0 && comments.creator.is_none() => {
                    let creator = value.trim().trim_matches(['(', ')']);
                    comments.creator = (!creator.is_empty()).then(|| creator.to_owned());
                }
                "DocumentFonts"
                | "DocumentNeededFonts"
                | "DocumentSuppliedFonts"
                | "IncludeFont" => comments.named.extend(names(value)),
                "DocumentNeededResources" | "DocumentSuppliedResources" | "IncludeResource" => {
                    comments.named.extend(font_resource(value));
                }
                "BeginFont" => comments.supplied.extend(names(value).take(1)),
                "BeginResource" => comments.supplied.extend(font_resource(value).take(1)),
                _ => {}
            }
            let key = key.to_owned();
            previous = key;
        }
        Ok(comments)
    }
}

fn corners(value: &str) -> Option<Corners> {
    let mut numbers = value
        .split_whitespace()
        .map(|number| number.parse::<f64>().ok());
    let mut next = || numbers.next()?.filter(|number| number.is_finite());
    Some((next()?, next()?, next()?, next()?))
}

fn names(value: &str) -> impl Iterator<Item = String> {
    value
        .split_whitespace()
        .filter(|name| *name != "(atend)")
        .map(|name| name.trim_matches(['(', ')', '/']).to_owned())
        .filter(|name| !name.is_empty())
}

/// The names of `font Helvetica Times-Roman`. A different resource type has none.
fn font_resource(value: &str) -> impl Iterator<Item = String> {
    let value = value.trim().strip_prefix("font ").unwrap_or_default();
    names(value)
}

/// A piece of the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Token<'a> {
    /// `/name`
    Name(&'a [u8]),
    /// An operator, a call or a number.
    Word(&'a [u8]),
    Open,
    Close,
    /// A string or an array bracket.
    Other,
}

struct Tokens<'a> {
    rest: &'a [u8],
    /// A bracket has no partner before the rest is this long.
    lone_until: usize,
}

fn is_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || b"\0()<>[]{}/%".contains(&byte)
}

impl<'a> Tokens<'a> {
    fn skip(&mut self, len: usize) {
        self.rest = self.rest.get(len..).unwrap_or_default();
    }

    fn word(&mut self) -> &'a [u8] {
        let len = self
            .rest
            .iter()
            .position(|byte| is_delimiter(*byte))
            .unwrap_or(self.rest.len());
        let word = self.rest.get(..len).unwrap_or_default();
        self.skip(len);
        word
    }

    /// The length of a string with its brackets. A bracket with no partner near it is not a
    /// string, and then no other bracket near it starts one.
    fn string_len(&mut self) -> Option<usize> {
        const LONGEST: usize = 1 << 16;
        if self.rest.len() > self.lone_until {
            return None;
        }
        let mut depth = 0_usize;
        let mut is_escaped = false;
        for (at, byte) in self.rest.iter().take(LONGEST).enumerate() {
            match byte {
                _ if is_escaped => is_escaped = false,
                b'\\' => is_escaped = true,
                b'(' => depth += 1,
                b')' if depth == 1 => return Some(at + 1),
                b')' => depth -= 1,
                _ => {}
            }
        }
        self.lone_until = self.rest.len().saturating_sub(LONGEST);
        None
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let first = *self.rest.first()?;
            return Some(match first {
                b'%' => {
                    let end = self
                        .rest
                        .iter()
                        .position(|byte| matches!(byte, b'\r' | b'\n'));
                    self.skip(end.unwrap_or(self.rest.len()));
                    continue;
                }
                byte if byte.is_ascii_whitespace() || byte == 0 => {
                    self.skip(1);
                    continue;
                }
                b'/' => {
                    self.skip(1);
                    if self.rest.starts_with(b"/") {
                        self.skip(1);
                    }
                    Token::Name(self.word())
                }
                b'{' => {
                    self.skip(1);
                    Token::Open
                }
                b'}' => {
                    self.skip(1);
                    Token::Close
                }
                b'(' => {
                    let len = self.string_len().unwrap_or(1);
                    self.skip(len);
                    Token::Other
                }
                b'<' | b'>' | b'[' | b']' | b')' => {
                    self.skip(1);
                    Token::Other
                }
                _ => Token::Word(self.word()),
            });
        }
    }
}

/// A line of image data. Data has no spaces, and a program line of this length has some.
fn is_data(line: &[u8]) -> bool {
    const SHORTEST: usize = 60;
    let is_binary = line
        .iter()
        .any(|byte| *byte >= 0x80 || (*byte < 0x20 && *byte != b'\t'));
    let is_dense = line.len() >= SHORTEST
        && !line.starts_with(b"%")
        && !line.starts_with(b"/")
        && !line.contains(&b' ');
    is_binary || is_dense
}

/// What a procedure calls.
#[derive(Debug, Default)]
struct Procedure<'a> {
    calls: Vec<&'a [u8]>,
    /// Whether some of the calls depend on a condition.
    is_conditional: bool,
}

/// The procedures that run where they stand, for example in a loop or after a condition.
const UNNAMED: &[u8] = b"";

#[derive(Debug, Default)]
struct Drawing<'a> {
    procedures: Vec<(&'a [u8], Vec<Procedure<'a>>)>,
    /// What the program calls outside of its procedures.
    calls: Vec<&'a [u8]>,
    /// The fonts that the program selects by name.
    selected: Vec<&'a [u8]>,
    /// The names that the program gives to its own fonts.
    defined: Vec<&'a [u8]>,
    /// The fonts with a font program in the file.
    supplied: Vec<&'a [u8]>,
    /// Whether the program selects a font by a computed name.
    has_computed_font: bool,
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

impl<'a> Drawing<'a> {
    fn read(program: &'a [u8], budget: &Budget) -> Result<Self, InspectError> {
        let mut drawing = Self::default();
        let mut scan = Scan::default();
        let mut skipped_bytes = 0_usize;
        let mut skipped_lines = 0_usize;
        let mut was_data = false;
        // A string can cross a line end, so the tokens come from blocks of lines.
        let mut block_start = 0_usize;
        let mut at = 0_usize;
        let flush = |from: usize, to: usize, drawing: &mut Self, scan: &mut Scan<'a>| {
            let rest = program.get(from..to).unwrap_or_default();
            let tokens = Tokens {
                rest,
                lone_until: usize::MAX,
            };
            for token in tokens {
                budget.item()?;
                drawing.see(token, scan);
            }
            Ok::<_, InspectError>(())
        };
        for line in lines(program) {
            let start = at;
            at += line.len() + 1;
            if skipped_bytes > 0 || skipped_lines > 0 {
                skipped_bytes = skipped_bytes.saturating_sub(line.len() + 1);
                skipped_lines = skipped_lines.saturating_sub(1);
                block_start = at;
                continue;
            }
            let count = line
                .strip_prefix(b"%%BeginData:")
                .or_else(|| line.strip_prefix(b"%%BeginBinary:"));
            if let Some(count) = count {
                let text = String::from_utf8_lossy(count);
                let number = text
                    .split_whitespace()
                    .next()
                    .and_then(|count| count.parse().ok());
                if text.contains("Lines") {
                    skipped_lines = number.unwrap_or(0);
                } else {
                    skipped_bytes = number.unwrap_or(0);
                }
            }
            let is_end = was_data && contains(line, b"~>");
            was_data = !is_end && is_data(line);
            if was_data || is_end || count.is_some() {
                flush(block_start, start, &mut drawing, &mut scan)?;
                block_start = at;
            }
        }
        flush(block_start, program.len(), &mut drawing, &mut scan)?;
        Ok(drawing)
    }

    fn push_procedure(&mut self, name: &'a [u8], body: Procedure<'a>) {
        if let Some((_, list)) = self.procedures.iter_mut().find(|(k, _)| *k == name) {
            list.push(body);
        } else {
            self.procedures.push((name, vec![body]));
        }
    }

    fn see(&mut self, token: Token<'a>, scan: &mut Scan<'a>) {
        match token {
            Token::Open => {
                if let Some((_, body, depth)) = &mut scan.open {
                    *depth += 1;
                    body.is_conditional = true;
                } else {
                    scan.open = Some((scan.name, Procedure::default(), 1));
                }
            }
            Token::Close => match scan.open.take() {
                Some((name, body, 1)) => {
                    self.push_procedure(name.unwrap_or(UNNAMED), body);
                }
                Some((name, body, depth)) => scan.open = Some((name, body, depth - 1)),
                None => {}
            },
            Token::Name(name) => self.see_name(name, scan),
            Token::Word(word) => {
                self.see_font_operator(word, scan);
                // `false 3 colorimage` has the count of the channels before the operator.
                let word: &[u8] = match (word, scan.last_word.replace(word)) {
                    (b"colorimage", Some(b"3")) => b"setrgbcolor",
                    (b"colorimage", Some(b"4")) => b"setcmykcolor",
                    _ => word,
                };
                match &mut scan.open {
                    Some((_, body, _)) => body.calls.push(word),
                    None if word == b"load" => {
                        // `/k /setcmykcolor load def` gives an operator a second name.
                        if let (Some(alias), Some(source)) = (scan.name_before, scan.name) {
                            self.push_procedure(
                                alias,
                                Procedure {
                                    calls: vec![source],
                                    is_conditional: false,
                                },
                            );
                        }
                    }
                    None => push_unique(&mut self.calls, word),
                }
            }
            Token::Other => {}
        }
        // `/Name 12 selectfont` has one word between the name and the operator.
        scan.words_since_name = match token {
            Token::Name(_) => 0,
            _ => scan.words_since_name.saturating_add(1),
        };
        if !matches!(token, Token::Name(_) | Token::Word(b"bind" | b"load")) && scan.open.is_none()
        {
            let is_number = matches!(token, Token::Word([b'0'..=b'9' | b'.' | b'-', ..]));
            if !is_number {
                scan.name = None;
            }
        }
    }

    fn see_name(&mut self, name: &'a [u8], scan: &mut Scan<'a>) {
        if scan.last_name == Some(b"FontName".as_slice()) && scan.words_since_name == 0 {
            push_unique(&mut self.supplied, name);
        }
        if name.starts_with(b"Device") || matches!(name, b"Separation" | b"Indexed") {
            // A color space by its name, for example `/DeviceRGB setcolorspace`.
            match &mut scan.open {
                Some((_, body, _)) => body.calls.push(name),
                None => push_unique(&mut self.calls, name),
            }
        }
        scan.last_name = Some(name);
        if scan.open.is_none() {
            scan.name_before = scan.name;
            scan.name = Some(name);
        }
    }

    fn see_font_operator(&mut self, word: &'a [u8], scan: &Scan<'a>) {
        let distance = match word {
            b"findfont" => 0,
            b"selectfont" => 1,
            b"definefont" => {
                if let Some(name) = scan.last_name {
                    push_unique(&mut self.defined, name);
                }
                return;
            }
            _ => return,
        };
        match scan.last_name.filter(|_| scan.words_since_name == distance) {
            Some(name) => push_unique(&mut self.selected, name),
            None => self.has_computed_font = true,
        }
    }

    fn fonts(&self, comments: &Comments) -> Option<Vec<EpsFont>> {
        let mut names: Vec<String> = self
            .selected
            .iter()
            .filter(|name| !self.defined.contains(*name))
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .chain(comments.named.iter().cloned())
            .chain(comments.supplied.iter().cloned())
            .collect();
        weavon_base::sort::sort_unstable(&mut names);
        names.dedup();
        if names.is_empty() && self.has_computed_font {
            return None;
        }
        let fonts = names.into_iter().map(|name| EpsFont {
            family: typeface::postscript_family(typeface::without_subset_prefix(&name).0),
            is_embedded: comments.supplied.iter().any(|s| s == &name)
                || self.supplied.contains(&name.as_bytes()),
            name,
        });
        Some(fonts.collect())
    }

    /// The color spaces that the drawing uses, or `None` when a condition in the program selects
    /// one of them.
    fn colors(&self, budget: &Budget) -> Result<Option<Vec<ColorModel>>, InspectError> {
        // Each name that the drawing can call, with whether it always calls it.
        let mut reached: Vec<(&[u8], bool)> = Vec::new();
        let mut waiting = vec![(UNNAMED, false)];
        waiting.extend(self.calls.iter().map(|call| (*call, true)));
        while let Some((name, is_certain)) = waiting.pop() {
            budget.item()?;
            if let Some((_, known)) = reached.iter_mut().find(|(k, _)| *k == name) {
                if *known || !is_certain {
                    continue;
                }
                *known = true;
            } else {
                reached.push((name, is_certain));
            }
            let own = self
                .procedures
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.as_slice())
                .unwrap_or_default();
            // The last definition counts, but this reader does not know which one ran.
            let is_certain = is_certain && own.len() == 1;
            for procedure in own {
                let is_certain = is_certain && !procedure.is_conditional;
                waiting.extend(procedure.calls.iter().map(|call| (*call, is_certain)));
            }
        }
        let mut colors: Vec<(ColorModel, bool)> = Vec::new();
        let mut record_color = |model: ColorModel, certain: bool| {
            if let Some((_, slot)) = colors.iter_mut().find(|(m, _)| *m == model) {
                *slot |= certain;
            } else {
                colors.push((model, certain));
            }
        };
        for (name, is_certain) in reached {
            let model = match name {
                b"setgray" | b"DeviceGray" => ColorModel::Gray,
                b"setrgbcolor" | b"sethsbcolor" | b"DeviceRGB" => ColorModel::Rgb,
                b"setcmykcolor" | b"DeviceCMYK" => ColorModel::Cmyk,
                b"setcustomcolor" | b"Separation" | b"DeviceN" => ColorModel::Separation,
                b"colorimage" => {
                    record_color(ColorModel::Rgb, false);
                    record_color(ColorModel::Cmyk, false);
                    continue;
                }
                _ => continue,
            };
            record_color(model, is_certain);
        }
        if colors.is_empty() {
            // A drawing starts with black in the gray space.
            colors.push((ColorModel::Gray, true));
        }
        weavon_base::sort::sort_unstable_by(&mut colors, |a, b| a.0.cmp(&b.0));
        let is_certain = colors.iter().all(|(_, is_certain)| *is_certain);
        Ok(is_certain.then(|| colors.into_iter().map(|(m, _)| m).collect()))
    }
}

#[derive(Debug, Default)]
struct Scan<'a> {
    /// The open procedure: its name, its content and the depth of its brackets.
    open: Option<(Option<&'a [u8]>, Procedure<'a>, usize)>,
    /// The name that a definition at this place would have, and the name before it.
    name: Option<&'a [u8]>,
    name_before: Option<&'a [u8]>,
    last_name: Option<&'a [u8]>,
    last_word: Option<&'a [u8]>,
    words_since_name: usize,
}
