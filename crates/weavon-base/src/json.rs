//! JSON values, their canonical form, and the escapes of JSON strings.

use crate::{BoundedBuf, BoundedVec, BudgetError, Fuel};
use alloc::{string::String, vec::Vec};
use core::convert::Infallible;

/// A fault of a JSON document.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum JsonError {
    /// The document needs more than the budget permits.
    Budget(BudgetError),
    /// A token at the wrong place, or an input that ends too early.
    Syntax,
    /// An object has two members with the same name.
    DuplicateKey,
    /// A string is not valid UTF-8.
    InvalidUtf8,
    /// An unknown escape, or a surrogate without its pair.
    InvalidEscape,
    /// A number does not follow the JSON grammar.
    InvalidNumber,
    /// Text follows the value.
    TrailingData,
}

impl From<BudgetError> for JsonError {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}

type Result<T> = core::result::Result<T, JsonError>;
use JsonError::*;

#[derive(Debug)]
enum Node {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(BoundedVec<usize>),
    Object(BoundedVec<(String, usize)>),
}

/// A parsed JSON document.
///
/// A value refers to its children by index, so the parser and the drop of a
/// document with many levels use no recursion.
#[derive(Debug)]
pub struct JsonValue {
    nodes: Vec<Node>,
    spans: Vec<core::ops::Range<usize>>,
}

/// A value of a [`JsonValue`].
#[derive(Debug, Clone, Copy)]
pub struct JsonRef<'a> {
    nodes: &'a [Node],
    spans: &'a [core::ops::Range<usize>],
    id: usize,
}

/// The type of a value, with its content or its length.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum JsonKind<'a> {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// The number as the document spells it.
    Number(&'a str),
    /// The string with its escapes resolved.
    String(&'a str),
    /// The number of elements.
    Array(usize),
    /// The number of members.
    Object(usize),
}

impl<'a> JsonRef<'a> {
    /// Returns the type of the value.
    pub fn kind(self) -> JsonKind<'a> {
        match &self.nodes[self.id] {
            Node::Null => JsonKind::Null,
            Node::Bool(b) => JsonKind::Bool(*b),
            Node::Number(n) => JsonKind::Number(n),
            Node::String(s) => JsonKind::String(s),
            Node::Array(a) => JsonKind::Array(a.len()),
            Node::Object(o) => JsonKind::Object(o.len()),
        }
    }

    /// The exact byte range of this value when parsed with [`JsonValue::parse_spanned`].
    pub fn source_range(self) -> Option<core::ops::Range<usize>> {
        self.spans.get(self.id).cloned()
    }

    /// Returns the member `key` of an object.
    pub fn get(self, key: &str) -> Option<Self> {
        let Node::Object(fields) = &self.nodes[self.id] else {
            return None;
        };
        let i = fields.binary_search_by(|(s, _)| s.as_str().cmp(key)).ok()?;
        Some(Self {
            id: fields[i].1,
            ..self
        })
    }

    /// Returns the element at `index` of an array.
    pub fn element(self, index: usize) -> Option<Self> {
        let Node::Array(items) = &self.nodes[self.id] else {
            return None;
        };
        Some(Self {
            id: *items.get(index)?,
            ..self
        })
    }

    /// Returns the member at `index` of an object, in the order of the names.
    pub fn field(self, index: usize) -> Option<(&'a str, Self)> {
        let Node::Object(fields) = &self.nodes[self.id] else {
            return None;
        };
        let (name, id) = fields.get(index)?;
        Some((name, Self { id: *id, ..self }))
    }
}

enum Frame {
    Array(BoundedVec<usize>),
    Object(BoundedVec<(String, usize)>, String),
}

struct Parser<'a, 'f> {
    rest: &'a [u8],
    fuel: &'f mut Fuel,
}

