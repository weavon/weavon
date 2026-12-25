//! Builds a document tree from XML 1.0 input.
//! Error wording matches the oracle replay in `tests/replay/parse-errors.txt`.

use std::collections::{HashMap, HashSet};

use weavon_ast::SortCold as _;
use weavon_ast::json::show_char;

mod subset;
use subset::parse_doctype;

/// The largest number of bytes that entity references can add to one document.
const MAX_ENTITY_BYTES: usize = 16 << 20;

/// The largest number of entity declarations in one document.
const MAX_ENTITIES: usize = 100_000;

/// An element name with its namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Name {
    pub(crate) local: String,
    pub(crate) namespace: Option<String>,
    pub(crate) prefix: Option<String>,
}

/// One child of an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Element(XmlElement),
    Text(String),
}

/// An element. The attributes are keyed by local name, sorted by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XmlElement {
    pub(crate) name: Name,
    pub(crate) attributes: Vec<(String, String)>,
    pub(crate) children: Vec<Node>,
}

impl XmlElement {
    /// The element children with the given local name (`getChildren`).
    pub(crate) fn children_named<'a>(
        &'a self,
        local: &'a str,
    ) -> impl Iterator<Item = &'a XmlElement> {
        self.elements().filter(move |e| e.name.local == local)
    }

    /// All element children (`allChildren`).
    pub(crate) fn elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// The text children joined (`getTextContent`).
    pub(crate) fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|node| match node {
                Node::Text(text) => Some(text.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }

    /// The value of an attribute.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
            .ok()
            .and_then(|idx| self.attributes.get(idx))
            .map(|(_, v)| v.as_str())
    }
}

/// An XML error: the text after `CiteprocXMLError: `. Boxed to 8 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::box_collection,
    reason = "the box keeps `XmlError` at 8 bytes, so each parser `Result` stays small"
)]
pub(crate) struct XmlError(pub(crate) Box<String>);

impl XmlError {
    #[cold]
    #[inline(never)]
    fn new(message: String) -> Self {
        Self(Box::new(message))
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pos {
    pub(super) line: usize,
    pub(super) col: usize,
}

#[derive(Debug)]
pub(super) struct RawError {
    pos: Pos,
    message: String,
    is_limit: bool,
}

#[cold]
#[inline(never)]
pub(super) fn err_at(pos: Pos, message: impl Into<String>) -> RawError {
    RawError {
        pos,
        message: message.into(),
        is_limit: false,
    }
}

#[cold]
#[inline(never)]
pub(super) fn limit_error(message: String) -> RawError {
    RawError {
        pos: Pos { line: 1, col: 1 },
        message,
        is_limit: true,
    }
}

#[derive(Debug, Clone)]
pub(super) enum EntityDef {
    Internal(String),
    External,
}

pub(super) struct Cursor<'a> {
    input: &'a str,
    at: usize,
    line: usize,
    col: usize,
}

impl<'a> Cursor<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            at: 0,
            line: 1,
            col: 1,
        }
    }

    pub(super) fn pos(&self) -> Pos {
        Pos {
            line: self.line,
            col: self.col,
        }
    }

    pub(super) fn offset(&self) -> usize {
        self.at
    }

    pub(super) fn rest(&self) -> &'a str {
        self.input.get(self.at..).unwrap_or("")
    }

    fn is_eof(&self) -> bool {
        self.at >= self.input.len()
    }

    pub(super) fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    pub(super) fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    pub(super) fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.at += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    /// Advances over `count` single-byte non-newline ASCII bytes.
    pub(super) fn advance_ascii(&mut self, count: usize) {
        self.at += count;
        self.col += count;
    }

    /// Advances over `len` bytes of `self.rest()`, updating line and column.
    pub(super) fn slice_advance(&mut self, len: usize) -> &'a str {
        let slice = self.input.get(self.at..self.at + len).unwrap_or("");
        if let Some(last_nl) = slice.rfind('\n') {
            self.line += slice.bytes().filter(|&b| b == b'\n').count();
            self.col = 1 + slice.get(last_nl + 1..).unwrap_or("").chars().count();
        } else {
            self.col += slice.chars().count();
        }
        self.at += len;
        slice
    }

    pub(super) fn advance_to_eof(&mut self) {
        let len = self.rest().len();
        let _ = self.slice_advance(len);
    }

    /// Consumes XML 1.0 whitespace (`#x20 | #x9 | #xD | #xA`).
    pub(super) fn eat_ws(&mut self) -> bool {
        let start = self.at;
        let len = self
            .rest()
            .bytes()
            .take_while(|&b| is_xml_ws_byte(b))
            .count();
        if len > 0 {
            let _ = self.slice_advance(len);
        }
        self.at > start
    }

    pub(super) fn err(&self, message: impl Into<String>) -> RawError {
        err_at(self.pos(), message)
    }

    pub(super) fn read_name(&mut self) -> Result<&'a str, RawError> {
        let Some(first) = self.peek() else {
            return Err(self.err("expected a name, found end of input"));
        };
        if !is_name_start_char(first) {
            if first.is_ascii() {
                return Err(self.err("expected a name"));
            }
            self.bump();
            return Err(self.err(format!(
                "character {} cannot start a name",
                show_char(first)
            )));
        }
        let start = self.at;
        self.bump();
        let tail_len = self
            .rest()
            .find(|c| !is_name_char(c))
            .unwrap_or(self.rest().len());
        let _ = self.slice_advance(tail_len);
        Ok(self.input.get(start..self.at).unwrap_or(""))
    }

    pub(super) fn skip_comment(&mut self) -> Result<(), RawError> {
        loop {
            let Some(idx) = self.rest().find('-') else {
                self.advance_to_eof();
                return Err(self.err("unterminated comment"));
            };
            let _ = self.slice_advance(idx);
            let dash_pos = self.pos();
            if self.starts_with("-->") {
                self.advance_ascii(3);
                return Ok(());
            }
            if self.starts_with("--") {
                return Err(err_at(dash_pos, "'--' is not allowed inside a comment"));
            }
            self.bump();
        }
    }

    pub(super) fn skip_pi(&mut self, check_xml_target: bool) -> Result<(), RawError> {
        let target = self.read_name()?;
        if check_xml_target && target.as_bytes().eq_ignore_ascii_case(b"xml") {
            return Err(
                self.err("the XML declaration is only allowed at the very start of the document")
            );
        }
        let Some(idx) = self.rest().find("?>") else {
            self.advance_to_eof();
            return Err(self.err("unterminated processing instruction"));
        };
        let _ = self.slice_advance(idx);
        self.advance_ascii(2);
        Ok(())
    }
}

