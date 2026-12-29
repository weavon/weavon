//! A reader of XML from files that a person did not write for Weavon.
//!
//! The reader has no entities of its own and no document type, so a small file
//! cannot become a large text. It limits the depth of the elements.

use std::borrow::Cow;
use std::error::Error;
use std::fmt;

use crate::xml_write::is_xml_char;

const XML_NAME: &str = "xml";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XML_SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// The largest depth of elements.
const MAX_DEPTH: usize = 256;
/// The largest number of attributes of an element.
const MAX_ATTRIBUTES: usize = 256;

/// A text that is not the XML that the reader accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    message: &'static str,
    offset: usize,
}

impl XmlError {
    pub(crate) const fn at_start(message: &'static str) -> Self {
        Self { message, offset: 0 }
    }

    /// The place in the text, in bytes.
    pub fn offset(&self) -> usize {
        self.offset
    }
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl Error for XmlError {}

/// A namespace that this crate reads. The Transitional and the Strict form of a
/// file have different names for each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ns {
    None,
    Word,
    Relationships,
    Drawing,
    WordDrawing,
    Picture,
    Math,
    Compatibility,
    Other,
}

impl Ns {
    fn of(uri: &str) -> Self {
        const TRANSITIONAL: &str = "http://schemas.openxmlformats.org/";
        const STRICT: &str = "http://purl.oclc.org/ooxml/";
        let Some(path) = uri
            .strip_prefix(TRANSITIONAL)
            .or_else(|| uri.strip_prefix(STRICT))
        else {
            return if uri.is_empty() {
                Self::None
            } else {
                Self::Other
            };
        };
        match path {
            "wordprocessingml/2006/main" | "wordprocessingml/main" => Self::Word,
            "officeDocument/2006/relationships" | "officeDocument/relationships" => {
                Self::Relationships
            }
            "drawingml/2006/main" | "drawingml/main" => Self::Drawing,
            "drawingml/2006/wordprocessingDrawing" | "drawingml/wordprocessingDrawing" => {
                Self::WordDrawing
            }
            "drawingml/2006/picture" | "drawingml/picture" => Self::Picture,
            "officeDocument/2006/math" | "officeDocument/math" => Self::Math,
            "markup-compatibility/2006" => Self::Compatibility,
            _ => Self::Other,
        }
    }
}

/// A step of the reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event<'a> {
    Start(Element<'a>),
    End,
    Text(Cow<'a, str>),
}

/// The start tag of an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Element<'a> {
    pub(crate) ns: Ns,
    pub(crate) local: &'a str,
    pub(crate) attributes: Vec<Attribute<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attribute<'a> {
    pub(crate) ns: Ns,
    pub(crate) local: &'a str,
    pub(crate) value: Cow<'a, str>,
}

impl Element<'_> {
    pub(crate) fn is(&self, ns: Ns, local: &str) -> bool {
        self.ns == ns && self.local == local
    }

    /// The value of an attribute.
    pub(crate) fn get(&self, ns: Ns, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.ns == ns && attribute.local == local)
            .map(|attribute| attribute.value.as_ref())
    }

    /// The value of an attribute with the prefix `w`.
    pub(crate) fn w(&self, local: &str) -> Option<&str> {
        self.get(Ns::Word, local)
    }
}

/// An element with all that is in it.
#[derive(Debug)]
pub(crate) struct Node<'a> {
    pub(crate) element: Element<'a>,
    pub(crate) children: Vec<Self>,
    pub(crate) text: String,
}

impl<'a> Node<'a> {
    /// The first child of WordprocessingML with a name.
    pub(crate) fn child(&self, local: &str) -> Option<&Self> {
        self.child_in(Ns::Word, local)
    }

    pub(crate) fn child_in(&self, ns: Ns, local: &str) -> Option<&Self> {
        self.children.iter().find(|node| node.element.is(ns, local))
    }

    /// The attribute `w:val` of a child.
    pub(crate) fn value(&self, local: &str) -> Option<&str> {
        self.child(local)?.element.w("val")
    }

    /// The first element at any depth that has a name.
    pub(crate) fn find(&self, ns: Ns, local: &str) -> Option<&Self> {
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.element.is(ns, local) {
                return Some(node);
            }
            stack.extend(node.children.iter().rev());
        }
        None
    }

    pub(crate) fn w(&self, local: &str) -> Option<&str> {
        self.element.w(local)
    }
}