impl Parser<'_, '_> {
    fn consume(&mut self, token: &[u8]) -> bool {
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn whitespace(&mut self) {
        while matches!(self.rest.first(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.rest = &self.rest[1..];
        }
    }

    fn byte(&mut self) -> Result<u8> {
        let (&b, rest) = self.rest.split_first().ok_or(Syntax)?;
        self.rest = rest;
        Ok(b)
    }

    fn hex4(&mut self) -> Result<u32> {
        let mut v = 0;
        for _ in 0..4 {
            let d = char::from(self.byte()?).to_digit(16).ok_or(InvalidEscape)?;
            v = v * 16 + d;
        }
        Ok(v)
    }

    fn scalar(&mut self) -> Result<char> {
        let hi = self.hex4()?;
        let value = if (0xd800..=0xdbff).contains(&hi) {
            if !self.consume(br"\u") {
                return Err(InvalidEscape);
            }
            let lo = self.hex4()?;
            if !(0xdc00..=0xdfff).contains(&lo) {
                return Err(InvalidEscape);
            }
            0x10000 + (hi - 0xd800) * 1024 + (lo - 0xdc00)
        } else {
            hi
        };
        char::from_u32(value).ok_or(InvalidEscape)
    }

    fn string(&mut self) -> Result<String> {
        if !self.consume(b"\"") {
            return Err(Syntax);
        }
        let mut buf = BoundedBuf::new();
        loop {
            match self.byte()? {
                b'"' => return String::from_utf8(buf.into_vec()).map_err(|_| InvalidUtf8),
                0..=31 => return Err(Syntax),
                b'\\' => {
                    let decoded = match self.byte()? {
                        b @ (b'"' | b'\\' | b'/') => b,
                        b'b' => 8,
                        b'f' => 12,
                        b'n' => 10,
                        b'r' => 13,
                        b't' => 9,
                        b'u' => {
                            let c = self.scalar()?;
                            buf.extend_from_slice(
                                c.encode_utf8(&mut [0; 4]).as_bytes(),
                                self.fuel,
                            )?;
                            continue;
                        }
                        _ => return Err(InvalidEscape),
                    };
                    buf.push(decoded, self.fuel)?;
                }
                b => buf.push(b, self.fuel)?,
            }
        }
    }

    fn key(&mut self) -> Result<String> {
        self.whitespace();
        let key = self.string()?;
        self.whitespace();
        if !self.consume(b":") {
            return Err(Syntax);
        }
        Ok(key)
    }

    fn digits(&mut self) -> Result<()> {
        let start = self.rest.len();
        while self.rest.first().is_some_and(u8::is_ascii_digit) {
            self.rest = &self.rest[1..];
        }
        if self.rest.len() == start {
            return Err(InvalidNumber);
        }
        Ok(())
    }

    fn number(&mut self) -> Result<Node> {
        let start = self.rest;
        self.consume(b"-");
        if self.consume(b"0") {
            if self.rest.first().is_some_and(u8::is_ascii_digit) {
                return Err(InvalidNumber);
            }
        } else {
            self.digits()?;
        }
        if self.consume(b".") {
            self.digits()?;
        }
        if self.consume(b"e") || self.consume(b"E") {
            if !self.consume(b"-") {
                self.consume(b"+");
            }
            self.digits()?;
        }
        let mut buf = BoundedBuf::new();
        buf.extend_from_slice(&start[..start.len() - self.rest.len()], self.fuel)?;
        Ok(Node::Number(
            String::from_utf8(buf.into_vec()).map_err(|_| InvalidUtf8)?,
        ))
    }

    fn document(mut self, capture: bool) -> Result<JsonValue> {
        let length = self.rest.len();
        let mut spans = BoundedVec::new();
        let mut starts = BoundedVec::new();
        let mut nodes = BoundedVec::new();
        let mut parents = BoundedVec::new();
        'next: loop {
            self.whitespace();
            let mut start = length - self.rest.len();
            let mut node = match self.rest.first().copied() {
                Some(b'n') if self.consume(b"null") => Node::Null,
                Some(b't') if self.consume(b"true") => Node::Bool(true),
                Some(b'f') if self.consume(b"false") => Node::Bool(false),
                Some(b'"') => Node::String(self.string()?),
                Some(b'-' | b'0'..=b'9') => self.number()?,
                Some(b'[' | b'{') => {
                    self.fuel.check_depth(parents.len() + 1)?;
                    let array = self.byte()? == b'[';
                    self.whitespace();
                    if array && self.consume(b"]") {
                        Node::Array(BoundedVec::new())
                    } else if !array && self.consume(b"}") {
                        Node::Object(BoundedVec::new())
                    } else {
                        let frame = if array {
                            Frame::Array(BoundedVec::new())
                        } else {
                            Frame::Object(BoundedVec::new(), self.key()?)
                        };
                        if capture {
                            starts.push(start, self.fuel)?;
                        }
                        parents.push(frame, self.fuel)?;
                        continue;
                    }
                }
                _ => return Err(Syntax),
            };
            loop {
                let id = nodes.len();
                nodes.push(node, self.fuel)?;
                if capture {
                    spans.push(start..length - self.rest.len(), self.fuel)?;
                }
                self.whitespace();
                node = match parents.pop() {
                    None => {
                        if !self.rest.is_empty() {
                            return Err(TrailingData);
                        }
                        return Ok(JsonValue {
                            nodes: nodes.into_vec(),
                            spans: spans.into_vec(),
                        });
                    }
                    Some(Frame::Array(mut items)) => {
                        items.push(id, self.fuel)?;
                        if self.consume(b",") {
                            parents.push(Frame::Array(items), self.fuel)?;
                            continue 'next;
                        }
                        if !self.consume(b"]") {
                            return Err(Syntax);
                        }
                        Node::Array(items)
                    }
                    Some(Frame::Object(mut fields, key)) => {
                        fields.push((key, id), self.fuel)?;
                        if self.consume(b",") {
                            let key = self.key()?;
                            parents.push(Frame::Object(fields, key), self.fuel)?;
                            continue 'next;
                        }
                        if !self.consume(b"}") {
                            return Err(Syntax);
                        }
                        if !self.fuel.sort_unique(&mut fields, |field| &field.0)? {
                            return Err(DuplicateKey);
                        }
                        Node::Object(fields)
                    }
                };
                if capture {
                    start = starts.pop().ok_or(Syntax)?;
                }
            }
        }
    }
}

/// The characters that a JSON string gets as an escape. Each choice escapes the
/// quotation mark, the backslash and the controls below U+0020, as RFC 8259
/// requires. Tab, line feed and carriage return have a short escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escapes {
    /// No more characters. Backspace and form feed are `\b` and `\f`.
    Required,
    /// U+007F to U+009F too. Backspace and form feed are `\b` and `\f`.
    Controls,
    /// U+007F to U+009F too. Backspace and form feed are `\u0008` and `\u000c`.
    ControlsHex,
}

