//! A bounded XML parse of UTF-8 or UTF-16 bytes, and the root element of
//! the first bytes of a document.

mod build;
mod fuel;

use std::borrow::Cow;

use weavon_archive::xml::{
    self, XmlElement, XmlError, XmlLimits, XmlNode, XmlOptions, first_invalid_xml_char,
};
use weavon_ast::Text;
use weavon_plugin_sdk::{Failure, fueled, has_fuel, has_room, proceed};

use crate::doc::copy;
use crate::text::{can_check_utf8, trim};
use crate::work::{abandon, can_hold, check_fuel, has_memory};

/// The largest XML document, in bytes, that [`parse`] reads.
pub const MAX_XML_BYTES: u64 = 4 << 20;

/// The deepest element nesting that [`parse`] reads.
pub const MAX_DEPTH: usize = 48;

/// The number of first bytes that [`root_name`] reads.
pub const SNIFF_BYTES: u64 = 64 << 10;

/// The largest number of bytes that [`parse`] puts in place of the entities of a document.
const MAX_ENTITY_BYTES: usize = 1 << 20;

const LIMITS: XmlLimits = XmlLimits {
    max_depth: MAX_DEPTH,
    max_entity_bytes: MAX_ENTITY_BYTES,
    max_entities: 1_024,
    max_attr_bytes: 1 << 20,
    max_nodes: 1 << 20,
    max_dom_bytes: 2 * MAX_XML_BYTES as usize,
};

fn utf16_unit(bytes: &[u8]) -> Option<fn([u8; 2]) -> u16> {
    match bytes {
        [0xFF, 0xFE, ..] => Some(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => Some(u16::from_be_bytes),
        _ => None,
    }
}

/// Decodes UTF-8 bytes, or UTF-16 bytes with a byte order mark.
///
/// # Errors
///
/// [`Failure::Malformed`] for bytes that are not text in one of those
/// encodings, and [`Failure::Limit`] when the host does not have the fuel.
pub fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, Failure> {
    /// The measured fuel to decode a byte of UTF-16, and to check its character.
    const UNITS_PER_BYTE: u64 = 55;
    /// The largest length of one character in UTF-8.
    const MAX_CHAR: usize = 4;
    let Some(unit) = utf16_unit(bytes) else {
        if !can_check_utf8(bytes) {
            return Err(Failure::Limit);
        }
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        return std::str::from_utf8(bytes)
            .map(Cow::Borrowed)
            .map_err(|_| Failure::Malformed);
    };
    check_fuel(bytes.len() as u64 * UNITS_PER_BYTE)?;
    let (units, []) = bytes.get(2..).unwrap_or_default().as_chunks() else {
        return Err(Failure::Malformed);
    };
    let mut text = String::new();
    for c in char::decode_utf16(units.iter().copied().map(unit)) {
        let c = c.map_err(|_| Failure::Malformed)?;
        if text.capacity() - text.len() < MAX_CHAR && !has_room(text.try_reserve(MAX_CHAR)) {
            return Err(Failure::Limit);
        }
        text.push(c);
    }
    Ok(Cow::Owned(text))
}

/// A parsed XML document. Its drop does not recurse, so a deep document
/// does not use a stack frame for each level. In a run that is near the end of its fuel,
/// the drop keeps the memory in use.
pub struct Document {
    root: XmlElement,
    /// The fuel to release the elements, or `None` when their number is not known.
    units_to_drop: Option<u64>,
}

impl Document {
    /// The root element of the document.
    pub fn root(&self) -> &XmlElement {
        &self.root
    }
}

impl Drop for Document {
    fn drop(&mut self) {
        let children = std::mem::take(&mut self.root.children);
        if self.units_to_drop.is_some_and(has_fuel) {
            xml::drop_nodes(children);
        } else {
            abandon(children);
        }
    }
}

/// Parses an XML document of at most [`MAX_XML_BYTES`] bytes. With
/// `html_entities`, the parse knows the named character references of
/// HTML, such as `&nbsp;`.
///
/// # Errors
///
/// [`Failure::Limit`] for a document that passes the depth, entity, or
/// memory cap, or that needs more fuel than the host has, and
/// [`Failure::Malformed`] for each other error.
pub fn parse(bytes: &[u8], html_entities: bool) -> Result<Document, Failure> {
    parse_with_depth(bytes, html_entities, MAX_DEPTH)
}

/// Parses an XML document as [`parse`] does, with at most `max_depth` levels of elements.
///
/// # Errors
///
/// The errors of [`parse`].
pub fn parse_with_depth(
    bytes: &[u8],
    html_entities: bool,
    max_depth: usize,
) -> Result<Document, Failure> {
    const UNITS_TO_DROP_NODE: u64 = 500;
    if bytes.len() as u64 > MAX_XML_BYTES {
        return Err(Failure::Limit);
    }
    let text = decode(bytes)?;
    if first_invalid_xml_char(&text).is_some() {
        return Err(Failure::Malformed);
    }
    let limits = XmlLimits {
        max_depth,
        ..LIMITS
    };
    if let Some(tree) = build::build(&text, html_entities, limits)? {
        return Ok(Document {
            root: tree.root,
            units_to_drop: Some(tree.nodes * UNITS_TO_DROP_NODE),
        });
    }
    let limits = XmlLimits {
        max_dom_bytes: max_dom_bytes()?,
        max_entity_bytes: fuel::max_entity_bytes(&text, html_entities)?,
        ..limits
    };
    let options = XmlOptions {
        html_entities,
        ..XmlOptions::default()
    };
    let doc = xml::parse(&text, &limits, options).map_err(failure)?;
    Ok(Document {
        root: doc.root,
        units_to_drop: None,
    })
}

/// The largest tree that the run has the memory for.
fn max_dom_bytes() -> Result<usize, Failure> {
    /// A list that grows has its old and its new memory, which has room for more nodes.
    const MEMORY_PER_BYTE: usize = 3;
    /// The length of the new memory that uses one unit.
    const BYTES_PER_UNIT: usize = 64;
    const UNITS: u64 = (LIMITS.max_dom_bytes * MEMORY_PER_BYTE / BYTES_PER_UNIT) as u64;
    check_fuel(UNITS)?;
    let mut bytes = LIMITS.max_dom_bytes;
    while !has_memory(bytes * MEMORY_PER_BYTE) {
        bytes /= 2;
    }
    Ok(bytes)
}

fn failure(error: XmlError) -> Failure {
    match error {
        XmlError::Depth(_) | XmlError::EntityBudget | XmlError::DomBudget => Failure::Limit,
        _ => Failure::Malformed,
    }
}

/// The value of the attribute `local` of `element`, which has no prefix.
pub fn attr<'e>(element: &'e XmlElement, local: &str) -> Option<&'e str> {
    const USUAL_ATTRIBUTES: usize = 1_000;
    const UNITS_PER_ATTRIBUTE: u64 = 60;
    let count = element.attrs.len();
    let has_fuel = count < USUAL_ATTRIBUTES || proceed(count as u64 * UNITS_PER_ATTRIBUTE);
    has_fuel.then(|| element.attr_unqualified(local)).flatten()
}

