use std::borrow::Cow;
use std::collections::HashSet;

use crate::entities::entity;
use crate::error::{MAX_DEPTH, Problem, SourceError, fail};

#[derive(Debug)]
pub(crate) struct Element<'a> {
    qualified_name: &'a str,
    pub(crate) name: &'a str,
    pub(crate) offset: usize,
    attributes: Vec<(&'a str, Cow<'a, str>)>,
    content: Vec<Content<'a>>,
}

#[derive(Debug)]
enum Content<'a> {
    Element(Element<'a>),
    Text(Cow<'a, str>),
}

impl<'a> Element<'a> {
    pub(crate) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_ref())
    }

    pub(crate) fn property_value(&self) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| local_name(key) == "val")
            .map(|(_, value)| value.as_ref())
    }

    pub(crate) fn elements(&self) -> impl Iterator<Item = &Element<'a>> {
        self.content.iter().filter_map(|item| match item {
            Content::Element(element) => Some(element),
            Content::Text(_) => None,
        })
    }

    pub(crate) fn child(&self, name: &str) -> Option<&Element<'a>> {
        self.elements().find(|element| element.name == name)
    }

    pub(crate) fn has_text(&self) -> bool {
        self.content
            .iter()
            .any(|part| matches!(part, Content::Text(text) if !text.trim().is_empty()))
    }

    pub(crate) fn text(&self) -> String {
        let mut text = String::new();
        self.push_text(&mut text);
        text
    }

    fn push_text(&self, text: &mut String) {
        for item in &self.content {
            match item {
                Content::Element(element) => element.push_text(text),
                Content::Text(part) => text.push_str(part),
            }
        }
    }
}

pub(crate) fn parse(source: &str) -> Result<Element<'_>, SourceError> {
    if let Some(offset) = source.find(|ch| !xml_char(ch)) {
        return fail(offset, Problem::Expected("an XML character"));
    }
    let mut reader = Reader { source, offset: 0 };
    reader.take("\u{feff}");
    let mut open: Vec<Element<'_>> = Vec::new();
    let mut root = None;
    while reader.offset < source.len() {
        let start = reader.offset;
        let closed = if reader.take("<!--") {
            let comment = reader.until("-->")?;
            if comment.contains("--") || comment.ends_with('-') {
                return fail(start, Problem::Expected("a valid XML comment"));
            }
            None
        } else if reader.take("<![CDATA[") {
            let text = reader.until("]]>")?;
            let Some(parent) = open.last_mut() else {
                return fail(start, Problem::Expected("an element"));
            };
            parent.content.push(Content::Text(Cow::Borrowed(text)));
            None
        } else if reader.take("<?") {
            reader.until("?>")?;
            None
        } else if reader.take("<!") {
            return fail(start, Problem::Doctype);
        } else if reader.take("</") {
            let name = reader.name()?;
            reader.skip_space();
            reader.require(">", "`>`")?;
            let Some(element) = open.pop() else {
                return fail(start, Problem::Expected("a start tag"));
            };
            if element.qualified_name != name {
                return fail(
                    start,
                    Problem::MismatchedTag {
                        open: element.qualified_name.to_owned(),
                        close: name.to_owned(),
                    },
                );
            }
            Some(element)
        } else if reader.take("<") {
            if root.is_some() {
                return fail(start, Problem::Expected("the end of the source"));
            }
            if open.len() >= MAX_DEPTH {
                return fail(start, Problem::TooDeep);
            }
            let (element, empty) = reader.start_tag(start)?;
            if empty {
                Some(element)
            } else {
                open.push(element);
                None
            }
        } else {
            let raw = reader.take_while(|ch| ch != '<');
            if let Some(index) = raw.find("]]>") {
                return fail(start + index, Problem::Expected("escaped text"));
            }
            let text = decode(raw, start)?;
            match open.last_mut() {
                Some(parent) => parent.content.push(Content::Text(text)),
                None if raw.chars().all(|ch| matches!(ch, ' ' | '\n' | '\t' | '\r')) => {}
                None => return fail(start, Problem::Expected("an element")),
            }
            None
        };
        if let Some(element) = closed {
            match open.last_mut() {
                Some(parent) => parent.content.push(Content::Element(element)),
                None => root = Some(element),
            }
        }
    }
    match root {
        Some(root) => Ok(root),
        None => fail(source.len(), Problem::UnexpectedEnd),
    }
}