/// Parses an XML 1.0 document and returns its root element.
pub(crate) fn parse_document(input: &str, max_depth: usize) -> Result<XmlElement, XmlError> {
    let input = input.trim_start_matches('\u{feff}');
    let mut parser = Parser::new(max_depth);
    parser.parse(input).map_err(|err| {
        if err.is_limit {
            XmlError::new(err.message)
        } else {
            XmlError::new(format!("{}:{}: {}", err.pos.line, err.pos.col, err.message))
        }
    })
}

struct Open {
    qname: String,
    element: XmlElement,
    bindings: Vec<(String, Option<String>)>,
}

struct Parser {
    max_depth: usize,
    stack: Vec<Open>,
    root: Option<XmlElement>,
    namespaces: HashMap<String, String>,
    entities: HashMap<String, EntityDef>,
    entity_bytes: usize,
    seen_doctype: bool,
    expanding: Vec<String>,
}

impl Parser {
    fn new(max_depth: usize) -> Self {
        Self {
            max_depth,
            stack: Vec::new(),
            root: None,
            namespaces: HashMap::new(),
            entities: HashMap::new(),
            entity_bytes: 0,
            seen_doctype: false,
            expanding: Vec::new(),
        }
    }

    fn parse(&mut self, input: &str) -> Result<XmlElement, RawError> {
        let mut cur = Cursor::new(input);

        if cur.starts_with("<?xml")
            && cur
                .rest()
                .as_bytes()
                .get(5)
                .is_some_and(|&b| is_xml_ws_byte(b))
        {
            cur.advance_ascii(5);
            let Some(idx) = cur.rest().find("?>") else {
                cur.advance_to_eof();
                return Err(cur.err("expected '?>' at end of XML declaration"));
            };
            let _ = cur.slice_advance(idx);
            cur.advance_ascii(2);
        }

        while self.root.is_none() {
            cur.eat_ws();
            if cur.is_eof() {
                return Err(cur.err("expected the root element"));
            }
            if cur.starts_with("<!--") {
                cur.advance_ascii(4);
                cur.skip_comment()?;
            } else if cur.starts_with("<?") {
                cur.advance_ascii(2);
                cur.skip_pi(true)?;
            } else if !self.seen_doctype && cur.starts_with("<!DOCTYPE") {
                cur.advance_ascii(9);
                parse_doctype(&mut cur, &mut self.entities)?;
                self.seen_doctype = true;
            } else if cur.starts_with("<!") {
                return Err(cur.err("expected '<!--' or '<![CDATA['"));
            } else if cur.starts_with("</") {
                cur.advance_ascii(2);
                return Err(cur.err("expected the root element"));
            } else if cur.peek() == Some('<') {
                self.parse_start_tag(&mut cur)?;
                if !self.stack.is_empty() {
                    self.parse_content(&mut cur, 0)?;
                }
            } else {
                return Err(cur.err("expected the root element"));
            }
        }

        loop {
            cur.eat_ws();
            if cur.is_eof() {
                return self
                    .root
                    .take()
                    .ok_or_else(|| cur.err("expected the root element"));
            }
            if cur.starts_with("<!--") {
                cur.advance_ascii(4);
                cur.skip_comment()?;
            } else if cur.starts_with("<?") {
                cur.advance_ascii(2);
                cur.skip_pi(true)?;
            } else {
                return Err(cur.err("unexpected content after the root element"));
            }
        }
    }

