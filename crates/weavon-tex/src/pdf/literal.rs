//! The operators of PDF in `\pdfliteral` and in the color stacks.

use std::ops::Range;

use crate::budget::MeteredVec;
use crate::canvas::{Canvas, Filling, point_at};
use crate::color::{color_of, number, part};
use crate::drawing::{Color, Segment};
use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::pdf::image::BIG_POINT;
use crate::values::{Value, entry};

/// The operators that [`Engine::draw_operator`] can run.
const KNOWN: [&str; 36] = [
    "m", "l", "c", "v", "y", "re", "h", "W", "W*", "n", "S", "s", "f", "F", "f*", "B", "B*", "b",
    "b*", "q", "Q", "cm", "w", "J", "j", "M", "d", "gs", "cs", "sc", "scn", "SC", "SCN", "CS",
    "ri", "i",
];
const COLORS: [&str; 6] = ["G", "g", "RG", "rg", "K", "k"];

/// The words that a reader finds in a literal.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Word {
    Number(f64),
    /// A name, a string or a dictionary.
    Operand,
    Operator,
}

struct Words<'a> {
    text: &'a str,
    at: usize,
}

impl Words<'_> {
    /// Returns the end of a string or of a dictionary, which starts at `at`.
    fn end_of_group(&self) -> usize {
        let bytes = &self.text.as_bytes()[self.at..];
        let mut depth = 0_usize;
        let mut escaped = false;
        for (index, byte) in bytes.iter().enumerate() {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'(' | b'<' => depth += 1,
                b')' | b'>' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return self.at + index + 1;
                    }
                }
                _ => {}
            }
        }
        self.text.len()
    }
}

impl Iterator for Words<'_> {
    type Item = (Word, Range<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        let mut rest = self.text[self.at..].trim_ascii_start();
        while rest.starts_with('%') {
            let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
            rest = rest[end..].trim_ascii_start();
        }
        let start = self.text.len() - rest.len();
        self.at = start;
        let first = rest.chars().next()?;
        let (word, end) = match first {
            '(' | '<' => (Word::Operand, self.end_of_group()),
            '[' | ']' | '{' | '}' | ')' | '>' => (Word::Operator, start + 1),
            _ => {
                let is_end = |ch: char| ch.is_ascii_whitespace() || "()<>[]{}/%".contains(ch);
                let name = &rest[first.len_utf8()..];
                let end = first.len_utf8() + name.find(is_end).unwrap_or(name.len());
                let word = match number(&rest[..end]) {
                    _ if first == '/' => Word::Operand,
                    Some(number) => Word::Number(number),
                    None => Word::Operator,
                };
                (word, start + end)
            }
        };
        self.at = end;
        Some((word, start..end))
    }
}

fn device_color(space: &str) -> Option<Color> {
    match space {
        "/DeviceGray" | "/DeviceRGB" => Some(Color::BLACK),
        "/DeviceCMYK" => Some(Color::Cmyk([0.0, 0.0, 0.0, 1.0])),
        _ => None,
    }
}

fn resource_name(operand: &str) -> &str {
    operand.trim_start_matches('/')
}

