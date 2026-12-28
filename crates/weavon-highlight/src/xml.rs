//! A small XML parser for syntax definition files.
//!
//! It supports elements, attributes, text, CDATA sections, comments,
//! processing instructions, the predefined entities, character references
//! and the general entities that the internal DTD subset declares. Input is
//! not trusted: the parser limits the element depth and the size of entity
//! expansion, and it never panics.

use std::collections::{HashMap, HashSet};

/// The deepest element nesting that the parser accepts.
const MAX_DEPTH: usize = 256;

/// The largest number of characters that entity expansion can produce in
/// one document. This stops exponential entity definitions.
const MAX_EXPANSION: usize = 16 * 1024 * 1024;

/// The deepest chain of entities that refer to other entities.
const MAX_ENTITY_DEPTH: usize = 32;

/// A node of the element tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Element(Element),
    Text(String),
}

/// An element with its attributes in document order and its child nodes.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) children: Vec<Node>,
}

impl Element {
    /// The value of an attribute, or an empty text when it is absent.
    pub(crate) fn attr(&self, key: &str) -> &str {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    }

    /// Tests whether the element has the attribute.
    pub(crate) fn has_attr(&self, key: &str) -> bool {
        self.attrs.iter().any(|(k, _)| k == key)
    }

    /// The child elements, in document order.
    pub(crate) fn child_elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// The child elements with a name.
    pub(crate) fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.child_elements().filter(move |e| e.name == name)
    }

    /// The concatenated text of the direct text children.
    pub(crate) fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|n| match n {
                Node::Text(t) => Some(t.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }
}

pub(crate) fn parse_definition(text: &str) -> Result<Element, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.contains('\r') {
        parse(&text.replace('\r', ""))
    } else {
        parse(text)
    }
}

/// Parses a document and returns its root element.
pub(crate) fn parse(text: &str) -> Result<Element, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut p = Parser {
        src: text,
        pos: 0,
        entities: HashMap::new(),
        expanded: 0,
    };
    p.prolog()?;
    if p.starts("<!") && !p.starts("<![CDATA[") {
        return Err(p.error_at(p.pos, "expected '<!--' or '<![CDATA['"));
    }
    if !p.starts("<") || p.starts("</") || p.starts("<![CDATA[") {
        return Err(p.error_at(p.pos, "expected the root element"));
    }
    let root = p.element(0)?;
    p.misc()?;
    if p.pos < p.src.len() {
        return Err(p.error_at(p.pos, "unexpected content after the root element"));
    }
    Ok(root)
}

#[cfg(test)]
thread_local! {
    /// The bytes and loop rounds that the parser examined, for the tests of
    /// linear work.
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts parser work in test builds.
#[cfg(test)]
fn count(n: usize) {
    STEPS.with(|s| s.set(s.get() + n));
}

#[cfg(not(test))]
fn count(_: usize) {}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    entities: HashMap<String, String>,
    expanded: usize,
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':' || (c as u32) > 0x7f
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-' || c == '.'
}

