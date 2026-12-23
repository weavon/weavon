//! The specials that describe the paper, a link or a destination.
//!
//! - `papersize=WIDTH,HEIGHT` is a special of dvips.
//! - `ps:SDict begin ... end` with `H.S`, `H.L`, `H.A`, `H.R` or an operation
//!   `pdfmark` comes from hyperref in the DVI mode. The specials of hyperref
//!   define these names as PostScript procedures.
//! - `pdf:bann`, `pdf:eann`, `pdf:ann` and `pdf:dest` are specials of dvipdfmx.

use std::rc::Rc;

use crate::color::{color_of, number};
use crate::drawing::Color;
use crate::scaled::Scaled;
use crate::scan::UNITS;
use crate::ship::rounded;

/// The size of the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paper {
    /// The size to the right.
    pub width: Scaled,
    /// The size down.
    pub height: Scaled,
}

/// The place that a [`Link`](crate::Link) opens.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    /// An address, for example `https://example.org`.
    Uri(Rc<str>),
    /// The name of a [`Destination`](crate::Destination).
    Destination(Rc<str>),
}

/// The line around the area of a [`Link`](crate::Link).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    /// The width of the line in points of PDF.
    pub width: f32,
    /// The color of the line.
    pub color: Color,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkForm {
    pub(crate) target: Target,
    pub(crate) border: Option<Border>,
}

/// A size here is in points of TeX.
#[derive(Debug, PartialEq)]
pub(crate) enum Mark {
    Paper(Paper),
    /// `H.S`: the current point is the lower left corner of the next link and
    /// the left side of the next destination.
    Start,
    /// `H.R`: the current point is the upper right corner and the upper side.
    End,
    /// `H.L` and `H.A`: the corner and the side are at this height above the
    /// current point.
    EndAbove {
        height: f64,
        moves_destination: bool,
    },
    Link(LinkForm),
    Destination(Rc<str>),
    OpenLink(LinkForm),
    CloseLink,
    /// A link with its own size at the current point.
    LinkBox {
        form: LinkForm,
        width: Scaled,
        height: Scaled,
        depth: Scaled,
    },
    DestinationHere(Rc<str>),
}

/// The longest special that can have a meaning here. It limits the memory for
/// the values of one special.
const MAX_LENGTH: usize = 1 << 16;

/// Returns `None` for a special that has no meaning here.
pub(crate) fn read_mark(text: &str) -> Option<Mark> {
    if text.len() > MAX_LENGTH {
        return None;
    }
    if let Some(sizes) = text.strip_prefix("papersize=") {
        let (width, height) = sizes.split_once(',')?;
        let [width, height] = [size_of(width)?, size_of(height)?];
        let is_paper = width.min(height) > Scaled::ZERO;
        return is_paper.then_some(Mark::Paper(Paper { width, height }));
    }
    if let Some(operation) = text.strip_prefix("pdf:") {
        return pdf_mark(operation.trim_ascii());
    }
    let program = text.strip_prefix("ps:SDict begin ")?.strip_suffix(" end")?;
    postscript_mark(program.trim_ascii())
}

/// hyperref puts the corner lower than the height of the line by this size.
const HEIGHT_MARGIN: f64 = 2.0;

fn postscript_mark(program: &str) -> Option<Mark> {
    if let Some(values) = program.strip_prefix('[') {
        let values = all_values(values.strip_suffix("pdfmark")?)?;
        let (Value::Name(kind), values) = values.split_last()? else {
            return None;
        };
        return match *kind {
            "ANN" => link_form(values).map(Mark::Link),
            "DEST" => entry(values, &["Dest"])?.to_text().map(Mark::Destination),
            _ => None,
        };
    }
    let above = |size: &str, moves_destination| {
        let height = size.trim_ascii().parse::<f64>().ok()? - HEIGHT_MARGIN;
        height.is_finite().then_some(Mark::EndAbove {
            height,
            moves_destination,
        })
    };
    match program {
        "H.S" => Some(Mark::Start),
        "H.R" => Some(Mark::End),
        _ => match program.strip_suffix("H.L") {
            Some(size) => above(size, false),
            None => above(program.strip_suffix("H.A")?, true),
        },
    }
}

