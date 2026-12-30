//! XML with namespaces, and edits that keep all other bytes.
//!
//! A span is a range of the original UTF-8 bytes. Each edit returns the text of a
//! checked document. Parse that text to get new node IDs.

use crate::{Error::*, Fuel, Result, charge_sort, join, utf8};
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::ops::Range;
use weavon_base::{
    BoundedBuf, BoundedVec,
    xml::{XmlAttribute, XmlEvent, XmlReader, XmlWriter, is_name_char, is_name_start},
};

/// The namespace of the prefix `xml`.
pub const XML: &str = "http://www.w3.org/XML/1998/namespace";
/// The namespace of the prefix `xmlns`.
pub const XMLNS: &str = "http://www.w3.org/2000/xmlns/";
/// The prefix that each document has without a declaration.
const XML_PREFIX: &str = "xml";

/// The place of a node in one [`XmlDoc`], in document order.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct NodeId(usize);
impl NodeId {
    /// Returns the index into [`XmlDoc::nodes`].
    pub fn index(self) -> usize {
        self.0
    }
}

/// A name in the spelling of the document.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct QName<'a> {
    /// The full name.
    pub raw: &'a str,
    /// The part before the colon.
    pub prefix: Option<&'a str>,
    /// The part after the colon, or the full name.
    pub local: &'a str,
}

/// A name with its namespace.
#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct ExpandedName<'a> {
    /// The namespace, or an empty string.
    pub namespace: Cow<'a, str>,
    /// The name without its prefix.
    pub local: &'a str,
}

/// An attribute of an [`Element`].
#[derive(Debug)]
pub struct Attribute<'a> {
    /// The name in the document.
    pub name: QName<'a>,
    /// The name with its namespace.
    pub expanded: ExpandedName<'a>,
    /// The value with each reference replaced.
    pub value: Cow<'a, str>,
}

/// The start of an element.
#[derive(Debug)]
pub struct Element<'a> {
    /// The name in the document.
    pub name: QName<'a>,
    /// The name with its namespace.
    pub expanded: ExpandedName<'a>,
    /// The attributes in the order of their expanded names, with the namespace
    /// declarations.
    pub attributes: Vec<Attribute<'a>>,
    /// Whether the element is an empty-element tag.
    pub empty: bool,
}
impl Element<'_> {
    /// Tells whether the element has this expanded name.
    pub fn is(&self, namespace: &str, local: &str) -> bool {
        self.expanded.local == local && self.expanded.namespace == namespace
    }
    /// Returns the value of the attribute with this expanded name.
    pub fn attr(&self, namespace: &str, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|a| a.expanded.local == local && a.expanded.namespace == namespace)
            .map(|a| a.value.as_ref())
    }
}

/// The kind and the content of a [`Node`].
#[derive(Debug)]
pub enum Kind<'a> {
    /// The XML declaration.
    Declaration,
    /// An element.
    Element(Element<'a>),
    /// Text with each reference replaced.
    Text(Cow<'a, str>),
    /// A CDATA section.
    Cdata(Cow<'a, str>),
    /// A comment.
    Comment(Cow<'a, str>),
    /// A processing instruction.
    Instruction {
        /// The name of the instruction.
        target: &'a str,
        /// The text after the name.
        data: Cow<'a, str>,
    },
}
/// A node of an [`XmlDoc`].
#[derive(Debug)]
pub struct Node<'a> {
    /// The place of the node.
    pub id: NodeId,
    /// The element that has the node.
    pub parent: Option<NodeId>,
    /// The content.
    pub kind: Kind<'a>,
    /// The bytes of the node, up to the end tag of an element.
    pub span: Range<usize>,
    start_end: usize,
    end_start: usize,
    after: usize,
}
impl<'a> Node<'a> {
    /// Returns the element, when the node is one.
    pub fn element(&self) -> Option<&Element<'a>> {
        match &self.kind {
            Kind::Element(e) => Some(e),
            _ => None,
        }
    }
    /// Returns the bytes between the start tag and the end tag.
    pub fn content_span(&self) -> Range<usize> {
        self.start_end..self.end_start
    }
}

/// A parsed document that borrows its text.
#[derive(Debug)]
pub struct XmlDoc<'a> {
    source: &'a str,
    nodes: Vec<Node<'a>>,
    root: NodeId,
}

