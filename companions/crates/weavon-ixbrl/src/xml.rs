//! A pull reader for XML with namespaces.
//!
//! The reader keeps the open elements only. It does not read a document type
//! definition, so no entity expands and no external file opens.

use std::borrow::Cow;
use std::sync::Arc;

use crate::document::Document;
use crate::error::{Error, ErrorKind};
use crate::name::Name;

const MAX_DEPTH: usize = 512;
const MAX_ATTRIBUTES: usize = 256;
const MAX_BINDINGS: usize = 512;
const MAX_SUBTREE_NODES: usize = 4096;
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

pub(crate) enum Event<'a> {
    Start(Tag<'a>),
    End,
    Text(Cow<'a, str>),
    Eof,
}

pub(crate) struct Tag<'a> {
    namespace: Option<Arc<str>>,
    pub(crate) local: &'a str,
    attributes: Vec<Attribute<'a>>,
    pub(crate) scope: Scope,
}

struct Attribute<'a> {
    namespace: Option<Arc<str>>,
    local: &'a str,
    value: Cow<'a, str>,
}

impl Tag<'_> {
    pub(crate) fn is(&self, namespace: &str, local: &str) -> bool {
        self.local == local && self.is_in(namespace)
    }

    pub(crate) fn is_in(&self, namespace: &str) -> bool {
        self.namespace.as_deref() == Some(namespace)
    }

    /// The value of an attribute that has no namespace.
    pub(crate) fn attribute(&self, local: &str) -> Option<&str> {
        self.find(None, local)
    }

    /// The value of an attribute that holds one name, with no space around it.
    pub(crate) fn token(&self, local: &str) -> Option<&str> {
        self.attribute(local).map(|value| value.trim_matches(SPACE))
    }

    pub(crate) fn id(&self) -> Option<&str> {
        self.token("id").filter(|id| is_part(id))
    }

    pub(crate) fn attribute_in(&self, namespace: &str, local: &str) -> Option<&str> {
        self.find(Some(namespace), local)
    }

    fn find(&self, namespace: Option<&str>, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|item| item.local == local && item.namespace.as_deref() == namespace)
            .map(|item| item.value.as_ref())
    }
}

/// The namespace bindings at one element.
#[derive(Clone, Default)]
pub(crate) struct Scope(Option<Arc<Binding>>);

struct Binding {
    prefix: String,
    namespace: Arc<str>,
    outer: Scope,
    count: usize,
}

impl Scope {
    fn count(&self) -> usize {
        self.0.as_ref().map_or(0, |binding| binding.count)
    }

    fn bind(&mut self, prefix: &str, namespace: &str) {
        let outer = self.clone();
        *self = Scope(Some(Arc::new(Binding {
            prefix: prefix.to_owned(),
            namespace: namespace.into(),
            count: outer.count() + 1,
            outer,
        })));
    }

    fn lookup(&self, prefix: &str) -> Option<Arc<str>> {
        let mut scope = self;
        while let Some(binding) = &scope.0 {
            if binding.prefix == prefix {
                return Some(Arc::clone(&binding.namespace));
            }
            scope = &binding.outer;
        }
        None
    }

    /// Reads a qualified name in the content or in an attribute value.
    pub(crate) fn name(&self, text: &str) -> Option<Name> {
        let (prefix, local) = split_name(text.trim_matches(SPACE))?;
        let namespace = match self.lookup(prefix) {
            Some(namespace) => namespace,
            None if prefix.is_empty() => "".into(),
            None => return None,
        };
        Some(Name::new(prefix, namespace, local))
    }
}

/// An element with all of its content.
pub(crate) struct Element {
    pub(crate) namespace: Option<Arc<str>>,
    pub(crate) local: String,
    pub(crate) attributes: Vec<(Option<Arc<str>>, String, String)>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) scope: Scope,
}

pub(crate) enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    fn new(tag: Tag<'_>) -> Self {
        Element {
            namespace: tag.namespace,
            local: tag.local.to_owned(),
            attributes: tag
                .attributes
                .into_iter()
                .map(|item| {
                    (
                        item.namespace,
                        item.local.to_owned(),
                        item.value.into_owned(),
                    )
                })
                .collect(),
            nodes: Vec::new(),
            scope: tag.scope,
        }
    }

    pub(crate) fn is(&self, namespace: &str, local: &str) -> bool {
        self.local == local && self.namespace.as_deref() == Some(namespace)
    }

    pub(crate) fn attribute(&self, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(namespace, name, _)| namespace.is_none() && name == local)
            .map(|(_, _, value)| value.as_str())
    }

    pub(crate) fn children(&self) -> impl Iterator<Item = &Element> {
        self.nodes.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    pub(crate) fn text(&self) -> String {
        self.nodes
            .iter()
            .map(|node| match node {
                Node::Text(text) => text.as_str(),
                Node::Element(_) => "",
            })
            .collect::<String>()
            .trim_matches(SPACE)
            .to_owned()
    }
}

