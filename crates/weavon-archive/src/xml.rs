//! Bounded, iterative, namespace-aware XML DOM parser and serializer.
//!
//! Designed for strict OOXML (DOCX/PPTX/XLSX), ODF (ODT/FODT), EPUB (OPF/NCX),
//! and future XML readers without recursion on document depth.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use weavon_ast::Text;
use weavon_core::shared::named_entity;
use weavon_core::shared::xml_scan::{self, AttributeNames, Attributes, Kind, Scanner};
use weavon_core::{Context, Error, Limits, XmlMemory};

/// Default maximum bytes expanded by entity references in one document (16 MiB).
pub const DEFAULT_MAX_ENTITY_BYTES: usize = 16 << 20;

/// Default maximum number of internal-subset `<!ENTITY>` declarations.
pub const DEFAULT_MAX_ENTITIES: usize = 100_000;

/// Default maximum size of a single attribute value in bytes (16 MiB).
pub const DEFAULT_MAX_ATTR_BYTES: usize = 16 << 20;

const NODE_BYTES: usize = std::mem::size_of::<XmlNode>();
const ATTR_BYTES: usize = std::mem::size_of::<(QName, Text)>();
const NS_DECL_BYTES: usize = std::mem::size_of::<(Option<Arc<str>>, Arc<str>)>();
const SHARED_STR_BYTES: usize = 2 * std::mem::size_of::<usize>();
const ENTITY_BYTES: usize = std::mem::size_of::<(Text, Text)>();

/// Maximum depth of nested entity expansion.
const MAX_ENTITY_DEPTH: usize = 64;

/// The largest attribute count for a linear check of resolved names.
const LINEAR_ATTR_CHECK_MAX: usize = 32;

/// Cap on the initial `Vec` capacity pre-reserved for non-`xmlns` attributes
/// on a single start tag so attacker-controlled inputs cannot over-allocate
/// ahead of DOM budget enforcement.
const INITIAL_ATTR_RESERVE_MAX: usize = 16;

const XML_NS_URI: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS_URI: &str = "http://www.w3.org/2000/xmlns/";

/// Resource limits enforced by [`parse`].
#[derive(Debug, Clone)]
pub struct XmlLimits {
    /// Maximum element nesting depth.
    pub max_depth: usize,
    /// Maximum cumulative bytes added by entity expansion across text and attributes.
    pub max_entity_bytes: usize,
    /// Maximum number of `<!ENTITY>` declarations in the internal DTD subset.
    pub max_entities: usize,
    /// Maximum byte length of any single attribute value.
    pub max_attr_bytes: usize,
    /// The largest memory, in bytes, of all trees that share `memory`. Each
    /// element, attribute, text node and string counts at its size.
    pub max_dom_bytes: usize,
    /// The count that each parse with these limits adds its trees to.
    pub memory: XmlMemory,
    /// What a `SYSTEM` or `PUBLIC` entity declaration does.
    pub external_entities: ExternalEntities,
}

/// What the parser does with an entity declaration that names an external
/// resource. The parser never loads the resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExternalEntities {
    /// The declaration binds nothing, so a reference to its name is an
    /// unknown entity. Pandoc does this.
    #[default]
    Ignore,
    /// The declaration binds its name, and a reference to the name is an
    /// [`XmlError::ExternalEntity`].
    Refuse,
}

impl XmlLimits {
    /// Derives XML limits from [`weavon_core::Limits`] with a new memory
    /// count. Use [`XmlLimits::for_document`] for the parts of a document.
    pub fn from_limits(limits: &Limits) -> Self {
        Self::with_memory(limits, XmlMemory::default())
    }

    /// Derives XML limits from the limits of `context` that add each tree
    /// to the XML memory of the conversion, so that all parts of one
    /// document share [`Limits::max_xml_memory`].
    pub fn for_document(context: &Context) -> Self {
        let external_entities = if context.compat_mode().is_native() {
            ExternalEntities::Refuse
        } else {
            ExternalEntities::Ignore
        };
        Self {
            external_entities,
            ..Self::with_memory(&context.limits, context.xml_memory())
        }
    }

    fn with_memory(limits: &Limits, memory: XmlMemory) -> Self {
        let cap = usize::try_from(limits.max_resource_size).unwrap_or(usize::MAX);
        Self {
            max_depth: limits.max_nesting_depth,
            max_entity_bytes: DEFAULT_MAX_ENTITY_BYTES.min(cap),
            max_entities: DEFAULT_MAX_ENTITIES,
            max_attr_bytes: DEFAULT_MAX_ATTR_BYTES.min(cap),
            max_dom_bytes: usize::try_from(limits.max_xml_memory).unwrap_or(usize::MAX),
            memory,
            external_entities: ExternalEntities::Ignore,
        }
    }

    /// Returns the bytes that a new tree can still use.
    pub fn remaining(&self) -> usize {
        let used = usize::try_from(self.memory.used()).unwrap_or(usize::MAX);
        self.max_dom_bytes.saturating_sub(used)
    }

    /// Returns the number of nodes that fit in [`XmlLimits::remaining`],
    /// for a reader that builds nodes without [`parse`].
    pub fn nodes_left(&self) -> usize {
        self.remaining() / NODE_BYTES
    }

    /// Adds `bytes` of a finished tree to the shared memory count.
    pub fn commit(&self, bytes: usize) {
        self.memory.add(u64::try_from(bytes).unwrap_or(u64::MAX));
    }
}

impl Default for XmlLimits {
    fn default() -> Self {
        Self::from_limits(&Limits::default())
    }
}

/// Per-format parsing options for [`parse`].
#[derive(Debug, Clone, Copy, Default)]
pub struct XmlOptions {
    /// When `true`, resolve HTML5 named character references (e.g. `&eacute;`)
    /// even without an internal DTD declaration. DOCX/ODT/EPUB set this `false`.
    pub html_entities: bool,
    /// Looks up an entity after the internal DTD and HTML entity tables.
    pub extra_entities: Option<fn(&str) -> Option<&'static str>>,
}

impl PartialEq for XmlOptions {
    fn eq(&self, other: &Self) -> bool {
        self.html_entities == other.html_entities
            && match (self.extra_entities, other.extra_entities) {
                // Compare the stored function addresses.
                (Some(left), Some(right)) => std::ptr::fn_addr_eq(left, right),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Eq for XmlOptions {}

/// A namespace-resolved XML qualified name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QName {
    /// Resolved namespace URI, if any (interned across the document).
    pub ns: Option<Arc<str>>,
    /// Namespace prefix as written in the XML, if any (interned across the document).
    pub prefix: Option<Arc<str>>,
    /// Local name (after `:` if prefixed).
    pub local: Text,
}

/// One child node of an [`XmlElement`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNode {
    /// A child element.
    Element(XmlElement),
    /// Character data.
    Text(Text),
}

/// An XML element node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlElement {
    /// Qualified element name.
    pub name: QName,
    /// Non-`xmlns` attributes in document order.
    pub attrs: Vec<(QName, Text)>,
    /// Namespace declarations (`xmlns` -> `None`, `xmlns:p` -> `Some("p")`)
    /// declared directly on this element, in document order.
    pub ns_decls: Vec<(Option<Arc<str>>, Arc<str>)>,
    /// Child nodes (elements and text).
    pub children: Vec<XmlNode>,
}

/// A parsed XML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlDoc {
    /// The single root element.
    pub root: XmlElement,
}

/// An XML fragment with its top-level nodes in input order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlFragment {
    /// Top-level elements and text.
    pub nodes: Vec<XmlNode>,
}

/// A position in the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlPos {
    /// Line number, starting at 1.
    pub line: usize,
    /// Column number, starting at 1.
    pub column: usize,
    /// Character offset, starting at 0.
    pub offset: usize,
}

impl fmt::Display for XmlPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{} ({})", self.line, self.column, self.offset)
    }
}

/// Errors from XML decoding and parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlError {
    /// XML syntax or well-formedness error.
    Syntax {
        /// Start of the error span.
        start: XmlPos,
        /// End of the error span, exclusive.
        end: XmlPos,
        /// Error description.
        detail: Text,
    },
    /// Element nesting exceeded `max_depth`.
    Depth(usize),
    /// Entity expansion or declaration count exceeded configured bounds.
    EntityBudget,
    /// Total DOM node count or allocated string bytes exceeded configured bounds.
    DomBudget,
    /// Reference to an undeclared named entity.
    UnknownEntity {
        /// Start of the error span.
        start: XmlPos,
        /// End of the error span, exclusive.
        end: XmlPos,
        /// Name of the entity.
        name: Text,
    },
    /// Reference to an entity that the DTD declares as external
    /// (`SYSTEM` or `PUBLIC`). The parser never loads it.
    ExternalEntity {
        /// Start of the error span.
        start: XmlPos,
        /// End of the error span, exclusive.
        end: XmlPos,
        /// Name of the entity, after a `%` for a parameter entity.
        name: Text,
        /// The system identifier of the declaration.
        system_id: Text,
    },
    /// Input bytes are not valid UTF-8.
    NotUtf8 {
        /// First invalid byte.
        byte: u8,
        /// Byte offset of the first invalid byte.
        offset: usize,
    },
}

impl XmlError {
    /// Formats the error with Pandoc-style positions.
    pub fn format_pandoc(&self) -> Text {
        match self {
            XmlError::Syntax { start, end, detail } => format!("{start}-{end}: {detail}").into(),
            XmlError::UnknownEntity { start, end, name } => {
                format!("{start}-{end}: Unresolved entity &{name};").into()
            }
            XmlError::ExternalEntity {
                start, end, name, ..
            } => format!("{start}-{end}: Unresolved entity {}", reference(name)).into(),
            XmlError::Depth(limit) => {
                format!("XML nesting exceeded limit of {limit} levels").into()
            }
            XmlError::EntityBudget => "XML entity expansion exceeded limit".into(),
            XmlError::DomBudget => "XML DOM allocation exceeded limit".into(),
            XmlError::NotUtf8 { byte, .. } => {
                format!(
                    "Cannot decode byte '\\x{byte:02x}': Data.Text.Internal.Encoding: Invalid UTF-8 stream"
                ).into()
            }
        }
    }
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_pandoc())
    }
}

impl std::error::Error for XmlError {}

const MAX_SHOWN_SYSTEM_ID: usize = 200;

/// Returns the reference to the entity `name` as XML writes it: `&name;`,
/// or `%name;` for a parameter entity.
fn reference(name: &str) -> String {
    if name.starts_with('%') {
        format!("{name};")
    } else {
        format!("&{name};")
    }
}

impl XmlError {
    /// Returns the refusal for a reference to an external entity in the XML
    /// of a `format` file (for example `DOCX`), and `None` for each other
    /// error. Only native mode gives [`XmlError::ExternalEntity`], because
    /// only there [`XmlLimits::for_document`] sets [`ExternalEntities::Refuse`].
    pub fn native_refusal(&self, format: &str) -> Option<Error> {
        let XmlError::ExternalEntity {
            name, system_id, ..
        } = self
        else {
            return None;
        };
        let shown: String = system_id.chars().take(MAX_SHOWN_SYSTEM_ID).collect();
        let reference = reference(name);
        Some(Error::Parse(
            format!(
                "The {format} file uses the external entity {reference} (system identifier {shown:?}) in its XML. Weavon does not load external entities, so it refuses the file. Remove the DOCTYPE declaration and the entity reference from the XML."
            )
            .into(),
        ))
    }
}

