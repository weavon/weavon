use std::ops::Range;

use weavon_archive::xml::{XmlBudget, XmlElement, XmlError, XmlNode, XmlParseError};
use weavon_core::shared::xml_scan::{Attributes, Kind, Scanner, split_name};

use super::types::EditResult;
use crate::package::PartXml;

/// Strict OOXML gives the vocabularies of ECMA-376 Part 1 other namespace
/// URIs than Transitional OOXML. Both URIs of a vocabulary map to one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Vocab {
    Presentation,
    Drawing,
    Spreadsheet,
    PackageRels,
    ContentTypes,
    OfficeRels,
    PowerPoint2010,
    Compatibility,
    Other,
}

impl Vocab {
    #[cold]
    #[inline(never)]
    fn of(uri: Option<&str>) -> Self {
        let uris = xml!(
            "http://schemas.openxmlformats.org/presentationml/2006/main|http://purl.oclc.org/ooxml/presentationml/main|http://schemas.openxmlformats.org/drawingml/2006/main|http://purl.oclc.org/ooxml/drawingml/main|http://schemas.openxmlformats.org/spreadsheetml/2006/main|http://purl.oclc.org/ooxml/spreadsheetml/main|http://schemas.openxmlformats.org/package/2006/relationships|http://schemas.openxmlformats.org/package/2006/content-types|http://schemas.openxmlformats.org/officeDocument/2006/relationships|http://purl.oclc.org/ooxml/officeDocument/relationships|http://schemas.microsoft.com/office/powerpoint/2010/main|http://schemas.openxmlformats.org/markup-compatibility/2006"
        );
        match crate::texts::list_pos(uris, uri.unwrap_or_default()) {
            Some(0 | 1) => Vocab::Presentation,
            Some(2 | 3) => Vocab::Drawing,
            Some(4 | 5) => Vocab::Spreadsheet,
            Some(6) => Vocab::PackageRels,
            Some(7) => Vocab::ContentTypes,
            Some(8 | 9) => Vocab::OfficeRels,
            Some(10) => Vocab::PowerPoint2010,
            Some(11) => Vocab::Compatibility,
            _ => Vocab::Other,
        }
    }
}

#[derive(Debug, Clone)]
struct Span {
    start_tag: Range<usize>,
    end_tag: Option<Range<usize>>,
}

pub(super) struct XmlPart {
    pub(super) name: String,
    pub(super) tree: Tree,
}

impl XmlPart {
    #[cold]
    #[inline(never)]
    pub(super) fn parse(name: &str, bytes: Vec<u8>, budget: &XmlBudget) -> EditResult<Self> {
        let bad = |detail: &dyn std::fmt::Display| {
            edit_err!(Parse, "The part {} is not valid XML: {}", name, detail)
        };
        let mut xml = PartXml::from_bytes(&bytes, budget).map_err(|error| match error {
            XmlParseError::Xml(
                XmlError::Depth(_) | XmlError::EntityBudget | XmlError::DomBudget,
            ) => edit_err!(Limit, "The part {} is larger than a limit: {}", name, error),
            _ => bad(&error),
        })?;
        let spans = scan_spans(&bytes).map_err(|detail| bad(&detail))?;
        let count = spans.len();
        let tree = Tree {
            nodes: flatten(&mut xml.root, spans),
            bytes,
        };
        let paired = tree.nodes.len() == count
            && tree.nodes.iter().all(|node| {
                let tag = tree.slice(node.span.start_tag.clone());
                let body = tag
                    .strip_prefix(b"<")
                    .and_then(|tag| tag.strip_suffix(b">"))
                    .unwrap_or_default();
                let body = body.strip_suffix(b"/").unwrap_or(body);
                let body = std::str::from_utf8(body).unwrap_or_default();
                split_name(body).0 == qualified(node.el.name.prefix.as_deref(), &node.el.name.local)
            });
        if !paired {
            return Err(bad(&"the tags do not match the elements"));
        }
        Ok(XmlPart {
            name: name.to_owned(),
            tree,
        })
    }
}

