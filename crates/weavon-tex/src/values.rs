//! The values of a dictionary in the form of PDF or of PostScript.

use std::rc::Rc;

use crate::color::number;
use crate::engine::{Engine, Run};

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

pub(crate) fn first_value(text: &str) -> Option<Value<'_>> {
    let mut reader = Reader { rest: text };
    reader.skip_blanks();
    reader.value(MAX_DEPTH).flatten()
}

impl Engine<'_> {
    pub(crate) fn values_of<'t>(&mut self, text: &'t str) -> Run<Vec<Value<'t>>> {
        self.pay_for_values(text.len())?;
        Ok(all_values(text).unwrap_or_default())
    }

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
        } else if self.rest.starts_with('(') {
            let (string, rest) = self.rest.split_at(string_size(self.rest.as_bytes())?);
            self.rest = rest;
            Value::Text(unescaped(&string[1..string.len() - 1]))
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
}

/// Returns the size of the string at the start of `bytes`, with its
/// parentheses. Returns `None` when the string has no end.
fn string_size(bytes: &[u8]) -> Option<usize> {
    let mut depth = 0_usize;
    let mut is_escaped = false;
    let end = bytes.iter().position(|byte| {
        match byte {
            _ if is_escaped => {
                is_escaped = false;
                return false;
            }
            b'\\' => is_escaped = true,
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        depth == 0
    })?;
    Some(end + 1)
}

/// Returns the size of the first token of `bytes`. A blank is a token. Returns
/// `None` at the end of the bytes and for a string that has no end.
pub(crate) fn token_size(bytes: &[u8]) -> Option<usize> {
    let size_to = |is_end: fn(u8) -> bool| {
        let rest = bytes.iter().skip(1);
        1 + rest.take_while(|byte| !is_end(**byte)).count()
    };
    let ends_word = |byte: u8| is_word_end(char::from(byte));
    match bytes {
        [b'(', ..] => string_size(bytes),
        [b'<', b'<', ..] | [b'>', b'>', ..] => Some(2),
        [b'<', ..] => Some(1 + bytes.iter().position(|byte| *byte == b'>')?),
        [b'%', ..] => Some(size_to(|byte| matches!(byte, b'\r' | b'\n'))),
        [b'/', ..] => Some(size_to(ends_word)),
        [first, ..] if ends_word(*first) => Some(1),
        [_, ..] => Some(size_to(ends_word)),
        [] => None,
    }
}

/// Reads the text between the parentheses of a string.
pub(crate) fn unescaped(text: &str) -> String {
    let mut rest = text.as_bytes();
    let mut bytes = Vec::new();
    while let [byte, after @ ..] = rest {
        let escape = (*byte == b'\\').then(|| escape(after)).flatten();
        let (byte, size) = escape.unwrap_or((Some(*byte), 0));
        bytes.extend(byte);
        rest = &after[size..];
    }
    text_of(bytes)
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

fn text_of(bytes: Vec<u8>) -> String {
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