fn pdf_mark(operation: &str) -> Option<Mark> {
    let name_end = operation.find(|ch: char| !ch.is_ascii_alphabetic());
    let (name, mut rest) = operation.split_at(name_end.unwrap_or(operation.len()));
    match name {
        "bann" | "bannot" | "beginann" => {
            let values = all_values(rest)?;
            link_form(values.first()?.as_dictionary()?).map(Mark::OpenLink)
        }
        "eann" | "eannot" | "endann" => Some(Mark::CloseLink),
        "ann" | "annot" | "annotate" | "annotation" => {
            let mut sizes = [Scaled::ZERO; 3];
            while let Some((key, after)) = rest.trim_ascii_start().split_once(' ')
                && let Some(place) = ["width", "height", "depth"]
                    .iter()
                    .position(|name| *name == key)
            {
                let after = after.trim_ascii_start();
                let end = after.find([' ', '<']).unwrap_or(after.len());
                sizes[place] = size_of(&after[..end])?;
                rest = &after[end..];
            }
            let [width, height, depth] = sizes;
            let form = link_form(all_values(rest)?.first()?.as_dictionary()?)?;
            Some(Mark::LinkBox {
                form,
                width,
                height,
                depth,
            })
        }
        "dest" => {
            let values = all_values(rest)?;
            values.first()?.to_text().map(Mark::DestinationHere)
        }
        _ => None,
    }
}

/// Reads a size such as `8.5in` or `614.295pt`.
fn size_of(text: &str) -> Option<Scaled> {
    let text = text.trim_ascii();
    let (number, unit) = text.split_at(text.find(|ch: char| ch.is_ascii_alphabetic())?);
    let unit = unit.strip_prefix("true").unwrap_or(unit).trim_ascii();
    let points = match unit {
        "pt" => 1.0,
        _ => {
            let (_, numerator, denominator) = UNITS.iter().find(|(name, ..)| *name == unit)?;
            *numerator as f64 / *denominator as f64
        }
    };
    let size = number.trim_ascii().parse::<f64>().ok()? * points * 65_536.0;
    let is_size = size.abs() <= f64::from(Scaled::MAX.0);
    is_size.then(|| rounded(size))
}

/// A value of PDF or PostScript.
#[derive(Debug, Clone, PartialEq)]
enum Value<'a> {
    Name(&'a str),
    Text(String),
    Number(f64),
    List(Vec<Value<'a>>),
    Dictionary(Vec<Value<'a>>),
    /// A value that has no meaning here, for example `true`.
    Other,
}

impl<'a> Value<'a> {
    fn as_dictionary(&self) -> Option<&[Value<'a>]> {
        match self {
            Value::Dictionary(values) => Some(values),
            _ => None,
        }
    }

    fn to_text(&self) -> Option<Rc<str>> {
        match self {
            Value::Text(text) => Some(text.as_str().into()),
            Value::Name(name) => Some((*name).into()),
            _ => None,
        }
    }
}

fn entry<'v, 'a>(values: &'v [Value<'a>], names: &[&str]) -> Option<&'v Value<'a>> {
    let (pairs, _) = values.as_chunks::<2>();
    pairs.iter().find_map(|pair| match pair {
        [Value::Name(name), value] if names.contains(name) => Some(value),
        _ => None,
    })
}

fn link_form(values: &[Value]) -> Option<LinkForm> {
    if entry(values, &["Subtype"]) != Some(&Value::Name("Link")) {
        return None;
    }
    let target = match entry(values, &["Dest"]) {
        Some(name) => Target::Destination(name.to_text()?),
        None => {
            let action = entry(values, &["Action", "A"])?.as_dictionary()?;
            match entry(action, &["URI"]) {
                Some(address) => Target::Uri(address.to_text()?),
                None if entry(action, &["S", "Subtype"]) == Some(&Value::Name("GoTo")) => {
                    Target::Destination(entry(action, &["D", "Dest"])?.to_text()?)
                }
                None => return None,
            }
        }
    };
    let numbers = |names: &[&str]| -> Option<Vec<f64>> {
        let Value::List(values) = entry(values, names)? else {
            return None;
        };
        let numbers = values.iter().map_while(|value| match value {
            Value::Number(number) => Some(*number),
            _ => None,
        });
        Some(numbers.collect())
    };
    // A link of PDF has a black border of one point when the file gives none.
    let width = match numbers(&["Border"]).as_deref() {
        Some([_, _, width, ..]) => *width as f32,
        _ => 1.0,
    };
    let color = numbers(&["Color", "C"]).and_then(|numbers| color_of(&numbers));
    let border = Border {
        width,
        color: color.unwrap_or(Color::BLACK),
    };
    Some(LinkForm {
        target,
        border: (width > 0.0).then_some(border),
    })
}

fn all_values(text: &str) -> Option<Vec<Value<'_>>> {
    const MAX_DEPTH: usize = 8;
    let mut reader = Reader { rest: text };
    let values = reader.values("", MAX_DEPTH)?;
    reader.rest.is_empty().then_some(values)
}

struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    /// Reads the values before `end`. An empty `end` is the end of the text.
    fn values(&mut self, end: &str, depth: usize) -> Option<Vec<Value<'a>>> {
        let depth = depth.checked_sub(1)?;
        let mut values = Vec::new();
        loop {
            self.rest = self.rest.trim_ascii_start();
            if self.rest.is_empty() || !end.is_empty() && self.rest.starts_with(end) {
                self.rest = self.rest.strip_prefix(end)?;
                return Some(values);
            }
            values.extend(self.value(depth)?);
        }
    }

    fn skips(&mut self, start: &str) -> bool {
        let rest = self.rest.strip_prefix(start);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// Returns no value for a PostScript operator.
    fn value(&mut self, depth: usize) -> Option<Option<Value<'a>>> {
        let value = if self.skips("<<") {
            Value::Dictionary(self.values(">>", depth)?)
        } else if self.skips("[") {
            Value::List(self.values("]", depth)?)
        } else if self.skips("(") {
            Value::Text(self.string()?)
        } else if self.skips("<") {
            let (digits, rest) = self.rest.split_once('>')?;
            self.rest = rest;
            Value::Text(hexadecimal(digits)?)
        } else if self.skips("/") {
            Value::Name(self.word())
        } else {
            let word = self.word();
            match word {
                "" => return None,
                "true" | "false" | "null" => Value::Other,
                _ if word.starts_with('@') => Value::Other,
                _ => match number(word) {
                    Some(number) => Value::Number(number),
                    None => return Some(None),
                },
            }
        };
        Some(Some(value))
    }

    fn word(&mut self) -> &'a str {
        let is_end = |ch: char| ch.is_ascii_whitespace() || "()<>[]{}/%".contains(ch);
        let end = self.rest.find(is_end).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }

    /// Reads a string after its first parenthesis.
    fn string(&mut self) -> Option<String> {
        let mut text = Vec::new();
        let mut depth = 1;
        let bytes = self.rest.as_bytes();
        let mut at = 0;
        loop {
            let byte = *bytes.get(at)?;
            at += 1;
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        self.rest = self.rest.get(at..)?;
                        return Some(text_of(text));
                    }
                }
                b'\\' => {
                    let (escaped, size) = escape(bytes.get(at..)?)?;
                    text.extend(escaped);
                    at += size;
                    continue;
                }
                _ => {}
            }
            text.push(byte);
        }
    }
}

/// Returns the byte of an escape without its backslash, and the size of the
/// escape.
fn escape(bytes: &[u8]) -> Option<(Option<u8>, usize)> {
    let digits = bytes.iter().take(3);
    let digits = digits.take_while(|byte| matches!(byte, b'0'..=b'7'));
    let (code, size) = digits.fold((0_u32, 0), |(code, size), digit| {
        (code * 8 + u32::from(digit - b'0'), size + 1)
    });
    if size > 0 {
        return Some((Some(code as u8), size));
    }
    let byte = match *bytes.first()? {
        b'\n' => return Some((None, 1)),
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'b' => 0x08,
        b'f' => 0x0c,
        byte => byte,
    };
    Some((Some(byte), 1))
}

fn hexadecimal(digits: &str) -> Option<String> {
    let digits = digits.chars().filter(|ch| !ch.is_ascii_whitespace());
    let digits: Vec<u8> = digits
        .map(|ch| Some(ch.to_digit(16)? as u8))
        .collect::<Option<_>>()?;
    let bytes = digits
        .chunks(2)
        .map(|pair| pair[0] * 16 + pair.get(1).unwrap_or(&0));
    Some(text_of(bytes.collect()))
}

