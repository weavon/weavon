//! XML parts as trees, with resolved namespaces.

use std::borrow::Cow;

use weavon_base::{
    BudgetError, Fuel,
    xml::{XmlAttribute, XmlError, XmlEvent, XmlReader},
};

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
            | "http://purl.oclc.org/ooxml/wordprocessingDrawing" => Self::WordDrawing,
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
        let text = String::from_utf16(&units).map_err(|_| damaged)?;
        let stripped = match text.split_once("?>") {
            Some((decl, rest)) if decl.starts_with("<?xml") => rest.to_owned(),
            _ => text,
        };
        Ok(Cow::Owned(stripped))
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
    let max_depth = depth.min(128);
    let byte_budget = source.len().saturating_mul(16).max(65_536);
    let step_budget = source.len().saturating_mul(32).max(65_536);
    let mut fuel = Fuel::new(byte_budget, step_budget, max_depth);
    let mut reader = XmlReader::new(source, &mut fuel);
    let mut open: Vec<Node<'a>> = vec![Node {
        namespace: Namespace::None,
        name: "",
        attributes: Vec::new(),
        children: Vec::new(),
    }];
    let mut scopes: Vec<(&'a str, Namespace, usize)> = vec![("", Namespace::None, 0)];

    while let Some(event) = reader.read_event().map_err(|err| match err {
        XmlError::Budget(BudgetError::DepthExceeded) => {
            InspectError::OverLimit("the depth of an XML part")
        }
        XmlError::Budget(_) => InspectError::OverLimit("items"),
        XmlError::ForbiddenDeclaration => InspectError::Damaged("an XML part has a document type"),
        _ => damaged,
    })? {
        budget.item()?;
        match event {
            XmlEvent::Start {
                name,
                attributes,
                empty,
            } => {
                let level = open.len();
                let node = start(name, attributes, level, &mut scopes, budget)?;
                if empty {
                    scopes.retain(|(_, _, d)| *d < level);
                    if let Some(parent) = open.last_mut() {
                        parent.children.push(Child::Node(node));
                    }
                } else {
                    open.push(node);
                }
            }
            XmlEvent::End(_) => {
                let node = open.pop().ok_or(damaged)?;
                let parent = open.last_mut().ok_or(damaged)?;
                parent.children.push(Child::Node(node));
                let level = open.len();
                scopes.retain(|(_, _, d)| *d < level);
            }
            XmlEvent::Text(text) | XmlEvent::Cdata(text) => {
                if let Some(parent) = open.last_mut() {
                    parent.children.push(Child::Text(text));
                }
            }
            XmlEvent::Declaration { .. }
            | XmlEvent::Comment(_)
            | XmlEvent::ProcessingInstruction { .. } => {}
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
    name: &'a str,
    raw: Vec<XmlAttribute<'a>>,
    level: usize,
    scopes: &mut Vec<(&'a str, Namespace, usize)>,
    budget: &Budget,
) -> Result<Node<'a>, InspectError> {
    let damaged = InspectError::Damaged("an XML tag");
    if !qualified(name) {
        return Err(damaged);
    }
    for attr in &raw {
        budget.item()?;
        if !qualified(attr.name) {
            return Err(damaged);
        }
        if let Some(prefix) = attr
            .name
            .strip_prefix("xmlns:")
            .or_else(|| (attr.name == "xmlns").then_some(""))
        {
            scopes.push((prefix, Namespace::of(&attr.value), level));
        }
    }
    if scopes.len() > MAX_SCOPES {
        return Err(InspectError::OverLimit("the namespaces of an XML part"));
    }
    let resolve = |qname: &'a str, is_attribute: bool| {
        let (prefix, local) = qname.split_once(':').unwrap_or(("", qname));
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
    for attr in raw {
        if attr.name == "xmlns" || attr.name.starts_with("xmlns:") {
            continue;
        }
        let (ns, local) = resolve(attr.name, true)?;
        attributes.push((ns, local, attr.value));
    }
    Ok(Node {
        namespace,
        name: local,
        attributes,
        children: Vec::new(),
    })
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
