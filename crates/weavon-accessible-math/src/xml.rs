use std::borrow::Cow;

use weavon_base::{
    BudgetError, Fuel,
    xml::{XmlError, XmlEvent, XmlReader},
};

use crate::error::{MAX_DEPTH, Problem, SourceError, fail};
use crate::symbols::entity;

#[derive(Debug)]
pub(crate) struct Element<'a> {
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

pub(crate) fn parse_with<T>(
    source: &str,
    visit: impl FnOnce(&Element<'_>) -> Result<T, SourceError>,
) -> Result<T, SourceError> {
    let expanded = expand_math_entities(source)?;
    let root = parse_expanded(&expanded)?;
    visit(&root)
}

pub(crate) fn xml_char(ch: char) -> bool {
    weavon_base::xml::is_char(ch)
}

fn local_name(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

fn valid_qname(name: &str) -> bool {
    let valid_part = |part: &str| part.starts_with(|ch: char| ch.is_alphabetic() || ch == '_');
    name.split(':').all(valid_part) && !local_name(name).contains(':')
}

fn expand_math_entities(source: &str) -> Result<Cow<'_, str>, SourceError> {
    if !source.contains('&') {
        return Ok(Cow::Borrowed(source));
    }
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let mut copied = 0;
    while i < bytes.len() {
        let rest = &source[i..];
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else {
                break;
            };
            i += end + 3;
        } else if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else {
                break;
            };
            i += end + 3;
        } else if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else {
                break;
            };
            i += end + 2;
        } else if rest.starts_with("<!") {
            return fail(i, Problem::Doctype);
        } else if bytes[i] == b'&' {
            let after = &source[i + 1..];
            let Some((name, _)) = after.split_once(';') else {
                return fail(i, Problem::Expected("`;` after a reference"));
            };
            if name.contains('<') || name.contains('&') {
                return fail(i, Problem::Expected("`;` after a reference"));
            }
            if matches!(name, "lt" | "gt" | "amp" | "quot" | "apos") {
                i += name.len() + 2;
                continue;
            }
            if let Some(number) = name.strip_prefix('#') {
                let valid = !number.contains('+')
                    && match number.strip_prefix('x') {
                        Some(digits) => u32::from_str_radix(digits, 16),
                        None => number.parse(),
                    }
                    .ok()
                    .and_then(char::from_u32)
                    .is_some_and(xml_char);
                if !valid {
                    return fail(i, Problem::UnknownEntity(name.chars().take(32).collect()));
                }
                i += name.len() + 2;
                continue;
            }
            let Some(ch) = entity(name) else {
                return fail(i, Problem::UnknownEntity(name.chars().take(32).collect()));
            };
            out.push_str(&source[copied..i]);
            out.push_str("&#x");
            push_hex_u32(&mut out, u32::from(ch));
            out.push(';');
            i += name.len() + 2;
            copied = i;
        } else if bytes[i] == b'<' {
            i += 1;
        } else {
            let Some(step) = rest.find(['<', '&']) else {
                break;
            };
            i += step;
        }
    }
    if copied == 0 {
        return Ok(Cow::Borrowed(source));
    }
    out.push_str(&source[copied..]);
    Ok(Cow::Owned(out))
}

fn push_hex_u32(out: &mut String, value: u32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0u8; 8];
    let mut v = value;
    let mut len = 0;
    loop {
        buf[len] = HEX[(v & 0xf) as usize];
        len += 1;
        v >>= 4;
        if v == 0 {
            break;
        }
    }
    for &b in buf[..len].iter().rev() {
        out.push(char::from(b));
    }
}

fn map_xml_error(err: XmlError, open_name: Option<&str>) -> SourceError {
    let problem = match err {
        XmlError::Budget(BudgetError::DepthExceeded) => Problem::TooDeep,
        XmlError::ForbiddenDeclaration => Problem::Doctype,
        XmlError::UnclosedTag | XmlError::MissingRoot => Problem::UnexpectedEnd,
        XmlError::MismatchedTag => Problem::MismatchedTag {
            open: open_name.unwrap_or_default().to_owned(),
            close: String::new(),
        },
        _ => Problem::Expected("valid XML"),
    };
    SourceError { offset: 0, problem }
}

fn parse_expanded(source: &str) -> Result<Element<'_>, SourceError> {
    let byte_budget = source.len().saturating_mul(16).max(65_536);
    let step_budget = source.len().saturating_mul(32).max(65_536);
    let mut fuel = Fuel::new(byte_budget, step_budget, MAX_DEPTH);
    let mut reader = XmlReader::new(source, &mut fuel);
    let mut open: Vec<(&str, Element<'_>)> = Vec::new();
    let mut root = None;

    while let Some(event) = reader
        .read_event()
        .map_err(|err| map_xml_error(err, open.last().map(|(q, _)| *q)))?
    {
        match event {
            XmlEvent::Start {
                name,
                attributes,
                empty,
            } => {
                if !valid_qname(name) {
                    return fail(0, Problem::Expected("a name"));
                }
                let mut attrs = Vec::with_capacity(attributes.len());
                for attr in attributes {
                    if !valid_qname(attr.name) {
                        return fail(0, Problem::Expected("a name"));
                    }
                    if !attr.name.starts_with("xmlns:") {
                        attrs.push((attr.name, attr.value));
                    }
                }
                let element = Element {
                    name: local_name(name),
                    offset: 0,
                    attributes: attrs,
                    content: Vec::new(),
                };
                if empty {
                    match open.last_mut() {
                        Some((_, parent)) => parent.content.push(Content::Element(element)),
                        None => root = Some(element),
                    }
                } else {
                    open.push((name, element));
                }
            }
            XmlEvent::End(_) => {
                let Some((_, element)) = open.pop() else {
                    return fail(0, Problem::Expected("a start tag"));
                };
                match open.last_mut() {
                    Some((_, parent)) => parent.content.push(Content::Element(element)),
                    None => root = Some(element),
                }
            }
            XmlEvent::Text(text) | XmlEvent::Cdata(text) => {
                if let Some((_, parent)) = open.last_mut() {
                    parent.content.push(Content::Text(text));
                }
            }
            XmlEvent::Declaration { .. }
            | XmlEvent::Comment(_)
            | XmlEvent::ProcessingInstruction { .. } => {}
        }
    }

    match root {
        Some(root) => Ok(root),
        None => fail(source.len(), Problem::UnexpectedEnd),
    }
}