impl Engine<'_> {
    /// Runs the operators of a literal. The operators that the engine does not
    /// know stay on the page as a text.
    pub(super) fn draw_literal(&mut self, canvas: &mut Canvas, text: &str) -> Run<()> {
        let mut words = Words { text, at: 0 };
        let mut numbers = MeteredVec::new(&self.meter);
        let mut operand = None;
        let mut start = None;
        let mut unknown: Option<Range<usize>> = None;
        while let Some((word, range)) = words.next() {
            self.charge(range.len())?;
            let first = *start.get_or_insert(range.start);
            let operator = &text[range.clone()];
            match word {
                Word::Number(number) => numbers.push(number)?,
                Word::Operand => operand = Some(operator),
                Word::Operator if operator == "[" || operator == "]" => {}
                Word::Operator => {
                    let is_known = KNOWN.contains(&operator) || COLORS.contains(&operator);
                    if is_known && let Some(unknown) = unknown.take() {
                        self.add_literal(canvas, &text[unknown])?;
                    }
                    if !is_known || !self.draw_operator(canvas, operator, &mut numbers, operand)? {
                        let first = unknown.map_or(first, |unknown| unknown.start);
                        unknown = Some(first..range.end);
                    }
                    if operator == "BI" {
                        let data = &text[range.end..];
                        let end = data.find("EI").unwrap_or(data.len());
                        words.at = range.end + end;
                    }
                    numbers.truncate(0);
                    (operand, start) = (None, None);
                }
            }
        }
        if let Some(first) = start {
            let first = unknown.map_or(first, |unknown| unknown.start);
            unknown = Some(first..text.len());
        }
        match unknown {
            Some(unknown) => self.add_literal(canvas, text[unknown].trim_ascii_end()),
            None => Ok(()),
        }
    }

    fn add_literal(&mut self, canvas: &mut Canvas, text: &str) -> Run<()> {
        self.add_output(text.len())?;
        canvas.add_literal(text.into())
    }

    /// Runs one operator with the lengths of PDF. Returns `false` when the
    /// operands are not correct or when a resource is not known.
    fn draw_operator(
        &mut self,
        canvas: &mut Canvas,
        name: &str,
        numbers: &mut [f64],
        operand: Option<&str>,
    ) -> Run<bool> {
        let lengths = match name {
            "m" | "l" | "c" | "v" | "y" | "re" | "w" | "d" => &mut *numbers,
            "cm" => numbers.get_mut(4..).unwrap_or_default(),
            _ => &mut [],
        };
        lengths.iter_mut().for_each(|length| *length *= BIG_POINT);
        let zero = canvas.zero();
        let name = match name {
            "F" => "f",
            "s" | "b" | "b*" if !self.draw_operation(canvas, zero, "h", &[])? => return Ok(false),
            "s" => "S",
            "b" => "B",
            "b*" => "B*",
            name => name,
        };
        match (name, &*numbers, operand) {
            ("y", &[x1, y1, x, y], _) => {
                self.draw_operation(canvas, zero, "c", &[x1, y1, x, y, x, y])
            }
            ("v", &[x2, y2, x, y], _) => {
                let Some(start) = canvas.current_point() else {
                    return Ok(false);
                };
                let [two, end] = [(x2, y2), (x, y)].map(|(x, y)| point_at(zero, x, y));
                canvas.extend(Segment::Curve(start, two, end))
            }
            ("Q", ..) => self.end_scope(canvas),
            ("gs", _, Some(state)) => self.set_graphics_state(canvas, state),
            ("cs", _, Some("/Pattern")) => Ok(true),
            ("cs", _, Some(space)) => {
                let color = device_color(space);
                canvas.set_fill(match color {
                    Some(color) => Filling::Color(color),
                    None => Filling::Resource(resource_name(space).into()),
                });
                Ok(color.is_some())
            }
            ("CS", _, Some(space)) => {
                let color = device_color(space);
                canvas.set_stroke(color.unwrap_or(Color::BLACK));
                Ok(color.is_some())
            }
            ("sc" | "scn", _, Some(pattern)) => {
                canvas.set_fill(Filling::Resource(resource_name(pattern).into()));
                Ok(true)
            }
            ("sc" | "scn", numbers, None) if !canvas.fills_with_resource() => {
                let color = color_of(numbers);
                color
                    .into_iter()
                    .for_each(|color| canvas.set_fill(Filling::Color(color)));
                Ok(color.is_some())
            }
            ("SC" | "SCN", numbers, None) => {
                let color = color_of(numbers);
                color.into_iter().for_each(|color| canvas.set_stroke(color));
                Ok(color.is_some())
            }
            ("sc" | "scn" | "SC" | "SCN" | "gs" | "cs" | "CS" | "ri" | "i" | "y" | "v", ..) => {
                Ok(false)
            }
            (name, numbers, _) => self.draw_operation(canvas, zero, name, numbers),
        }
    }

    /// Ends a scope of a literal. When its end is at a different place than its
    /// start, all later parts of the page move, as in a PDF file of pdfTeX.
    pub(super) fn end_scope(&mut self, canvas: &mut Canvas) -> Run<bool> {
        let here = canvas.zero();
        match canvas.restore()? {
            Some(start) => canvas.shift_from(start, here).map(|()| true),
            None => {
                self.report(Problem::UnbalancedSave, "Q")?;
                Ok(true)
            }
        }
    }

    /// Runs `gs`. A program can define the state after the page, and then the
    /// operator stays on the page as a text.
    fn set_graphics_state(&mut self, canvas: &mut Canvas, name: &str) -> Run<bool> {
        let resources = canvas.resources.clone();
        let resources = self.values_of(&resources)?;
        let states = entry(&resources, &["ExtGState"]);
        let name = resource_name(name);
        self.with_dictionary(states, |engine, states| {
            engine.with_dictionary(entry(states, &[name]), |_, state| {
                let mut is_complete = true;
                for pair in state.as_chunks::<2>().0 {
                    match pair {
                        [Value::Name("CA"), Value::Number(opacity)] => {
                            canvas.set_opacity(None, Some(part(*opacity)));
                        }
                        [Value::Name("ca"), Value::Number(opacity)] => {
                            canvas.set_opacity(Some(part(*opacity)), None);
                        }
                        [Value::Name("Type"), _] => {}
                        [Value::Name("BM"), Value::Name("Normal")] => {}
                        _ => is_complete = false,
                    }
                }
                Ok(is_complete)
            })
        })
    }

    fn with_dictionary(
        &mut self,
        value: Option<&Value>,
        run: impl FnOnce(&mut Self, &[Value]) -> Run<bool>,
    ) -> Run<bool> {
        match value {
            Some(Value::Dictionary(values)) => run(self, values),
            Some(Value::Reference(number)) => {
                let Some(object) = self.pdf.object(*number) else {
                    return Ok(false);
                };
                let text = object.text.clone();
                let text = self.host_text(&text)?;
                match &self.values_of(&text)?[..] {
                    [Value::Dictionary(values)] => run(self, values),
                    _ => Ok(false),
                }
            }
            _ => Ok(false),
        }
    }
}
