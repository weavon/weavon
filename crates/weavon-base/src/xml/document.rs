//! A document tree for input that can have a document type definition.
//!
//! [`XmlReader`](super::XmlReader) is the reader for input that has none. The
//! errors have the places and the words that Pandoc gives.

use super::{is_char, is_name_char, is_name_start, is_space};
use alloc::{
    borrow::ToOwned,
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec::Vec,
};

mod subset;
#[cfg(test)]
mod tests;

/// The largest number of bytes that entity references can add to a document.
const MAX_ENTITY_BYTES: usize = 16 << 20;

/// The largest number of entity declarations in a document.
const MAX_ENTITIES: usize = 100_000;

const NO_ROOT: &str = "expected the root element";
const NO_MARKUP: &str = "expected '<!--' or '<![CDATA['";

/// One child of an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNode {
    /// A child element.
    Element(XmlElement),
    /// Character data. Two text nodes never follow each other.
    Text(String),
}

/// An element.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct XmlElement {
    /// The name, with its prefix.
    pub name: String,
    /// The names, with their prefixes, and the values in document order.
    pub attributes: Vec<(String, String)>,
    /// The elements and the text in document order.
    pub children: Vec<XmlNode>,
}

impl XmlElement {
    /// Returns the value of an attribute. The last one wins when a caller has
    /// removed the prefixes and two names became equal.
    pub fn attr(&self, name: &str) -> Option<&str> {
        let mut attributes = self.attributes.iter().rev();
        attributes.find_map(|(key, value)| (key == name).then_some(value.as_str()))
    }

    /// Returns the value of an attribute, or an empty text when it is absent.
    pub fn attr_or_empty(&self, name: &str) -> &str {
        self.attr(name).unwrap_or_default()
    }

    /// Returns the child elements.
    pub fn elements(&self) -> impl Iterator<Item = &Self> {
        self.children.iter().filter_map(|node| match node {
            XmlNode::Element(element) => Some(element),
            XmlNode::Text(_) => None,
        })
    }

    /// Returns the child elements with a name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Self> {
        self.elements().filter(move |element| element.name == name)
    }

    /// Returns the joined text children.
    pub fn text(&self) -> String {
        let texts = self.children.iter().filter_map(|node| match node {
            XmlNode::Text(text) => Some(text.as_str()),
            XmlNode::Element(_) => None,
        });
        texts.collect()
    }
}

/// Parses a document and returns its root element.
///
/// `max_depth` limits the open elements and the open entity references. `quote`
/// quotes a text for an error message.
pub fn parse_document(
    input: &str,
    max_depth: usize,
    quote: fn(&str) -> String,
) -> Result<XmlElement, String> {
    let mut parser = Parser {
        max_depth,
        quote,
        stack: Vec::new(),
        root: None,
        entities: Entities::default(),
        entity_bytes: 0,
        expanding: Vec::new(),
    };
    // Later crates would call the copy of `trim_start_matches` that this crate
    // makes, and could not inline their own.
    let mut text = input;
    while let Some(rest) = text.strip_prefix('\u{feff}') {
        text = rest;
    }
    parser.document(text).map_err(|error| {
        let (place, message) = *error.0;
        match place {
            Some((line, column)) => format!("{line}:{column}: {message}"),
            None => message,
        }
    })
}

/// The line and the column of an error, or `None` for a limit, and the text.
struct Fault(Box<(Option<(usize, usize)>, String)>);

type Parsed<T> = Result<T, Fault>;

#[cold]
#[inline(never)]
fn fault_at(place: (usize, usize), message: impl Into<String>) -> Fault {
    Fault(Box::new((Some(place), message.into())))
}

#[cold]
#[inline(never)]
fn limit_fault(before: &str, limit: usize, after: &str) -> Fault {
    Fault(Box::new((
        None,
        format!("{before}{limit}{after} (a Weavon limit)"),
    )))
}

#[derive(Default)]
struct Entities {
    internal: BTreeMap<String, String>,
    external: BTreeSet<String>,
}

struct Cursor<'a> {
    input: &'a str,
    at: usize,
    line: usize,
    column: usize,
}