/// Iterator over direct child elements of an [`XmlElement`].
#[derive(Clone)]
pub struct Elements<'a>(std::slice::Iter<'a, XmlNode>);

impl<'a> Iterator for Elements<'a> {
    type Item = &'a XmlElement;

    #[inline(never)]
    fn next(&mut self) -> Option<Self::Item> {
        for node in self.0.by_ref() {
            if let XmlNode::Element(el) = node {
                return Some(el);
            }
        }
        None
    }
}

/// Iterator over direct child elements matching a local name and optional namespace.
#[derive(Clone)]
pub struct FilteredElements<'a, 'b> {
    inner: std::slice::Iter<'a, XmlNode>,
    ns: Option<&'b str>,
    local: &'b str,
}

impl<'a> Iterator for FilteredElements<'a, '_> {
    type Item = &'a XmlElement;

    #[inline(never)]
    fn next(&mut self) -> Option<Self::Item> {
        for node in self.inner.by_ref() {
            if let XmlNode::Element(el) = node
                && el.name.local == self.local
                && (self.ns.is_none() || el.name.ns.as_deref() == self.ns)
            {
                return Some(el);
            }
        }
        None
    }
}

impl XmlElement {
    /// Returns the value of the first attribute with matching namespace URI and local name.
    pub fn attr(&self, ns: &str, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(q, _)| q.local == local && q.ns.as_deref() == Some(ns))
            .map(|(_, v)| v.as_str())
    }

    /// Returns the value of the first attribute with matching local name (ignoring namespace).
    pub fn attr_local(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(q, _)| q.local == local)
            .map(|(_, v)| v.as_str())
    }

    /// Returns the value of the first attribute with matching local name and no namespace.
    pub fn attr_unqualified(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(q, _)| q.local == local && q.ns.is_none())
            .map(|(_, v)| v.as_str())
    }

    /// Returns the first child element with matching namespace URI and local name.
    pub fn child(&self, ns: &str, local: &str) -> Option<&XmlElement> {
        self.children_ns(ns, local).next()
    }

    /// Returns the first child element with matching local name.
    pub fn child_local(&self, local: &str) -> Option<&XmlElement> {
        self.children_local(local).next()
    }

    /// Iterates over all child elements with matching namespace URI and local name.
    pub fn children_ns<'a, 'b>(&'a self, ns: &'b str, local: &'b str) -> FilteredElements<'a, 'b> {
        FilteredElements {
            inner: self.children.iter(),
            ns: Some(ns),
            local,
        }
    }

    /// Iterates over all child elements with matching local name.
    pub fn children_local<'a, 'b>(&'a self, local: &'b str) -> FilteredElements<'a, 'b> {
        FilteredElements {
            inner: self.children.iter(),
            ns: None,
            local,
        }
    }

    /// Iterates over all direct child elements.
    pub fn elements(&self) -> Elements<'_> {
        Elements(self.children.iter())
    }

    /// Concatenates all direct text children of this element.
    pub fn text(&self) -> Text {
        let mut out = Text::default();
        for node in &self.children {
            if let XmlNode::Text(t) = node {
                out.push_str(t);
            }
        }
        out
    }

    /// Concatenates all descendant text iteratively (never recurses on depth).
    pub fn all_text(&self) -> Text {
        let mut out = Text::default();
        let mut stack: Vec<&[XmlNode]> = vec![&self.children];
        while let Some(slice) = stack.pop() {
            if let Some((first, rest)) = slice.split_first() {
                if !rest.is_empty() {
                    stack.push(rest);
                }
                match first {
                    XmlNode::Text(t) => out.push_str(t),
                    XmlNode::Element(el) => {
                        if !el.children.is_empty() {
                            stack.push(&el.children);
                        }
                    }
                }
            }
        }
        out
    }

    /// Serializes this element and its subtree to XML iteratively.
    pub fn write_to(&self, out: &mut String) {
        enum Step<'a> {
            Element(&'a XmlElement),
            Text(&'a str),
            Close(&'a XmlElement),
        }
        let mut stack = vec![Step::Element(self)];
        while let Some(step) = stack.pop() {
            match step {
                Step::Text(t) => escape_xml_text(t, out),
                Step::Element(elem) => {
                    out.push('<');
                    write_qname(&elem.name, out);
                    for (prefix, uri) in &elem.ns_decls {
                        match prefix {
                            Some(p) => {
                                out.push_str(" xmlns:");
                                out.push_str(p);
                            }
                            None => out.push_str(" xmlns"),
                        }
                        out.push_str("=\"");
                        escape_xml_attr(uri, out);
                        out.push('"');
                    }
                    for (attr_name, value) in &elem.attrs {
                        out.push(' ');
                        write_qname(attr_name, out);
                        out.push_str("=\"");
                        escape_xml_attr(value, out);
                        out.push('"');
                    }
                    if elem.children.is_empty() {
                        out.push_str(" />");
                    } else {
                        out.push('>');
                        stack.push(Step::Close(elem));
                        for child in elem.children.iter().rev() {
                            match child {
                                XmlNode::Element(el) => stack.push(Step::Element(el)),
                                XmlNode::Text(t) => stack.push(Step::Text(t.as_str())),
                            }
                        }
                    }
                }
                Step::Close(elem) => {
                    out.push_str("</");
                    write_qname(&elem.name, out);
                    out.push('>');
                }
            }
        }
    }
}

fn write_qname(name: &QName, out: &mut String) {
    if let Some(prefix) = &name.prefix {
        out.push_str(prefix);
        out.push(':');
    }
    out.push_str(&name.local);
}

/// Returns `true` if `ch` is forbidden in XML 1.0 character data.
#[inline]
pub fn is_illegal_xml_1_0_char(ch: char) -> bool {
    matches!(
        ch,
        '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}'
    )
}

/// Strips characters forbidden by XML 1.0 in place (no-op when none are present).
pub fn strip_illegal_xml_1_0_chars(text: &mut String) {
    if text.chars().any(is_illegal_xml_1_0_char) {
        text.retain(|c| !is_illegal_xml_1_0_char(c));
    }
}

/// Escapes character data for XML text content, stripping illegal XML 1.0 control characters.
pub fn escape_xml_text(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if is_illegal_xml_1_0_char(c) => {}
            _ => out.push(ch),
        }
    }
}

/// Escapes character data for a double-quoted XML attribute value.
pub fn escape_xml_attr(text: &str, out: &mut String) {
    escape_xml_text_quot(text, out);
}

/// Escapes XML text, including double quotation marks.
pub fn escape_xml_text_quot(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if is_illegal_xml_1_0_char(c) => {}
            _ => out.push(ch),
        }
    }
}

/// Escapes XML text, including `"` as `&quot;` and `'` as `&#39;`, and strips
/// the characters that XML 1.0 forbids.
pub fn escape_xml_text_apos(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if is_illegal_xml_1_0_char(c) => {}
            _ => out.push(ch),
        }
    }
}

/// Decodes strict UTF-8 bytes, stripping an optional UTF-8 BOM.
pub fn decode_utf8(bytes: &[u8]) -> Result<&str, XmlError> {
    let stripped = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let bom_len = bytes.len() - stripped.len();
    std::str::from_utf8(stripped).map_err(|err| {
        let idx = err.valid_up_to();
        let byte = stripped.get(idx).copied().unwrap_or(0);
        XmlError::NotUtf8 {
            byte,
            offset: bom_len + idx,
        }
    })
}

/// Releases a tree of [`XmlNode`] values iteratively without overflowing the
/// call stack on deeply nested XML documents.
pub fn drop_nodes(mut nodes: Vec<XmlNode>) {
    while let Some(node) = nodes.pop() {
        if let XmlNode::Element(mut element) = node {
            nodes.append(&mut element.children);
        }
    }
}

/// Validates an XML namespace binding (`xmlns="..."` when `prefix` is `None`,
/// or `xmlns:prefix="..."` when `Some(prefix)`) against the XML Namespaces 1.0
/// reserved-prefix and reserved-URI rules.
pub fn check_xmlns_binding(prefix: Option<&str>, uri: &str) -> Result<(), &'static str> {
    match prefix {
        None => {
            if uri == XML_NS_URI || uri == XMLNS_NS_URI {
                return Err("reserved namespace URI cannot be bound to default namespace");
            }
        }
        Some("") => return Err("empty namespace prefix"),
        Some("xmlns") => return Err("prefix 'xmlns' cannot be declared"),
        Some("xml") => {
            if uri != XML_NS_URI {
                return Err(
                    "prefix 'xml' can only be bound to http://www.w3.org/XML/1998/namespace",
                );
            }
        }
        Some(_) => {
            if uri == XML_NS_URI || uri == XMLNS_NS_URI {
                return Err("reserved namespace URI cannot be bound to prefix");
            }
        }
    }
    Ok(())
}

/// Parses an XML document string into an [`XmlDoc`] within `limits`.
pub fn parse(input: &str, limits: &XmlLimits, options: XmlOptions) -> Result<XmlDoc, XmlError> {
    parse_with_namespaces(input, limits, options, &[])
}

/// Parses an XML document string into an [`XmlDoc`] within `limits`,
/// pre-binding `default_namespaces` (`(prefix, uri)`) in the initial namespace
/// scope so well-known undeclared prefixes (such as OOXML `a14`) resolve
/// cleanly while keeping general XML namespace checking strict.
pub fn parse_with_namespaces(
    input: &str,
    limits: &XmlLimits,
    options: XmlOptions,
    default_namespaces: &[(&str, &str)],
) -> Result<XmlDoc, XmlError> {
    let input = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let mut nodes = parse_nodes(input, limits, options, false, None, default_namespaces)?;
    match nodes.pop() {
        Some(XmlNode::Element(root)) => Ok(XmlDoc { root }),
        _ => Err(syntax_at(
            input,
            input.len()..input.len(),
            "missing root element",
        )),
    }
}

/// Parses zero or more top-level text and element nodes with one shared budget.
pub fn parse_fragment(
    input: &str,
    limits: &XmlLimits,
    options: XmlOptions,
) -> Result<XmlFragment, XmlError> {
    parse_nodes(input, limits, options, true, None, &[]).map(|nodes| XmlFragment { nodes })
}

/// Parses zero or more top-level text and element nodes with one shared budget,
/// notifying `on_pi` for each processing instruction with `(parent_element, target, content)`.
///
/// `parent_element` is the 0-based pre-order index of the containing element in the
/// returned fragment, or `None` when the instruction appears at the top level.
pub fn parse_fragment_with_pi<F>(
    input: &str,
    limits: &XmlLimits,
    options: XmlOptions,
    mut on_pi: F,
) -> Result<XmlFragment, XmlError>
where
    F: FnMut(Option<usize>, &str, &str),
{
    parse_nodes(input, limits, options, true, Some(&mut on_pi), &[])
        .map(|nodes| XmlFragment { nodes })
}