struct Open<'a> {
    name: &'a str,
    scope: Scope,
}

pub(crate) struct Reader<'a> {
    document: &'a str,
    source: &'a str,
    position: usize,
    open: Vec<Open<'a>>,
    is_empty_element: bool,
    has_root: bool,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(document: &Document<'a>) -> Result<Self, Error> {
        let reader = Reader {
            document: document.name(),
            source: document.text()?,
            position: 0,
            open: Vec::new(),
            is_empty_element: false,
            has_root: false,
        };
        match reader.source.find(|ch| !xml_char(ch)) {
            Some(offset) => {
                Err(reader.error_at(offset, ErrorKind::Malformed("a control character")))
            }
            None => Ok(reader),
        }
    }

    /// Makes an error at the current position.
    pub(crate) fn error(&self, kind: ErrorKind) -> Error {
        self.error_at(self.position, kind)
    }

    fn error_at(&self, offset: usize, kind: ErrorKind) -> Error {
        let before = self.source.as_bytes().iter().take(offset);
        Error {
            document: self.document.to_owned(),
            line: Some(before.filter(|byte| **byte == b'\n').count() + 1),
            kind,
        }
    }

    fn malformed<T>(&self, problem: &'static str) -> Result<T, Error> {
        Err(self.error(ErrorKind::Malformed(problem)))
    }

    fn rest(&self) -> &'a str {
        &self.source[self.position..]
    }

    pub(crate) fn next(&mut self) -> Result<Event<'a>, Error> {
        if self.is_empty_element {
            self.is_empty_element = false;
            self.open.pop();
            return Ok(Event::End);
        }
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                return match (self.open.is_empty(), self.has_root) {
                    (true, true) => Ok(Event::Eof),
                    (true, false) => self.malformed("no element"),
                    (false, _) => self.malformed("an element is not closed"),
                };
            }
            if !rest.starts_with('<') {
                let raw = &rest[..rest.find('<').unwrap_or(rest.len())];
                if self.open.is_empty() && !raw.trim_matches(SPACE).is_empty() {
                    return self.malformed("text outside the root element");
                }
                if raw.contains("]]>") {
                    return self.malformed("a CDATA end marker occurs in text");
                }
                let text = self.decode(raw, false)?;
                self.position += raw.len();
                return Ok(Event::Text(text));
            }
            if let Some(comment) = rest.strip_prefix("<!--") {
                let body = self.skip(comment, 4, "-->", "a comment is not closed")?;
                if body.contains("--") || body.ends_with('-') {
                    return self.malformed("a comment contains an invalid hyphen sequence");
                }
            } else if let Some(data) = rest.strip_prefix("<![CDATA[") {
                if self.open.is_empty() {
                    return self.malformed("text outside the root element");
                }
                let text = self.skip(data, 9, "]]>", "a CDATA section is not closed")?;
                return Ok(Event::Text(Cow::Borrowed(text)));
            } else if let Some(instruction) = rest.strip_prefix("<?") {
                self.skip(
                    instruction,
                    2,
                    "?>",
                    "a processing instruction is not closed",
                )?;
            } else if let Some(declaration) = rest.strip_prefix("<!") {
                self.skip_plain_doctype(declaration)?;
            } else if let Some(end) = rest.strip_prefix("</") {
                return self.end_tag(end);
            } else {
                return self.start_tag(&rest[1..]).map(Event::Start);
            }
        }
    }

    fn skip(
        &mut self,
        content: &'a str,
        opening: usize,
        close: &str,
        problem: &'static str,
    ) -> Result<&'a str, Error> {
        let Some(length) = content.find(close) else {
            return self.malformed(problem);
        };
        self.position += opening + length + close.len();
        Ok(&content[..length])
    }

    fn skip_plain_doctype(&mut self, declaration: &'a str) -> Result<(), Error> {
        let is_plain = declaration.split_once('>').is_some_and(|(content, _)| {
            let mut words = content.split_ascii_whitespace();
            words
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("doctype"))
                && words
                    .next()
                    .is_some_and(|word| word.eq_ignore_ascii_case("html"))
                && words.next().is_none()
        });
        if !is_plain || self.has_root {
            return Err(self.error(ErrorKind::DocumentType));
        }
        self.skip(declaration, 2, ">", "a declaration is not closed")?;
        Ok(())
    }

    fn end_tag(&mut self, rest: &'a str) -> Result<Event<'a>, Error> {
        let Some(length) = rest.find('>') else {
            return self.malformed("a tag is not closed");
        };
        let name = rest[..length].trim_end_matches(SPACE);
        if self.open.last().is_none_or(|open| open.name != name) {
            return self.malformed("an end tag does not match its start tag");
        }
        self.open.pop();
        self.position += 2 + length + 1;
        Ok(Event::End)
    }

    fn start_tag(&mut self, rest: &'a str) -> Result<Tag<'a>, Error> {
        if self.open.is_empty() && self.has_root {
            return self.malformed("a second root element");
        }
        if self.open.len() == MAX_DEPTH {
            return Err(self.error(ErrorKind::Limit("512 nested elements")));
        }
        let name = &rest[..name_length(rest)];
        let Some((prefix, local)) = split_name(name) else {
            return self.malformed("a tag has no valid name");
        };
        let mut scope = self
            .open
            .last()
            .map_or_else(Scope::default, |open| open.scope.clone());
        let mut raw = Vec::new();
        let mut bindings = Vec::new();
        let mut cursor = &rest[name.len()..];
        loop {
            let trimmed = cursor.trim_start_matches(SPACE);
            if let Some(after) = trimmed.strip_prefix("/>") {
                self.is_empty_element = true;
                cursor = after;
                break;
            }
            if let Some(after) = trimmed.strip_prefix('>') {
                cursor = after;
                break;
            }
            if trimmed.len() == cursor.len() {
                return self.malformed("a tag is not closed");
            }
            if raw.len() + bindings.len() == MAX_ATTRIBUTES {
                return Err(self.error(ErrorKind::Limit("256 attributes on one element")));
            }
            let key = &trimmed[..name_length(trimmed)];
            let Some(name) = split_name(key) else {
                return self.malformed("an attribute has no valid name");
            };
            let after = trimmed[key.len()..].trim_start_matches(SPACE);
            let Some((value, after)) = after
                .strip_prefix('=')
                .and_then(|after| quoted(after.trim_start_matches(SPACE)))
            else {
                return self.malformed("an attribute has no quoted value");
            };
            let value = self.decode(value, true)?;
            let binding = match name {
                ("xmlns", prefix) => Some(prefix),
                ("", "xmlns") => Some(""),
                _ => None,
            };
            if let Some(prefix) = binding {
                if bindings.contains(&prefix) {
                    return self.malformed("a namespace declaration occurs twice");
                }
                bindings.push(prefix);
                self.bind(&mut scope, prefix, &value)?;
            } else {
                raw.push((name, value));
            }
            cursor = after;
        }
        let attributes = raw
            .into_iter()
            .map(|((prefix, local), value)| {
                let namespace = match prefix {
                    "" => None,
                    prefix => Some(self.namespace(&scope, prefix)?),
                };
                Ok(Attribute {
                    namespace,
                    local,
                    value,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        for (index, item) in attributes.iter().enumerate() {
            if attributes[..index]
                .iter()
                .any(|other| other.local == item.local && other.namespace == item.namespace)
            {
                return self.malformed("an attribute occurs two times");
            }
        }
        let namespace = match prefix {
            "" => scope.lookup("").filter(|namespace| !namespace.is_empty()),
            prefix => Some(self.namespace(&scope, prefix)?),
        };
        self.position = self.source.len() - cursor.len();
        self.has_root = true;
        self.open.push(Open {
            name,
            scope: scope.clone(),
        });
        Ok(Tag {
            namespace,
            local,
            attributes,
            scope,
        })
    }

    fn bind(&self, scope: &mut Scope, prefix: &str, namespace: &str) -> Result<(), Error> {
        if (prefix == "xml") != (namespace == XML_NAMESPACE)
            || prefix == "xmlns"
            || namespace == "http://www.w3.org/2000/xmlns/"
            || (namespace.is_empty() && !prefix.is_empty())
        {
            return self.malformed("a namespace prefix has no valid binding");
        }
        if scope.count() == MAX_BINDINGS {
            return Err(self.error(ErrorKind::Limit("512 namespace bindings")));
        }
        scope.bind(prefix, namespace);
        Ok(())
    }

    fn namespace(&self, scope: &Scope, prefix: &str) -> Result<Arc<str>, Error> {
        if prefix == "xml" {
            return Ok(XML_NAMESPACE.into());
        }
        match scope.lookup(prefix) {
            Some(namespace) => Ok(namespace),
            None => self.malformed("a namespace prefix is not bound"),
        }
    }

    /// Reads the content of the element that `tag` opened, up to its end tag.
    pub(crate) fn subtree(&mut self, tag: Tag<'a>) -> Result<Element, Error> {
        let mut outer = Vec::new();
        let mut current = Element::new(tag);
        for _ in 0..MAX_SUBTREE_NODES {
            match self.next()? {
                Event::Start(tag) => outer.push(std::mem::replace(&mut current, Element::new(tag))),
                Event::Text(text) => current.nodes.push(Node::Text(text.into_owned())),
                Event::End => match outer.pop() {
                    Some(mut parent) => {
                        std::mem::swap(&mut parent, &mut current);
                        current.nodes.push(Node::Element(parent));
                    }
                    None => return Ok(current),
                },
                Event::Eof => return self.malformed("an element is not closed"),
            }
        }
        Err(self.error(ErrorKind::Limit("4096 parts in one context or unit")))
    }

    fn decode(&self, raw: &'a str, is_attribute: bool) -> Result<Cow<'a, str>, Error> {
        let is_special = |c: char| match c {
            '&' | '\r' => true,
            '\n' | '\t' | '<' => is_attribute,
            _ => false,
        };
        if !raw.contains(is_special) {
            return Ok(Cow::Borrowed(raw));
        }
        let mut text = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(offset) = rest.find(is_special) {
            text.push_str(&rest[..offset]);
            let special = &rest[offset..];
            let length = if special.starts_with('&') {
                let (c, length) = self.reference(special)?;
                text.push(c);
                length
            } else if special.starts_with('<') {
                return self.malformed("an attribute value holds <");
            } else {
                text.push(if is_attribute { ' ' } else { '\n' });
                if special.starts_with("\r\n") { 2 } else { 1 }
            };
            rest = &special[length..];
        }
        text.push_str(rest);
        Ok(Cow::Owned(text))
    }

    /// Reads a reference that starts with `&`. Gives its character and length.
    fn reference(&self, text: &str) -> Result<(char, usize), Error> {
        let is_end = |c: char| !(c.is_ascii_alphanumeric() || c == '#');
        let name = text[1..].split(is_end).next().unwrap_or_default();
        if !text[1 + name.len()..].starts_with(';') {
            return self.malformed("& does not start a reference");
        }
        let c = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => match name.strip_prefix('#') {
                Some(number) => match character(number) {
                    Some(c) => c,
                    None => return self.malformed("a character reference is not valid"),
                },
                None => return Err(self.error(ErrorKind::UndefinedEntity(name.to_owned()))),
            },
        };
        Ok((c, name.len() + 2))
    }
}

fn character(number: &str) -> Option<char> {
    let (digits, radix) = match number.strip_prefix('x') {
        Some(digits) => (digits, 16),
        None => (number, 10),
    };
    if digits.contains('#') {
        return None;
    }
    char::from_u32(u32::from_str_radix(digits, radix).ok()?).filter(|c| xml_char(*c))
}

fn xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

fn quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    text[1..].split_once(quote)
}

fn name_length(text: &str) -> usize {
    text.find(|c: char| SPACE.contains(&c) || matches!(c, '/' | '>' | '=' | '<' | '"' | '\''))
        .unwrap_or(text.len())
}

/// Splits a qualified name into its prefix and its local part.
fn split_name(name: &str) -> Option<(&str, &str)> {
    let (prefix, local) = match name.split_once(':') {
        Some((prefix, local)) => (is_part(prefix).then_some(prefix)?, local),
        None => ("", name),
    };
    is_part(local).then_some((prefix, local))
}

fn is_part(name: &str) -> bool {
    let is_start = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
    name.starts_with(is_start)
        && !name.contains(|c: char| {
            c.is_ascii() && !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.')
        })
}