fn is_xml_char(n: u32) -> bool {
    matches!(n, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

impl<'a> Parser<'a> {
    fn error_at(&self, pos: usize, message: &str) -> String {
        let before = self.src.get(..pos).unwrap_or(self.src);
        let line = 1 + before.matches('\n').count();
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let column = 1 + before.get(line_start..).unwrap_or("").chars().count();
        format!("{line}:{column}: {message}")
    }

    fn error(&self, what: &str) -> String {
        self.error_at(self.pos, what)
    }

    fn rest(&self) -> &'a str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn starts(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    fn eat(&mut self, s: &str) -> bool {
        if self.starts(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(self.error(&format!("expected {s:?}")))
        }
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            count(1);
            if c == ' ' || c == '\t' || c == '\n' || c == '\r' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// Moves past the next `end` and returns the text before it.
    fn until(&mut self, end: &str) -> Result<&'a str, String> {
        let found = self.rest().find(end);
        count(found.map_or(self.rest().len(), |i| i + end.len()));
        match found {
            Some(i) => {
                let s = &self.rest()[..i];
                self.pos += i + end.len();
                Ok(s)
            }
            None => Err(self.error(&format!("missing {end:?}"))),
        }
    }

    fn name_slice(&mut self) -> Result<&'a str, String> {
        let rest = self.rest();
        let mut chars = rest.char_indices();
        match chars.next() {
            Some((_, c)) if is_name_start(c) => {}
            None => return Err(self.error_at(self.pos, "expected a name, found end of input")),
            Some(_) => return Err(self.error_at(self.pos, "expected a name")),
        }
        let end = chars
            .find(|&(_, c)| !is_name_char(c))
            .map_or(rest.len(), |(i, _)| i);
        self.pos += end;
        Ok(&rest[..end])
    }

    fn name(&mut self) -> Result<String, String> {
        self.name_slice().map(str::to_string)
    }

    fn comment(&mut self) -> Result<(), String> {
        let start = self.pos;
        let found = self.rest().find("-->");
        count(found.map_or(self.rest().len(), |i| i + 3));
        let Some(i) = found else {
            return Err(self.error_at(self.src.len(), "unterminated comment"));
        };
        let body = &self.rest()[..i];
        if let Some(bad) = body.find("--") {
            return Err(self.error_at(start + bad, "'--' is not allowed inside a comment"));
        }
        self.pos += i + 3;
        Ok(())
    }

    fn pi(&mut self) -> Result<(), String> {
        if self.peek().is_none() {
            return Err(self.error_at(self.pos, "expected a name, found end of input"));
        }
        let is_xml_decl = self.starts("xml")
            && self.rest().get(3..).is_none_or(|rest| {
                rest.is_empty() || rest.starts_with([' ', '\t', '\n', '\r', '?'])
            });
        self.until("?>").map_err(|_| {
            self.error_at(
                self.src.len(),
                if is_xml_decl {
                    "expected '?>' at end of XML declaration"
                } else {
                    "unterminated processing instruction"
                },
            )
        })?;
        Ok(())
    }

    fn prolog(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws();
            if self.eat("<?") {
                self.pi()?;
            } else if self.eat("<!--") {
                self.comment()?;
            } else if self.starts("<!DOCTYPE") {
                self.pos += "<!DOCTYPE".len();
                self.doctype()?;
            } else {
                return Ok(());
            }
        }
    }

    fn misc(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws();
            if self.eat("<?") {
                self.pi()?;
            } else if self.eat("<!--") {
                self.comment()?;
            } else {
                return Ok(());
            }
        }
    }

    fn doctype(&mut self) -> Result<(), String> {
        loop {
            match self.peek() {
                None => {
                    return Err(self.error_at(
                        self.src.len(),
                        "expected '>' at end of document type declaration",
                    ));
                }
                Some('>') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('[') => {
                    self.pos += 1;
                    self.internal_subset()?;
                }
                Some(q @ ('"' | '\'')) => {
                    self.pos += 1;
                    self.until(if q == '"' { "\"" } else { "'" })?;
                }
                Some(c) => self.pos += c.len_utf8(),
            }
        }
    }

    fn internal_subset(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws();
            if self.eat("]") {
                return Ok(());
            } else if self.peek().is_none() {
                return Err(self.error_at(self.src.len(), "expected ']' at end of internal subset"));
            } else if self.eat("<!--") {
                self.comment()?;
            } else if self.eat("<?") {
                self.pi()?;
            } else if self.eat("<!ENTITY") {
                self.entity_decl()?;
            } else if self.eat("<!") {
                self.skip_markup_decl()?;
            } else if self.peek() == Some('%') {
                self.until(";")?;
            } else {
                return Err(self.error_at(
                    self.pos,
                    "expected a markup declaration in the internal subset",
                ));
            }
        }
    }

    fn skip_markup_decl(&mut self) -> Result<(), String> {
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated declaration")),
                Some('>') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some(q @ ('"' | '\'')) => {
                    self.pos += 1;
                    self.until(if q == '"' { "\"" } else { "'" })?;
                }
                Some(c) => self.pos += c.len_utf8(),
            }
        }
    }

    fn entity_decl(&mut self) -> Result<(), String> {
        self.skip_ws();
        let parameter = self.eat("%");
        self.skip_ws();
        let name = self.name()?;
        self.skip_ws();
        let value = match self.peek() {
            Some(q @ ('"' | '\'')) => {
                self.pos += 1;
                let raw = self.until(if q == '"' { "\"" } else { "'" })?;
                Some(self.char_refs_only(raw)?)
            }
            _ => None,
        };
        self.skip_markup_decl()?;
        if let Some(value) = value
            && !parameter
        {
            count(1);
            // The first declaration of an entity is binding.
            self.entities.entry(name).or_insert(value);
        }
        Ok(())
    }

    /// Replaces the character references of an entity value. General
    /// entity references stay, because they expand at the place of use.
    fn char_refs_only(&self, raw: &str) -> Result<String, String> {
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(i) = rest.find("&#") {
            out.push_str(&rest[..i]);
            let after = &rest[i + 2..];
            let end = after
                .find(';')
                .ok_or_else(|| self.error("unterminated character reference"))?;
            out.push(char_ref(&after[..end]).ok_or_else(|| self.error("bad character reference"))?);
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }

    fn element(&mut self, depth: usize) -> Result<Element, String> {
        if depth > MAX_DEPTH {
            return Err(self.error("elements are nested too deeply"));
        }
        self.expect("<")?;
        let name = self.name()?;
        let mut el = Element {
            name,
            ..Element::default()
        };
        const SMALL_ATTRS: usize = 32;
        let mut small_keys = [""; SMALL_ATTRS];
        let mut large_keys: Option<HashSet<&'a str>> = None;
        loop {
            count(1);
            let before = self.pos;
            self.skip_ws();
            if self.eat("/>") {
                return Ok(el);
            }
            if self.eat(">") {
                break;
            }
            if self.starts("/") {
                return Err(self.error_at(self.pos, "expected '>' or '/>'"));
            }
            if self.pos == before {
                if self.peek().is_none() {
                    return Err(
                        self.error_at(self.src.len(), "unexpected end of input in start tag")
                    );
                }
                return Err(
                    self.error_at(self.pos, "expected whitespace, '>' or '/>' in start tag")
                );
            }
            let key = self.name_slice()?;
            self.skip_ws();
            if !self.eat("=") {
                return Err(self.error_at(self.pos, "expected '=' after attribute name"));
            }
            self.skip_ws();
            let quote = match self.peek() {
                Some(q @ ('"' | '\'')) => q,
                _ => return Err(self.error_at(self.pos, "expected a quoted attribute value")),
            };
            self.pos += 1;
            let val_start = self.pos;
            let raw = self
                .until(if quote == '"' { "\"" } else { "'" })
                .map_err(|_| self.error_at(self.src.len(), "unexpected end of input"))?;
            if let Some(lt) = raw.find('<') {
                return Err(self.error_at(val_start + lt, "'<' is not allowed in attribute values"));
            }
            let mut value = String::new();
            self.expand(raw, val_start, &mut value, 0, true)?;
            if let Some(keys) = &mut large_keys {
                count(1);
                if !keys.insert(key) {
                    return Err(self.error_at(self.pos, &format!("duplicate attribute '{key}'")));
                }
            } else {
                let seen = &small_keys[..el.attrs.len()];
                count(seen.len() + 1);
                if seen.contains(&key) {
                    return Err(self.error_at(self.pos, &format!("duplicate attribute '{key}'")));
                }
                if el.attrs.len() < SMALL_ATTRS {
                    small_keys[el.attrs.len()] = key;
                } else {
                    let mut set = HashSet::with_capacity(SMALL_ATTRS * 2);
                    set.extend(seen.iter().copied());
                    set.insert(key);
                    large_keys = Some(set);
                }
            }
            el.attrs.push((key.to_string(), value));
        }
        let mut text = String::new();
        let mut items = HashSet::new();
        loop {
            count(1);
            if self.eat("</") {
                let close_start = self.pos;
                let close = self.name()?;
                self.skip_ws();
                if !self.eat(">") {
                    return Err(self.error_at(self.pos, "expected '>' at end of end tag"));
                }
                if close != el.name {
                    return Err(self.error_at(
                        close_start,
                        &format!(
                            "mismatched end tag: expected </{}>, found </{close}>",
                            el.name
                        ),
                    ));
                }
                flush_text(&mut el, &mut text);
                return Ok(el);
            } else if self.eat("<!--") {
                self.comment()?;
            } else if self.eat("<![CDATA[") {
                let data = self
                    .until("]]>")
                    .map_err(|_| self.error_at(self.src.len(), "unterminated CDATA section"))?;
                text.push_str(data);
            } else if self.eat("<?") {
                self.pi()?;
            } else if self.starts("<!") {
                return Err(self.error_at(self.pos, "expected '<!--' or '<![CDATA['"));
            } else if self.starts("<") {
                // A keyword list is a set, so its element keeps one of the items
                // that have the same source.
                let is_list = el.name == "list";
                if is_list
                    && let Some(item) = self.next_two_tags()
                    && items.contains(item)
                {
                    self.pos += item.len();
                    continue;
                }
                let start = self.pos;
                let child = self.element(depth + 1)?;
                // The limit to items without child elements prevents that nested
                // lists read the same source again at each level.
                if is_list && child.child_elements().next().is_none() {
                    let item = self.src.get(start..self.pos).unwrap_or_default();
                    count(item.len());
                    if !items.insert(item) {
                        continue;
                    }
                }
                flush_text(&mut el, &mut text);
                el.children.push(Node::Element(child));
            } else if self.peek().is_none() {
                return Err(
                    self.error_at(self.src.len(), "unexpected end of input: unclosed element")
                );
            } else {
                let text_start = self.pos;
                let rest = self.rest();
                let end = rest.find('<').unwrap_or(rest.len());
                count(end);
                let raw = &rest[..end];
                if let Some(bad) = raw.find("]]>") {
                    return Err(
                        self.error_at(text_start + bad, "']]>' is not allowed in character data")
                    );
                }
                self.pos += end;
                self.expand(raw, text_start, &mut text, 0, false)?;
            }
        }
    }

    /// The source up to the end of the second tag. This is the complete source of
    /// an element that has only plain text.
    fn next_two_tags(&self) -> Option<&'a str> {
        let rest = self.rest();
        let close = 1 + rest.get(1..)?.find('<')?;
        let end = close + 1 + rest.get(close..)?.find('>')?;
        count(end);
        rest.get(..end)
    }

    /// Appends `raw` to `out` with each reference expanded. In an attribute
    /// value, white space characters become spaces.
    fn expand(
        &mut self,
        raw: &str,
        base_pos: usize,
        out: &mut String,
        depth: usize,
        attribute: bool,
    ) -> Result<(), String> {
        if depth > MAX_ENTITY_DEPTH {
            return Err(self.error_at(base_pos, "entities are nested too deeply"));
        }
        let mut rest = raw;
        let mut offset = 0usize;
        while let Some(i) = rest.find('&') {
            count(i + 1);
            push_text(out, &rest[..i], attribute);
            let amp_pos = if depth == 0 {
                base_pos + offset + i
            } else {
                base_pos
            };
            let after = &rest[i + 1..];
            if let Some(after_hash) = after.strip_prefix('#') {
                let (hex, digits_str, digits_rel) = match after_hash.strip_prefix('x') {
                    Some(hex_str) => (true, hex_str, 3usize),
                    None => (false, after_hash, 2usize),
                };
                let digit_len = digits_str
                    .bytes()
                    .take_while(|b| {
                        if hex {
                            b.is_ascii_hexdigit()
                        } else {
                            b.is_ascii_digit()
                        }
                    })
                    .count();
                if digit_len == 0 {
                    let err_pos = if depth == 0 {
                        amp_pos + digits_rel
                    } else {
                        base_pos
                    };
                    return Err(self.error_at(err_pos, "expected digits in character reference"));
                }
                let after_digits = &digits_str[digit_len..];
                if !after_digits.starts_with(';') {
                    let err_pos = if depth == 0 {
                        amp_pos + digits_rel + digit_len
                    } else {
                        base_pos
                    };
                    return Err(self.error_at(err_pos, "expected ';' after character reference"));
                }
                let digits = &digits_str[..digit_len];
                let code = if hex {
                    u32::from_str_radix(digits, 16).ok()
                } else {
                    digits.parse::<u32>().ok()
                };
                let after_semi_pos = if depth == 0 {
                    amp_pos + digits_rel + digit_len + 1
                } else {
                    base_pos
                };
                let Some(n) = code else {
                    return Err(self.error_at(after_semi_pos, "character reference out of range"));
                };
                let Some(ch) = is_xml_char(n).then(|| char::from_u32(n)).flatten() else {
                    return Err(self.error_at(
                        after_semi_pos,
                        &format!("character reference to illegal character #{n}"),
                    ));
                };
                out.push(ch);
                let consumed = i + digits_rel + digit_len + 1;
                offset += consumed;
                rest = &after_digits[1..];
                continue;
            }
            let Some(end) = after.find(';') else {
                let name_len = after
                    .char_indices()
                    .take_while(|&(idx, c)| {
                        if idx == 0 {
                            is_name_start(c)
                        } else {
                            is_name_char(c)
                        }
                    })
                    .last()
                    .map_or(0, |(idx, c)| idx + c.len_utf8());
                let err_pos = if depth == 0 {
                    amp_pos + 1 + name_len
                } else {
                    base_pos
                };
                return Err(self.error_at(err_pos, "expected ';' after entity reference"));
            };
            let reference = &after[..end];
            let after_semi_pos = if depth == 0 {
                amp_pos + 1 + end + 1
            } else {
                base_pos
            };
            let consumed = i + 1 + end + 1;
            offset += consumed;
            rest = &after[end + 1..];
            let predefined = match reference {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => None,
            };
            if let Some(c) = predefined {
                out.push(c);
                continue;
            }
            count(1);
            let value = self.entities.get(reference).cloned().ok_or_else(|| {
                self.error_at(after_semi_pos, &format!("undeclared entity '{reference}'"))
            })?;
            self.expanded += value.len();
            if self.expanded > MAX_EXPANSION {
                return Err(self.error_at(after_semi_pos, "entity expansion is too large"));
            }
            // Keep white space that comes from an entity in an attribute value;
            // only literal white space becomes a space.
            self.expand(&value, after_semi_pos, out, depth + 1, false)?;
        }
        push_text(out, rest, attribute);
        Ok(())
    }
}