/// Reads XML from the start to the end.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    text: &'a str,
    at: usize,
    open: Vec<&'a str>,
    /// Each prefix with its namespace and the depth of its element.
    scopes: Vec<(usize, &'a str, Cow<'a, str>)>,
    /// The last tag was empty, so its end comes next.
    ends: bool,
    /// The text is a part of a document, so it can have more than one root.
    is_fragment: bool,
    has_root: bool,
}

impl<'a> Reader<'a> {
    /// Reads a document.
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text: text.strip_prefix('\u{FEFF}').unwrap_or(text),
            at: 0,
            open: Vec::new(),
            scopes: vec![
                (0, XML_NAME, Cow::Borrowed(XML_NS)),
                (0, "", Cow::Borrowed("")),
            ],
            ends: false,
            is_fragment: false,
            has_root: false,
        }
    }

    pub(crate) fn validate(mut self) -> Result<(), XmlError> {
        while self.next_event()?.is_some() {}
        Ok(())
    }

    /// Reads elements that use the prefixes `w` and `m` of the output.
    pub(crate) fn fragment(text: &'a str) -> Self {
        let mut reader = Self::new(text);
        reader.is_fragment = true;
        reader.scopes.extend([
            (
                0,
                "w",
                Cow::Borrowed("http://schemas.openxmlformats.org/wordprocessingml/2006/main"),
            ),
            (
                0,
                "m",
                Cow::Borrowed("http://schemas.openxmlformats.org/officeDocument/2006/math"),
            ),
        ]);
        reader
    }

    pub(crate) fn error(&self, message: &'static str) -> XmlError {
        XmlError {
            message,
            offset: self.at,
        }
    }

    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or_default()
    }

    /// Goes past `mark` and gives the text before it.
    fn until(&mut self, mark: &str, message: &'static str) -> Result<&'a str, XmlError> {
        let (before, _) = self
            .rest()
            .split_once(mark)
            .ok_or_else(|| self.error(message))?;
        self.at += before.len() + mark.len();
        Ok(before)
    }

    /// The next step, or `None` at the end of the text.
    pub(crate) fn next_event(&mut self) -> Result<Option<Event<'a>>, XmlError> {
        if self.ends {
            self.ends = false;
            self.close();
            return Ok(Some(Event::End));
        }
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                if !self.open.is_empty() || !self.has_root {
                    return Err(self.error("the XML ends too early"));
                }
                return Ok(None);
            }
            if let Some(comment) = rest.strip_prefix("<!--") {
                self.at += rest.len() - comment.len();
                let body = self.until("-->", "a comment has no end")?;
                self.check_text(body)?;
                if body.contains("--") || body.ends_with('-') {
                    return Err(self.error("a comment has two hyphens"));
                }
            } else if rest.starts_with("<![CDATA[") {
                if self.open.is_empty() {
                    return Err(self.error("text is outside of the root element"));
                }
                self.at += "<![CDATA[".len();
                let body = self.until("]]>", "a CDATA section has no end")?;
                self.check_text(body)?;
                return Ok(Some(Event::Text(Cow::Borrowed(body))));
            } else if rest.starts_with("<?") {
                let start = self.at;
                self.at += 2;
                let target = self.name()?;
                let body = self.until("?>", "a processing instruction has no end")?;
                self.check_text(body)?;
                if !body.is_empty() && !body.starts_with(XML_SPACE) {
                    return Err(self.error("a processing instruction needs a space after its name"));
                }
                if target.eq_ignore_ascii_case(XML_NAME)
                    && (target != XML_NAME || start != 0 || self.is_fragment || !declaration(body))
                {
                    return Err(self.error("invalid XML declaration"));
                }
            } else if rest.starts_with("<!") {
                return Err(self.error("a document type is not permitted"));
            } else if rest.starts_with("</") {
                self.at += 2;
                let name = self.until(">", "an end tag has no end")?;
                if self.open.last() != Some(&name.trim_end_matches(XML_SPACE)) {
                    return Err(self.error("an end tag does not match its start tag"));
                }
                self.close();
                return Ok(Some(Event::End));
            } else if rest.starts_with('<') {
                self.at += 1;
                return self.start_tag().map(|element| Some(Event::Start(element)));
            } else {
                let end = rest.find('<').unwrap_or(rest.len());
                let text = rest.get(..end).unwrap_or_default();
                if text.contains("]]>") {
                    return Err(self.error("the text has the end of a CDATA section"));
                }
                let value = self.unescape(text)?;
                self.at += end;
                if !self.open.is_empty() {
                    return Ok(Some(Event::Text(value)));
                }
                if !text.trim_matches(XML_SPACE).is_empty() {
                    return Err(self.error("text is outside of the root element"));
                }
            }
        }
    }

    fn close(&mut self) {
        let depth = self.open.len();
        self.open.pop();
        while self
            .scopes
            .last()
            .is_some_and(|(at, _, _)| *at == depth && depth > 0)
        {
            self.scopes.pop();
        }
    }

    fn check_text(&self, text: &str) -> Result<(), XmlError> {
        if text.chars().all(is_xml_char) {
            Ok(())
        } else {
            Err(self.error("a character is not permitted in XML"))
        }
    }

    fn unescape(&self, text: &'a str) -> Result<Cow<'a, str>, XmlError> {
        self.check_text(text)?;
        if !text.contains('&') {
            return Ok(Cow::Borrowed(text));
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('&') {
            out.push_str(before);
            let (name, tail) = after
                .split_once(';')
                .ok_or_else(|| self.error("a reference has no end"))?;
            out.push(match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => character(name)
                    .ok_or_else(|| self.error("an entity or a character is not permitted"))?,
            });
            rest = tail;
        }
        out.push_str(rest);
        Ok(Cow::Owned(out))
    }

    fn name(&mut self) -> Result<&'a str, XmlError> {
        let rest = self.rest();
        let part = |c: char| {
            name_start(c)
                || matches!(c, '-' | '.' | ':' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
        };
        let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let name = rest.get(..end).unwrap_or_default();
        let (prefix, local) = split(name);
        let starts = |name: &str| name.starts_with(name_start);
        if name.starts_with(':')
            || !starts(local)
            || local.contains(':')
            || !(prefix.is_empty() || starts(prefix))
        {
            return Err(self.error("a name is not permitted in XML"));
        }
        self.at += end;
        Ok(name)
    }

    /// Goes past white space, and tells if there was any.
    fn space(&mut self) -> bool {
        let rest = self.rest();
        let space = rest.trim_start_matches(XML_SPACE);
        self.at += rest.len() - space.len();
        space.len() < rest.len()
    }

    fn start_tag(&mut self) -> Result<Element<'a>, XmlError> {
        if self.open.is_empty() && self.has_root && !self.is_fragment {
            return Err(self.error("the document has two root elements"));
        }
        let name = self.name()?;
        self.has_root = true;
        let mut raw: Vec<(&'a str, Cow<'a, str>)> = Vec::new();
        loop {
            let spaced = self.space();
            let rest = self.rest();
            if rest.starts_with('>') {
                self.at += 1;
                break;
            }
            if rest.starts_with("/>") {
                self.at += 2;
                self.ends = true;
                break;
            }
            if !spaced {
                return Err(self.error("a tag has no space before an attribute"));
            }
            raw.push(self.attribute()?);
            if raw.len() > MAX_ATTRIBUTES {
                return Err(self.error("an element has too many attributes"));
            }
        }
        self.open.push(name);
        if self.open.len() > MAX_DEPTH {
            return Err(self.error("the elements are nested too deep"));
        }
        self.element(name, raw)
    }

    fn attribute(&mut self) -> Result<(&'a str, Cow<'a, str>), XmlError> {
        let name = self.name()?;
        self.space();
        if !self.rest().starts_with('=') {
            return Err(self.error("an attribute has no value"));
        }
        self.at += 1;
        self.space();
        let quote = match self.rest().chars().next() {
            Some('"') => "\"",
            Some('\'') => "'",
            _ => return Err(self.error("the value of an attribute has no quote")),
        };
        self.at += 1;
        let value = self.until(quote, "the value of an attribute has no end")?;
        if value.contains('<') {
            return Err(self.error("the value of an attribute has a tag"));
        }
        Ok((name, self.unescape(value)?))
    }

    /// Finds the namespaces of a start tag.
    fn element(
        &mut self,
        name: &'a str,
        raw: Vec<(&'a str, Cow<'a, str>)>,
    ) -> Result<Element<'a>, XmlError> {
        let depth = self.open.len();
        for (at, (key, value)) in raw.iter().enumerate() {
            if raw.iter().take(at).any(|(other, _)| other == key) {
                return Err(self.error("an element has an attribute two times"));
            }
            let prefix = if *key == "xmlns" {
                Some("")
            } else {
                key.strip_prefix("xmlns:")
            };
            if let Some(prefix) = prefix {
                if (!prefix.is_empty() && value.is_empty())
                    || prefix == "xmlns"
                    || (prefix == XML_NAME) != (value == XML_NS)
                    || value == "http://www.w3.org/2000/xmlns/"
                {
                    return Err(self.error("invalid XML namespace declaration"));
                }
                self.scopes.push((depth, prefix, value.clone()));
            }
        }
        let mut attributes = Vec::with_capacity(raw.len());
        let mut expanded = std::collections::BTreeSet::new();
        for (key, value) in raw {
            let (prefix, local) = split(key);
            if prefix == "xmlns" || key == "xmlns" {
                continue;
            }
            let ns = if prefix.is_empty() {
                Ns::None
            } else {
                let uri = self.namespace(prefix)?;
                if !expanded.insert((uri, local)) {
                    return Err(self.error("two attributes have the same expanded name"));
                }
                Ns::of(uri)
            };
            attributes.push(Attribute { ns, local, value });
        }
        let (prefix, local) = split(name);
        Ok(Element {
            ns: Ns::of(self.namespace(prefix)?),
            local,
            attributes,
        })
    }

    fn namespace(&self, prefix: &str) -> Result<&str, XmlError> {
        self.scopes
            .iter()
            .rev()
            .find(|(_, known, _)| *known == prefix)
            .map(|(_, _, ns)| ns.as_ref())
            .ok_or_else(|| self.error("a prefix has no namespace"))
    }

    /// Reads the rest of an element whose start tag was the last event.
    pub(crate) fn subtree(&mut self, element: Element<'a>) -> Result<Node<'a>, XmlError> {
        let mut path: Vec<Node<'a>> = Vec::new();
        let mut node = node(element);
        loop {
            match self.next_event()? {
                Some(Event::Start(element)) => {
                    path.push(std::mem::replace(&mut node, self::node(element)));
                }
                Some(Event::Text(text)) => node.text.push_str(&text),
                Some(Event::End) => match path.pop() {
                    Some(mut parent) => {
                        parent.children.push(node);
                        node = parent;
                    }
                    None => return Ok(node),
                },
                None => return Err(self.error("the XML ends too early")),
            }
        }
    }

    /// Goes past the rest of an element whose start tag was the last event.
    pub(crate) fn skip(&mut self) -> Result<(), XmlError> {
        let mut depth = 1_usize;
        while depth > 0 {
            match self.next_event()? {
                Some(Event::Start(_)) => depth += 1,
                Some(Event::End) => depth -= 1,
                Some(Event::Text(_)) => {}
                None => return Err(self.error("the XML ends too early")),
            }
        }
        Ok(())
    }
}