    fn parse_content(&mut self, cur: &mut Cursor<'_>, base_depth: usize) -> Result<(), RawError> {
        loop {
            if base_depth == 0 && self.stack.is_empty() {
                return Ok(());
            }
            if cur.is_eof() {
                if self.stack.len() > base_depth {
                    return Err(cur.err("unexpected end of input: unclosed element"));
                }
                return Ok(());
            }
            match cur.peek() {
                Some('<') => {
                    if cur.starts_with("<!--") {
                        cur.advance_ascii(4);
                        cur.skip_comment()?;
                    } else if cur.starts_with("<![CDATA[") {
                        cur.advance_ascii(9);
                        let Some(idx) = cur.rest().find("]]>") else {
                            cur.advance_to_eof();
                            return Err(cur.err("unterminated CDATA section"));
                        };
                        let text = cur.slice_advance(idx);
                        cur.advance_ascii(3);
                        self.push_normalized_text(text);
                    } else if cur.starts_with("<!") {
                        return Err(cur.err("expected '<!--' or '<![CDATA['"));
                    } else if cur.starts_with("<?") {
                        cur.advance_ascii(2);
                        cur.skip_pi(true)?;
                    } else if cur.starts_with("</") {
                        self.parse_end_tag(cur, base_depth)?;
                    } else {
                        self.parse_start_tag(cur)?;
                    }
                }
                Some('&') => {
                    cur.bump();
                    if cur.peek() == Some('#') {
                        cur.bump();
                        let ch = parse_char_ref(cur)?;
                        let mut buf = [0u8; 4];
                        self.push_text(ch.encode_utf8(&mut buf));
                    } else {
                        let name = cur.read_name()?;
                        if cur.peek() != Some(';') {
                            return Err(cur.err("expected ';' after entity reference"));
                        }
                        cur.bump();
                        let ref_pos = cur.pos();
                        self.expand_content_entity(name, ref_pos)?;
                    }
                }
                Some(_) => {
                    let len = cur.rest().find(['<', '&']).unwrap_or(cur.rest().len());
                    let text = cur.slice_advance(len);
                    self.push_normalized_text(text);
                }
                None => {}
            }
        }
    }