pub(crate) fn ncname(s: &str) -> bool {
    s.starts_with(is_name_start) && !s.contains(|c| c == ':' || !is_name_char(c))
}
impl<'a> QName<'a> {
    /// Splits a name at its colon and checks both parts.
    pub fn parse(raw: &'a str) -> Result<Self> {
        let (prefix, local) = match raw.split_once(':') {
            Some((p, s)) => (Some(p), s),
            None => (None, raw),
        };
        if !ncname(local) || prefix.is_some_and(|p| !ncname(p)) {
            return Err(Namespace);
        }
        Ok(Self { raw, prefix, local })
    }
    fn binding(&self) -> Option<&'a str> {
        if self.raw == "xmlns" {
            Some("")
        } else if self.prefix == Some("xmlns") {
            Some(self.local)
        } else {
            None
        }
    }
}

struct Binding<'a> {
    prefix: &'a str,
    uri: Cow<'a, str>,
    owner: NodeId,
}
#[derive(Default)]
struct Scope<'a> {
    bindings: BoundedVec<Binding<'a>>,
}

fn copy_uri<'a>(value: &Cow<'a, str>, fuel: &mut Fuel) -> Result<Cow<'a, str>> {
    Ok(match value {
        Cow::Borrowed(s) => Cow::Borrowed(s),
        Cow::Owned(s) => Cow::Owned(join(&[s], fuel)?),
    })
}
impl<'a> Scope<'a> {
    fn close(&mut self, id: NodeId) {
        while self.bindings.last().is_some_and(|b| b.owner == id) {
            self.bindings.pop();
        }
    }
    fn namespace(&self, q: QName<'a>, attribute: bool, fuel: &mut Fuel) -> Result<&Cow<'a, str>> {
        match q.prefix {
            _ if attribute && q.binding().is_some() => Ok(&Cow::Borrowed(XMLNS)),
            Some("xmlns") => Err(Namespace),
            Some(XML_PREFIX) => Ok(&Cow::Borrowed(XML)),
            None if attribute => Ok(&Cow::Borrowed("")),
            prefix => {
                let wanted = prefix.unwrap_or_default();
                for b in self.bindings.iter().rev() {
                    fuel.step(1 + wanted.len().min(b.prefix.len()))?;
                    if b.prefix == wanted {
                        return Ok(&b.uri);
                    }
                }
                if prefix.is_some() {
                    Err(Namespace)
                } else {
                    Ok(&Cow::Borrowed(""))
                }
            }
        }
    }
    fn resolve(&self, q: QName<'a>, attribute: bool, fuel: &mut Fuel) -> Result<ExpandedName<'a>> {
        let namespace = copy_uri(self.namespace(q, attribute, fuel)?, fuel)?;
        Ok(ExpandedName {
            namespace,
            local: q.local,
        })
    }
    fn declare(
        &mut self,
        prefix: &'a str,
        uri: Cow<'a, str>,
        owner: NodeId,
        fuel: &mut Fuel,
    ) -> Result<()> {
        if prefix == "xmlns"
            || (prefix == XML_PREFIX) != (uri == XML)
            || uri == XMLNS
            || (!prefix.is_empty() && uri.is_empty())
            || uri.chars().any(char::is_whitespace)
        {
            return Err(Namespace);
        }
        self.bindings.push(Binding { prefix, uri, owner }, fuel)?;
        Ok(())
    }
    fn element(
        &mut self,
        owner: NodeId,
        raw: &'a str,
        attrs: Vec<XmlAttribute<'a>>,
        empty: bool,
        fuel: &mut Fuel,
    ) -> Result<Element<'a>> {
        for a in &attrs {
            if let Some(prefix) = QName::parse(a.name)?.binding() {
                self.declare(prefix, copy_uri(&a.value, fuel)?, owner, fuel)?;
            }
        }
        let name = QName::parse(raw)?;
        let expanded = self.resolve(name, false, fuel)?;
        let mut attributes = BoundedVec::new();
        attributes.try_reserve_exact(attrs.len(), fuel)?;
        for a in attrs {
            let q = QName::parse(a.name)?;
            let expanded = self.resolve(q, true, fuel)?;
            charge_sort(
                attributes.capacity(),
                expanded.namespace.len() + q.local.len(),
                fuel,
            )?;
            attributes.push(
                Attribute {
                    name: q,
                    expanded,
                    value: a.value,
                },
                fuel,
            )?;
        }
        weavon_base::sort::sort_unstable_by(&mut attributes, |a, b| a.expanded.cmp(&b.expanded));
        if attributes
            .windows(2)
            .any(|pair| pair[0].expanded == pair[1].expanded)
        {
            return Err(DuplicateAttribute);
        }
        if empty {
            self.close(owner);
        }
        Ok(Element {
            name,
            expanded,
            attributes: attributes.into_vec(),
            empty,
        })
    }
}

/// A start tag, an end tag or an empty-element tag.
#[derive(Debug)]
pub struct Tag<'a, 's> {
    /// The name without its prefix.
    pub local: &'a str,
    /// The namespace, or an empty string.
    pub namespace: &'s str,
    /// The bytes of the tag.
    pub span: Range<usize>,
    /// The number of elements around the element. It is 0 for the root.
    pub depth: usize,
    /// Whether the tag is an empty-element tag.
    pub empty: bool,
    /// Whether the tag is an end tag.
    pub closing: bool,
    pub(crate) attributes: Vec<XmlAttribute<'a>>,
}

impl Tag<'_, '_> {
    /// Returns the value of the attribute with this name in the document. It does not
    /// return a namespace declaration.
    pub fn attr(&self, name: &str) -> Option<&str> {
        if name == "xmlns" || name.starts_with("xmlns:") {
            return None;
        }
        self.attributes
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.value.as_ref())
    }
}