type PiCallback<'pi> = &'pi mut dyn FnMut(Option<usize>, &str, &str);

fn parse_nodes(
    input: &str,
    limits: &XmlLimits,
    options: XmlOptions,
    fragment: bool,
    on_pi: Option<PiCallback<'_>>,
    default_namespaces: &[(&str, &str)],
) -> Result<Vec<XmlNode>, XmlError> {
    if let Some((idx, ch)) = first_invalid_xml_char(input) {
        return Err(syntax_at(
            input,
            idx..idx + ch.len_utf8(),
            "invalid XML 1.0 character",
        ));
    }
    let mut parser = Parser::new(
        input,
        limits.clone(),
        options,
        fragment,
        on_pi,
        default_namespaces,
    );
    parser.parse_stream(input, 0, None)?;
    limits.commit(parser.dom_bytes);
    Ok(parser.nodes)
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn position(input: &str, byte_offset: usize) -> XmlPos {
    let prefix = &input[..floor_char_boundary(input, byte_offset)];
    let mut pos = XmlPos {
        line: 1,
        column: 1,
        offset: 0,
    };
    for ch in prefix.chars() {
        pos.offset += 1;
        if ch == '\n' {
            pos.line += 1;
            pos.column = 1;
        } else {
            pos.column += 1;
        }
    }
    pos
}

fn syntax_at(input: &str, span: Range<usize>, detail: impl Into<Text>) -> XmlError {
    XmlError::Syntax {
        start: position(input, span.start),
        end: position(input, span.end),
        detail: detail.into(),
    }
}

/// Counts `=` bytes outside quoted attribute values so values containing many
/// `=` characters do not inflate attribute-count estimates.
fn count_unquoted_eq(bytes: &[u8]) -> usize {
    let mut count = 0usize;
    let mut quote: Option<u8> = None;
    for &b in bytes {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'=' {
            count += 1;
        }
    }
    count
}

struct OpenElement {
    element: XmlElement,
    bound_prefixes: Vec<Option<Arc<str>>>,
    /// The index of the first child of this element in `Parser::pending`.
    children_start: usize,
    /// 0-based pre-order element index assigned when this element opened.
    element_id: usize,
}

type NsBindings = Vec<(Option<Arc<str>>, Vec<Arc<str>>)>;

struct Parser<'a, 'pi> {
    root_input: &'a str,
    limits: XmlLimits,
    options: XmlOptions,
    stack: Vec<OpenElement>,
    /// The children of all open elements, the innermost last. A closed
    /// element moves its children to a vector of the exact size, which
    /// saves the growth copies and the spare capacity of each element.
    pending: Vec<XmlNode>,
    nodes: Vec<XmlNode>,
    fragment: bool,
    element_count: usize,
    on_pi: Option<PiCallback<'pi>>,
    namespaces: NsBindings,
    interned: Vec<Arc<str>>,
    entities: BTreeMap<Text, Text>,
    external_system_ids: BTreeMap<Text, Text>,
    /// The parameter entities under [`ExternalEntities::Refuse`]: the system
    /// identifier of an external one, `None` for an internal one.
    parameter_entities: BTreeMap<Text, Option<Text>>,
    entity_bytes: usize,
    dom_budget: usize,
    dom_bytes: usize,
    expanding: Vec<Text>,
    seen_doctype: bool,
    /// Changes each time a namespace binding starts or ends.
    ns_generation: u64,
    /// The last prefix that [`Parser::resolve_prefix`] resolved, its
    /// namespace, and the `ns_generation` of that resolution.
    prefix_cache: Option<(Arc<str>, Option<Arc<str>>, u64)>,
}

impl<'a, 'pi> Parser<'a, 'pi> {
    fn new(
        root_input: &'a str,
        limits: XmlLimits,
        options: XmlOptions,
        fragment: bool,
        on_pi: Option<PiCallback<'pi>>,
        default_namespaces: &[(&str, &str)],
    ) -> Self {
        let dom_budget = limits.remaining();
        let mut parser = Self {
            root_input,
            limits,
            options,
            stack: Vec::new(),
            pending: Vec::new(),
            nodes: Vec::new(),
            fragment,
            element_count: 0,
            on_pi,
            namespaces: Vec::new(),
            interned: Vec::new(),
            entities: BTreeMap::new(),
            external_system_ids: BTreeMap::new(),
            parameter_entities: BTreeMap::new(),
            entity_bytes: 0,
            dom_budget,
            dom_bytes: 0,
            expanding: Vec::new(),
            seen_doctype: false,
            ns_generation: 0,
            prefix_cache: None,
        };
        let xml_prefix: Arc<str> = Arc::from("xml");
        let xml_uri: Arc<str> = Arc::from(XML_NS_URI);
        parser.interned.push(Arc::clone(&xml_uri));
        parser.interned.push(Arc::clone(&xml_prefix));
        parser.namespaces.push((Some(xml_prefix), vec![xml_uri]));
        for &(prefix, uri) in default_namespaces {
            if prefix.is_empty()
                || uri.is_empty()
                || matches!(prefix, "xml" | "xmlns")
                || parser
                    .namespaces
                    .iter()
                    .any(|(k, _)| k.as_deref() == Some(prefix))
            {
                continue;
            }
            let p: Arc<str> = Arc::from(prefix);
            let u: Arc<str> = Arc::from(uri);
            parser.interned.push(Arc::clone(&u));
            parser.interned.push(Arc::clone(&p));
            parser.namespaces.push((Some(p), vec![u]));
        }
        parser
    }

    fn push_ns(&mut self, prefix: Option<Arc<str>>, uri: Arc<str>) {
        if let Some((_, uris)) = self.namespaces.iter_mut().find(|(k, _)| *k == prefix) {
            uris.push(uri);
        } else {
            self.namespaces.push((prefix, vec![uri]));
        }
    }

    fn charge_dom(&mut self, bytes: usize) -> Result<(), XmlError> {
        self.dom_bytes = self.dom_bytes.saturating_add(bytes);
        if self.dom_bytes > self.dom_budget {
            return Err(XmlError::DomBudget);
        }
        Ok(())
    }

    fn intern(&mut self, s: &str) -> Result<Arc<str>, XmlError> {
        match self.interned.binary_search_by(|a| a.as_ref().cmp(s)) {
            Ok(i) => Ok(Arc::clone(&self.interned[i])),
            Err(i) => {
                self.charge_dom(SHARED_STR_BYTES.saturating_add(s.len()))?;
                let arc: Arc<str> = Arc::from(s);
                self.interned.insert(i, Arc::clone(&arc));
                Ok(arc)
            }
        }
    }

    fn syntax_span(&self, span: Range<usize>, detail: impl AsRef<str>) -> XmlError {
        self.syntax_span_str(span, detail.as_ref())
    }

    #[cold]
    #[inline(never)]
    fn syntax_span_str(&self, span: Range<usize>, detail: &str) -> XmlError {
        syntax_at(self.root_input, span, detail)
    }

    fn unknown_entity(&self, span: &Range<usize>, name: &str) -> XmlError {
        let start = position(self.root_input, span.start);
        let end = position(self.root_input, span.end);
        match self.external_system_ids.get(name) {
            Some(system_id) => XmlError::ExternalEntity {
                start,
                end,
                name: Text::from(name),
                system_id: system_id.clone(),
            },
            None => XmlError::UnknownEntity {
                start,
                end,
                name: Text::from(name),
            },
        }
    }

    fn lookup_entity(&mut self, name: &str) -> Result<Option<&'static str>, XmlError> {
        // The longest HTML entity name has 31 characters before its semicolon.
        if self.options.html_entities
            && name.len() <= 31
            && let Some(value) = named_entity(&format!("{name};"))
        {
            return Ok(Some(value));
        }
        let value = self.options.extra_entities.and_then(|lookup| lookup(name));
        if let Some(value) = value {
            self.charge_entity_bytes(value.len())?;
        }
        Ok(value)
    }

    fn parse_stream(
        &mut self,
        src: &str,
        entity_depth: usize,
        origin: Option<Range<usize>>,
    ) -> Result<(), XmlError> {
        if entity_depth > MAX_ENTITY_DEPTH {
            return Err(XmlError::EntityBudget);
        }
        let input = if origin.is_none() {
            src.strip_prefix('\u{FEFF}').unwrap_or(src)
        } else {
            src
        };
        let bom_len = src.len() - input.len();
        let mut reader = Scanner::new(input.as_bytes());
        let base_depth = self.stack.len();
        loop {
            let start = reader.position() + bom_len;
            let event = reader.read();
            let end = reader.position() + bom_len;
            let span = origin.clone().unwrap_or(start..end);
            let event = event.map_err(|error| {
                let at = if matches!(error, xml_scan::Error::DoctypeName) {
                    end - 1
                } else {
                    start
                };
                self.syntax_span(origin.clone().unwrap_or(at..end), error.message())
            })?;
            let body = &input[event.body];
            match event.kind {
                Kind::Start | Kind::Empty => {
                    self.on_start(body, &span, event.kind == Kind::Empty)?
                }
                Kind::End => self.on_end(xml_scan::end_name(body), span, base_depth)?,
                Kind::Text => {
                    if body.starts_with('&') {
                        return Err(self.syntax_span(
                            span,
                            "entity or character reference not closed: `;` not found before end of input",
                        ));
                    }
                    self.push_text(&xml_scan::normalize_text(body), &span)?;
                }
                Kind::CData => self.push_text(body, &span)?,
                Kind::Reference => self.on_general_ref(body, span, entity_depth)?,
                Kind::Doctype => {
                    if entity_depth > 0 {
                        return Err(self.syntax_span(span, "DOCTYPE not allowed inside entity"));
                    }
                    if self.seen_doctype
                        || !self.stack.is_empty()
                        || self.nodes.iter().any(
                            |node| !matches!(node, XmlNode::Text(text) if is_xml_whitespace(text)),
                        )
                    {
                        return Err(self.syntax_span(span, "unexpected DOCTYPE"));
                    }
                    self.seen_doctype = true;
                    self.parse_doctype(body, span)?;
                }
                Kind::Comment => {
                    if let Some(at) = body
                        .find("--")
                        .or_else(|| body.ends_with('-').then(|| body.len() - 1))
                    {
                        let at = start + "<!--".len() + at;
                        return Err(self.syntax_span(
                            origin.clone().unwrap_or(at..end),
                            "forbidden string `--` was found in a comment",
                        ));
                    }
                }
                Kind::Declaration => {}
                Kind::Pi => {
                    if let Some(on_pi) = self.on_pi.as_deref_mut() {
                        let (target, content) = xml_scan::split_name(body);
                        let content = content.trim_start_matches([' ', '\t', '\r', '\n']);
                        let parent = self.stack.last().map(|open| open.element_id);
                        on_pi(parent, target, content);
                    }
                }
                Kind::Eof => {
                    if self.stack.len() > base_depth
                        && let Some(open) = self.stack.last()
                    {
                        return Err(self.syntax_span(
                            span,
                            format!("unclosed element <{}>", open.element.name.local),
                        ));
                    }
                    return Ok(());
                }
            }
        }
    }

    fn on_start(&mut self, tag: &str, span: &Range<usize>, empty: bool) -> Result<(), XmlError> {
        if !self.fragment && !self.nodes.is_empty() {
            return Err(self.syntax_span(span.clone(), "multiple root elements"));
        }
        if self.stack.len() >= self.limits.max_depth {
            return Err(XmlError::Depth(self.limits.max_depth));
        }

        let (raw_name, raw_attrs) = xml_scan::split_name(tag);
        if raw_name.is_empty() {
            return Err(self.syntax_span(span.clone(), "empty element name"));
        }
        if !self.fragment && !xml_scan::is_name(raw_name) {
            return Err(self.syntax_span(span.clone(), "invalid element name"));
        }

        let mut ns_decls: Vec<(Option<Arc<str>>, Arc<str>)> = Vec::new();
        let mut bound_prefixes: Vec<Option<Arc<str>>> = Vec::new();
        // The attributes keep the raw name in `local` until the namespace
        // declarations of the whole tag are known.
        let mut attrs: Vec<(QName, Text)> = Vec::new();

        let attr_bound = count_unquoted_eq(raw_attrs.as_bytes());
        let mut attributes = Attributes::new(tag, raw_name.len());
        let mut names = AttributeNames::new(tag);
        while let Some(attr) = attributes.read().map_err(|error| {
            self.syntax_span(
                span.clone(),
                format!("position {}: malformed attribute", error.at),
            )
        })? {
            if let Some(previous) = names.insert(&attr) {
                return Err(self.syntax_span(
                    span.clone(),
                    format!(
                        "position {}: duplicated attribute, previous declaration at position {previous}",
                        attr.at,
                    ),
                ));
            }
            let key = attr.name;
            if !self.fragment && !xml_scan::is_name(key) {
                return Err(self.syntax_span(span.clone(), "invalid attribute name"));
            }
            if !self.fragment && attr.value.contains('<') {
                return Err(self.syntax_span(span.clone(), "unescaped '<' in attribute"));
            }
            let value = self.expand_attr_value(attr.value, span)?;
            if value.len() > self.limits.max_attr_bytes {
                return Err(XmlError::EntityBudget);
            }
            if key == "xmlns" {
                if let Err(msg) = check_xmlns_binding(None, &value) {
                    return Err(self.syntax_span(span.clone(), msg));
                }
                let uri = self.intern(&value)?;
                self.charge_dom(NS_DECL_BYTES)?;
                self.push_ns(None, Arc::clone(&uri));
                bound_prefixes.push(None);
                self.ns_generation += 1;
                ns_decls.push((None, uri));
            } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                if let Err(msg) = check_xmlns_binding(Some(prefix), &value) {
                    return Err(self.syntax_span(span.clone(), msg));
                }
                let p = self.intern(prefix)?;
                let uri = self.intern(&value)?;
                self.charge_dom(NS_DECL_BYTES)?;
                self.push_ns(Some(Arc::clone(&p)), Arc::clone(&uri));
                bound_prefixes.push(Some(Arc::clone(&p)));
                self.ns_generation += 1;
                ns_decls.push((Some(p), uri));
            } else {
                self.charge_dom(ATTR_BYTES + key.len().saturating_add(value.len()))?;
                if attrs.capacity() == 0 {
                    attrs.reserve_exact(attr_bound.min(INITIAL_ATTR_RESERVE_MAX));
                }
                let raw = QName {
                    ns: None,
                    prefix: None,
                    local: Text::from(key),
                };
                attrs.push((raw, value));
            }
        }

        let elem_name = self.resolve_qname(raw_name, span)?;
        self.charge_dom(NODE_BYTES + elem_name.local.len())?;
        for (name, _) in &mut attrs {
            self.resolve_attr_qname(name, span)?;
        }
        self.check_duplicate_resolved_attrs(&attrs, span)?;

        let element = XmlElement {
            name: elem_name,
            attrs,
            ns_decls,
            children: Vec::new(),
        };
        let element_id = self.element_count;
        self.element_count += 1;
        self.stack.push(OpenElement {
            element,
            bound_prefixes,
            children_start: self.pending.len(),
            element_id,
        });
        if empty {
            self.pop_element();
        }
        Ok(())
    }

    fn on_end(
        &mut self,
        raw_end: &str,
        span: Range<usize>,
        base_depth: usize,
    ) -> Result<(), XmlError> {
        let (prefix, local) = raw_end
            .split_once(':')
            .map_or((None, raw_end), |(p, l)| (Some(p), l));
        if self.stack.len() > base_depth
            && let Some(open) = self.stack.last()
            && open.element.name.local == local
            && open.element.name.prefix.as_deref() == prefix
        {
            self.pop_element();
            return Ok(());
        }
        Err(self.syntax_span(span, format!("Unexpected close tag {raw_end}")))
    }

    fn pop_element(&mut self) {
        if let Some(open) = self.stack.pop() {
            for prefix in &open.bound_prefixes {
                if let Some((_, uris)) = self.namespaces.iter_mut().find(|(k, _)| k == prefix) {
                    uris.pop();
                }
            }
            if !open.bound_prefixes.is_empty() {
                self.ns_generation += 1;
            }
            let mut element = open.element;
            element.children = self.pending.drain(open.children_start..).collect();
            self.children().push(XmlNode::Element(element));
        }
    }

    fn push_text(&mut self, text: &str, span: &Range<usize>) -> Result<(), XmlError> {
        if text.is_empty() {
            return Ok(());
        }
        if first_invalid_xml_char(text).is_some() {
            return Err(self.syntax_span(span.clone(), "invalid XML 1.0 character in text"));
        }
        if !self.fragment && self.stack.is_empty() {
            if is_xml_whitespace(text) {
                return Ok(());
            }
            return Err(self.syntax_span(span.clone(), "character data outside root element"));
        }
        let adding_node = !matches!(self.last_child(), Some(XmlNode::Text(_)));
        self.charge_dom(usize::from(adding_node) * NODE_BYTES + text.len())?;
        if let Some(XmlNode::Text(prev)) = self.last_child() {
            prev.push_str(text);
        } else {
            self.children().push(XmlNode::Text(Text::from(text)));
        }
        Ok(())
    }

    /// The vector that takes the next child: `pending` in an element,
    /// else the top-level nodes.
    fn children(&mut self) -> &mut Vec<XmlNode> {
        if self.stack.is_empty() {
            &mut self.nodes
        } else {
            &mut self.pending
        }
    }

    /// The last child of the innermost open element, or the last top-level node.
    fn last_child(&mut self) -> Option<&mut XmlNode> {
        match self.stack.last() {
            Some(open) => self.pending[open.children_start..].last_mut(),
            None => self.nodes.last_mut(),
        }
    }

    fn on_general_ref(
        &mut self,
        name: &str,
        span: Range<usize>,
        entity_depth: usize,
    ) -> Result<(), XmlError> {
        if let Some(resolved) = resolve_builtin_or_char_ref(name) {
            let resolved = resolved.map_err(|msg| self.syntax_span(span.clone(), msg))?;
            self.push_text(&resolved, &span)?;
            return Ok(());
        }
        if let Some(replacement) = self.entities.get(name).cloned() {
            if self.expanding.iter().any(|k| k.as_str() == name) {
                return Err(self.syntax_span(span.clone(), format!("recursive entity &{name};")));
            }
            self.charge_entity_bytes(replacement.len())?;
            let key = Text::from(name);
            self.expanding.push(key);
            let res = if replacement.contains('<') || replacement.contains('&') {
                self.parse_stream(&replacement, entity_depth + 1, Some(span))
            } else {
                self.push_text(&replacement, &span)
            };
            self.expanding.pop();
            return res;
        }
        if let Some(val) = self.lookup_entity(name)? {
            self.push_text(val, &span)?;
            return Ok(());
        }
        Err(self.unknown_entity(&span, name))
    }

    fn expand_attr_value(&mut self, raw: &str, span: &Range<usize>) -> Result<Text, XmlError> {
        if first_invalid_xml_char(raw).is_some() {
            return Err(self.syntax_span(span.clone(), "invalid XML 1.0 character in attribute"));
        }
        if !raw.contains('&') {
            return Ok(Text::from(raw));
        }
        let mut out = String::with_capacity(raw.len());
        self.expand_attr_into(raw, span, 0, &mut out)?;
        Ok(out.into())
    }

    fn expand_attr_into(
        &mut self,
        raw: &str,
        span: &Range<usize>,
        depth: usize,
        out: &mut String,
    ) -> Result<(), XmlError> {
        if depth > MAX_ENTITY_DEPTH {
            return Err(XmlError::EntityBudget);
        }
        let mut rest = raw;
        while let Some(amp) = rest.find('&') {
            out.push_str(&rest[..amp]);
            let after_amp = &rest[amp + 1..];
            let Some(semi) = after_amp.find(';') else {
                return Err(
                    self.syntax_span(span.clone(), "unterminated entity reference in attribute")
                );
            };
            let name = &after_amp[..semi];
            rest = &after_amp[semi + 1..];
            if let Some(resolved) = resolve_builtin_or_char_ref(name) {
                let s = resolved.map_err(|msg| self.syntax_span(span.clone(), msg))?;
                out.push_str(&s);
            } else if let Some(replacement) = self.entities.get(name).cloned() {
                if self.expanding.iter().any(|k| k.as_str() == name) {
                    return Err(
                        self.syntax_span(span.clone(), format!("recursive entity &{name};"))
                    );
                }
                self.charge_entity_bytes(replacement.len())?;
                if out.len().saturating_add(replacement.len()) > self.limits.max_attr_bytes {
                    return Err(XmlError::EntityBudget);
                }
                let key = Text::from(name);
                self.expanding.push(key);
                let r = self.expand_attr_into(&replacement, span, depth + 1, out);
                self.expanding.pop();
                r?;
            } else if let Some(val) = self.lookup_entity(name)? {
                if out.len().saturating_add(val.len()) > self.limits.max_attr_bytes {
                    return Err(XmlError::EntityBudget);
                }
                if first_invalid_xml_char(val).is_some() {
                    return Err(
                        self.syntax_span(span.clone(), "invalid XML 1.0 character in attribute")
                    );
                }
                out.push_str(val);
            } else {
                return Err(self.unknown_entity(span, name));
            }
            if out.len() > self.limits.max_attr_bytes {
                return Err(XmlError::EntityBudget);
            }
        }
        out.push_str(rest);
        Ok(())
    }

    fn charge_entity_bytes(&mut self, added: usize) -> Result<(), XmlError> {
        self.entity_bytes = self.entity_bytes.saturating_add(added);
        if self.entity_bytes > self.limits.max_entity_bytes {
            return Err(XmlError::EntityBudget);
        }
        Ok(())
    }

    /// Checks that no two resolved attributes on the same start tag share the
    /// same `(ns_uri, local_name)` pair (XML Namespaces 1.0 §6.3).
    fn check_duplicate_resolved_attrs(
        &self,
        attrs: &[(QName, Text)],
        span: &Range<usize>,
    ) -> Result<(), XmlError> {
        if attrs.len() <= 1 {
            return Ok(());
        }
        if attrs.len() <= LINEAR_ATTR_CHECK_MAX {
            for i in 1..attrs.len() {
                let (name, _) = &attrs[i];
                let Some(ns) = &name.ns else {
                    continue;
                };
                for (prev, _) in &attrs[..i] {
                    if prev.ns.as_ref().is_some_and(|p_ns| p_ns == ns) && prev.local == name.local {
                        return Err(self.syntax_span(
                            span.clone(),
                            format!("duplicated attribute {}", name.local),
                        ));
                    }
                }
            }
        } else {
            let mut seen: Vec<(&str, &str)> = Vec::with_capacity(attrs.len());
            for (name, _) in attrs {
                let Some(ns) = name.ns.as_deref() else {
                    continue;
                };
                let key = (ns, name.local.as_str());
                match seen.binary_search(&key) {
                    Ok(_) => {
                        return Err(self.syntax_span(
                            span.clone(),
                            format!("duplicated attribute {}", name.local),
                        ));
                    }
                    Err(pos) => seen.insert(pos, key),
                }
            }
        }
        Ok(())
    }

    /// Resolves an attribute name that holds the raw name in `local`, as
    /// [`Parser::resolve_qname`] does. The local part stays in its buffer.
    fn resolve_attr_qname(
        &mut self,
        name: &mut QName,
        span: &Range<usize>,
    ) -> Result<(), XmlError> {
        if let Some(colon) = name.local.find(':') {
            let prefix = &name.local[..colon];
            let local = &name.local[colon + 1..];
            if prefix.is_empty() {
                return Err(self.syntax_span(span.clone(), "empty namespace prefix"));
            }
            if local.is_empty() {
                return Err(self.syntax_span(span.clone(), "empty attribute local name"));
            }
            if !self.fragment && local.contains(':') {
                return Err(self.syntax_span(span.clone(), "multiple colons in attribute name"));
            }
            let (p, ns) = self.resolve_prefix(prefix, span)?;
            name.ns = ns;
            name.prefix = Some(p);
            name.local.replace_range(..=colon, "");
        }
        Ok(())
    }

    /// Interns `prefix` and returns it with its current namespace URI, if
    /// any. Most names of a document use one prefix, so the last result
    /// is kept until a namespace binding changes.
    fn resolve_prefix(
        &mut self,
        prefix: &str,
        span: &Range<usize>,
    ) -> Result<(Arc<str>, Option<Arc<str>>), XmlError> {
        if let Some((p, ns, generation)) = &self.prefix_cache
            && *generation == self.ns_generation
            && **p == *prefix
        {
            if !self.fragment && ns.is_none() {
                return Err(self.syntax_span(
                    span.clone(),
                    format!("undeclared namespace prefix '{prefix}'"),
                ));
            }
            return Ok((Arc::clone(p), ns.clone()));
        }
        let p = self.intern(prefix)?;
        let ns = self
            .namespaces
            .iter()
            .find(|(k, _)| k.as_deref() == Some(p.as_ref()))
            .and_then(|(_, v)| v.last())
            .filter(|u| !u.is_empty())
            .cloned();
        if !self.fragment && ns.is_none() {
            return Err(self.syntax_span(
                span.clone(),
                format!("undeclared namespace prefix '{prefix}'"),
            ));
        }
        self.prefix_cache = Some((Arc::clone(&p), ns.clone(), self.ns_generation));
        Ok((p, ns))
    }

    /// Resolves an element name. Unprefixed attributes do not inherit the
    /// default namespace in XML, so [`Parser::resolve_attr_qname`] resolves them.
    fn resolve_qname(&mut self, raw: &str, span: &Range<usize>) -> Result<QName, XmlError> {
        let (prefix, ns, local) = match raw.split_once(':') {
            Some((prefix, local)) => {
                if prefix.is_empty() {
                    return Err(self.syntax_span(span.clone(), "empty namespace prefix"));
                }
                if prefix == "xmlns" {
                    return Err(self.syntax_span(
                        span.clone(),
                        "reserved 'xmlns' prefix is not allowed on an element name",
                    ));
                }
                if local.is_empty() {
                    return Err(self.syntax_span(span.clone(), "empty element local name"));
                }
                if !self.fragment && local.contains(':') {
                    return Err(self.syntax_span(span.clone(), "multiple colons in element name"));
                }
                let (p, ns) = self.resolve_prefix(prefix, span)?;
                (Some(p), ns, local)
            }
            None => {
                let ns = self
                    .namespaces
                    .iter()
                    .find(|(k, _)| k.is_none())
                    .and_then(|(_, v)| v.last())
                    .filter(|u| !u.is_empty())
                    .cloned();
                (None, ns, raw)
            }
        };
        Ok(QName {
            ns,
            prefix,
            local: Text::from(local),
        })
    }

    /// Parses internal DTD subset `[ ... ]` for `<!ENTITY name "value">`
    /// declarations while ignoring external `PUBLIC`/`SYSTEM` identifiers.
    fn parse_doctype(&mut self, raw: &str, span: Range<usize>) -> Result<(), XmlError> {
        // Locate internal subset `[ ... ]` outside quotes.
        let bytes = raw.as_bytes();
        let mut i = 0usize;
        let mut subset_start = None;
        while i < bytes.len() {
            match bytes[i] {
                b'"' | b'\'' => {
                    let q = bytes[i];
                    i += 1;
                    while i < bytes.len() && bytes[i] != q {
                        i += 1;
                    }
                    i += 1;
                }
                b'[' => {
                    subset_start = Some(i + 1);
                    break;
                }
                _ => i += 1,
            }
        }
        let Some(start) = subset_start else {
            return Ok(());
        };
        // Find matching closing `]` scanning from the end.
        let Some(rel_end) = raw[start..].rfind(']') else {
            return Err(self.syntax_span(span, "unclosed DOCTYPE internal subset"));
        };
        let subset = &raw[start..start + rel_end];
        let mut cur = subset;
        loop {
            let at = cur.find('<').unwrap_or(cur.len());
            self.check_parameter_references(&cur[..at], &span)?;
            if at == cur.len() {
                break;
            }
            cur = &cur[at..];
            let Some(length) = xml_scan::dtd_markup_len(cur.as_bytes()) else {
                return Err(self.syntax_span(span, "unclosed markup in DTD"));
            };
            let (markup, next) = cur.split_at(length);
            cur = next;
            let Some(rest) = markup.strip_prefix("<!ENTITY").filter(|rest| {
                rest.as_bytes()
                    .first()
                    .is_some_and(|&b| xml_scan::is_space(b))
            }) else {
                continue;
            };
            let rest = rest.trim_start();
            if let Some(parameter) = rest.strip_prefix('%') {
                if self.limits.external_entities == ExternalEntities::Refuse {
                    self.declare_parameter(parameter)?;
                }
                continue;
            }
            let (name, after_name) = xml_scan::split_name(rest);
            let after_name = after_name.trim_start();
            let Some(&quote @ (b'"' | b'\'')) = after_name.as_bytes().first() else {
                if self.limits.external_entities == ExternalEntities::Refuse
                    && let Some(system_id) = system_literal(after_name)
                {
                    self.declare(name, system_id, true)?;
                }
                continue;
            };
            let body = &after_name[1..];
            if let Some(end_q) = body.find(char::from(quote)) {
                self.declare(name, &body[..end_q], false)?;
            }
        }
        Ok(())
    }

    /// Binds the parameter entity of the declaration text after `%`. The
    /// first declaration of a name binds it.
    fn declare_parameter(&mut self, declaration: &str) -> Result<(), XmlError> {
        let (name, after_name) = xml_scan::split_name(declaration.trim_start());
        let after_name = after_name.trim_start();
        let system_id = if after_name.starts_with(['"', '\'']) {
            None
        } else {
            let Some(system_id) = system_literal(after_name) else {
                return Ok(());
            };
            Some(system_id)
        };
        if self.parameter_entities.contains_key(name) {
            return Ok(());
        }
        let declared =
            self.entities.len() + self.external_system_ids.len() + self.parameter_entities.len();
        if declared >= self.limits.max_entities {
            return Err(XmlError::EntityBudget);
        }
        self.charge_dom(ENTITY_BYTES + name.len().saturating_add(system_id.map_or(0, str::len)))?;
        self.parameter_entities
            .insert(Text::from(name), system_id.map(Text::from));
        Ok(())
    }

    /// Returns an [`XmlError::ExternalEntity`] when `text`, which is between
    /// the declarations of the internal subset, references an external
    /// parameter entity.
    fn check_parameter_references(&self, text: &str, span: &Range<usize>) -> Result<(), XmlError> {
        let mut rest = text;
        while let Some(at) = rest.find('%') {
            rest = &rest[at + 1..];
            if let Some((name, _)) = rest.split_once(';')
                && let Some(Some(system_id)) = self.parameter_entities.get(name)
            {
                return Err(XmlError::ExternalEntity {
                    start: position(self.root_input, span.start),
                    end: position(self.root_input, span.end),
                    name: format!("%{name}").into(),
                    system_id: system_id.clone(),
                });
            }
        }
        Ok(())
    }

    /// Binds `name` to an internal value or to the system identifier of an
    /// external declaration. XML 1.0 section 4.2 binds the first declaration
    /// of a name.
    fn declare(&mut self, name: &str, value: &str, external: bool) -> Result<(), XmlError> {
        if self.entities.contains_key(name) || self.external_system_ids.contains_key(name) {
            return Ok(());
        }
        if self.entities.len() + self.external_system_ids.len() >= self.limits.max_entities {
            return Err(XmlError::EntityBudget);
        }
        self.charge_dom(ENTITY_BYTES + name.len().saturating_add(value.len()))?;
        let table = if external {
            &mut self.external_system_ids
        } else {
            &mut self.entities
        };
        table.insert(Text::from(name), Text::from(value));
        Ok(())
    }
}