    fn parse_start_tag(&mut self, cur: &mut Cursor<'_>) -> Result<(), RawError> {
        cur.bump();
        let qname = cur.read_name()?.to_owned();
        let mut seen_attrs: HashSet<String> = HashSet::new();
        let mut raw_attrs: Vec<(String, String)> = Vec::new();
        let empty = loop {
            match cur.peek() {
                None => return Err(cur.err("unexpected end of input in start tag")),
                Some('>') => {
                    cur.bump();
                    break false;
                }
                Some('/') => {
                    if cur.starts_with("/>") {
                        cur.advance_ascii(2);
                        break true;
                    }
                    return Err(cur.err("expected '>' or '/>'"));
                }
                Some(c) if is_xml_ws(c) => {
                    cur.eat_ws();
                    match cur.peek() {
                        Some('>') => {
                            cur.bump();
                            break false;
                        }
                        Some('/') => {
                            if cur.starts_with("/>") {
                                cur.advance_ascii(2);
                                break true;
                            }
                            return Err(cur.err("expected '>' or '/>'"));
                        }
                        _ => {
                            let attr_name = cur.read_name()?.to_owned();
                            cur.eat_ws();
                            if cur.peek() != Some('=') {
                                return Err(cur.err("expected '=' after attribute name"));
                            }
                            cur.bump();
                            cur.eat_ws();
                            let Some(quote @ ('"' | '\'')) = cur.peek() else {
                                return Err(cur.err("expected a quoted attribute value"));
                            };
                            cur.bump();
                            let value = self.parse_attr_value(cur, quote)?;
                            if !seen_attrs.insert(attr_name.clone()) {
                                return Err(cur.err(format!("duplicate attribute '{attr_name}'")));
                            }
                            raw_attrs.push((attr_name, value));
                        }
                    }
                }
                Some(_) => return Err(cur.err("expected whitespace, '>' or '/>' in start tag")),
            }
        };

        if self.stack.len() >= self.max_depth {
            return Err(limit_error(weavon_data::wrap_u64(
                "the style is nested deeper than ",
                self.max_depth as u64,
                " levels (a Weavon limit)",
            )));
        }

        let mut bindings = Vec::new();
        let mut plain = Vec::with_capacity(raw_attrs.len());
        for (name, value) in raw_attrs {
            let prefix = match name.strip_prefix("xmlns") {
                Some("") => Some(String::new()),
                Some(rest) => rest.strip_prefix(':').map(str::to_owned),
                None => None,
            };
            if let Some(prefix) = prefix {
                let prev = self.namespaces.insert(prefix.clone(), value);
                bindings.push((prefix, prev));
            } else {
                plain.push((name, value));
            }
        }

        let name = self.resolve(&qname, false);
        let mut keyed: Vec<(String, Option<String>, usize, String)> = plain
            .into_iter()
            .enumerate()
            .map(|(idx, (attr_qname, value))| {
                let resolved = self.resolve(&attr_qname, true);
                (resolved.local, resolved.namespace, idx, value)
            })
            .collect();
        keyed.sort_cold_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
        let mut attributes: Vec<(String, String)> = Vec::with_capacity(keyed.len());
        for (local, _ns, _idx, value) in keyed {
            match attributes.last_mut() {
                Some((last_k, last_v)) if *last_k == local => *last_v = value,
                _ => attributes.push((local, value)),
            }
        }

        let element = XmlElement {
            name,
            attributes,
            children: Vec::new(),
        };
        self.stack.push(Open {
            qname,
            element,
            bindings,
        });
        if empty {
            self.close();
        }
        Ok(())
    }

    fn parse_end_tag(&mut self, cur: &mut Cursor<'_>, base_depth: usize) -> Result<(), RawError> {
        cur.advance_ascii(2);
        let tag_pos = cur.pos();
        let qname = cur.read_name()?;
        cur.eat_ws();
        if cur.peek() != Some('>') {
            return Err(cur.err("expected '>' at end of end tag"));
        }
        cur.bump();
        if self.stack.len() == base_depth {
            return Err(err_at(
                tag_pos,
                "end tag without matching start tag in entity replacement text",
            ));
        }
        let Some(open) = self.stack.last() else {
            return Err(err_at(tag_pos, "expected the root element"));
        };
        if open.qname != qname {
            return Err(err_at(
                tag_pos,
                format!(
                    "mismatched end tag: expected </{}>, found </{qname}>",
                    open.qname
                ),
            ));
        }
        self.close();
        Ok(())
    }

    fn close(&mut self) {
        if let Some(open) = self.stack.pop() {
            for (prefix, prev) in open.bindings.into_iter().rev() {
                match prev {
                    Some(uri) => {
                        self.namespaces.insert(prefix, uri);
                    }
                    None => {
                        self.namespaces.remove(&prefix);
                    }
                }
            }
            match self.stack.last_mut() {
                Some(parent) => parent.element.children.push(Node::Element(open.element)),
                None => self.root = Some(open.element),
            }
        }
    }