/// Checks that `source` is well-formed and that each name has a namespace.
pub fn validate(source: &str, fuel: &mut Fuel) -> Result<()> {
    visit_tags(source, fuel, |_| Ok(()))
}

/// Checks a document like [`validate`], and gives each tag to `visit` in document
/// order. It keeps no tree. An error can come after some calls of `visit`.
pub fn visit_tags<'a>(
    source: &'a str,
    fuel: &mut Fuel,
    mut visit: impl FnMut(Tag<'a, '_>) -> Result<()>,
) -> Result<()> {
    fuel.step(source.len().max(1))?;
    let bytes = source
        .matches("xmlns")
        .count()
        .checked_mul(size_of::<Binding>())
        .ok_or(weavon_base::BudgetError::Overflow)?;
    fuel.reserve(bytes)?;
    let steps = fuel.steps_left();
    let mut work = Fuel::new(bytes, steps, 0);
    let result = validate_events(source, XmlReader::new(source, fuel), &mut work, &mut visit);
    fuel.step(steps - work.steps_left())?;
    result
}

fn validate_events<'a>(
    source: &'a str,
    reader: XmlReader<'a, '_>,
    work: &mut Fuel,
    visit: &mut impl FnMut(Tag<'a, '_>) -> Result<()>,
) -> Result<()> {
    let mut scope = Scope::default();
    let mut depth = 0;
    let mut offset = if source.starts_with('\u{feff}') { 3 } else { 0 };
    for event in reader {
        let event = event?;
        let span = span(&event, source, offset, depth == 0)?;
        offset = span.end;
        match event {
            XmlEvent::Start {
                name,
                mut attributes,
                empty,
            } => {
                let owner = NodeId(depth);
                for a in &mut attributes {
                    if let Some(prefix) = QName::parse(a.name)?.binding() {
                        scope.declare(prefix, core::mem::take(&mut a.value), owner, work)?;
                    }
                }
                let qname = QName::parse(name)?;
                let namespace = scope.namespace(qname, false, work)?;
                for (i, a) in attributes.iter().enumerate() {
                    let q = QName::parse(a.name)?;
                    if q.prefix.is_none() || q.binding().is_some() {
                        continue;
                    }
                    let uri = scope.namespace(q, true, work)?;
                    for b in &attributes[..i] {
                        work.step(1 + b.name.len())?;
                        let Some((prefix, local)) = b.name.split_once(':') else {
                            continue;
                        };
                        if q.local == local && prefix != "xmlns" {
                            let other = scope.namespace(QName::parse(b.name)?, true, work)?;
                            work.step(uri.len().min(other.len()))?;
                            if uri == other {
                                return Err(DuplicateAttribute);
                            }
                        }
                    }
                }
                visit(Tag {
                    local: qname.local,
                    namespace,
                    span,
                    depth,
                    empty,
                    closing: false,
                    attributes,
                })?;
                if empty {
                    scope.close(owner);
                } else {
                    depth += 1;
                }
            }
            XmlEvent::End(name) => {
                depth -= 1;
                let qname = QName::parse(name)?;
                let namespace = scope.namespace(qname, false, work)?;
                visit(Tag {
                    local: qname.local,
                    namespace,
                    span,
                    depth,
                    empty: false,
                    closing: true,
                    attributes: Vec::new(),
                })?;
                scope.close(NodeId(depth));
            }
            XmlEvent::ProcessingInstruction { target, .. } if !ncname(target) => {
                return Err(Namespace);
            }
            _ => {}
        }
    }
    Ok(())
}

