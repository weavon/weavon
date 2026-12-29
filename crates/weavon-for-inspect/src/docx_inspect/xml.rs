//! XML parts as trees, with resolved namespaces.

use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::error::{Budget, InspectError};

/// Each lookup of a prefix searches the open declarations, so their number has a limit.
const MAX_SCOPES: usize = 512;

/// The namespaces that carry facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Namespace {
    None,
    Word,
    Drawing,
    WordDrawing,
    Relationship,
    PackageRelationship,
    Compatibility,
    Other,
}

impl Namespace {
    /// The namespace of a URI, in the transitional and in the strict edition of the format.
    fn of(uri: &str) -> Self {
        match uri {
            "" => Self::None,
            "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            | "http://purl.oclc.org/ooxml/wordprocessingml/main" => Self::Word,
            "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing" => Self::WordDrawing,
            "http://schemas.openxmlformats.org/drawingml/2006/main"
            | "http://purl.oclc.org/ooxml/drawingml/main" => Self::Drawing,
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            | "http://purl.oclc.org/ooxml/officeDocument/relationships" => Self::Relationship,
            "http://schemas.openxmlformats.org/package/2006/relationships" => {
                Self::PackageRelationship
            }
            "http://schemas.openxmlformats.org/markup-compatibility/2006" => Self::Compatibility,
            _ => Self::Other,
        }
    }
}

#[derive(Debug)]
pub(super) enum Child<'a> {
    Node(Node<'a>),
    Text(Cow<'a, str>),
}

#[derive(Debug)]
pub(super) struct Node<'a> {
    pub(super) namespace: Namespace,
    pub(super) name: &'a str,
    attributes: Vec<(Namespace, &'a str, Cow<'a, str>)>,
    pub(super) children: Vec<Child<'a>>,
}

impl<'a> Node<'a> {
    /// The name of an element of the main Word namespace, or an empty text.
    pub(super) fn word(&self) -> &'a str {
        if self.namespace == Namespace::Word {
            self.name
        } else {
            ""
        }
    }

    pub(super) fn attribute(&self, namespace: Namespace, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(found, key, _)| *found == namespace && *key == name)
            .map(|(_, _, value)| value.as_ref())
    }

    /// An attribute of the main Word namespace.
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.attribute(Namespace::Word, name)
    }

    pub(super) fn nodes(&self) -> impl Iterator<Item = &Node<'a>> {
        self.children.iter().filter_map(|child| match child {
            Child::Node(node) => Some(node),
            Child::Text(_) => None,
        })
    }

    pub(super) fn child(&self, name: &str) -> Option<&Node<'a>> {
        self.nodes().find(|node| node.word() == name)
    }

    pub(super) fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|child| match child {
                Child::Text(text) => Some(text.as_ref()),
                Child::Node(_) => None,
            })
            .collect()
    }

    /// Calls `visit` for this node and for each node below it. It skips the old rendering that
    /// a newer drawing carries for old programs.
    pub(super) fn walk<'n>(&'n self, visit: &mut impl FnMut(&'n Node<'a>)) {
        if self.namespace == Namespace::Compatibility && self.name == "Fallback" {
            return;
        }
        visit(self);
        for node in self.nodes() {
            node.walk(visit);
        }
    }
}

/// The text of a part, from UTF-8 or UTF-16.
pub(super) fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, InspectError> {
    let damaged = InspectError::Damaged("the encoding of an XML part");
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, tail) = rest.as_chunks::<2>();
        if !tail.is_empty() {
            return Err(damaged);
        }
        let units: Vec<u16> = pairs.iter().map(|pair| unit(*pair)).collect();
        String::from_utf16(&units)
            .map(Cow::Owned)
            .map_err(|_| damaged)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] | rest => std::str::from_utf8(rest)
            .map(Cow::Borrowed)
            .map_err(|_| damaged),
    }
}