    fn resolve(&self, qname: &str, attribute: bool) -> Name {
        let (prefix, local) = match qname.split_once(':') {
            Some((prefix, local)) => (Some(prefix), local),
            None => (None, qname),
        };
        let namespace = match prefix {
            Some("xml") => Some("http://www.w3.org/XML/1998/namespace".to_owned()),
            Some(prefix) => self.namespaces.get(prefix).cloned(),
            None if attribute => None,
            None => self
                .namespaces
                .get("")
                .filter(|uri| !uri.is_empty())
                .cloned(),
        };
        let prefix = match (prefix, &namespace) {
            (Some(prefix), None) => Some(prefix.to_owned()),
            _ => None,
        };
        Name {
            local: local.to_owned(),
            namespace,
            prefix,
        }
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(open) = self.stack.last_mut() {
            match open.element.children.last_mut() {
                Some(Node::Text(prev)) => prev.push_str(text),
                _ => open.element.children.push(Node::Text(text.to_owned())),
            }
        }
    }

    fn push_normalized_text(&mut self, text: &str) {
        if !text.contains('\r') {
            self.push_text(text);
            return;
        }
        let mut normalized = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                normalized.push('\n');
            } else {
                normalized.push(c);
            }
        }
        self.push_text(&normalized);
    }

    fn count(&mut self, bytes: usize) -> Result<(), RawError> {
        self.entity_bytes += bytes;
        if self.entity_bytes > MAX_ENTITY_BYTES {
            return Err(limit_error(weavon_data::wrap_u64(
                "entity references add more than ",
                MAX_ENTITY_BYTES as u64,
                " bytes (a Weavon limit)",
            )));
        }
        Ok(())
    }

    fn lookup_internal_entity(&mut self, name: &str, ref_pos: Pos) -> Result<String, RawError> {
        let val = match self.entities.get(name) {
            None => return Err(err_at(ref_pos, format!("undeclared entity '{name}'"))),
            Some(EntityDef::External) => {
                return Err(err_at(
                    ref_pos,
                    format!(
                        "reference to external entity '{name}' (external entities are not loaded)"
                    ),
                ));
            }
            Some(EntityDef::Internal(val)) => val.clone(),
        };
        if self.expanding.iter().any(|e| e == name) {
            return Err(err_at(
                ref_pos,
                format!("recursive reference to entity '{name}'"),
            ));
        }
        if self.expanding.len() >= self.max_depth {
            return Err(limit_error(weavon_data::wrap_u64(
                "the style is nested deeper than ",
                self.max_depth as u64,
                " levels (a Weavon limit)",
            )));
        }
        self.count(val.len())?;
        Ok(val)
    }

    fn expand_content_entity(&mut self, name: &str, ref_pos: Pos) -> Result<(), RawError> {
        if let Some(ch) = predefined_entity(name) {
            self.count(ch.len_utf8())?;
            let mut buf = [0u8; 4];
            self.push_text(ch.encode_utf8(&mut buf));
            return Ok(());
        }
        let val = self.lookup_internal_entity(name, ref_pos)?;
        self.expanding.push(name.to_owned());
        let mut sub = Cursor::new(&val);
        let base_depth = self.stack.len();
        let result = self.parse_content(&mut sub, base_depth);
        self.expanding.pop();
        result.map_err(|err| wrap_entity_error(name, ref_pos, err))
    }

    fn parse_attr_value(&mut self, cur: &mut Cursor<'_>, quote: char) -> Result<String, RawError> {
        let mut out = String::new();
        loop {
            match cur.peek() {
                None => return Err(cur.err("unexpected end of input")),
                Some(c) if c == quote => {
                    cur.bump();
                    return Ok(out);
                }
                Some('<') => return Err(cur.err("'<' is not allowed in attribute values")),
                Some('&') => {
                    cur.bump();
                    if cur.peek() == Some('#') {
                        cur.bump();
                        out.push(parse_char_ref(cur)?);
                    } else {
                        let name = cur.read_name()?;
                        if cur.peek() != Some(';') {
                            return Err(cur.err("expected ';' after entity reference"));
                        }
                        cur.bump();
                        let ref_pos = cur.pos();
                        self.expand_attr_entity(name, ref_pos, &mut out)?;
                    }
                }
                Some('\r') => {
                    cur.bump();
                    if cur.peek() == Some('\n') {
                        cur.bump();
                    }
                    out.push(' ');
                }
                Some('\n' | '\t') => {
                    cur.bump();
                    out.push(' ');
                }
                Some(_) => {
                    let len = cur
                        .rest()
                        .find(['<', '&', '\r', '\n', '\t', quote])
                        .unwrap_or(cur.rest().len());
                    out.push_str(cur.slice_advance(len));
                }
            }
        }
    }

    fn expand_attr_entity(
        &mut self,
        name: &str,
        ref_pos: Pos,
        out: &mut String,
    ) -> Result<(), RawError> {
        if let Some(ch) = predefined_entity(name) {
            self.count(ch.len_utf8())?;
            out.push(ch);
            return Ok(());
        }
        let val = self.lookup_internal_entity(name, ref_pos)?;
        self.expanding.push(name.to_owned());
        let result = self.expand_attr_entity_text(&val, out);
        self.expanding.pop();
        result.map_err(|err| wrap_entity_error(name, ref_pos, err))
    }

    fn expand_attr_entity_text(&mut self, text: &str, out: &mut String) -> Result<(), RawError> {
        let mut cur = Cursor::new(text);
        loop {
            match cur.peek() {
                None => return Ok(()),
                Some('<') => return Err(cur.err("'<' is not allowed in attribute values")),
                Some('&') => {
                    cur.bump();
                    if cur.peek() == Some('#') {
                        cur.bump();
                        out.push(parse_char_ref(&mut cur)?);
                    } else {
                        let name = cur.read_name()?;
                        if cur.peek() != Some(';') {
                            return Err(cur.err("expected ';' after entity reference"));
                        }
                        cur.bump();
                        let ref_pos = cur.pos();
                        self.expand_attr_entity(name, ref_pos, out)?;
                    }
                }
                Some('\r') => {
                    cur.bump();
                    if cur.peek() == Some('\n') {
                        cur.bump();
                    }
                    out.push(' ');
                }
                Some('\n' | '\t') => {
                    cur.bump();
                    out.push(' ');
                }
                Some(_) => {
                    let len = cur
                        .rest()
                        .find(['<', '&', '\r', '\n', '\t'])
                        .unwrap_or(cur.rest().len());
                    out.push_str(cur.slice_advance(len));
                }
            }
        }
    }
}