/// Returns the system literal of an external entity declaration that starts
/// with `SYSTEM "uri"` or `PUBLIC "id" "uri"`, as XML 1.0 rule 75 defines
/// them. Returns `None` for each other text, for example `SYSTEMX "uri"`.
fn system_literal(declaration: &str) -> Option<&str> {
    let (mut rest, literals) = match declaration.strip_prefix("SYSTEM") {
        Some(rest) => (rest, 1),
        None => (declaration.strip_prefix("PUBLIC")?, 2),
    };
    let mut literal = "";
    for _ in 0..literals {
        let after_space = rest.trim_start_matches([' ', '\t', '\n', '\r']);
        if after_space.len() == rest.len() {
            return None;
        }
        let quote @ ('"' | '\'') = after_space.chars().next()? else {
            return None;
        };
        let (body, after) = after_space[1..].split_once(quote)?;
        literal = body;
        rest = after;
    }
    Some(literal)
}

pub(crate) fn resolve_builtin_or_char_ref(name: &str) -> Option<Result<String, &'static str>> {
    match name {
        "amp" => Some(Ok("&".to_owned())),
        "lt" => Some(Ok("<".to_owned())),
        "gt" => Some(Ok(">".to_owned())),
        "quot" => Some(Ok("\"".to_owned())),
        "apos" => Some(Ok("'".to_owned())),
        _ if name.starts_with('#') => {
            let body = &name[1..];
            let parsed = if let Some(hex) = body.strip_prefix('x') {
                if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Some(Err("invalid hex character reference"));
                }
                u32::from_str_radix(hex, 16).ok()
            } else {
                if body.is_empty() || !body.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(Err("invalid decimal character reference"));
                }
                body.parse::<u32>().ok()
            };
            match parsed.and_then(char::from_u32) {
                Some(ch) if is_valid_xml_char(ch) => Some(Ok(ch.to_string())),
                _ => Some(Err("invalid XML character reference")),
            }
        }
        _ => None,
    }
}