pub(crate) fn xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

fn local_name(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

struct Reader<'a> {
    source: &'a str,
    offset: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        self.source.get(self.offset..).unwrap_or_default()
    }

    fn take(&mut self, prefix: &str) -> bool {
        let found = self.rest().starts_with(prefix);
        if found {
            self.offset += prefix.len();
        }
        found
    }

    fn require(&mut self, token: &str, item: &'static str) -> Result<(), SourceError> {
        if self.take(token) {
            Ok(())
        } else if self.rest().is_empty() {
            fail(self.offset, Problem::UnexpectedEnd)
        } else {
            fail(self.offset, Problem::Expected(item))
        }
    }

    fn until(&mut self, end: &str) -> Result<&'a str, SourceError> {
        let Some((text, _)) = self.rest().split_once(end) else {
            return fail(self.source.len(), Problem::UnexpectedEnd);
        };
        self.offset += text.len() + end.len();
        Ok(text)
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|ch| !accept(ch)).unwrap_or(rest.len());
        self.offset += end;
        rest.get(..end).unwrap_or_default()
    }

    fn skip_space(&mut self) {
        self.take_while(|ch| ch.is_ascii_whitespace());
    }

    fn name(&mut self) -> Result<&'a str, SourceError> {
        let offset = self.offset;
        let name =
            self.take_while(|ch| ch.is_alphanumeric() || matches!(ch, ':' | '-' | '_' | '.'));
        let valid_start = |part: &str| part.starts_with(|ch: char| ch.is_alphabetic() || ch == '_');
        if !name.split(':').all(valid_start) || local_name(name).contains(':') {
            return fail(offset, Problem::Expected("a name"));
        }
        Ok(name)
    }

    fn start_tag(&mut self, offset: usize) -> Result<(Element<'a>, bool), SourceError> {
        let qualified_name = self.name()?;
        let mut seen = HashSet::new();
        let mut element = Element {
            qualified_name,
            name: local_name(qualified_name),
            offset,
            attributes: Vec::new(),
            content: Vec::new(),
        };
        loop {
            let before_space = self.offset;
            self.skip_space();
            if self.take("/>") {
                return Ok((element, true));
            }
            if self.take(">") {
                return Ok((element, false));
            }
            if self.rest().is_empty() {
                return fail(self.offset, Problem::UnexpectedEnd);
            }
            if self.offset == before_space {
                return fail(
                    self.offset,
                    Problem::Expected("a space before an attribute"),
                );
            }
            let name = self.name()?;
            if !seen.insert(name) {
                return fail(before_space, Problem::Expected("a unique attribute name"));
            }
            self.skip_space();
            self.require("=", "`=`")?;
            self.skip_space();
            let quote = if self.take("\"") {
                "\""
            } else if self.take("'") {
                "'"
            } else {
                return fail(self.offset, Problem::Expected("a quotation mark"));
            };
            let start = self.offset;
            let raw = self.until(quote)?;
            if let Some(index) = raw.find('<') {
                return fail(
                    start + index,
                    Problem::Expected("an escaped less-than sign"),
                );
            }
            let value = decode(raw, start)?;
            if !name.starts_with("xmlns:") {
                element.attributes.push((name, value));
            }
        }
    }
}

fn decode(text: &str, offset: usize) -> Result<Cow<'_, str>, SourceError> {
    if !text.contains('&') {
        return Ok(Cow::Borrowed(text));
    }
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        decoded.push_str(before);
        let at = offset + text.len() - after.len() - 1;
        let Some((name, tail)) = after.split_once(';') else {
            return fail(at, Problem::Expected("`;` after a reference"));
        };
        let Some(ch) = reference(name) else {
            return fail(at, Problem::UnknownEntity(name.chars().take(32).collect()));
        };
        decoded.push(ch);
        rest = tail;
    }
    decoded.push_str(rest);
    Ok(Cow::Owned(decoded))
}

fn reference(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        if number.contains('+') {
            return None;
        }
        let code = match number.strip_prefix('x') {
            Some(digits) => u32::from_str_radix(digits, 16),
            None => number.parse(),
        };
        return code
            .ok()
            .and_then(char::from_u32)
            .filter(|ch| xml_char(*ch));
    }
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => entity(name),
    }
}