#[cold]
#[inline(never)]
fn wrap_entity_error(name: &str, ref_pos: Pos, err: RawError) -> RawError {
    if err.is_limit {
        err
    } else {
        err_at(ref_pos, format!("in entity '{name}': {}", err.message))
    }
}

fn predefined_entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

/// Parses a character reference after `&#` has been consumed.
pub(super) fn parse_char_ref(cur: &mut Cursor<'_>) -> Result<char, RawError> {
    let hex = if cur.peek() == Some('x') {
        cur.bump();
        true
    } else {
        false
    };
    let start = cur.offset();
    let mut code: u64 = 0;
    let mut overflow = false;
    while let Some(c) = cur.peek() {
        let digit = if hex { c.to_digit(16) } else { c.to_digit(10) };
        let Some(d) = digit else {
            break;
        };
        cur.bump();
        let radix = if hex { 16 } else { 10 };
        match code
            .checked_mul(radix)
            .and_then(|v| v.checked_add(u64::from(d)))
        {
            Some(next) => code = next,
            None => overflow = true,
        }
    }
    if cur.offset() == start {
        return Err(cur.err("expected digits in character reference"));
    }
    if cur.peek() != Some(';') {
        return Err(cur.err("expected ';' after character reference"));
    }
    cur.bump();
    let valid = !overflow
        && matches!(
            code,
            0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
        );
    if !valid {
        return Err(cur.err(format!("character reference to illegal character #{code}")));
    }
    u32::try_from(code)
        .ok()
        .and_then(char::from_u32)
        .ok_or_else(|| cur.err(format!("character reference to illegal character #{code}")))
}

