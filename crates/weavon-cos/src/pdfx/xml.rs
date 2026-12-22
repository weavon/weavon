use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use weavon_core::shared::xml_scan::{
    AttributeNames, Attributes, Kind, Scanner, end_name, is_name, is_space, is_valid_xml_char,
    predefined_or_char_reference, split_name,
};

use super::follow;
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Indirect};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct QName {
    pub(super) namespace: Rc<str>,
    pub(super) local: String,
}

impl QName {
    pub(super) fn is(&self, namespace: &str, local: &str) -> bool {
        *self.namespace == *namespace && self.local == local
    }
}

/// Each range is the place of the markup in the decoded text.
pub(super) enum Event<'e> {
    Open(&'e QName, Vec<Attribute>, Range<usize>),
    Text(&'e str),
    Close(Range<usize>),
}

pub(super) struct Attribute {
    name: QName,
    value: String,
    place: Range<usize>,
}

fn bad(reason: &'static str) -> CosError {
    CosError::malformed(0, reason)
}

fn decode(bytes: &[u8]) -> Result<Cow<'_, str>> {
    let wide = |unit: fn([u8; 2]) -> u16| {
        let units = bytes[2..].as_chunks().0.iter().map(|&pair| unit(pair));
        char::decode_utf16(units)
            .collect::<std::result::Result<String, _>>()
            .map(Cow::Owned)
            .map_err(|_| bad("not UTF-16 text"))
    };
    if bytes.starts_with(b"\xFE\xFF") {
        return wide(u16::from_be_bytes);
    }
    if bytes.starts_with(b"\xFF\xFE") {
        return wide(u16::from_le_bytes);
    }
    std::str::from_utf8(bytes)
        .map(Cow::Borrowed)
        .map_err(|_| bad("not UTF-8 text"))
}

struct Namespaces {
    bindings: HashMap<String, Vec<Rc<str>>>,
}

impl Namespaces {
    fn new() -> Self {
        let xml = ("xml".to_owned(), vec![XML.into()]);
        Namespaces {
            bindings: HashMap::from([xml]),
        }
    }

    fn qname(&self, name: &str, is_attribute: bool) -> Result<QName> {
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        if !is_name(name) || local.is_empty() || local.contains(':') {
            return Err(bad("a name is not a qualified name"));
        }
        let namespace = match prefix {
            "" if is_attribute => "".into(),
            _ => match self.bindings.get(prefix).and_then(|uris| uris.last()) {
                Some(uri) => Rc::clone(uri),
                None if prefix.is_empty() => "".into(),
                None => return Err(bad("a prefix has no namespace")),
            },
        };
        Ok(QName {
            namespace,
            local: local.to_owned(),
        })
    }
}

struct Element<'t> {
    tag: &'t str,
    prefixes: Vec<&'t str>,
}

pub(super) fn read(
    bytes: &[u8],
    limits: &CosLimits,
    visit: &mut dyn FnMut(Event<'_>),
) -> Result<()> {
    let text = decode(bytes)?;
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
            return Err(CosError::Limit(Limit::Entries));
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
                    return Err(bad("the document has two root elements"));
                }
                if open.len() >= limits.max_depth {
                    return Err(CosError::Limit(Limit::Depth));
                }
                has_root = true;
                let element = open_element(body, at, place.clone(), &mut namespaces, visit)?;
                open.push(element);
                if token.kind == Kind::Empty {
                    close_element(&mut open, place, &mut namespaces, visit);
                }
            }
            Kind::End => {
                if open.last().map(|element| element.tag) != Some(end_name(body)) {
                    return Err(bad("an end tag does not match its start tag"));
                }
                close_element(&mut open, place, &mut namespaces, visit);
            }
            Kind::Text if open.is_empty() => {
                if !body.bytes().all(is_space) {
                    return Err(bad("text occurs outside the root element"));
                }
            }
            Kind::Text | Kind::CData => {
                if !body.chars().all(is_valid_xml_char) || body.contains('&') {
                    return Err(bad("text has a character that XML does not permit"));
                }
                visit(Event::Text(body));
            }
            Kind::Reference => {
                let ch = reference(body)?;
                visit(Event::Text(ch.encode_utf8(&mut [0; 4])));
            }
            Kind::Comment | Kind::Pi | Kind::Declaration | Kind::Doctype => {}
            Kind::Eof => break,
        }
    }
    if !open.is_empty() || !has_root {
        return Err(bad("the root element is missing or does not end"));
    }
    Ok(())
}

fn reference(name: &str) -> Result<char> {
    predefined_or_char_reference(name)
        .and_then(std::result::Result::ok)
        .ok_or_else(|| bad("a reference has no value"))
}