impl<'a> Cursor<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            at: 0,
            line: 1,
            column: 1,
        }
    }

    fn place(&self) -> (usize, usize) {
        (self.line, self.column)
    }

    fn fault(&self, message: impl Into<String>) -> Fault {
        fault_at(self.place(), message)
    }

    fn rest(&self) -> &'a str {
        self.input.get(self.at..).unwrap_or_default()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Moves over the next `len` bytes and returns them.
    fn take(&mut self, len: usize) -> &'a str {
        #[cfg(test)]
        tests::STEPS.with(|steps| steps.set(steps.get() + len));
        let taken = self.rest().get(..len).unwrap_or_default();
        if let Some(newline) = taken.rfind('\n') {
            self.line += taken.bytes().filter(|&byte| byte == b'\n').count();
            self.column = taken[newline..].chars().count();
        } else {
            self.column += taken.chars().count();
        }
        self.at += len;
        taken
    }

    fn bump(&mut self) {
        let len = self.peek().map_or(0, char::len_utf8);
        self.take(len);
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.rest().starts_with(text);
        if found {
            self.take(text.len());
        }
        found
    }

    /// Moves to the first character that is one of `ends`, or to the end.
    fn take_before(&mut self, ends: &[char]) -> &'a str {
        let rest = self.rest();
        self.take(rest.find(ends).unwrap_or(rest.len()))
    }

    /// Moves after the next `end` and returns the text before it.
    fn take_through(&mut self, end: &str, message: &str) -> Parsed<&'a str> {
        let rest = self.rest();
        let Some(len) = rest.find(end) else {
            self.take(rest.len());
            return Err(self.fault(message));
        };
        let taken = self.take(len);
        self.take(end.len());
        Ok(taken)
    }

    fn eat_space(&mut self) -> bool {
        let bytes = self.rest().bytes();
        let len = bytes.take_while(|&byte| is_space(byte)).count();
        self.take(len);
        len > 0
    }

    fn need_space(&mut self) -> Parsed<()> {
        if self.eat_space() {
            Ok(())
        } else {
            Err(self.fault("expected whitespace"))
        }
    }

    fn expect(&mut self, expected: &str, message: &str) -> Parsed<()> {
        if self.eat(expected) {
            Ok(())
        } else {
            Err(self.fault(message))
        }
    }

    fn name(&mut self) -> Parsed<&'a str> {
        let rest = self.rest();
        let Some(first) = rest.chars().next() else {
            return Err(self.fault("expected a name, found end of input"));
        };
        if !is_name_start(first) {
            if first.is_ascii() {
                return Err(self.fault("expected a name"));
            }
            self.bump();
            let code = u32::from(first);
            return Err(self.fault(format!("character '\\{code}' cannot start a name")));
        }
        Ok(self.take(rest.find(|c| !is_name_char(c)).unwrap_or(rest.len())))
    }

    fn at_quote(&self) -> bool {
        matches!(self.peek(), Some('"' | '\''))
    }

    /// Reads the quote that starts a value.
    fn quote(&mut self, message: &str) -> Parsed<char> {
        match self.peek() {
            Some(quote @ ('"' | '\'')) => {
                self.bump();
                Ok(quote)
            }
            _ => Err(self.fault(message)),
        }
    }

    /// Reads an entity reference after the `&`.
    fn entity_name(&mut self) -> Parsed<&'a str> {
        let name = self.name()?;
        self.expect(";", "expected ';' after entity reference")?;
        Ok(name)
    }

    /// Reads a character reference after the `&#`.
    fn char_ref(&mut self) -> Parsed<char> {
        let radix = if self.eat("x") { 16 } else { 10 };
        let chars = self.rest().chars();
        let digits = self.take(chars.take_while(|c| c.is_digit(radix)).count());
        if digits.is_empty() {
            return Err(self.fault("expected digits in character reference"));
        }
        self.expect(";", "expected ';' after character reference")?;
        let code = u32::from_str_radix(digits, radix).unwrap_or(u32::MAX);
        let code = code.min(u32::from(char::MAX) + 1);
        char::from_u32(code)
            .filter(|&c| is_char(c))
            .ok_or_else(|| self.fault(format!("character reference to illegal character #{code}")))
    }

    fn comment(&mut self) -> Parsed<()> {
        loop {
            self.take_before(&['-']);
            if self.eat("-->") {
                return Ok(());
            }
            if self.rest().starts_with("--") {
                return Err(self.fault("'--' is not allowed inside a comment"));
            }
            if self.rest().is_empty() {
                return Err(self.fault("unterminated comment"));
            }
            self.bump();
        }
    }

    fn instruction(&mut self) -> Parsed<()> {
        const DECLARATION: &str = "xml";
        if self.name()?.eq_ignore_ascii_case(DECLARATION) {
            return Err(
                self.fault("the XML declaration is only allowed at the very start of the document")
            );
        }
        self.take_through("?>", "unterminated processing instruction")?;
        Ok(())
    }
}

struct Parser {
    max_depth: usize,
    quote: fn(&str) -> String,
    stack: Vec<XmlElement>,
    root: Option<XmlElement>,
    entities: Entities,
    entity_bytes: usize,
    expanding: Vec<String>,
}