fn is_xml_whitespace(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

/// Fast single-pass 32-byte SWAR scan for the first XML 1.0 illegal character
/// in a valid UTF-8 string.
pub fn first_invalid_xml_char(text: &str) -> Option<(usize, char)> {
    const LO: u64 = 0x2020_2020_2020_2020;
    const HI: u64 = 0x8080_8080_8080_8080;

    let bytes = text.as_bytes();
    let len = bytes.len();
    let (words, tail) = bytes.as_chunks::<8>();
    let (quads, rem_words) = words.as_chunks::<4>();

    for (qi, &[c0, c1, c2, c3]) in quads.iter().enumerate() {
        let w0 = u64::from_ne_bytes(c0);
        let w1 = u64::from_ne_bytes(c1);
        let w2 = u64::from_ne_bytes(c2);
        let w3 = u64::from_ne_bytes(c3);
        let bad = ((w0 | w0.wrapping_sub(LO))
            | (w1 | w1.wrapping_sub(LO))
            | (w2 | w2.wrapping_sub(LO))
            | (w3 | w3.wrapping_sub(LO)))
            & HI;
        if bad != 0
            && let Err(found) = check_xml_quad(bytes, qi * 32, [c0, c1, c2, c3], [w0, w1, w2, w3])
        {
            return Some(found);
        }
    }

    let rem_start = quads.len() * 32;
    for (wi, &chunk) in rem_words.iter().enumerate() {
        let w = u64::from_ne_bytes(chunk);
        if ((w | w.wrapping_sub(LO)) & HI) != 0
            && let Err(found) = check_xml_word(bytes, rem_start + wi * 8, chunk)
        {
            return Some(found);
        }
    }

    let tail_start = len - tail.len();
    check_xml_char_slice(bytes, tail_start, len)
}

#[inline(never)]
fn check_xml_quad(
    bytes: &[u8],
    base: usize,
    chunks: [[u8; 8]; 4],
    words: [u64; 4],
) -> Result<(), (usize, char)> {
    const LO: u64 = 0x2020_2020_2020_2020;
    const HI: u64 = 0x8080_8080_8080_8080;
    for k in 0..4 {
        let w = words[k];
        if ((w | w.wrapping_sub(LO)) & HI) != 0 {
            check_xml_word(bytes, base + k * 8, chunks[k])?;
        }
    }
    Ok(())
}

#[inline(always)]
fn check_xml_word(bytes: &[u8], base: usize, chunk: [u8; 8]) -> Result<(), (usize, char)> {
    for (j, &b) in chunk.iter().enumerate() {
        if b < 0x20 {
            if !matches!(b, 0x09 | 0x0A | 0x0D) {
                return Err((base + j, char::from(b)));
            }
        } else if b == 0xEF
            && let Some(found) = check_nonchar_ef(bytes, base + j)
        {
            return Err(found);
        }
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn check_nonchar_ef(bytes: &[u8], i: usize) -> Option<(usize, char)> {
    if i + 2 < bytes.len() && bytes[i + 1] == 0xBF && matches!(bytes[i + 2], 0xBE | 0xBF) {
        let ch = if bytes[i + 2] == 0xBE {
            '\u{FFFE}'
        } else {
            '\u{FFFF}'
        };
        return Some((i, ch));
    }
    None
}

#[cold]
#[inline(never)]
fn check_xml_char_slice(bytes: &[u8], mut i: usize, end: usize) -> Option<(usize, char)> {
    while i < end {
        let b = bytes[i];
        if b < 0x20 {
            if !matches!(b, 0x09 | 0x0A | 0x0D) {
                return Some((i, char::from(b)));
            }
        } else if b == 0xEF
            && let Some(found) = check_nonchar_ef(bytes, i)
        {
            return Some(found);
        }
        i += 1;
    }
    None
}

fn is_valid_xml_char(ch: char) -> bool {
    let cp = u32::from(ch);
    cp == 0x9
        || cp == 0xA
        || cp == 0xD
        || (0x20..=0xD7FF).contains(&cp)
        || (0xE000..=0xFFFD).contains(&cp)
        || (0x10000..=0x10FFFF).contains(&cp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native() -> XmlLimits {
        XmlLimits {
            external_entities: ExternalEntities::Refuse,
            ..XmlLimits::default()
        }
    }

    #[test]
    fn a_reference_to_an_external_entity_names_the_entity_and_its_system_id() {
        let limits = native();
        for (decl, system_id) in [
            (r#"SYSTEM "file:///etc/hosts""#, "file:///etc/hosts"),
            (
                r#"PUBLIC "-//X//Y" 'http://127.0.0.1/x'"#,
                "http://127.0.0.1/x",
            ),
            ("SYSTEM\n\t'a b'", "a b"),
        ] {
            for body in ["<r>&x;</r>", r#"<r a="&x;"/>"#] {
                let input = format!("<!DOCTYPE r [<!ENTITY x {decl}>]>{body}");
                let err = parse(&input, &limits, XmlOptions::default()).err();
                let Some(XmlError::ExternalEntity {
                    name,
                    system_id: id,
                    ..
                }) = &err
                else {
                    unreachable!("{input}: {err:?}");
                };
                assert_eq!((name.as_str(), id.as_str()), ("x", system_id), "{input}");
                let pandoc = err
                    .as_ref()
                    .map(XmlError::format_pandoc)
                    .unwrap_or_default();
                assert!(pandoc.ends_with(": Unresolved entity &x;"), "{pandoc}");
            }
        }
    }

    #[test]
    fn an_unused_external_entity_is_not_an_error() {
        let unused = r#"<!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/hosts">]><r>a</r>"#;
        assert!(parse(unused, &native(), XmlOptions::default()).is_ok());
        let undeclared = parse(
            "<!DOCTYPE r []><r>&y;</r>",
            &native(),
            XmlOptions::default(),
        );
        assert!(matches!(undeclared, Err(XmlError::UnknownEntity { .. })));
    }

    #[test]
    fn the_first_declaration_of_an_entity_binds_it() {
        let internal = r#"<!ENTITY x "in">"#;
        let external = r#"<!ENTITY x SYSTEM "file:///etc/hosts">"#;
        let text = |first: &str, second: &str, limits: &XmlLimits| {
            let input = format!("<!DOCTYPE r [{first}{second}]><r>&x;</r>");
            parse(&input, limits, XmlOptions::default()).map(|doc| doc.root.text())
        };
        assert_eq!(text(internal, external, &native()), Ok("in".into()));
        assert!(matches!(
            text(external, internal, &native()),
            Err(XmlError::ExternalEntity { .. })
        ));
        let pandoc = XmlLimits::default();
        assert_eq!(text(internal, external, &pandoc), Ok("in".into()));
        assert_eq!(text(external, internal, &pandoc), Ok("in".into()));
    }

    #[test]
    fn a_used_external_parameter_entity_is_an_error_in_native_mode() {
        let used = r#"<!DOCTYPE r [<!ENTITY % pe SYSTEM "file:///etc/hosts"> %pe;]><r/>"#;
        let err = parse(used, &native(), XmlOptions::default()).err();
        let Some(XmlError::ExternalEntity {
            name, system_id, ..
        }) = &err
        else {
            unreachable!("{err:?}");
        };
        assert_eq!(
            (name.as_str(), system_id.as_str()),
            ("%pe", "file:///etc/hosts")
        );
        let Some(Error::Parse(message)) = err.as_ref().and_then(|e| e.native_refusal("DOCX"))
        else {
            unreachable!("a parameter entity has a refusal");
        };
        assert!(
            message.contains("external entity %pe; (system"),
            "{message}"
        );
        assert!(parse(used, &XmlLimits::default(), XmlOptions::default()).is_ok());
        for input in [
            r#"<!DOCTYPE r [<!ENTITY % pe SYSTEM "file:///etc/hosts">]><r/>"#,
            r#"<!DOCTYPE r [<!ENTITY % pe "<!ENTITY x 'y'>"> <!ENTITY % pe SYSTEM "file:///etc/hosts"> %pe;]><r/>"#,
            r#"<!DOCTYPE r SYSTEM "file:///etc/hosts"><r/>"#,
        ] {
            assert!(
                parse(input, &native(), XmlOptions::default()).is_ok(),
                "{input}"
            );
        }
    }

    #[test]
    fn a_declaration_with_a_malformed_external_identifier_binds_nothing() {
        for decl in [
            r#"SYSTEMX "file:///etc/hosts""#,
            r#"SYSTEM"file:///etc/hosts""#,
            "SYSTEM",
            r#"PUBLIC "-//X//Y""#,
            r#"PUBLIC "-//X//Y""file:///etc/hosts""#,
            r#"system "file:///etc/hosts""#,
        ] {
            let input = format!("<!DOCTYPE r [<!ENTITY x {decl}>]><r>&x;</r>");
            let err = parse(&input, &native(), XmlOptions::default()).err();
            assert!(
                matches!(err, Some(XmlError::UnknownEntity { .. })),
                "{input}: {err:?}"
            );
        }
    }

    #[test]
    fn the_external_entity_refusal_exists_only_in_native_mode() {
        let input = r#"<!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/hosts">]><r>&x;</r>"#;
        let Err(pandoc) = parse(input, &XmlLimits::default(), XmlOptions::default()) else {
            unreachable!("a used external entity is an error");
        };
        assert!(
            matches!(pandoc, XmlError::UnknownEntity { .. }),
            "{pandoc:?}"
        );
        assert_eq!(pandoc.native_refusal("ODT"), None);
        let Err(err) = parse(input, &native(), XmlOptions::default()) else {
            unreachable!("a used external entity is an error");
        };
        let Some(Error::Parse(message)) = err.native_refusal("ODT") else {
            unreachable!("an external entity has a native refusal");
        };
        assert!(
            message.starts_with(
                "The ODT file uses the external entity &x; (system identifier \"file:///etc/hosts\")"
            ),
            "{message}"
        );
        assert_eq!(XmlError::EntityBudget.native_refusal("ODT"), None);
    }

    #[test]
    fn duplicate_attributes_report_both_offsets() {
        let many: String = (0..40).map(|i| format!(" a{i}=\"1\"")).collect();
        for (tag, key) in [
            (r#"<e x="1" y="2" x="3"/>"#.to_owned(), "x="),
            (
                r#"<p:e xmlns:p="u" p:x="1" xmlns:p="v"/>"#.to_owned(),
                "xmlns:p=",
            ),
            (format!("<e{many} a3=\"2\"/>"), "a3="),
        ] {
            let first = tag.find(key).expect("first attribute") - 1;
            let last = tag.rfind(key).expect("last attribute") - 1;
            let result = parse(&tag, &XmlLimits::default(), XmlOptions::default());
            let Err(XmlError::Syntax { detail, .. }) = result else {
                unreachable!("expected duplicate attribute error for {tag}");
            };
            assert_eq!(
                detail,
                format!(
                    "position {last}: duplicated attribute, previous declaration at position {first}"
                ),
                "{tag}",
            );
        }
        assert!(
            parse(
                &format!("<e{many}/>"),
                &XmlLimits::default(),
                XmlOptions::default()
            )
            .is_ok()
        );
    }

    #[test]
    fn reports_pandoc_spans_for_close_tags_and_entities() {
        let limits = XmlLimits::default();
        let options = XmlOptions::default();
        for (input, expected) in [
            (
                "<broken><p>X</broken>",
                "1:13 (12)-1:22 (21): Unexpected close tag broken",
            ),
            (
                "<package>       <p></package>",
                "1:20 (19)-1:30 (29): Unexpected close tag package",
            ),
            (
                "<a>&hellip;</a>",
                "1:4 (3)-1:12 (11): Unresolved entity &hellip;",
            ),
            (
                "<a>é😀\n&hellip;</a>",
                "2:1 (6)-2:9 (14): Unresolved entity &hellip;",
            ),
            (
                r#"<a b="&hellip;">x</a>"#,
                "1:1 (0)-1:17 (16): Unresolved entity &hellip;",
            ),
            ("</what>", "1:1 (0)-1:8 (7): Unexpected close tag what"),
        ] {
            assert_eq!(
                parse(input, &limits, options)
                    .expect_err("invalid XML")
                    .format_pandoc(),
                expected
            );
        }
    }

    #[test]
    fn fragments_keep_top_level_nodes_and_source_positions() {
        let limits = XmlLimits::default();
        let options = XmlOptions::default();
        let input = "before &amp; <p>x</p><p>y</p><![CDATA[after]]>";
        let fragment = parse_fragment(input, &limits, options).expect("fragment");
        assert!(matches!(
            fragment.nodes.as_slice(),
            [XmlNode::Text(before), XmlNode::Element(x), XmlNode::Element(y), XmlNode::Text(after)]
                if before == "before & " && x.text() == "x" && y.text() == "y" && after == "after"
        ));
        assert!(
            parse_fragment("", &limits, options)
                .expect("empty fragment")
                .nodes
                .is_empty()
        );
        assert!(parse("<p/><p/>", &limits, options).is_err());
        assert_eq!(
            parse_fragment("é\n<p></b>", &limits, options)
                .expect_err("mismatched tag")
                .format_pandoc(),
            "2:4 (5)-2:8 (9): Unexpected close tag b"
        );
        assert_eq!(
            parse_fragment(
                "<p/><p/><p/>",
                &XmlLimits {
                    max_dom_bytes: 2 * (NODE_BYTES + 1),
                    ..limits.clone()
                },
                options
            ),
            Err(XmlError::DomBudget)
        );
    }

    #[test]
    fn extra_entities_follow_dtd_and_html_precedence_and_share_a_budget() {
        let limits = XmlLimits::default();
        let options = XmlOptions {
            html_entities: true,
            extra_entities: Some(|name| match name {
                "b.alpha" => Some("𝛂"),
                "hellip" | "nbsp" => Some("extra"),
                _ => None,
            }),
        };
        let input = r#"<!DOCTYPE a [<!ENTITY nbsp "DTD">]><a title="&b.alpha;">&nbsp;&hellip;&b.alpha;</a>"#;
        let doc = parse(input, &limits, options).expect("entities");
        assert_eq!(doc.root.attr_local("title"), Some("𝛂"));
        assert_eq!(doc.root.text(), "DTD…𝛂");
        let fragment_input = format!(" \n{input}<b>&b.alpha;</b>");
        assert_eq!(
            parse_fragment(&fragment_input, &limits, options)
                .expect("fragment with DTD")
                .nodes
                .len(),
            3
        );

        let input = "<a>&b.alpha;</a><b>&b.alpha;</b>";
        assert_eq!(
            parse_fragment(
                input,
                &XmlLimits {
                    max_entity_bytes: 7,
                    ..limits
                },
                options
            ),
            Err(XmlError::EntityBudget)
        );
    }

    #[test]
    fn escapes_quotes_in_xml_text() {
        let mut out = "prefix: ".to_owned();
        escape_xml_text_quot("<&>\"'", &mut out);
        assert_eq!(out, "prefix: &lt;&amp;&gt;&quot;'");
        out.clear();
        escape_xml_text("a\x00\x01\t\n\r\x0b\x0c\x1bb\u{fffe}\u{ffff}c", &mut out);
        assert_eq!(out, "a\t\n\rbc");
        out.clear();
        escape_xml_attr("x\x0c\x0b\x1by", &mut out);
        assert_eq!(out, "xy");
    }

    #[test]
    fn parses_namespaces_and_preserves_root_decls() {
        let xml = r#"<w:document xmlns:w="urn:custom" xmlns:r="urn:rel"><w:body><y:p xmlns:y="urn:custom" r:id="1">hi &amp; bye</y:p></w:body></w:document>"#;
        let doc = parse(xml, &XmlLimits::default(), XmlOptions::default()).expect("parse");
        assert_eq!(doc.root.name.local, "document");
        assert_eq!(doc.root.name.ns.as_deref(), Some("urn:custom"));
        assert_eq!(doc.root.ns_decls.len(), 2);
        let body = doc.root.child("urn:custom", "body").expect("body");
        let p = body.child("urn:custom", "p").expect("p");
        assert_eq!(p.attr("urn:rel", "id"), Some("1"));
        assert_eq!(p.text(), "hi & bye");
    }

    #[test]
    fn expands_internal_entities_and_stops_billion_laughs() {
        let ok = r#"<!DOCTYPE doc [<!ENTITY x "EXPANDED">]><doc a="&x;">&x;</doc>"#;
        let doc = parse(ok, &XmlLimits::default(), XmlOptions::default()).expect("ok");
        assert_eq!(doc.root.text(), "EXPANDED");
        assert_eq!(doc.root.attr_local("a"), Some("EXPANDED"));

        let mut bomb = String::from("<!DOCTYPE lolz [\n<!ENTITY lol \"lol\">\n");
        for i in 1..=20 {
            let prev = if i == 1 {
                "lol".to_owned()
            } else {
                format!("lol{}", i - 1)
            };
            bomb.push_str(&format!(
                "<!ENTITY lol{i} \"&{p};&{p};&{p};&{p};&{p};&{p};&{p};&{p};&{p};&{p};\">\n",
                p = prev
            ));
        }
        bomb.push_str("]><lolz>&lol20;</lolz>");
        let limits = XmlLimits {
            max_entity_bytes: 64 * 1024,
            ..XmlLimits::default()
        };
        assert_eq!(
            parse(&bomb, &limits, XmlOptions::default()).err(),
            Some(XmlError::EntityBudget)
        );
    }

    #[test]
    fn skips_comments_and_instructions_in_the_dtd() {
        let input = r#"<!DOCTYPE doc SYSTEM "external[>id" [
            <?example ]> <!ENTITY value "wrong"> ?>
            <!-- ]> <!ENTITY value "wrong"> -->
            <!ENTITY value "correct > ]">
        ]><doc>&value;</doc>"#;
        let doc = parse(input, &XmlLimits::default(), XmlOptions::default()).expect("XML with DTD");
        assert_eq!(doc.root.text(), "correct > ]");
    }

    #[test]
    fn rejects_malformed_attribute_syntax() {
        for input in [
            r#"<a x="1"y="2"/>"#,
            r#"<a x = 1/>"#,
            r#"<a 1x="1"/>"#,
            r#"<a x="1">"#,
            r#"<a x="1/>"#,
            r#"<a x="<"/>"#,
        ] {
            assert!(
                matches!(
                    parse(input, &XmlLimits::default(), XmlOptions::default()),
                    Err(XmlError::Syntax { .. })
                ),
                "{input}"
            );
        }
    }

    #[test]
    fn skips_external_public_dtd_without_io() {
        let mathml = r#"<!DOCTYPE math:math PUBLIC "-//OpenOffice.org//DTD Modified W3C MathML 1.01//EN" "math.dtd"><math:math xmlns:math="http://www.w3.org/1998/Math/MathML"><math:mi>x</math:mi></math:math>"#;
        let doc = parse(mathml, &XmlLimits::default(), XmlOptions::default()).expect("mathml");
        assert_eq!(doc.root.name.local, "math");
    }

    #[test]
    fn strict_mode_rejects_unknown_entities_and_bare_amp() {
        assert!(matches!(
            parse("<a b='1&2'/>", &XmlLimits::default(), XmlOptions::default()),
            Err(XmlError::Syntax { .. })
        ));
        assert!(matches!(
            parse("<a>&eacute;</a>", &XmlLimits::default(), XmlOptions::default()),
            Err(XmlError::UnknownEntity { name, .. }) if name == "eacute"
        ));
        let doc = parse(
            "<a>&eacute;</a>",
            &XmlLimits::default(),
            XmlOptions {
                html_entities: true,
                ..XmlOptions::default()
            },
        )
        .expect("html entities");
        assert_eq!(doc.root.text(), "é");
    }

    #[test]
    fn deep_nesting_safe_on_small_stack() {
        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let depth = 50_000usize;
                let mut xml = String::with_capacity(depth * 7);
                for _ in 0..depth {
                    xml.push_str("<a>");
                }
                for _ in 0..depth {
                    xml.push_str("</a>");
                }
                let err = parse(&xml, &XmlLimits::default(), XmlOptions::default());
                assert_eq!(err, Err(XmlError::Depth(128)));
            })
            .expect("spawn");
        handle.join().expect("no stack overflow");
    }

    #[test]
    fn decode_utf8_strips_bom_and_reports_bad_byte() {
        assert_eq!(decode_utf8(b"\xEF\xBB\xBF<a/>"), Ok("<a/>"));
        assert_eq!(
            decode_utf8(b"abc\xE9def"),
            Err(XmlError::NotUtf8 {
                byte: 0xE9,
                offset: 3
            })
        );
    }

    #[test]
    fn interns_namespace_uris_and_caps_dom_budget() {
        let long_ns = format!("urn:{}", "x".repeat(4096));
        let mut xml = format!(r#"<p:root xmlns:p="{long_ns}">"#);
        for _ in 0..500 {
            xml.push_str("<p:item/>");
        }
        xml.push_str("</p:root>");
        // Without interning, 501 elements * 4 KiB > 2 MiB; with interning, well under 128 KiB.
        let limits = XmlLimits {
            max_dom_bytes: 128 * 1024,
            ..XmlLimits::default()
        };
        let doc = parse(&xml, &limits, XmlOptions::default()).expect("interned ns fits");
        let root_ns = doc.root.name.ns.as_ref().expect("root ns");
        let first_child = doc.root.elements().next().expect("child");
        let child_ns = first_child.name.ns.as_ref().expect("child ns");
        assert!(Arc::ptr_eq(root_ns, child_ns));

        // Byte cap rejects excess DOM string bytes.
        let tight_bytes = XmlLimits {
            max_dom_bytes: 2 * 1024,
            ..XmlLimits::default()
        };
        assert_eq!(
            parse(&xml, &tight_bytes, XmlOptions::default()).err(),
            Some(XmlError::DomBudget)
        );
    }

    #[test]
    fn charges_attributes_before_reading_the_rest_of_the_tag() {
        let xml = r#"<tag first="value" second="value" broken/>"#;
        let limits = XmlLimits {
            max_dom_bytes: 3,
            ..XmlLimits::default()
        };
        assert_eq!(
            parse(xml, &limits, XmlOptions::default()).err(),
            Some(XmlError::DomBudget)
        );
    }

    #[test]
    fn each_element_costs_its_size_in_memory_not_its_bytes_in_the_input() {
        let xml = format!("<r>{}</r>", "<a/>".repeat(1_000));
        let limits = XmlLimits {
            max_dom_bytes: 1_000 * NODE_BYTES,
            ..XmlLimits::default()
        };
        assert!(xml.len() < limits.max_dom_bytes);
        assert_eq!(
            parse(&xml, &limits, XmlOptions::default()).err(),
            Some(XmlError::DomBudget)
        );
    }

    #[test]
    fn the_parts_of_one_document_share_one_memory_budget() {
        let mut context = Context::pure();
        context.limits.max_xml_memory = 64 * 1024;
        let part = format!("<r>{}</r>", "<a/>".repeat(64 * 1024 / NODE_BYTES * 2 / 3));
        let limits = XmlLimits::for_document(&context);
        assert!(parse(&part, &limits, XmlOptions::default()).is_ok());
        assert_eq!(
            parse(
                &part,
                &XmlLimits::for_document(&context),
                XmlOptions::default()
            )
            .err(),
            Some(XmlError::DomBudget)
        );
        let alone = XmlLimits::from_limits(&context.limits);
        assert!(parse(&part, &alone, XmlOptions::default()).is_ok());
    }

    #[test]
    fn rejects_forbidden_xml10_literal_chars() {
        for sample in [
            "<a b='x\x00y'/>",
            "<a>\x01</a>",
            "<a>\x0B</a>",
            "<a>\x0C</a>",
            "<a>\x1F</a>",
            "<a><![CDATA[bad\x08data]]></a>",
            "<a>\u{FFFE}</a>",
            "<a>\u{FFFF}</a>",
        ] {
            assert!(
                matches!(
                    parse(sample, &XmlLimits::default(), XmlOptions::default()),
                    Err(XmlError::Syntax { .. })
                ),
                "expected syntax error for {sample:?}"
            );
        }
        // Legal whitespace (TAB, LF, CR) remains accepted.
        let ok = parse(
            "<a>\t\n\r ok</a>",
            &XmlLimits::default(),
            XmlOptions::default(),
        )
        .expect("legal whitespace");
        assert!(ok.root.text().contains("ok"));
    }

    #[test]
    fn enforces_xml_namespaces_undeclared_prefixes_and_duplicate_expanded_attrs() {
        let limits = XmlLimits::default();
        let options = XmlOptions::default();

        for invalid in [
            "<u:root/>",
            "<root u:attr=\"1\"/>",
            "<xmlns:root/>",
            "<root xmlns:a=\"\" a:k=\"1\"/>",
            "<root xmlns:a=\"urn:same\" xmlns:b=\"urn:same\" a:k=\"1\" b:k=\"2\"/>",
            "<root a:k=\"1\" b:k=\"2\" xmlns:a=\"urn:same\" xmlns:b=\"urn:same\"/>",
        ] {
            assert!(
                matches!(
                    parse(invalid, &limits, options),
                    Err(XmlError::Syntax { .. })
                ),
                "expected namespace syntax error for {invalid}"
            );
        }

        // Built-in `xml:` prefix and distinct namespaces remain accepted.
        let doc = parse(
            r#"<root xml:space="preserve" xmlns="urn:same" xmlns:a="urn:same" xmlns:b="urn:other" k="0" a:k="1" b:k="2"/>"#,
            &limits,
            options,
        )
        .expect("valid namespaced document");
        assert_eq!(
            doc.root
                .attr("http://www.w3.org/XML/1998/namespace", "space"),
            Some("preserve")
        );
    }

    #[test]
    fn enforces_reserved_xml_and_xmlns_namespace_binding_rules() {
        let limits = XmlLimits::default();
        let options = XmlOptions::default();

        for invalid in [
            r#"<root xmlns:xml="urn:evil"/>"#,
            r#"<root xmlns:xml=""/>"#,
            r#"<root xmlns:xml="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns="http://www.w3.org/XML/1998/namespace"/>"#,
            r#"<root xmlns="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns:a="http://www.w3.org/XML/1998/namespace"/>"#,
            r#"<root xmlns:a="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns:xmlns="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns:xmlns="urn:evil"/>"#,
            r#"<root xmlns:xmlns=""/>"#,
            r#"<xmlns:root/>"#,
        ] {
            assert!(
                matches!(
                    parse(invalid, &limits, options),
                    Err(XmlError::Syntax { .. })
                ),
                "expected reserved namespace syntax error for {invalid}"
            );
        }

        // Explicitly declaring `xmlns:xml` to its W3C-defined URI is valid.
        let doc = parse(
            r#"<root xmlns:xml="http://www.w3.org/XML/1998/namespace" xml:space="preserve"/>"#,
            &limits,
            options,
        )
        .expect("valid xmlns:xml binding");
        assert_eq!(doc.root.attr(XML_NS_URI, "space"), Some("preserve"));
    }

    #[test]
    fn quoted_equals_in_attr_value_do_not_over_reserve_attr_vec() {
        let many_eq = "=".repeat(4096);
        let xml = format!(r#"<root a="{many_eq}"/>"#);
        let doc = parse(&xml, &XmlLimits::default(), XmlOptions::default())
            .expect("single attribute with many equals");
        assert_eq!(doc.root.attrs.len(), 1);
        assert!(
            doc.root.attrs.capacity() <= INITIAL_ATTR_RESERVE_MAX,
            "unexpected attr capacity: {}",
            doc.root.attrs.capacity()
        );
        assert_eq!(count_unquoted_eq(br#" a="====" b='===='"#), 2);
    }

    #[test]
    fn switches_duplicate_attr_tracking_to_hash_after_32_attrs() {
        let limits = XmlLimits::default();
        let options = XmlOptions::default();

        // 48 distinct attributes succeed and keep exact count.
        let mut distinct = String::from("<root");
        for i in 0..48 {
            distinct.push_str(&format!(r#" a{i}="{i}""#));
        }
        distinct.push_str("/>");
        let doc = parse(&distinct, &limits, options).expect("48 distinct attributes");
        assert_eq!(doc.root.attrs.len(), 48);

        // Duplicate occurring after the 32-attribute linear threshold is caught.
        let mut dup_late = String::from("<root");
        for i in 0..40 {
            dup_late.push_str(&format!(r#" a{i}="{i}""#));
        }
        dup_late.push_str(r#" a0="dup"/>"#);
        assert!(matches!(
            parse(&dup_late, &limits, options),
            Err(XmlError::Syntax { .. })
        ));

        // Unquoted/malformed attributes after >32 valid attrs fail cleanly as syntax error.
        let mut unquoted = String::from("<root");
        for i in 0..40 {
            unquoted.push_str(&format!(r#" a{i}="{i}""#));
        }
        unquoted.push_str(" bad=unquoted/>");
        assert!(matches!(
            parse(&unquoted, &limits, options),
            Err(XmlError::Syntax { .. })
        ));
    }

    #[test]
    fn enforces_reserved_xml_and_xmlns_rules_in_fragment_mode() {
        let limits = XmlLimits::default();
        let options = XmlOptions::default();

        for invalid in [
            r#"<root xmlns:xml="urn:evil"/>"#,
            r#"<root xmlns:xml=""/>"#,
            r#"<root xmlns:xml="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns="http://www.w3.org/XML/1998/namespace"/>"#,
            r#"<root xmlns="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns:a="http://www.w3.org/XML/1998/namespace"/>"#,
            r#"<root xmlns:a="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns:xmlns="http://www.w3.org/2000/xmlns/"/>"#,
            r#"<root xmlns:xmlns="urn:evil"/>"#,
            r#"<root xmlns:xmlns=""/>"#,
            r#"<xmlns:root/>"#,
        ] {
            assert!(
                matches!(
                    parse_fragment(invalid, &limits, options),
                    Err(XmlError::Syntax { .. })
                ),
                "expected reserved namespace syntax error in fragment mode for {invalid}"
            );
        }

        // Valid `xmlns:xml` and undeclared prefixes remain accepted in fragment mode.
        let nodes = parse_fragment(
            r#"<root xmlns:xml="http://www.w3.org/XML/1998/namespace" xml:space="preserve"/><ns:p/>"#,
            &limits,
            options,
        )
        .expect("valid fragment");
        assert_eq!(nodes.nodes.len(), 2);
    }

    #[test]
    fn parse_with_namespaces_resolves_prebound_prefix_while_keeping_strict_parse_unchanged() {
        let limits = XmlLimits::default();
        let options = XmlOptions::default();
        let xml = r#"<p:sld xmlns:p="urn:p"><a14:m><m:oMath xmlns:m="urn:m"/></a14:m></p:sld>"#;
        let a14_uri = "http://schemas.microsoft.com/office/drawing/2010/main";

        // Default strict `parse` still rejects undeclared `a14`.
        assert!(matches!(
            parse(xml, &limits, options),
            Err(XmlError::Syntax { .. })
        ));

        // Pre-binding `a14` resolves it cleanly while still rejecting other undeclared prefixes.
        let doc = parse_with_namespaces(xml, &limits, options, &[("a14", a14_uri)])
            .expect("prebound a14");
        let a14_m = doc.root.child(a14_uri, "m").expect("a14:m element");
        assert!(a14_m.child("urn:m", "oMath").is_some());

        let unknown = r#"<p:sld xmlns:p="urn:p"><bogus:x/></p:sld>"#;
        assert!(matches!(
            parse_with_namespaces(unknown, &limits, options, &[("a14", a14_uri)]),
            Err(XmlError::Syntax { .. })
        ));

        // Explicit `xmlns:a14` declaration overrides the prebound URI.
        let overridden = r#"<p:sld xmlns:p="urn:p" xmlns:a14="urn:override"><a14:m/></p:sld>"#;
        let doc = parse_with_namespaces(overridden, &limits, options, &[("a14", a14_uri)])
            .expect("overridden a14");
        assert!(doc.root.child("urn:override", "m").is_some());
    }
}