/// Moves the elements below `root` into one list in document order. Each
/// element keeps its text and gives up its child elements.
#[cold]
#[inline(never)]
fn flatten(root: &mut XmlElement, spans: Vec<Span>) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::with_capacity(spans.len());
    let mut spans = spans.into_iter();
    let mut open: Vec<(usize, std::vec::IntoIter<XmlNode>)> = Vec::new();
    let mut next = Some(XmlElement {
        name: root.name.clone(),
        attrs: std::mem::take(&mut root.attrs),
        ns_decls: std::mem::take(&mut root.ns_decls),
        children: std::mem::take(&mut root.children),
    });
    loop {
        if let Some(mut el) = next.take() {
            let children = std::mem::take(&mut el.children).into_iter();
            let parent = open.last().map(|&(at, _)| at);
            open.push((nodes.len(), children));
            nodes.push(Node {
                el,
                parent,
                end: 0,
                span: spans.next().unwrap_or(Span {
                    start_tag: 0..0,
                    end_tag: None,
                }),
            });
        }
        let Some((at, children)) = open.last_mut() else {
            return nodes;
        };
        let end = nodes.len();
        let node = nodes.get_mut(*at);
        match children.next() {
            Some(XmlNode::Element(child)) => next = Some(child),
            Some(text) => {
                if let Some(node) = node {
                    node.el.children.push(text);
                }
            }
            None => {
                if let Some(node) = node {
                    node.end = end;
                }
                open.pop();
            }
        }
    }
}

#[cold]
#[inline(never)]
fn scan_spans(bytes: &[u8]) -> Result<Vec<Span>, &'static str> {
    let mut scanner = Scanner::new(bytes);
    let mut spans: Vec<Span> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    loop {
        let start = scanner.position();
        let token = scanner.read().map_err(|error| error.message())?;
        let end = scanner.position();
        match token.kind {
            Kind::Eof => break,
            Kind::Doctype => return Err("the part has a document type declaration"),
            Kind::Start => {
                open.push(spans.len());
                spans.push(Span {
                    start_tag: start..end,
                    end_tag: None,
                });
            }
            Kind::Empty => spans.push(Span {
                start_tag: start..end,
                end_tag: None,
            }),
            Kind::End => {
                let span = open
                    .pop()
                    .and_then(|idx| spans.get_mut(idx))
                    .ok_or("an end tag has no start tag")?;
                span.end_tag = Some(start..end);
            }
            _ => {}
        }
    }
    if open.is_empty() {
        Ok(spans)
    } else {
        Err("an element does not end")
    }
}

pub(super) struct Node {
    pub(super) el: XmlElement,
    pub(super) parent: Option<usize>,
    end: usize,
    span: Span,
}

pub(super) struct Tree {
    pub(super) bytes: Vec<u8>,
    nodes: Vec<Node>,
}

impl Tree {
    pub(super) fn node(&self, idx: usize) -> Option<&Node> {
        self.nodes.get(idx)
    }

    pub(super) fn el(&self, idx: usize) -> Option<&XmlElement> {
        self.nodes.get(idx).map(|node| &node.el)
    }

    pub(super) fn is(&self, idx: usize, vocab: Vocab, local: &str) -> bool {
        self.el(idx).is_some_and(|el| {
            el.name.local.as_str() == local && Vocab::of(el.name.ns.as_deref()) == vocab
        })
    }

    pub(super) fn vocab(&self, idx: usize) -> Vocab {
        Vocab::of(self.el(idx).and_then(|el| el.name.ns.as_deref()))
    }

    pub(super) fn local(&self, idx: usize) -> &str {
        self.el(idx).map_or("", |el| el.name.local.as_str())
    }

    pub(super) fn descendants(&self, idx: usize) -> Range<usize> {
        self.nodes.get(idx).map_or(0..0, |node| idx + 1..node.end)
    }

    fn next_child(&self, at: &mut Range<usize>) -> Option<usize> {
        let child = at.start;
        if child >= at.end {
            return None;
        }
        at.start = self.nodes.get(child)?.end;
        Some(child)
    }

    pub(super) fn children(&self, idx: usize) -> std::vec::IntoIter<usize> {
        let mut rest = self.descendants(idx);
        let mut found = Vec::new();
        while let Some(child) = self.next_child(&mut rest) {
            found.push(child);
        }
        found.into_iter()
    }

    pub(super) fn child(&self, idx: usize, vocab: Vocab, local: &str) -> Option<usize> {
        let mut rest = self.descendants(idx);
        while let Some(child) = self.next_child(&mut rest) {
            if self.is(child, vocab, local) {
                return Some(child);
            }
        }
        None
    }