/// Reads a part. A document type declaration is an error, because the Office format forbids it.
pub(super) fn parse<'a>(
    source: &'a str,
    depth: usize,
    budget: &Budget,
) -> Result<Node<'a>, InspectError> {
    let damaged = InspectError::Damaged("an XML part");
    let mut open: Vec<Node<'a>> = vec![Node {
        namespace: Namespace::None,
        name: "",
        attributes: Vec::new(),
        children: Vec::new(),
    }];
    let mut scopes: Vec<(&'a str, Namespace, usize)> = vec![("", Namespace::None, 0)];
    if !source.chars().all(xml_char) {
        return Err(damaged);
    }
    let mut names = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        budget.item()?;
        let after = |mark: &str| {
            rest.find(mark)
                .and_then(|at| rest.get(at + mark.len()..))
                .ok_or(damaged)
        };
        if !rest.starts_with('<') {
            let end = rest.find('<').unwrap_or(rest.len());
            let (text, next) = rest.split_at(end);
            if text.contains("]]>") || (open.len() == 1 && !text.trim().is_empty()) {
                return Err(damaged);
            }
            if let Some(parent) = open.last_mut() {
                parent.children.push(Child::Text(unescape(text)?));
            }
            rest = next;
        } else if rest.starts_with("<!--") {
            rest = after("-->")?;
        } else if rest.starts_with("<?") {
            rest = after("?>")?;
        } else if let Some(data) = rest.strip_prefix("<![CDATA[") {
            if open.len() == 1 {
                return Err(damaged);
            }
            let (text, next) = data.split_once("]]>").ok_or(damaged)?;
            if let Some(parent) = open.last_mut() {
                parent.children.push(Child::Text(Cow::Borrowed(text)));
            }
            rest = next;
        } else if rest.starts_with("<!") {
            return Err(InspectError::Damaged("an XML part has a document type"));
        } else if let Some(end) = rest.strip_prefix("</") {
            let (name, next) = end.split_once('>').ok_or(damaged)?;
            let node = open.pop().ok_or(damaged)?;
            let parent = open.last_mut().ok_or(damaged)?;
            if names.pop() != Some(name.trim_end()) {
                return Err(damaged);
            }
            parent.children.push(Child::Node(node));
            let level = open.len();
            scopes.retain(|(_, _, depth)| *depth < level);
            rest = next;
        } else {
            let end = tag_end(rest).ok_or(damaged)?;
            let tag = rest.get(1..end).ok_or(damaged)?;
            let is_empty = tag.ends_with('/');
            let level = open.len();
            if level > depth.min(128) {
                return Err(InspectError::OverLimit("the depth of an XML part"));
            }
            let tag = tag.strip_suffix('/').unwrap_or(tag);
            let (name, node) = start(tag, level, &mut scopes, budget)?;
            if is_empty {
                scopes.retain(|(_, _, depth)| *depth < level);
                if let Some(parent) = open.last_mut() {
                    parent.children.push(Child::Node(node));
                }
            } else {
                names.push(name);
                open.push(node);
            }
            rest = rest.get(end + 1..).unwrap_or_default();
        }
    }
    let document = open.pop().filter(|_| open.is_empty()).ok_or(damaged)?;
    let mut nodes = document
        .children
        .into_iter()
        .filter_map(|child| match child {
            Child::Node(node) => Some(node),
            Child::Text(_) => None,
        });
    let root = nodes.next().ok_or(damaged)?;
    if nodes.next().is_some() {
        return Err(damaged);
    }
    Ok(root)
}

fn xml_char(c: char) -> bool {
    matches!(c,'\t'|'\n'|'\r'|'\u{20}'..='\u{d7ff}'|'\u{e000}'..='\u{fffd}'|'\u{10000}'..='\u{10ffff}')
}

fn qualified(name: &str) -> bool {
    let valid = |part: &str| {
        let mut chars = part.chars();
        chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
            && chars.all(|c| {
                c.is_alphanumeric()
                    || matches!(c, '_' | '-' | '.' | '\u{b7}' | '\u{300}'..='\u{36f}')
            })
    };
    name.split_once(':').map_or_else(
        || valid(name),
        |(prefix, local)| valid(prefix) && valid(local),
    )
}

