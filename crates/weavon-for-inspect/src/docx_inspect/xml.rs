//! XML parts as trees with resolved namespaces, backed by `weavon_core::shared::xml_scan`.

use std::borrow::Cow;

use weavon_core::shared::xml_scan::{
    Attributes, Kind, Scanner, end_name, is_name, predefined_or_char_reference, split_name,
};

use crate::error::{Budget, InspectError};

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
pub(super) enum Child {
    Node(Node),
    Text(String),
}

#[derive(Debug)]
pub(super) struct Node {
    namespace: Namespace,
    name: String,
    attributes: Vec<(Namespace, String, String)>,
    children: Vec<Child>,
}

pub(super) trait NodeExt {
    fn ns(&self) -> Namespace;
    fn local(&self) -> &str;
    fn word(&self) -> &str;
    fn attribute(&self, namespace: Namespace, name: &str) -> Option<&str>;
    fn get(&self, name: &str) -> Option<&str>;
    fn nodes(&self) -> impl Iterator<Item = &Node>;
    fn child(&self, name: &str) -> Option<&Node>;
    fn text(&self) -> String;
    fn walk(&self, visit: &mut dyn FnMut(&Node));
}

impl NodeExt for Node {
    fn ns(&self) -> Namespace {
        self.namespace
    }

    fn local(&self) -> &str {
        &self.name
    }

    fn word(&self) -> &str {
        if self.namespace == Namespace::Word {
            &self.name
        } else {
            ""
        }
    }

    fn attribute(&self, namespace: Namespace, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(found, key, _)| *found == namespace && key == name)
            .map(|(_, _, value)| value.as_str())
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.attribute(Namespace::Word, name)
    }

    fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.children.iter().filter_map(|child| match child {
            Child::Node(node) => Some(node),
            Child::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Node> {
        self.nodes().find(|node| node.word() == name)
    }

    fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|child| match child {
                Child::Text(text) => Some(text.as_str()),
                Child::Node(_) => None,
            })
            .collect()
    }

    fn walk(&self, visit: &mut dyn FnMut(&Node)) {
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

fn unescape(raw: &str) -> Result<String, InspectError> {
    let damaged = InspectError::Damaged("an XML entity");
    if !raw.contains('&') {
        return Ok(raw.to_owned());
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let (name, tail) = after.split_once(';').ok_or(damaged)?;
        let ch = predefined_or_char_reference(name)
            .ok_or(damaged)?
            .map_err(|_| damaged)?;
        out.push(ch);
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

fn qualified(name: &str) -> bool {
    match name.split_once(':') {
        Some((p, l)) => {
            !p.is_empty() && !l.is_empty() && !l.contains(':') && is_name(p) && is_name(l)
        }
        None => is_name(name),
    }
}

/// Reads a part. A document type declaration is an error, because the Office format forbids it.
pub(super) fn parse(source: &str, depth: usize, budget: &Budget) -> Result<Node, InspectError> {
    let damaged = InspectError::Damaged("an XML part");
    let max_depth = depth.min(128);
    let mut scanner = Scanner::new(source.as_bytes());
    let mut open: Vec<(&str, Node)> = vec![(
        "",
        Node {
            namespace: Namespace::None,
            name: String::new(),
            attributes: Vec::new(),
            children: Vec::new(),
        },
    )];
    let mut scopes: Vec<(&str, Namespace, usize)> = vec![("", Namespace::None, 0)];

    loop {
        let tok = scanner.read().map_err(|_| damaged)?;
        if tok.kind == Kind::Eof {
            break;
        }
        budget.item()?;
        let body = source.get(tok.body).ok_or(damaged)?;
        match tok.kind {
            Kind::Doctype => return Err(InspectError::Damaged("an XML part has a document type")),
            Kind::Start | Kind::Empty => {
                if open.len() > max_depth {
                    return Err(InspectError::OverLimit("the depth of an XML part"));
                }
                let (name, _) = split_name(body);
                let mut attrs = Vec::new();
                let mut parser = Attributes::new(body, name.len());
                while let Some(attr) = parser.read().map_err(|_| damaged)? {
                    if attr.value.contains('<') || attrs.iter().any(|(k, _)| *k == attr.name) {
                        return Err(damaged);
                    }
                    attrs.push((attr.name, unescape(attr.value)?));
                }
                let level = open.len();
                let node = start(name, attrs, level, &mut scopes, budget)?;
                if tok.kind == Kind::Empty {
                    scopes.retain(|(_, _, d)| *d < level);
                    if let Some((_, parent)) = open.last_mut() {
                        parent.children.push(Child::Node(node));
                    }
                } else {
                    open.push((name, node));
                }
            }
            Kind::End => {
                let close = end_name(body);
                let (expected, node) = open.pop().ok_or(damaged)?;
                if open.is_empty() || expected != close {
                    return Err(damaged);
                }
                if let Some((_, parent)) = open.last_mut() {
                    parent.children.push(Child::Node(node));
                }
                let level = open.len();
                scopes.retain(|(_, _, d)| *d < level);
            }
            Kind::Text => {
                if body.contains('&') || body.contains("]]>") {
                    return Err(damaged);
                }
                if let Some((_, parent)) = open.last_mut() {
                    parent.children.push(Child::Text(body.to_owned()));
                }
            }
            Kind::Reference => {
                let ch = predefined_or_char_reference(body)
                    .ok_or(damaged)?
                    .map_err(|_| damaged)?;
                if let Some((_, parent)) = open.last_mut() {
                    parent.children.push(Child::Text(ch.to_string()));
                }
            }
            Kind::CData => {
                if let Some((_, parent)) = open.last_mut() {
                    parent.children.push(Child::Text(body.to_owned()));
                }
            }
            Kind::Declaration | Kind::Comment | Kind::Pi | Kind::Eof => {}
        }
    }

    let (_, document) = open.pop().filter(|_| open.is_empty()).ok_or(damaged)?;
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

fn start<'a>(
    name: &'a str,
    raw: Vec<(&'a str, String)>,
    level: usize,
    scopes: &mut Vec<(&'a str, Namespace, usize)>,
    budget: &Budget,
) -> Result<Node, InspectError> {
    let damaged = InspectError::Damaged("an XML tag");
    if !qualified(name) {
        return Err(damaged);
    }
    for (attr_name, attr_value) in &raw {
        budget.item()?;
        if !qualified(attr_name) {
            return Err(damaged);
        }
        if let Some(prefix) = attr_name
            .strip_prefix("xmlns:")
            .or_else(|| (*attr_name == "xmlns").then_some(""))
        {
            scopes.push((prefix, Namespace::of(attr_value), level));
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
    for (attr_name, attr_value) in raw {
        if attr_name == "xmlns" || attr_name.starts_with("xmlns:") {
            continue;
        }
        let (ns, local) = resolve(attr_name, true)?;
        if attributes
            .iter()
            .any(|(ens, elocal, _)| *ens == ns && elocal == local)
        {
            return Err(damaged);
        }
        attributes.push((ns, local.to_owned(), attr_value));
    }
    Ok(Node {
        namespace,
        name: local.to_owned(),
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
        Ok(format!("{:?} {} {}", node.ns(), node.local(), node.text()))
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
