use crate::gather::Put as _;
use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use weavon_core::shared::xml_scan::{
    AttributeNames, Attributes, Kind, Scanner, end_name, is_name, is_space, is_valid_xml_char,
    predefined_or_char_reference, split_name,
};

use crate::error::{Fault, Result};
use crate::limits::{CosLimits, Limit};
use crate::map::CosMap;

pub(super) const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
pub(super) const XML: &str = "http://www.w3.org/XML/1998/namespace";
pub(super) const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

#[derive(Debug, Clone)]
pub(super) struct QName {
    pub(super) namespace: Rc<str>,
    pub(super) prefix: String,
    pub(super) local: String,
}

impl QName {
    pub(super) fn is(&self, namespace: &str, local: &str) -> bool {
        *self.namespace == *namespace && self.local == local
    }

    pub(super) fn key(&self) -> (&str, &str) {
        (&self.namespace, &self.local)
    }
}

/// Each range is the place of the markup in the decoded text.
pub(super) enum Event<'e> {
    Open(&'e QName, Vec<Attribute>, Range<usize>),
    Text(&'e str, Range<usize>),
    Comment(&'e str, Range<usize>),
    /// A processing instruction or the XML declaration.
    Instruction(&'e str, Range<usize>),
    Close(Range<usize>),
}

pub(super) struct Attribute {
    pub(super) name: QName,
    pub(super) value: String,
    pub(super) place: Range<usize>,
    raw_value_len: usize,
}

impl Attribute {
    pub(super) fn value_place(&self) -> Range<usize> {
        let end = self.place.end - 1;
        end - self.raw_value_len..end
    }
}

fn bad(reason: &'static str) -> Fault {
    Fault::malformed(0, reason)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Cow<'_, str>> {
    let wide = |unit: fn([u8; 2]) -> u16| {
        let (pairs, rest) = bytes[2..].as_chunks();
        if !rest.is_empty() {
            return Err(bad(cold!("not UTF-16 text")));
        }
        let units = pairs.iter().map(|&pair| unit(pair));
        char::decode_utf16(units)
            .collect::<std::result::Result<String, _>>()
            .map(Cow::Owned)
            .map_err(|_| bad(cold!("not UTF-16 text")))
    };
    if bytes.starts_with(b"\xFE\xFF") {
        return wide(u16::from_be_bytes);
    }
    if bytes.starts_with(b"\xFF\xFE") {
        return wide(u16::from_le_bytes);
    }
    std::str::from_utf8(bytes)
        .map(Cow::Borrowed)
        .map_err(|_| bad(cold!("not UTF-8 text")))
}

struct Namespaces {
    bindings: CosMap<String, Vec<Rc<str>>>,
}

impl Namespaces {
    fn new() -> Self {
        let mut bindings = CosMap::new();
        bindings.insert("xml".to_owned(), vec![XML.into()]);
        Namespaces { bindings }
    }

    fn qname(&self, name: &str, is_attribute: bool) -> Result<QName> {
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        if !is_name(name) || local.is_empty() || local.contains(':') {
            return Err(bad(cold!("a name is not a qualified name")));
        }
        let namespace = match prefix {
            "" if is_attribute => "".into(),
            _ => match self.bindings.get(prefix).and_then(|uris| uris.last()) {
                Some(uri) => Rc::clone(uri),
                None if prefix.is_empty() => "".into(),
                None => return Err(bad(cold!("a prefix has no namespace"))),
            },
        };
        Ok(QName {
            namespace,
            prefix: prefix.to_owned(),
            local: local.to_owned(),
        })
    }
}

struct Element<'t> {
    tag: &'t str,
    prefixes: Vec<&'t str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Grammar {
    Document,
    /// An XMP packet (ISO 16684-1, 7).
    Packet,
}

pub(super) fn read(
    text: &str,
    grammar: Grammar,
    limits: &CosLimits,
    visit: &mut dyn FnMut(Event<'_>),
) -> Result<()> {
    let text = text.trim_end_matches('\0');
    let slice = |range: Range<usize>| text.get(range).unwrap_or_default();
    let mut scanner = Scanner::new(text.as_bytes());
    let mut namespaces = Namespaces::new();
    let mut open: Vec<Element<'_>> = Vec::new();
    let mut has_root = false;
    let mut entries = 0usize;
    loop {
        entries += 1;
        if entries > limits.max_entries {
            return Err(Fault::limit(Limit::Entries));
        }
        limits.check()?;
        let start = scanner.position();
        let token = scanner.read().map_err(|error| bad(error.message()))?;
        let place = start..scanner.position();
        let at = token.body.start;
        let body = slice(token.body);
        match token.kind {
            Kind::Start | Kind::Empty => {
                if open.is_empty() && has_root {
                    return Err(bad(cold!("the document has two root elements")));
                }
                if open.len() >= limits.max_depth {
                    return Err(Fault::limit(Limit::Depth));
                }
                has_root = true;
                let element = open_element(body, at, place.clone(), &mut namespaces, visit)?;
                open.put(element);
                if token.kind == Kind::Empty {
                    close_element(&mut open, place, &mut namespaces, visit);
                }
            }
            Kind::End => {
                if open.last().map(|element| element.tag) != Some(end_name(body)) {
                    return Err(bad(cold!("an end tag does not match its start tag")));
                }
                close_element(&mut open, place, &mut namespaces, visit);
            }
            Kind::Text if open.is_empty() => {
                let body = body.trim_start_matches('\u{FEFF}');
                if !body.bytes().all(is_space) {
                    return Err(bad(cold!("text occurs outside the root element")));
                }
            }
            Kind::CData | Kind::Doctype if grammar == Grammar::Packet => {
                return Err(bad(cold!(
                    "XMP does not permit character data sections and document types"
                )));
            }
            Kind::Text | Kind::CData => {
                if !body.chars().all(is_valid_xml_char) || body.contains('&') {
                    return Err(bad(cold!("text has a character that XML does not permit")));
                }
                visit(Event::Text(body, place));
            }
            Kind::Reference => {
                let ch = reference(body)?;
                visit(Event::Text(ch.encode_utf8(&mut [0; 4]), place));
            }
            Kind::Comment => visit(Event::Comment(body, place)),
            Kind::Pi | Kind::Declaration => visit(Event::Instruction(body, place)),
            Kind::Doctype => {}
            Kind::Eof => break,
        }
    }
    if !open.is_empty() || !has_root {
        return Err(bad(cold!("the root element is missing or does not end")));
    }
    Ok(())
}

fn reference(name: &str) -> Result<char> {
    predefined_or_char_reference(name)
        .and_then(std::result::Result::ok)
        .ok_or_else(|| bad(cold!("a reference has no value")))
}

fn attribute_value(raw: &str) -> Result<String> {
    if raw.contains('<') || !raw.chars().all(is_valid_xml_char) {
        return Err(bad(cold!(
            "an attribute has a character that XML does not permit"
        )));
    }
    let mut parts = raw.split('&');
    let mut value = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (name, rest) = part
            .split_once(';')
            .ok_or_else(|| bad(cold!("a reference has no value")))?;
        value.push(reference(name)?);
        value.push_str(rest);
    }
    Ok(value)
}

fn open_element<'t>(
    body: &'t str,
    at: usize,
    place: Range<usize>,
    namespaces: &mut Namespaces,
    visit: &mut dyn FnMut(Event<'_>),
) -> Result<Element<'t>> {
    let tag = split_name(body).0;
    let mut reader = Attributes::new(body, tag.len());
    let mut names = AttributeNames::new(body);
    let mut attributes = Vec::new();
    let mut prefixes = Vec::new();
    while let Some(attribute) = reader
        .read()
        .map_err(|_| bad(cold!("a tag has an attribute that is not valid")))?
    {
        if names.insert(&attribute).is_some() {
            return Err(bad(cold!("a tag has the same attribute two times")));
        }
        let value = attribute_value(attribute.value)?;
        let start = at + attribute.at;
        let quote = body
            .get(attribute.at..)
            .and_then(|text| text.find(['"', '\'']));
        let raw_value_len = attribute.value.len();
        let place = start..start + quote.unwrap_or_default() + raw_value_len + 2;
        let prefix = match attribute.name {
            "xmlns" => Some(""),
            name => name.strip_prefix("xmlns:"),
        };
        if let Some(prefix) = prefix {
            namespaces
                .bindings
                .get_or_default(prefix.to_owned())
                .put(value.as_str().into());
            prefixes.put(prefix);
        }
        attributes.put(Attribute {
            name: QName {
                namespace: prefix.map_or("", |_| XMLNS).into(),
                prefix: String::new(),
                local: prefix.unwrap_or(attribute.name).to_owned(),
            },
            value,
            place,
            raw_value_len,
        });
    }
    let name = namespaces.qname(tag, false)?;
    for Attribute { name, .. } in &mut attributes {
        if name.namespace.is_empty() {
            *name = namespaces.qname(&name.local, true)?;
        }
    }
    visit(Event::Open(&name, attributes, place));
    Ok(Element { tag, prefixes })
}

fn close_element(
    open: &mut Vec<Element<'_>>,
    place: Range<usize>,
    namespaces: &mut Namespaces,
    visit: &mut dyn FnMut(Event<'_>),
) {
    for prefix in open
        .pop()
        .map(|element| element.prefixes)
        .unwrap_or_default()
    {
        if let Some(uris) = namespaces.bindings.get_mut(prefix) {
            uris.pop();
        }
    }
    visit(Event::Close(place));
}