/// Reads a document into one node.
pub(crate) fn document(text: &str) -> Result<Node<'_>, XmlError> {
    let mut reader = Reader::new(text);
    let Some(Event::Start(root)) = reader.next_event()? else {
        return Err(reader.error("the XML has no element"));
    };
    let node = reader.subtree(root)?;
    reader.validate()?;
    Ok(node)
}

const fn node(element: Element<'_>) -> Node<'_> {
    Node {
        element,
        children: Vec::new(),
        text: String::new(),
    }
}

/// The prefix and the local name.
fn split(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
}

/// The character of `#38` or `#x26`.
fn character(name: &str) -> Option<char> {
    let number = name.strip_prefix('#')?;
    let (digits, radix) = match number.strip_prefix('x') {
        Some(digits) => (digits, 16),
        None => (number, 10),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    char::from_u32(u32::from_str_radix(digits, radix).ok()?).filter(|c| is_xml_char(*c))
}

fn declaration(mut body: &str) -> bool {
    fn value<'a>(body: &mut &'a str, key: &str) -> Option<&'a str> {
        let tail = body.trim_start_matches(XML_SPACE);
        if tail.len() == body.len() {
            return None;
        }
        let tail = tail.strip_prefix(key)?.trim_start_matches(XML_SPACE);
        let tail = tail.strip_prefix('=')?.trim_start_matches(XML_SPACE);
        let quote = tail.chars().next().filter(|q| matches!(q, '"' | '\''))?;
        let (text, rest) = tail.strip_prefix(quote)?.split_once(quote)?;
        *body = rest;
        Some(text)
    }
    value(&mut body, "version") == Some("1.0")
        && value(&mut body, "encoding").is_none_or(|name| name.eq_ignore_ascii_case("utf-8"))
        && matches!(value(&mut body, "standalone"), None | Some("yes" | "no"))
        && body.trim_matches(XML_SPACE).is_empty()
}

/// XML 1.0, production 4. The caller handles the namespace separator.
fn name_start(c: char) -> bool {
    matches!(c, 'A'..='Z' | '_' | 'a'..='z'
        | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}'
        | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}'
        | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}'
        | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}