fn span(event: &XmlEvent<'_>, source: &str, offset: usize, outside: bool) -> Result<Range<usize>> {
    let rest = source.get(offset..).ok_or(InvalidEdit)?;
    let raw = if outside {
        rest.trim_start_matches([' ', '\t', '\r', '\n'])
    } else {
        rest
    };
    let start = source.len() - raw.len();
    let end = match event {
        XmlEvent::Text(_) => raw.find('<').unwrap_or(raw.len()),
        XmlEvent::Comment(_) => raw.find("-->").ok_or(InvalidEdit)? + 3,
        XmlEvent::Cdata(_) => raw.find("]]>").ok_or(InvalidEdit)? + 3,
        XmlEvent::Declaration { .. } | XmlEvent::ProcessingInstruction { .. } => {
            raw.find("?>").ok_or(InvalidEdit)? + 2
        }
        _ => {
            let mut quote = None;
            raw.bytes()
                .position(|b| match quote {
                    Some(q) => {
                        if q == b {
                            quote = None;
                        }
                        false
                    }
                    None if matches!(b, b'\'' | b'"') => {
                        quote = Some(b);
                        false
                    }
                    None => b == b'>',
                })
                .ok_or(InvalidEdit)?
                + 1
        }
    };
    Ok(start..start + end)
}