/// The child elements of `element`, while the run has fuel.
pub fn elements(element: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    fueled(&element.children).filter_map(|node| match node {
        XmlNode::Element(element) => Some(element),
        XmlNode::Text(_) => None,
    })
}

/// The child elements of `element` with the local name `local`, while the run has fuel.
pub fn children<'e>(element: &'e XmlElement, local: &str) -> impl Iterator<Item = &'e XmlElement> {
    elements(element).filter(move |child| child.name.local == local)
}

/// The first child element of `element` with the local name `local`.
pub fn child<'e>(element: &'e XmlElement, local: &str) -> Option<&'e XmlElement> {
    children(element, local).next()
}

/// The qualified name of the first element of `head`, the first bytes of a
/// document, after the XML declaration, comments, processing instructions,
/// and the document type declaration.
///
/// # Errors
///
/// [`Failure::Limit`] when the host does not have the fuel for the longest search.
pub fn root_name(head: &[u8]) -> Result<Option<String>, Failure> {
    /// Most documents have the name in these bytes.
    const USUAL_BYTES: usize = 1 << 10;
    const UNITS_PER_BYTE: u64 = 180;
    if let Some(start) = head.get(..USUAL_BYTES) {
        check_fuel(start.len() as u64 * UNITS_PER_BYTE)?;
        let name = find_root_name(start, false);
        if name.is_some() {
            return Ok(name);
        }
    }
    check_fuel(head.len() as u64 * UNITS_PER_BYTE)?;
    Ok(find_root_name(head, true))
}

/// The name in `head`. A name can end at the end of `head` when `is_whole` is true.
fn find_root_name(head: &[u8], is_whole: bool) -> Option<String> {
    /// A wrong byte becomes U+FFFD, and a text doubles its memory when it is full.
    const MEMORY_PER_BYTE: usize = 9;
    let text = match (utf16_unit(head), str::from_utf8(head)) {
        (None, Ok(text)) => Cow::Borrowed(text),
        _ if !can_hold(head.len() * MEMORY_PER_BYTE) => return None,
        (None, Err(_)) => String::from_utf8_lossy(head),
        (Some(unit), _) => {
            let (units, _) = head.get(2..).unwrap_or_default().as_chunks();
            Cow::Owned(
                char::decode_utf16(units.iter().copied().map(unit))
                    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect(),
            )
        }
    };
    let mut rest = text.trim_start_matches('\u{FEFF}');
    loop {
        rest = rest.get(rest.find('<')?..)?;
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.get(after.find("-->")? + 3..)?;
        } else if let Some(after) = rest.strip_prefix("<?") {
            rest = after.get(after.find("?>")? + 2..)?;
        } else if rest.starts_with("<!") {
            rest = skip_declaration(rest)?;
        } else {
            let name = rest.get(1..)?;
            let end = name
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .or(is_whole.then_some(name.len()))?;
            return Some(copy(name.get(..end)?)).filter(|name| !name.is_empty());
        }
    }
}

fn skip_declaration(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '>' if depth == 0 => return text.get(at + 1..),
            _ => {}
        }
    }
    None
}

/// The first descendant of `element`, in document order, with the local
/// name `local`.
pub fn find<'e>(element: &'e XmlElement, local: &str) -> Option<&'e XmlElement> {
    elements(element).find_map(|child| {
        if child.name.local == local {
            Some(child)
        } else {
            find(child, local)
        }
    })
}

/// The text of the descendants of `element`, with white space at its ends
/// removed.
pub fn text(element: &XmlElement) -> String {
    let mut text = String::new();
    push_text(element, &mut text);
    let trimmed = trim(&text);
    if trimmed.len() < text.len() {
        return copy(trimmed);
    }
    text
}

/// The text of the descendants of `element`.
pub fn all_text(element: &XmlElement) -> Text {
    let mut text = String::new();
    push_text(element, &mut text);
    text.into()
}

fn push_text(element: &XmlElement, out: &mut String) {
    for node in fueled(&element.children) {
        match node {
            XmlNode::Text(text) => {
                if has_room(out.try_reserve(text.len())) {
                    out.push_str(text);
                }
            }
            XmlNode::Element(child) => push_text(child, out),
        }
    }
}

/// The local part of a qualified name.
pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

#[cfg(test)]
mod tests;