fn is_xml_ws_byte(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

fn is_xml_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// XML 1.0 Fifth Edition `NameStartChar`.
pub(super) fn is_name_start_char(c: char) -> bool {
    weavon_core::shared::xml_scan::is_name(c.encode_utf8(&mut [0; 4]))
}

/// XML 1.0 Fifth Edition `NameChar`.
pub(super) fn is_name_char(c: char) -> bool {
    is_name_start_char(c)
        || matches!(
            c,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{0300}'..='\u{036F}' | '\u{203F}'..='\u{2040}'
        )
}

/// XML 1.0 Fifth Edition `PubidChar`.
pub(super) fn is_pubid_char(c: char) -> bool {
    matches!(
        c,
        ' ' | '\r'
            | '\n'
            | 'a'..='z'
            | 'A'..='Z'
            | '0'..='9'
            | '-'
            | '\''
            | '('
            | ')'
            | '+'
            | ','
            | '.'
            | '/'
            | ':'
            | '='
            | '?'
            | ';'
            | '!'
            | '*'
            | '#'
            | '@'
            | '$'
            | '_'
            | '%'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_core::shared::show_string;

    fn parse(input: &str) -> Result<XmlElement, String> {
        parse_document(input, 128).map_err(|e| *e.0)
    }

    #[test]
    fn the_tree_keeps_text_children_and_attributes_by_local_name() {
        let root = parse("<a xmlns='u' xml:lang='de' b='1'>x<c/>y&amp;z<![CDATA[<w>]]></a>")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.name.namespace.as_deref(), Some("u"));
        assert_eq!(root.attr("lang"), Some("de"));
        assert_eq!(root.attr("b"), Some("1"));
        assert_eq!(root.attr("xmlns"), None);
        assert_eq!(root.text(), "xy&z<w>");
        assert_eq!(root.elements().count(), 1);
        assert_eq!(root.children_named("c").count(), 1);
    }

    #[test]
    fn a_namespaced_attribute_beats_a_plain_one_and_duplicates_error() {
        let root = parse("<a xml:lang='x' lang='y'/>").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("lang"), Some("x"));
        let root = parse("<a lang='y' xml:lang='x'/>").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("lang"), Some("x"));
        assert_eq!(
            parse("<a b='1' b='2'/>"),
            Err("1:15: duplicate attribute 'b'".to_owned())
        );
    }

    #[test]
    fn entities_of_the_internal_subset_expand() {
        let root = parse(
            "<!DOCTYPE a [<!ENTITY e \"vv\"><!ENTITY % p \"q\">]><a t='&e;&#65;&#x42;'>&e;</a>",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("t"), Some("vvAB"));
        assert_eq!(root.text(), "vv");
    }

    #[test]
    fn errors_have_the_texts_of_pandoc_3_15() {
        assert_eq!(parse(""), Err("1:1: expected the root element".to_owned()));
        assert_eq!(
            parse("<!-- c -->"),
            Err("1:11: expected the root element".to_owned())
        );
        assert_eq!(
            parse("hello"),
            Err("1:1: expected the root element".to_owned())
        );
        assert_eq!(
            parse("<a/><b c='1'/>"),
            Err("1:5: unexpected content after the root element".to_owned())
        );
        assert_eq!(
            parse("<a>"),
            Err("1:4: unexpected end of input: unclosed element".to_owned())
        );
        assert_eq!(
            parse("<a t='&e;'/>"),
            Err("1:10: undeclared entity 'e'".to_owned())
        );
        assert_eq!(
            parse("<a>&e;</a>"),
            Err("1:7: undeclared entity 'e'".to_owned())
        );
        assert_eq!(
            parse("<a b=c>"),
            Err("1:6: expected a quoted attribute value".to_owned())
        );
        assert_eq!(
            parse("<a"),
            Err("1:3: unexpected end of input in start tag".to_owned())
        );
        assert_eq!(
            parse("<a/><!-- x"),
            Err("1:11: unterminated comment".to_owned())
        );
    }

    #[test]
    fn attribute_values_reject_lt_bare_amp_and_bad_char_refs() {
        for value in [
            "a<b",
            "a & b",
            "&#0;",
            "&#xD800;",
            "&#x110000;",
            "&#xZ;",
            "&;",
            "&#;",
        ] {
            let input = format!("<a x='1' b='{value}'/>");
            assert!(parse(&input).is_err(), "{value}");
        }
    }

    #[test]
    fn show_string_escapes_as_haskell_does() {
        assert_eq!(show_string("a\"b\\"), "\"a\\\"b\\\\\"");
        assert_eq!(show_string("é1é"), "\"\\233\\&1\\233\"");
        assert_eq!(show_string("\n\u{e}H\u{7f}"), "\"\\n\\SO\\&H\\DEL\"");
    }

    fn steps_of(input: &str) -> usize {
        subset::SUBSET_STEPS.with(|steps| steps.set(0));
        let _ = parse(input);
        subset::SUBSET_STEPS.with(std::cell::Cell::get)
    }

    #[test]
    fn the_internal_subset_reads_in_linear_steps() {
        const BODY: &str = "<style><citation><layout/></citation></style>";
        let overlap: fn(usize) -> String = |n| {
            format!(
                "<!DOCTYPE s [{}{}]>{BODY}",
                "<!ENTITY".repeat(n),
                " x>".repeat(n)
            )
        };
        let many: fn(usize) -> String = |n| {
            let decls: String = (0..n)
                .map(|i| format!("<!ENTITY e{i} 'v'><!-- c --><!ELEMENT a ANY>"))
                .collect();
            format!("<!DOCTYPE s [{decls}]>{BODY}")
        };
        let repeated: [fn(usize) -> String; 6] = [
            |n| format!("{}-->", "<!-- a -> ".repeat(n)),
            |n| format!("{} <", "<!-- 'a' --> ".repeat(n)),
            |n| format!("{} <", "<!--'--><!--\"-->".repeat(n)),
            |n| format!("{} <", "<!-- '\"--> \" ".repeat(n)),
            |n| format!("{} <", "<!-- a --><!ENTITY f 'v'>".repeat(n)),
            |n| format!("{}{}", "<!-- \" -> ".repeat(n), "'-->".repeat(n)),
        ];
        for make in repeated {
            let subset = |n| format!("<!DOCTYPE s [{} ]>{BODY}", make(n));
            let (small, large) = (subset(1_000), subset(4_000));
            let (a, b) = (steps_of(&small), steps_of(&large));
            assert!(
                a <= 6 * small.len() && b <= 6 * large.len(),
                "{a} {b} {}",
                make(1)
            );
        }
        for make in [overlap, many] {
            let (small, large) = (make(1_000), make(4_000));
            let (a, b) = (steps_of(&small), steps_of(&large));
            assert!(a <= 3 * small.len() && b <= 3 * large.len(), "{a} {b}");
        }
    }

    #[test]
    fn entities_with_markup_go_on_the_element_stack() {
        let root =
            parse("<!DOCTYPE s [<!ENTITY f '<c v=\"q\"/>'><!ENTITY e \"&f;<d/>\">]><a>&e;</a>")
                .unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<&str> = root.elements().map(|e| e.name.local.as_str()).collect();
        assert_eq!(names, ["c", "d"]);
        assert_eq!(root.elements().next().and_then(|c| c.attr("v")), Some("q"));
        let root = parse("<!DOCTYPE s [<!ENTITY a 'x'><!ENTITY b '&a;y&#65;&amp;'>]><a t='&b;'/>")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("t"), Some("xyA&"));
        let root = parse("<!DOCTYPE s [<!ENTITY f 'y'><!ENTITY e '<c v=\"&f;\"/>'>]><a>&e;</a>")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.elements().next().and_then(|c| c.attr("v")), Some("y"));
        assert_eq!(
            parse("<!DOCTYPE s [<!ENTITY a '&b;'><!ENTITY b '&a;'>]><a>&a;</a>"),
            Err("1:56: in entity 'a': in entity 'b': recursive reference to entity 'a'".to_owned())
        );
        assert_eq!(
            parse("<!DOCTYPE s [<!-- <!ENTITY e 'x'> -->]><a>&e;</a>"),
            Err("1:46: undeclared entity 'e'".to_owned())
        );
        assert_eq!(
            parse("<!DOCTYPE s [<!ENTITY e 'p<![CDATA[x]]>r'>]><a t='[&e;]'/>"),
            Err("1:55: in entity 'e': '<' is not allowed in attribute values".to_owned())
        );
    }

    #[test]
    fn nesting_stops_at_the_limit() {
        let deep = format!("{}{}", "<g>".repeat(5), "</g>".repeat(5));
        assert!(parse_document(&deep, 5).is_ok());
        let error = parse_document(&deep, 4)
            .err()
            .map(|e| e.0)
            .unwrap_or_default();
        assert!(error.contains("nested deeper than 4 levels"), "{error}");
    }
}