impl Parser {
    fn document(&mut self, input: &str) -> Parsed<XmlElement> {
        let mut cur = Cursor::new(input);
        let after = input.strip_prefix("<?xml").and_then(|s| s.bytes().next());
        if after.is_some_and(is_space) {
            cur.take_through("?>", "expected '?>' at end of XML declaration")?;
        }
        let mut can_have_doctype = true;
        loop {
            cur.eat_space();
            if cur.rest().is_empty() {
                return self.root.take().ok_or_else(|| cur.fault(NO_ROOT));
            }
            if cur.eat("<!--") {
                cur.comment()?;
            } else if cur.eat("<?") {
                cur.instruction()?;
            } else if self.root.is_some() {
                return Err(cur.fault("unexpected content after the root element"));
            } else if can_have_doctype && cur.eat("<!DOCTYPE") {
                subset::doctype(&mut cur, &mut self.entities, self.quote)?;
                can_have_doctype = false;
            } else if cur.rest().starts_with("<!") {
                return Err(cur.fault(NO_MARKUP));
            } else if cur.eat("</") || !cur.eat("<") {
                return Err(cur.fault(NO_ROOT));
            } else {
                self.start_tag(&mut cur)?;
                if !self.stack.is_empty() {
                    self.content(&mut cur, 0)?;
                }
            }
        }
    }

    /// Reads the content up to the end of the root element, or up to the end of
    /// the replacement text of an entity.
    fn content(&mut self, cur: &mut Cursor<'_>, base_depth: usize) -> Parsed<()> {
        while base_depth > 0 || !self.stack.is_empty() {
            if cur.rest().is_empty() {
                if self.stack.len() > base_depth {
                    return Err(cur.fault("unexpected end of input: unclosed element"));
                }
                break;
            }
            if cur.eat("<!--") {
                cur.comment()?;
            } else if cur.eat("<![CDATA[") {
                let text = cur.take_through("]]>", "unterminated CDATA section")?;
                self.push_source_text(text);
            } else if cur.rest().starts_with("<!") {
                return Err(cur.fault(NO_MARKUP));
            } else if cur.eat("<?") {
                cur.instruction()?;
            } else if cur.eat("</") {
                self.end_tag(cur, base_depth)?;
            } else if cur.eat("<") {
                self.start_tag(cur)?;
            } else if cur.eat("&#") {
                let c = cur.char_ref()?;
                self.push_text(c.encode_utf8(&mut [0; 4]));
            } else if cur.eat("&") {
                let name = cur.entity_name()?;
                self.content_entity(name, cur.place())?;
            } else {
                let start = cur.place();
                let text = cur.take_before(&['<', '&']);
                if let Some(end) = text.find("]]>") {
                    let mut before = Cursor::new(text);
                    (before.line, before.column) = start;
                    before.take(end);
                    return Err(before.fault("']]>' is not allowed in character data"));
                }
                self.push_source_text(text);
            }
        }
        Ok(())
    }

    fn start_tag(&mut self, cur: &mut Cursor<'_>) -> Parsed<()> {
        let mut element = XmlElement {
            name: cur.name()?.to_owned(),
            ..XmlElement::default()
        };
        let mut names = BTreeSet::new();
        let is_empty = loop {
            let has_space = cur.eat_space();
            if cur.eat(">") {
                break false;
            }
            if cur.eat("/>") {
                break true;
            }
            match cur.peek() {
                Some('/') => return Err(cur.fault("expected '>' or '/>'")),
                _ if has_space => {}
                None => return Err(cur.fault("unexpected end of input in start tag")),
                Some(_) => {
                    return Err(cur.fault("expected whitespace, '>' or '/>' in start tag"));
                }
            }
            let name = cur.name()?.to_owned();
            cur.eat_space();
            cur.expect("=", "expected '=' after attribute name")?;
            cur.eat_space();
            let quote = cur.quote("expected a quoted attribute value")?;
            let mut value = String::new();
            self.attribute_text(cur, Some(quote), &mut value)?;
            if !names.insert(name.clone()) {
                return Err(cur.fault(format!("duplicate attribute '{name}'")));
            }
            element.attributes.push((name, value));
        };
        if self.stack.len() >= self.max_depth {
            return Err(self.depth_fault());
        }
        self.stack.push(element);
        if is_empty {
            self.close();
        }
        Ok(())
    }

    fn end_tag(&mut self, cur: &mut Cursor<'_>, base_depth: usize) -> Parsed<()> {
        let place = cur.place();
        let name = cur.name()?;
        cur.eat_space();
        cur.expect(">", "expected '>' at end of end tag")?;
        let open = match self.stack.last() {
            Some(open) if self.stack.len() > base_depth => open.name.as_str(),
            _ => {
                return Err(fault_at(
                    place,
                    "end tag without matching start tag in entity replacement text",
                ));
            }
        };
        if open != name {
            return Err(fault_at(
                place,
                format!("mismatched end tag: expected </{open}>, found </{name}>"),
            ));
        }
        self.close();
        Ok(())
    }