impl<'a> XmlDoc<'a> {
    /// Parses a document in UTF-8.
    pub fn parse(bytes: &'a [u8], fuel: &mut Fuel) -> Result<Self> {
        fuel.step(bytes.len().max(1))?;
        let source = utf8(bytes)?;
        let bytes_before = fuel.bytes_left();
        let steps_before = fuel.steps_left();
        let count = XmlReader::new(source, fuel).try_fold(0, |n, e| {
            e.map(|e| n + usize::from(!matches!(e, XmlEvent::End(_))))
        })?;
        let reader_bytes = bytes_before - fuel.bytes_left();
        let reader_steps = steps_before - fuel.steps_left();
        fuel.reserve(reader_bytes)?;
        fuel.step(reader_steps)?;
        let mut reader_fuel = Fuel::new(reader_bytes, reader_steps, usize::MAX);
        let mut nodes = BoundedVec::<Node>::new();
        nodes.try_reserve_exact(count, fuel)?;
        let mut scope = Scope::default();
        let mut parent: Option<NodeId> = None;
        let mut root = None;
        let mut offset = if source.starts_with('\u{feff}') { 3 } else { 0 };
        for event in XmlReader::new(source, &mut reader_fuel) {
            let event = event?;
            let span = span(&event, source, offset, parent.is_none())?;
            offset = span.end;
            let id = NodeId(nodes.len());
            let kind = match event {
                XmlEvent::Start {
                    name,
                    attributes,
                    empty,
                } => {
                    if parent.is_none() {
                        root = Some(id);
                    }
                    Kind::Element(scope.element(id, name, attributes, empty, fuel)?)
                }
                XmlEvent::End(_) => {
                    let open = parent.ok_or(InvalidEdit)?;
                    let node = &mut nodes[open.0];
                    node.span.end = offset;
                    node.end_start = span.start;
                    node.after = id.0;
                    parent = node.parent;
                    scope.close(open);
                    continue;
                }
                XmlEvent::Text(t) => Kind::Text(t),
                XmlEvent::Cdata(t) => Kind::Cdata(t),
                XmlEvent::Comment(t) => Kind::Comment(t),
                XmlEvent::Declaration { .. } => Kind::Declaration,
                XmlEvent::ProcessingInstruction { target, data } => {
                    if !ncname(target) {
                        return Err(Namespace);
                    }
                    Kind::Instruction { target, data }
                }
            };
            let opens = matches!(&kind,Kind::Element(e) if !e.empty);
            nodes.push(
                Node {
                    id,
                    parent,
                    span,
                    kind,
                    start_end: offset,
                    end_start: offset,
                    after: id.0 + 1,
                },
                fuel,
            )?;
            if opens {
                parent = Some(id);
            }
        }
        Ok(Self {
            source,
            nodes: nodes.into_vec(),
            root: root.ok_or(InvalidEdit)?,
        })
    }
    /// Returns the text of the document.
    pub fn source(&self) -> &'a str {
        self.source
    }
    /// Returns the root element.
    pub fn root(&self) -> NodeId {
        self.root
    }
    /// Returns all nodes in document order.
    pub fn nodes(&self) -> &[Node<'a>] {
        &self.nodes
    }
    /// Returns the node with this ID.
    pub fn node(&self, id: NodeId) -> Option<&Node<'a>> {
        self.nodes.get(id.0)
    }
    /// Returns the original text of a node.
    pub fn raw(&self, id: NodeId) -> Option<&'a str> {
        self.source.get(self.node(id)?.span.clone())
    }
    /// Returns a node and all nodes in it.
    pub fn subtree(&self, id: NodeId) -> &[Node<'a>] {
        self.node(id).map_or(&[], |n| &self.nodes[id.0..n.after])
    }
    /// Returns the nodes directly in an element.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = &Node<'a>> {
        let mut next = id.0 + 1;
        let end = self.node(id).map_or(0, |n| n.after);
        core::iter::from_fn(move || {
            if next >= end {
                return None;
            }
            let child = self.nodes.get(next)?;
            next = child.after;
            Some(child)
        })
    }

    /// Replaces one range of the text and checks the result.
    pub fn replace_span(&self, range: Range<usize>, xml: &str, fuel: &mut Fuel) -> Result<String> {
        replace_spans(self.source, &[(range, xml)], fuel)
    }
    /// Calls [`replace_spans`] for the text of this document.
    pub fn replace_spans(&self, edits: &[(Range<usize>, &str)], fuel: &mut Fuel) -> Result<String> {
        replace_spans(self.source, edits, fuel)
    }
    /// Removes a node and checks the result.
    pub fn remove_node(&self, id: NodeId, fuel: &mut Fuel) -> Result<String> {
        self.replace_span(self.node(id).ok_or(InvalidEdit)?.span.clone(), "", fuel)
    }
    /// Adds one element at the end of an element. It can use the prefixes of its new
    /// parent.
    pub fn insert_child(&self, id: NodeId, xml: &str, fuel: &mut Fuel) -> Result<String> {
        let node = self.node(id).ok_or(InvalidEdit)?;
        let elem = node.element().ok_or(InvalidEdit)?;
        let mut start = node.end_start;
        let result = if elem.empty {
            start -= 2;
            let replacement = join(&[">", xml, "</", elem.name.raw, ">"], fuel)?;
            let edited = splice(self.source, &[(start..node.span.end, &replacement)], fuel)?;
            start += 1;
            edited
        } else {
            splice(self.source, &[(start..start, xml)], fuel)?
        };
        let mut depth = None;
        let mut single = false;
        visit_tags(&result, fuel, |tag| {
            if tag.span.start == start && !tag.closing {
                depth = Some(tag.depth);
            }
            if depth == Some(tag.depth) && (tag.empty || tag.closing) {
                single = tag.span.end == start + xml.len();
                depth = None;
            }
            Ok(())
        })?;
        if !single {
            return Err(InvalidEdit);
        }
        Ok(result)
    }
    /// Sets the value of the attribute `key`, which is a name in the spelling of the
    /// document. The other attributes keep their order and spelling.
    pub fn set_attr(&self, id: NodeId, key: &str, value: &str, fuel: &mut Fuel) -> Result<String> {
        let node = self.node(id).ok_or(InvalidEdit)?;
        let e = node.element().ok_or(InvalidEdit)?;
        let mut writer = XmlWriter::new(fuel);
        writer.empty("x", &[(key, value)])?;
        let tag = writer.finish()?;
        let attr = &tag[3..tag.len() - 2];
        let end = node.start_end - if e.empty { 2 } else { 1 };
        let mut cursor = node.span.start + 1 + e.name.raw.len();
        fuel.step(end - cursor)?;
        while cursor < end {
            let rest = self.source[cursor..end].trim_start();
            if rest.is_empty() {
                break;
            }
            let at = end - rest.len();
            let (name, tail) = rest.split_once('=').ok_or(InvalidEdit)?;
            let quoted = tail.trim_start();
            let q = quoted.chars().next().ok_or(InvalidEdit)?;
            cursor = end - quoted.len() + 2 + quoted[1..].find(q).ok_or(InvalidEdit)?;
            if name.trim_end() == key {
                return self.replace_span(at..cursor, attr, fuel);
            }
        }
        self.replace_span(end..end, &tag[2..tag.len() - 2], fuel)
    }
}