    pub(super) fn find(&self, vocab: Vocab, local: &str) -> std::vec::IntoIter<usize> {
        let mut found = Vec::new();
        for idx in 0..self.nodes.len() {
            if self.is(idx, vocab, local) {
                found.push(idx);
            }
        }
        found.into_iter()
    }

    pub(super) fn ancestors(&self, idx: usize) -> std::vec::IntoIter<usize> {
        let mut found = Vec::new();
        let mut at = idx;
        while let Some(parent) = self.nodes.get(at).and_then(|node| node.parent) {
            found.push(parent);
            at = parent;
        }
        found.into_iter()
    }

    pub(super) fn outer(&self, idx: usize) -> Range<usize> {
        self.nodes.get(idx).map_or(0..0, |node| {
            let end = node
                .span
                .end_tag
                .as_ref()
                .map_or(node.span.start_tag.end, |tag| tag.end);
            node.span.start_tag.start..end
        })
    }

    pub(super) fn start_tag(&self, idx: usize) -> Range<usize> {
        self.nodes
            .get(idx)
            .map_or(0..0, |node| node.span.start_tag.clone())
    }

    pub(super) fn inner(&self, idx: usize) -> Option<Range<usize>> {
        let node = self.nodes.get(idx)?;
        let end = node.span.end_tag.as_ref()?;
        Some(node.span.start_tag.end..end.start)
    }

    pub(super) fn slice(&self, range: Range<usize>) -> &[u8] {
        self.bytes.get(range).unwrap_or_default()
    }

    pub(super) fn attr(&self, idx: usize, local: &str) -> Option<&str> {
        self.el(idx)?.attr_unqualified(local)
    }

    pub(super) fn rel_id(&self, idx: usize) -> Option<&str> {
        self.el(idx)?
            .attrs
            .iter()
            .find(|(name, _)| {
                name.local.as_str() == "id" && Vocab::of(name.ns.as_deref()) == Vocab::OfficeRels
            })
            .map(|(_, value)| value.as_str())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn raw_attrs(&self, idx: usize) -> Vec<AttrSpan<'_>> {
        let tag = self.start_tag(idx);
        let Ok(raw) = std::str::from_utf8(self.slice(tag.clone())) else {
            return Vec::new();
        };
        let Some(body) = raw.strip_prefix('<') else {
            return Vec::new();
        };
        let body = body
            .strip_suffix("/>")
            .or_else(|| body.strip_suffix('>'))
            .unwrap_or(body);
        let offset = |part: &str| tag.start + 1 + (part.as_ptr() as usize - body.as_ptr() as usize);
        let mut attributes = Attributes::new(body, split_name(body).0.len());
        let mut spans = Vec::new();
        while let Ok(Some(attribute)) = attributes.read() {
            let name_start = offset(attribute.name);
            let value_start = offset(attribute.value);
            let value = value_start..value_start + attribute.value.len();
            let before = self.slice(tag.start..name_start);
            let gap = before.len() - before.trim_ascii_end().len();
            spans.push(AttrSpan {
                name: attribute.name,
                with_space: name_start - gap..value.end + 1,
                value,
            });
        }
        spans
    }

    pub(super) fn raw_attr_range(&self, idx: usize, written_name: &str) -> Option<Range<usize>> {
        self.raw_attrs(idx)
            .into_iter()
            .find(|attribute| attribute.name == written_name)
            .map(|attribute| attribute.value)
    }

    pub(super) fn rel_id_name(&self, idx: usize) -> Option<String> {
        let el = self.el(idx)?;
        el.attrs.iter().find_map(|(name, _)| {
            (name.local.as_str() == "id" && Vocab::of(name.ns.as_deref()) == Vocab::OfficeRels)
                .then(|| qualified(name.prefix.as_deref(), "id"))
        })
    }

    pub(super) fn sibling_name(&self, idx: usize, local: &str) -> String {
        qualified(self.el(idx).and_then(|el| el.name.prefix.as_deref()), local)
    }
}

pub(super) struct AttrSpan<'d> {
    pub(super) name: &'d str,
    pub(super) with_space: Range<usize>,
    pub(super) value: Range<usize>,
}

pub(super) fn qualified(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(prefix) if !prefix.is_empty() => weavon_data::concat3(prefix, ":", local),
        _ => local.to_owned(),
    }
}