    fn close(&mut self) {
        let closed = self.stack.pop();
        match (self.stack.last_mut(), closed) {
            (Some(parent), Some(element)) => parent.push(XmlNode::Element(element)),
            (None, closed) => self.root = closed,
            (Some(_), None) => {}
        }
    }

    fn push_text(&mut self, text: &str) {
        let Some(open) = self.stack.last_mut() else {
            return;
        };
        match open.children.last_mut() {
            Some(XmlNode::Text(before)) => before.push_str(text),
            _ if text.is_empty() => {}
            _ => open.push(XmlNode::Text(text.to_owned())),
        }
    }

    /// Adds text of the source, where each line end is a line feed.
    fn push_source_text(&mut self, text: &str) {
        if text.bytes().any(|byte| byte == b'\r') {
            self.push_text(&text.replace("\r\n", "\n").replace('\r', "\n"));
        } else {
            self.push_text(text);
        }
    }

    #[cold]
    #[inline(never)]
    fn depth_fault(&self) -> Fault {
        limit_fault(
            "the input is nested deeper than ",
            self.max_depth,
            " levels",
        )
    }

    fn count(&mut self, bytes: usize) -> Parsed<()> {
        self.entity_bytes += bytes;
        if self.entity_bytes > MAX_ENTITY_BYTES {
            return Err(limit_fault(
                "entity references add more than ",
                MAX_ENTITY_BYTES,
                " bytes",
            ));
        }
        Ok(())
    }

    /// Gives the replacement text of an entity to `read`.
    fn expand(
        &mut self,
        name: &str,
        place: (usize, usize),
        read: impl FnOnce(&mut Self, &mut Cursor<'_>) -> Parsed<()>,
    ) -> Parsed<()> {
        let Some(value) = self.entities.internal.get(name).cloned() else {
            return Err(fault_at(
                place,
                if self.entities.external.contains(name) {
                    format!(
                        "reference to external entity '{name}' (external entities are not loaded)"
                    )
                } else {
                    format!("undeclared entity '{name}'")
                },
            ));
        };
        if self.expanding.iter().any(|open| open == name) {
            return Err(fault_at(
                place,
                format!("recursive reference to entity '{name}'"),
            ));
        }
        if self.expanding.len() >= self.max_depth {
            return Err(self.depth_fault());
        }
        self.count(value.len())?;
        self.expanding.push(name.to_owned());
        let result = read(self, &mut Cursor::new(&value));
        self.expanding.pop();
        result.map_err(|fault| match *fault.0 {
            (Some(_), message) => fault_at(place, format!("in entity '{name}': {message}")),
            limit => Fault(Box::new(limit)),
        })
    }

    fn content_entity(&mut self, name: &str, place: (usize, usize)) -> Parsed<()> {
        if let Some(c) = predefined(name) {
            self.count(c.len_utf8())?;
            self.push_text(c.encode_utf8(&mut [0; 4]));
            return Ok(());
        }
        let base_depth = self.stack.len();
        self.expand(name, place, |parser, cur| parser.content(cur, base_depth))
    }

    /// Reads the text of an attribute value up to `quote`, or up to the end when
    /// the text is the value of an entity.
    fn attribute_text(
        &mut self,
        cur: &mut Cursor<'_>,
        quote: Option<char>,
        out: &mut String,
    ) -> Parsed<()> {
        let ends = ['<', '&', '\r', '\n', '\t', quote.unwrap_or('<')];
        loop {
            out.push_str(cur.take_before(&ends));
            match cur.peek() {
                None if quote.is_none() => return Ok(()),
                None => return Err(cur.fault("unexpected end of input")),
                Some('<') => return Err(cur.fault("'<' is not allowed in attribute values")),
                Some('&') if cur.eat("&#") => out.push(cur.char_ref()?),
                Some('&') => {
                    cur.bump();
                    let name = cur.entity_name()?;
                    let place = cur.place();
                    if let Some(c) = predefined(name) {
                        self.count(c.len_utf8())?;
                        out.push(c);
                    } else {
                        self.expand(name, place, |parser, cur| {
                            parser.attribute_text(cur, None, out)
                        })?;
                    }
                }
                Some('\r' | '\n' | '\t') => {
                    if !cur.eat("\r\n") {
                        cur.bump();
                    }
                    out.push(' ');
                }
                Some(_) => {
                    cur.bump();
                    return Ok(());
                }
            }
        }
    }
}

impl XmlElement {
    /// Adds a child. Most elements have one child, and `Vec` reserves four.
    fn push(&mut self, child: XmlNode) {
        if self.children.is_empty() {
            self.children.reserve_exact(1);
        }
        self.children.push(child);
    }
}

fn predefined(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}