pub(crate) fn splice(
    source: &str,
    edits: &[(Range<usize>, &str)],
    fuel: &mut Fuel,
) -> Result<String> {
    let mut len = source.len();
    let mut last = 0;
    fuel.step(edits.len())?;
    for (range, text) in edits {
        if range.start < last || source.get(range.clone()).is_none() {
            return Err(InvalidEdit);
        }
        len = len
            .checked_sub(range.len())
            .and_then(|v| v.checked_add(text.len()))
            .ok_or(weavon_base::BudgetError::Overflow)?;
        last = range.end;
    }
    fuel.step(len)?;
    let mut out = BoundedBuf::new();
    out.try_reserve_exact(len, fuel)?;
    let mut last = 0;
    for (range, text) in edits {
        out.extend_from_slice(&source.as_bytes()[last..range.start], fuel)?;
        out.extend_from_slice(text.as_bytes(), fuel)?;
        last = range.end;
    }
    out.extend_from_slice(&source.as_bytes()[last..], fuel)?;
    crate::string(out.into_vec())
}

/// Replaces ranges of `source` and checks the result once. The ranges are in order, do
/// not overlap, and all refer to `source`.
pub fn replace_spans(
    source: &str,
    edits: &[(Range<usize>, &str)],
    fuel: &mut Fuel,
) -> Result<String> {
    let result = splice(source, edits, fuel)?;
    validate(&result, fuel)?;
    Ok(result)
}