/// Gives the content of a JSON string to `sink` in pieces, without the
/// quotation marks. The first error of `sink` stops the scan.
///
/// ```
/// use weavon_base::json::{Escapes, escape};
///
/// let mut out = String::new();
/// escape("a\u{8}\u{7f}", Escapes::Required, |piece| {
///     out.push_str(piece);
///     Ok::<(), ()>(())
/// })?;
/// assert_eq!(out, "a\\b\u{7f}");
/// # Ok::<(), ()>(())
/// ```
pub fn escape<E>(
    text: &str,
    escapes: Escapes,
    mut sink: impl FnMut(&str) -> core::result::Result<(), E>,
) -> core::result::Result<(), E> {
    const HEX: &str = "0123456789abcdef";
    let mut start = 0;
    for (at, c) in text.char_indices() {
        let short = match c {
            '"' => Some("\\\""),
            '\\' => Some(r"\\"),
            '\n' => Some(r"\n"),
            '\r' => Some(r"\r"),
            '\t' => Some(r"\t"),
            '\u{8}' if escapes != Escapes::ControlsHex => Some(r"\b"),
            '\u{c}' if escapes != Escapes::ControlsHex => Some(r"\f"),
            '\0'..' ' => None,
            '\u{7f}'..='\u{9f}' if escapes != Escapes::Required => None,
            _ => continue,
        };
        sink(&text[start..at])?;
        if let Some(short) = short {
            sink(short)?;
        } else {
            let (high, low) = (c as usize >> 4, c as usize & 15);
            sink(r"\u00")?;
            sink(&HEX[high..=high])?;
            sink(&HEX[low..=low])?;
        }
        start = at + c.len_utf8();
    }
    sink(&text[start..])
}