fn push_text(out: &mut String, s: &str, attribute: bool) {
    if attribute {
        out.extend(s.chars().map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            c => c,
        }));
    } else {
        out.push_str(s);
    }
}

fn flush_text(el: &mut Element, text: &mut String) {
    if !text.is_empty() {
        if el.children.capacity() == 0 {
            // The first `push` would reserve space for four nodes.
            el.children = Vec::with_capacity(1);
        }
        el.children.push(Node::Text(std::mem::take(text)));
    }
}

fn char_ref(code: &str) -> Option<char> {
    let n = match code.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => code.parse::<u32>().ok()?,
    };
    char::from_u32(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_elements_attributes_and_text() {
        let doc = parse(
            "<?xml version=\"1.0\"?>\n<a x='1' y=\"&lt;&#65;&#x42;\">t<b/>u<!-- c --><![CDATA[<&>]]></a>\n",
        );
        assert_eq!(
            doc,
            Ok(Element {
                name: "a".into(),
                attrs: vec![("x".into(), "1".into()), ("y".into(), "<AB".into())],
                children: vec![
                    Node::Text("t".into()),
                    Node::Element(Element {
                        name: "b".into(),
                        ..Element::default()
                    }),
                    Node::Text("u<&>".into()),
                ],
            })
        );
    }

    #[test]
    fn expands_internal_entities() {
        let src = "<!DOCTYPE l [\n<!ENTITY a \"x&#34;\">\n<!ENTITY b \"[&a;]\">\n<!ELEMENT l ANY>\n]>\n<l v=\"&b;&b;\">&a;</l>";
        let doc = parse(src);
        assert_eq!(doc.as_ref().map(|e| e.attr("v")), Ok("[x\"][x\"]"));
        assert_eq!(doc.map(|e| e.text()), Ok("x\"".to_string()));
    }

    #[test]
    fn entity_white_space_stays_in_attributes() {
        let src = "<!DOCTYPE a [<!ENTITY tab \"&#009;\">]><a v=\"&tab;x\"/>";
        assert_eq!(
            parse(src).map(|e| e.attr("v").to_string()),
            Ok("\tx".to_string())
        );
    }

    #[test]
    fn attribute_white_space_becomes_spaces() {
        assert_eq!(
            parse("<a v=\"1\t2\n3\"/>").map(|e| e.attr("v").to_string()),
            Ok("1 2 3".to_string())
        );
    }

    #[test]
    fn rejects_bad_documents() {
        for bad in [
            "",
            "<a>",
            "<a></b>",
            "<a x=1/>",
            "<a x='1' x='2'/>",
            "<a>&nope;</a>",
            "<a>&#xZZ;</a>",
            "<a/><b/>",
            "<a v='<'/>",
            "<a>&amp</a>",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        let many: Vec<String> = (0..40).map(|i| format!("k{i}='v'")).collect();
        let dup_over_threshold = format!("<a {} k5='dup'/>", many.join(" "));
        assert!(parse(&dup_over_threshold).is_err());
        let dup_at_boundary = format!("<a {} k31='dup'/>", many[..32].join(" "));
        assert!(parse(&dup_at_boundary).is_err());
    }

    #[test]
    fn errors_have_the_messages_of_pandoc() {
        let cases = [
            ("<language", "1:10: unexpected end of input in start tag"),
            (
                "<language name=\"X\" ",
                "1:20: expected a name, found end of input",
            ),
            ("<language x>", "1:12: expected '=' after attribute name"),
            ("<language x=1/>", "1:13: expected a quoted attribute value"),
            ("<language x=\"1", "1:15: unexpected end of input"),
            (
                "<language x='<'/>",
                "1:14: '<' is not allowed in attribute values",
            ),
            ("<language x='1' x='2'/>", "1:22: duplicate attribute 'x'"),
            ("<", "1:2: expected a name, found end of input"),
            ("<1>", "1:2: expected a name"),
            ("<!-- x", "1:7: unterminated comment"),
            (
                "<!-- a -- b --><a/>",
                "1:8: '--' is not allowed inside a comment",
            ),
            (
                "<language\nname=\"X\"",
                "2:9: unexpected end of input in start tag",
            ),
            ("<a>", "1:4: unexpected end of input: unclosed element"),
            (
                "<a></b>",
                "1:6: mismatched end tag: expected </a>, found </b>",
            ),
            (
                "<a><b></a>",
                "1:9: mismatched end tag: expected </b>, found </a>",
            ),
            ("", "1:1: expected the root element"),
            ("   \n  ", "2:3: expected the root element"),
            ("hello", "1:1: expected the root element"),
            (
                "<a/>trailing",
                "1:5: unexpected content after the root element",
            ),
            ("<a/><b/>", "1:5: unexpected content after the root element"),
            (
                "<?xml version=\"1.0\"",
                "1:20: expected '?>' at end of XML declaration",
            ),
            ("<?pi foo", "1:9: unterminated processing instruction"),
            ("<a><![CDATA[foo</a>", "1:20: unterminated CDATA section"),
            ("<a>]]></a>", "1:4: ']]>' is not allowed in character data"),
            (
                "<!DOCTYPE language",
                "1:19: expected '>' at end of document type declaration",
            ),
            (
                "<!DOCTYPE a [<!ENTITY e '1'>",
                "1:29: expected ']' at end of internal subset",
            ),
            (
                "<!DOCTYPE a [bad]><a/>",
                "1:14: expected a markup declaration in the internal subset",
            ),
            ("<a>&nope;</a>", "1:10: undeclared entity 'nope'"),
            ("<a>&amp</a>", "1:8: expected ';' after entity reference"),
            (
                "<a>&#xZZ;</a>",
                "1:7: expected digits in character reference",
            ),
            ("<a>&#65</a>", "1:8: expected ';' after character reference"),
            (
                "<a>&#0;</a>",
                "1:8: character reference to illegal character #0",
            ),
            (
                "<a>&#xD800;</a>",
                "1:12: character reference to illegal character #55296",
            ),
            (
                "<a>&#xFFFE;</a>",
                "1:12: character reference to illegal character #65534",
            ),
            (
                "<a>&#x110000;</a>",
                "1:14: character reference to illegal character #1114112",
            ),
            ("<a></a", "1:7: expected '>' at end of end tag"),
            ("<a></a x>", "1:8: expected '>' at end of end tag"),
            ("<a!>", "1:3: expected whitespace, '>' or '/>' in start tag"),
            (
                "<a x='1'y='2'/>",
                "1:9: expected whitespace, '>' or '/>' in start tag",
            ),
            ("<language / >", "1:11: expected '>' or '/>'"),
            ("<!", "1:1: expected '<!--' or '<![CDATA['"),
            ("<a><!", "1:4: expected '<!--' or '<![CDATA['"),
            ("<aé", "1:4: unexpected end of input in start tag"),
            ("\t<language", "1:11: unexpected end of input in start tag"),
        ];
        for (input, message) in cases {
            assert_eq!(parse(input), Err(message.to_string()), "{input:?}");
        }
        assert_eq!(
            parse_definition("\u{feff}<language\r\nname=\"X\""),
            Err("2:9: unexpected end of input in start tag".to_string())
        );
    }

    #[test]
    fn limits_depth_and_expansion() {
        let deep = "<a>".repeat(MAX_DEPTH + 2);
        assert!(parse(&deep).is_err());
        let mut dtd = String::from("<!DOCTYPE a [<!ENTITY e0 \"xxxxxxxxxx\">");
        for i in 1..12 {
            let p = i - 1;
            dtd.push_str(&format!(
                "<!ENTITY e{i} \"&e{p};&e{p};&e{p};&e{p};&e{p};&e{p};&e{p};&e{p};\">"
            ));
        }
        dtd.push_str("]><a>&e11;</a>");
        assert!(parse(&dtd).is_err());
        let cyclic = "<!DOCTYPE a [<!ENTITY x \"&y;\"><!ENTITY y \"&x;\">]><a>&x;</a>";
        assert!(parse(cyclic).is_err());
    }

    #[test]
    fn helpers_find_children() {
        let doc = parse("<r><k n='1'/><j/><k n='2'>a<z/>b</k></r>").unwrap_or_default();
        let names: Vec<&str> = doc.children_named("k").map(|e| e.attr("n")).collect();
        assert_eq!(names, vec!["1", "2"]);
        assert_eq!(doc.child_elements().count(), 3);
        let last = doc.children_named("k").nth(1).cloned().unwrap_or_default();
        assert_eq!(last.text(), "ab");
        assert!(last.has_attr("n"));
        assert!(!last.has_attr("m"));
        assert_eq!(last.attr("m"), "");
    }

    /// Runs `f` on a thread with a 2 MB stack, as a library user has it.
    fn on_small_stack(f: impl FnOnce() + Send + 'static) {
        let done = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(f)
            .map(|h| h.join().is_ok());
        assert_eq!(done.ok(), Some(true));
    }

    #[test]
    fn deep_nesting_gives_an_error_on_a_small_stack() {
        on_small_stack(|| {
            for n in [10_000, 100_000] {
                assert!(parse(&"<a>".repeat(n)).is_err());
                let closed = format!("{}{}", "<a>".repeat(n), "</a>".repeat(n));
                assert!(parse(&closed).is_err());
            }
            let ok = format!("{}{}", "<a>".repeat(MAX_DEPTH), "</a>".repeat(MAX_DEPTH));
            assert!(parse(&ok).is_ok());
        });
    }

    /// The work of the parser for one input, in counted steps.
    fn steps(text: &str) -> usize {
        STEPS.with(|s| s.set(0));
        let _ = parse(text);
        STEPS.with(std::cell::Cell::get)
    }

    #[test]
    fn repeated_constructs_take_linear_work() {
        let constructs: [fn(usize) -> String; 12] = [
            |n| {
                let attrs: Vec<String> = (0..n).map(|i| format!("k{i}='v'")).collect();
                format!("<a {}/>", attrs.join(" "))
            },
            |n| format!("<a>{}</a>", "<b/>".repeat(n)),
            |n| format!("<a>{}</a>", "<!-- c -->".repeat(n)),
            |n| format!("<a>{}</a>", "&amp;x".repeat(n)),
            |n| format!("<!DOCTYPE a [<!ENTITY e 'xy'>]><a>{}</a>", "&e;".repeat(n)),
            |n| format!("<a>{}", "<!-- ".repeat(n)),
            |n| format!("<list>{}</list>", "<item/> ".repeat(n)),
            |n| format!("<list>{}</list>", "<item>a</item>".repeat(n)),
            |n| {
                let items: String = (0..n).map(|i| format!("<item>{i:05}</item>")).collect();
                format!("<list>{items}</list>")
            },
            |n| {
                let (open, close) = ("<list>".repeat(200), "</list>".repeat(200));
                format!("{open}<item>{}</item>{close}", "a".repeat(n))
            },
            |n| {
                let ents: String = (0..n).map(|i| format!("<!ENTITY e{i:05} 'x'>")).collect();
                format!("<!DOCTYPE a [{ents}]><a/>")
            },
            |n| {
                let ents: String = (0..n).map(|i| format!("<!ENTITY e{i:05} 'x'>")).collect();
                let refs: String = (0..n).map(|i| format!("&e{i:05};")).collect();
                format!("<!DOCTYPE a [{ents}]><a>{refs}</a>")
            },
        ];
        for (index, make) in constructs.into_iter().enumerate() {
            let small = make(12_500);
            let large = make(50_000);
            let (s_small, s_large) = (steps(&small), steps(&large));
            assert!(
                s_large <= 4 * s_small + 64 && s_large <= 4 * large.len() + 64,
                "construct {index}: {s_small} {s_large} for {} bytes",
                large.len()
            );
        }
    }
}