/// A text that is not UTF-8 has one character for each byte.
fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|error| {
        error
            .as_bytes()
            .iter()
            .map(|byte| char::from(*byte))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_of(entries: &str) -> Option<Target> {
        match read_mark(&format!("pdf:bann <</Subtype/Link{entries}>>"))? {
            Mark::OpenLink(form) => Some(form.target),
            _ => None,
        }
    }

    #[test]
    fn a_string_has_the_escapes_of_pdf() {
        for (value, address) in [
            ("(a(b)c)", "a(b)c"),
            (r"(a\(b\\c\)d)", r"a(b\c)d"),
            (r"(\101\1012\60)", "AA20"),
            ("(a\\\nb)", "ab"),
            ("(caf\u{e9})", "caf\u{e9}"),
            (r"(caf\351)", "caf\u{e9}"),
            (r"(caf\303\251)", "caf\u{e9}"),
            ("<61 62 6>", "ab`"),
            ("<4A4b>", "JK"),
        ] {
            let target = target_of(&format!("/A<</S/URI/URI {value}>>"));
            assert_eq!(target, Some(Target::Uri(address.into())), "{value}");
        }
        for value in ["(a", r"(a\", r"(a\)", "<6g>", "<61", "", "12", "[(a)]"] {
            let target = target_of(&format!("/A<</S/URI/URI {value}>>"));
            assert_eq!(target, None, "{value}");
        }
    }

    #[test]
    fn a_link_has_the_border_of_pdf() {
        let border = |width, color| Some(Border { width, color });
        for (entries, expected) in [
            ("", border(1.0, Color::BLACK)),
            ("/Border[0 0 0]", None),
            ("/Border[0 0 2]/C[0.5]", border(2.0, Color::Gray(0.5))),
            (
                "/Border[0 0 1[3 3]]/C[1 0 0]",
                border(1.0, Color::Rgb([1.0, 0.0, 0.0])),
            ),
            ("/Border[0 0 -1]", None),
            ("/C[1 0]", border(1.0, Color::BLACK)),
        ] {
            let text = format!("pdf:ann <</Subtype/Link/Dest(a){entries}>>");
            let mark = Mark::LinkBox {
                form: LinkForm {
                    target: Target::Destination("a".into()),
                    border: expected,
                },
                width: Scaled::ZERO,
                height: Scaled::ZERO,
                depth: Scaled::ZERO,
            };
            assert_eq!(read_mark(&text), Some(mark), "{entries}");
        }
    }

    #[test]
    fn a_target_can_be_an_action_or_a_destination() {
        for (entries, target) in [
            ("/Dest/a", Some(Target::Destination("a".into()))),
            ("/Dest(a)", Some(Target::Destination("a".into()))),
            ("/A<</S/GoTo/D(a)>>", Some(Target::Destination("a".into()))),
            ("/A<</S/GoToR/D(a)/F(b.pdf)>>", None),
            ("/A<</S/Launch/F(b)>>", None),
            ("/Dest[3 /Fit]", None),
            ("", None),
        ] {
            assert_eq!(target_of(entries), target, "{entries}");
        }
        let other = "pdf:bann <</Subtype/Text/Dest(a)>>";
        assert_eq!(read_mark(other), None);
    }

    #[test]
    fn a_paper_has_each_unit_of_tex() {
        let paper = |text: &str| match read_mark(&format!("papersize={text}")) {
            Some(Mark::Paper(Paper { width, height })) => Some((width.0, height.0)),
            _ => None,
        };
        assert_eq!(paper("1pt,1pc"), Some((65_536, 12 * 65_536)));
        assert_eq!(paper("1in, 2.54cm"), Some((4_736_287, 4_736_287)));
        assert_eq!(paper("72truebp,25.4 mm"), Some((4_736_287, 4_736_287)));
        for text in [
            "1pt",
            "1pt,",
            "1,1",
            "0pt,1pt",
            "-1pt,1pt",
            "1ex,1pt",
            "nanpt,1pt",
        ] {
            assert_eq!(paper(text), None, "{text}");
        }
        assert_eq!(paper("1e9in,1pt"), None);
    }

    #[test]
    fn deep_and_long_values_have_no_meaning() {
        let nested = |depth: usize| {
            let (open, close) = ("[".repeat(depth), "]".repeat(depth));
            read_mark(&format!(
                "pdf:bann <</Subtype/Link/Dest(a)/X{open}{close}>>"
            ))
        };
        assert!(nested(5).is_some());
        assert!(nested(8).is_none());
        assert!(nested(10_000).is_none());
        let name = |size: usize| read_mark(&format!("pdf:dest ({})", "a".repeat(size)));
        assert!(name(1_000).is_some());
        assert!(name(MAX_LENGTH).is_none());
    }
}