/// Appends `text` to `out` as a JSON string with its quotation marks.
pub fn push_string(out: &mut String, text: &str, escapes: Escapes) {
    out.push('"');
    let Ok(()) = escape(text, escapes, |piece| {
        out.push_str(piece);
        Ok::<_, Infallible>(())
    });
    out.push('"');
}

fn quoted(s: &str, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    fuel.step(s.len())?;
    out.push(b'"', fuel)?;
    escape(s, Escapes::Required, |piece| {
        out.extend_from_slice(piece.as_bytes(), fuel)
    })?;
    out.push(b'"', fuel)?;
    Ok(())
}

impl JsonValue {
    /// Parses one JSON document.
    pub fn parse(input: &str, fuel: &mut Fuel) -> Result<Self> {
        Self::parse_bytes(input.as_bytes(), fuel)
    }

    /// Parses one JSON document. Its strings must be UTF-8.
    pub fn parse_bytes(input: &[u8], fuel: &mut Fuel) -> Result<Self> {
        fuel.step(input.len())?;
        Parser { rest: input, fuel }.document(false)
    }

    /// Parse JSON and record byte ranges for digesting values without re-encoding them.
    pub fn parse_spanned(input: &[u8], fuel: &mut Fuel) -> Result<Self> {
        fuel.step(input.len())?;
        Parser { rest: input, fuel }.document(true)
    }

    /// Returns the value of the document.
    pub fn root(&self) -> JsonRef<'_> {
        JsonRef {
            nodes: &self.nodes,
            spans: &self.spans,
            id: self.nodes.len() - 1,
        }
    }

    /// Returns the document with sorted object members and no white space.
    ///
    /// The names have the order of their UTF-8 bytes, and each number keeps its
    /// spelling, so `1`, `1.0` and `1e0` stay different. RFC 8785 differs in
    /// both points: it sorts by UTF-16 code unit and writes each number again.
    pub fn canonical(&self, fuel: &mut Fuel) -> Result<String> {
        let mut out = BoundedBuf::new();
        let mut stack = BoundedVec::new();
        let mut current = (self.root().id, 0);
        loop {
            fuel.step(1)?;
            let (id, index) = current;
            match &self.nodes[id] {
                Node::Null => out.extend_from_slice(b"null", fuel)?,
                Node::Bool(true) => out.extend_from_slice(b"true", fuel)?,
                Node::Bool(false) => out.extend_from_slice(b"false", fuel)?,
                Node::Number(n) => {
                    fuel.step(n.len())?;
                    out.extend_from_slice(n.as_bytes(), fuel)?;
                }
                Node::String(s) => quoted(s, &mut out, fuel)?,
                container => {
                    let array = matches!(container, Node::Array(_));
                    if index == 0 {
                        fuel.check_depth(stack.len() + 1)?;
                        out.push(if array { b'[' } else { b'{' }, fuel)?;
                    }
                    let item = JsonRef {
                        nodes: &self.nodes,
                        spans: &self.spans,
                        id,
                    };
                    let child = if array {
                        item.element(index).map(|child| (None, child))
                    } else {
                        item.field(index).map(|(name, child)| (Some(name), child))
                    };
                    if let Some((key, child)) = child {
                        if index != 0 {
                            out.push(b',', fuel)?;
                        }
                        if let Some(name) = key {
                            quoted(name, &mut out, fuel)?;
                            out.push(b':', fuel)?;
                        }
                        stack.push((id, index + 1), fuel)?;
                        current = (child.id, 0);
                        continue;
                    }
                    out.push(if array { b']' } else { b'}' }, fuel)?;
                }
            }
            let Some(parent) = stack.pop() else { break };
            current = parent;
        }
        String::from_utf8(out.into_vec()).map_err(|_| InvalidUtf8)
    }
}