fn attribute_value(raw: &str) -> Result<String> {
    if raw.contains('<') || !raw.chars().all(is_valid_xml_char) {
        return Err(bad("an attribute has a character that XML does not permit"));
    }
    let mut parts = raw.split('&');
    let mut value = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (name, rest) = part
            .split_once(';')
            .ok_or_else(|| bad("a reference has no value"))?;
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
        .map_err(|_| bad("a tag has an attribute that is not valid"))?
    {
        if names.insert(&attribute).is_some() {
            return Err(bad("a tag has the same attribute two times"));
        }
        let value = attribute_value(attribute.value)?;
        let prefix = match attribute.name {
            "xmlns" => Some(""),
            name => name.strip_prefix("xmlns:"),
        };
        if let Some(prefix) = prefix {
            namespaces
                .bindings
                .entry(prefix.to_owned())
                .or_default()
                .push(value.into());
            prefixes.push(prefix);
        } else {
            let start = at + attribute.at;
            let quote = body
                .get(attribute.at..)
                .and_then(|text| text.find(['"', '\'']));
            let end = start + quote.unwrap_or_default() + attribute.value.len() + 2;
            attributes.push((attribute.name, value, start..end));
        }
    }
    let name = namespaces.qname(tag, false)?;
    let attributes = attributes
        .into_iter()
        .map(|(name, value, place)| {
            let name = namespaces.qname(name, true)?;
            Ok(Attribute { name, value, place })
        })
        .collect::<Result<_>>()?;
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

/// The items of an array are one text.
#[derive(Default)]
pub(super) struct Xmp {
    values: HashMap<QName, String>,
    places: Vec<(Rc<str>, Range<usize>)>,
}

impl Xmp {
    /// The inner error is the reason why the packet cannot be read.
    pub(super) fn of(
        doc: &CosDoc<'_>,
        catalog: &Dict,
    ) -> Result<std::result::Result<Self, &'static str>> {
        let Some((_, found)) = follow(doc, catalog.get(b"Metadata"))? else {
            return Ok(Ok(Xmp::default()));
        };
        let Indirect::Stream(stream) = found else {
            return Ok(Err("the value is not a stream"));
        };
        let Some(bytes) = skip_damage(doc.decode_stream(&stream))? else {
            return Ok(Err("the stream data is damaged"));
        };
        match Xmp::parse(&bytes, doc.limits()) {
            Ok(xmp) => Ok(Ok(xmp)),
            Err(CosError::Malformed { reason, .. }) => Ok(Err(reason)),
            Err(error) => Err(error),
        }
    }

    /// Returns the text of a packet without the properties of `namespaces`.
    pub(super) fn without(
        packet: &[u8],
        namespaces: &[&str],
        limits: &CosLimits,
    ) -> Result<String> {
        let xmp = Xmp::parse(packet, limits)?;
        let text = decode(packet)?;
        let mut kept = String::with_capacity(text.len());
        let mut at = 0;
        for (namespace, place) in xmp.places {
            if namespaces.contains(&&*namespace) {
                kept.push_str(text.get(at..place.start).unwrap_or_default());
                at = place.end;
            }
        }
        kept.push_str(text.get(at..).unwrap_or_default());
        Ok(kept)
    }

    fn parse(bytes: &[u8], limits: &CosLimits) -> Result<Self> {
        let mut xmp = Xmp::default();
        let mut level = 0usize;
        let mut rdf = None;
        let mut property: Option<(QName, String, usize)> = None;
        read(bytes, limits, &mut |event| match event {
            Event::Open(name, attributes, place) => {
                level += 1;
                if name.is(RDF, "RDF") {
                    rdf = rdf.or(Some(level));
                } else if rdf == Some(level.wrapping_sub(1)) {
                    for attribute in attributes {
                        let namespace = Rc::clone(&attribute.name.namespace);
                        xmp.places.push((namespace, attribute.place));
                        xmp.values.entry(attribute.name).or_insert(attribute.value);
                    }
                } else if rdf == Some(level.wrapping_sub(2)) {
                    property = Some((name.clone(), String::new(), place.start));
                }
            }
            Event::Text(text) => {
                if let Some((_, value, _)) = &mut property {
                    value.push_str(text);
                }
            }
            Event::Close(place) => {
                if rdf == Some(level.wrapping_sub(2))
                    && let Some((name, value, start)) = property.take()
                {
                    let namespace = Rc::clone(&name.namespace);
                    xmp.places.push((namespace, start..place.end));
                    let value = || value.trim().to_owned();
                    xmp.values.entry(name).or_insert_with(value);
                }
                level -= 1;
            }
        })?;
        Ok(xmp)
    }

    pub(super) fn get(&self, namespace: &str, local: &str) -> Option<&str> {
        let key = QName {
            namespace: namespace.into(),
            local: local.to_owned(),
        };
        self.values.get(&key).map(String::as_str)
    }
}