fn start<'a>(
    tag: &'a str,
    level: usize,
    scopes: &mut Vec<(&'a str, Namespace, usize)>,
    budget: &Budget,
) -> Result<(&'a str, Node<'a>), InspectError> {
    let damaged = InspectError::Damaged("an XML tag");
    let name_end = tag
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(tag.len());
    let (name, mut rest) = tag.split_at(name_end);
    if !qualified(name) {
        return Err(damaged);
    }
    let mut keys = BTreeSet::new();
    let mut raw = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let (key, after) = rest.split_once('=').ok_or(damaged)?;
        let after = after.trim_start();
        let quote = after
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))
            .ok_or(damaged)?;
        let (value, next) = after
            .get(1..)
            .and_then(|after| after.split_once(quote))
            .ok_or(damaged)?;
        budget.item()?;
        let key = key.trim_end();
        if !qualified(key)
            || !keys.insert(key)
            || value.contains('<')
            || (!next.is_empty() && !next.starts_with(char::is_whitespace))
        {
            return Err(damaged);
        }
        raw.push((key, unescape(value)?));
        rest = next;
    }
    for (key, value) in &raw {
        if let Some(prefix) = key
            .strip_prefix("xmlns:")
            .or_else(|| (*key == "xmlns").then_some(""))
        {
            scopes.push((prefix, Namespace::of(value), level));
        }
    }
    if scopes.len() > MAX_SCOPES {
        return Err(InspectError::OverLimit("the namespaces of an XML part"));
    }
    let resolve = |name: &'a str, is_attribute: bool| {
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        if prefix.is_empty() && is_attribute {
            return Ok((Namespace::None, local));
        }
        let found = scopes.iter().rev().find(|(known, _, _)| *known == prefix);
        let namespace = if prefix == "xml" {
            Namespace::Other
        } else {
            found.ok_or(damaged)?.1
        };
        Ok((namespace, local))
    };
    let (namespace, local) = resolve(name, false)?;
    let mut attributes = Vec::new();
    for (key, value) in raw {
        if key == "xmlns" || key.starts_with("xmlns:") {
            continue;
        }
        let (namespace, local) = resolve(key, true)?;
        attributes.push((namespace, local, value));
    }
    Ok((
        name,
        Node {
            namespace,
            name: local,
            attributes,
            children: Vec::new(),
        },
    ))
}

fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    text.bytes().position(|byte| {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None => return byte == b'>',
        }
        false
    })
}

fn unescape(text: &str) -> Result<Cow<'_, str>, InspectError> {
    if !text.contains('&') {
        return Ok(Cow::Borrowed(text));
    }
    let damaged = InspectError::Damaged("a character reference in an XML part");
    let mut parts = text.split('&');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (name, after) = part.split_once(';').ok_or(damaged)?;
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = match name.strip_prefix("#x") {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => name.strip_prefix('#').and_then(|code| code.parse().ok()),
                };
                code.and_then(char::from_u32)
                    .filter(|c| xml_char(*c))
                    .ok_or(damaged)?
            }
        });
        out.push_str(after);
    }
    Ok(Cow::Owned(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Limits;

    fn read(source: &str) -> Result<String, InspectError> {
        let node = parse(source, 8, &Budget::new(Limits::default()))?;
        Ok(format!(
            "{:?} {} {}",
            node.namespace,
            node.name,
            node.text()
        ))
    }

    #[test]
    fn a_namespace_decides_and_not_the_prefix() -> Result<(), InspectError> {
        let word = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        assert_eq!(
            read(&format!("<x:t xmlns:x='{word}'>a&amp;&#66;</x:t>"))?,
            "Word t a&B"
        );
        assert_eq!(read(&format!("<t xmlns=\"{word}\"/>"))?, "Word t ");
        assert_eq!(read("<w:t xmlns:w='urn:x'/>")?, "Other t ");
        Ok(())
    }

    #[test]
    fn damaged_and_hostile_parts_are_errors() {
        let deep = "<a>".repeat(20);
        for source in [
            "",
            "<a>",
            "<a></b>",
            "</a>",
            "<a b></a>",
            "<a>&bomb;</a>",
            "<!DOCTYPE a [<!ENTITY b 'c'>]><a/>",
            deep.as_str(),
        ] {
            assert!(read(source).is_err(), "{source}");
        }
    }
}
