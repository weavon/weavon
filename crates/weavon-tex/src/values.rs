//! The values of a dictionary in the form of PDF or of PostScript.

use std::rc::Rc;

use crate::color::number;
use crate::engine::{Engine, Run};

/// The largest number of lists and dictionaries in each other.
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value<'a> {
    Name(&'a str),
    Text(String),
    Number(f64),
    List(Vec<Value<'a>>),
    Dictionary(Vec<Value<'a>>),
    /// The number of an object, from `7 0 R`.
    Reference(i32),
    Boolean(bool),
    Other,
}

impl<'a> Value<'a> {
    pub(crate) fn as_dictionary(&self) -> Option<&[Value<'a>]> {
        match self {
            Value::Dictionary(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn to_text(&self) -> Option<Rc<str>> {
        match self {
            Value::Text(text) => Some(text.as_str().into()),
            Value::Name(name) => Some((*name).into()),
            _ => None,
        }
    }
}

pub(crate) fn entry<'v, 'a>(values: &'v [Value<'a>], names: &[&str]) -> Option<&'v Value<'a>> {
    let (pairs, _) = values.as_chunks::<2>();
    pairs.iter().find_map(|pair| match pair {
        [Value::Name(name), value] if names.contains(name) => Some(value),
        _ => None,
    })
}

pub(crate) fn all_values(text: &str) -> Option<Vec<Value<'_>>> {
    let mut reader = Reader { rest: text };
    let values = reader.values("", MAX_DEPTH)?;
    reader.rest.is_empty().then_some(values)
}

/// Reads the value at the start of a text.
pub(crate) fn first_value(text: &str) -> Option<Value<'_>> {
    let mut reader = Reader { rest: text };
    reader.skip_blanks();
    reader.value(MAX_DEPTH).flatten()
}

impl Engine<'_> {
    /// Reads all values of a text of the program. A text that is not correct
    /// has none.
    pub(crate) fn values_of<'t>(&mut self, text: &'t str) -> Run<Vec<Value<'t>>> {
        self.pay_for_values(text.len())?;
        Ok(all_values(text).unwrap_or_default())
    }

    /// Pays for the values of a text, which can have one value in each byte.
    pub(crate) fn pay_for_values(&mut self, bytes: usize) -> Run<()> {
        self.charge(bytes)?;
        self.meter.check_room(bytes * size_of::<Value>())
    }
}

struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    fn values(&mut self, end: &str, depth: usize) -> Option<Vec<Value<'a>>> {
        let depth = depth.checked_sub(1)?;
        let mut values = Vec::new();
        loop {
            self.skip_blanks();
            if self.rest.is_empty() || !end.is_empty() && self.rest.starts_with(end) {
                self.rest = self.rest.strip_prefix(end)?;
                return Some(values);
            }
            values.extend(self.value(depth)?);
            if let [.., Value::Number(number), Value::Number(_)] = values[..]
                && self.ends_reference()
            {
                values.truncate(values.len() - 2);
                values.push(Value::Reference(number as i32));
            }
        }
    }

    fn skip_blanks(&mut self) {
        loop {
            self.rest = self.rest.trim_ascii_start();
            let Some(comment) = self.rest.strip_prefix('%') else {
                return;
            };
            let end = comment.find(['\r', '\n']).unwrap_or(comment.len());
            self.rest = &comment[end..];
        }
    }

    fn ends_reference(&mut self) -> bool {
        let rest = self.rest.trim_ascii_start().strip_prefix('R');
        let rest = rest.filter(|rest| rest.is_empty() || rest.starts_with(is_word_end));
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn skips(&mut self, start: &str) -> bool {
        let rest = self.rest.strip_prefix(start);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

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
                "true" | "false" => Value::Boolean(word == "true"),
                "null" => Value::Other,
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
        let end = self.rest.find(is_word_end).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }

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

fn is_word_end(ch: char) -> bool {
    ch.is_ascii_whitespace() || "()<>[]{}/%".contains(ch)
}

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

pub(crate) fn text_of(bytes: Vec<u8>) -> String {
    // The mark of the byte order starts a text in UTF-16.
    if let Some(units) = bytes.strip_prefix(b"\xfe\xff") {
        let (units, _) = units.as_chunks::<2>();
        let units: Vec<u16> = units.iter().map(|unit| u16::from_be_bytes(*unit)).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8(bytes).unwrap_or_else(|error| {
        error
            .as_bytes()
            .iter()
            .map(|byte| char::from(*byte))
            .collect()
    })
}
