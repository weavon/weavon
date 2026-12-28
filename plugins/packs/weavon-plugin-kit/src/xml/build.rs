//! The tree of an XML text.
//!
//! The parser of `weavon-archive` cannot ask the host for fuel, and for an error it unpacks
//! a message that no plugin shows. So this builds the trees of the texts that have no
//! declarations in their document type, and asks the host before each part.

use std::sync::Arc;

use weavon_archive::xml::{
    DomCharge, QName, XmlBudget, XmlElement, XmlLimits, XmlNode, check_xmlns_binding,
};
use weavon_ast::Text;
use weavon_core::shared::text_from;
use weavon_core::shared::xml_scan::{
    AttributeNames, Attributes, Kind, Scanner, Token, end_name, is_name, is_space, normalize_text,
    predefined_or_char_reference, split_name,
};
use weavon_plugin_sdk::Failure;

use crate::entity;
use crate::text::plain_len;
use crate::work::{Kept, can_hold, check_fuel, push};

/// The namespace of the prefix `xml`, which has no declaration.
const XML_URI: &str = "http://www.w3.org/XML/1998/namespace";

/// A part of a text with more bytes, or a list with more items, asks for its own fuel and
/// memory.
const USUAL_LEN: usize = 1_000;

/// The root element of a text, and the number of nodes and attributes of its tree.
pub(super) struct Tree {
    pub(super) root: XmlElement,
    pub(super) nodes: u64,
}

/// Builds the tree of `text`, with the names of HTML when `html_entities` is true. The
/// result is `None` for a text whose document type has declarations.
///
/// # Errors
///
/// [`Failure::Limit`] when the tree passes one of `limits` or the host does not have the
/// fuel or the memory, and [`Failure::Malformed`] for a text that is not XML.
pub(super) fn build(
    text: &str,
    html_entities: bool,
    limits: XmlLimits,
) -> Result<Option<Tree>, Failure> {
    let mut builder = Kept::new(Builder {
        html_entities,
        has_returns: text.contains('\r'),
        limits,
        size: DomCharge::new(&XmlBudget::new(limits)),
        count: 0,
        nodes: Vec::new(),
        open: Vec::new(),
        bindings: vec![Binding {
            prefix: Some(("xml", "xml".into())),
            uri: XML_URI.into(),
        }],
        attrs: Vec::new(),
        prefixed: Vec::new(),
        has_root: false,
        has_doctype: false,
    });
    if !builder.read(text.trim_start_matches('\u{FEFF}'))? {
        return Ok(None);
    }
    let mut builder = Kept::into_inner(builder);
    let nodes = builder.count;
    match builder.nodes.pop() {
        Some(XmlNode::Element(root)) => Ok(Some(Tree { root, nodes })),
        _ => Err(Failure::Malformed),
    }
}

/// An element whose end tag is not read.
struct Open<'t> {
    name: &'t str,
    /// The index of the element in the nodes. Its children come after it.
    node: usize,
    /// The number of the declarations around the element.
    bindings: usize,
}

/// The declaration of a namespace, with no prefix for the default namespace.
struct Binding<'t> {
    prefix: Option<(&'t str, Arc<str>)>,
    /// The empty text ends the use of the prefix.
    uri: Arc<str>,
}

struct Builder<'t> {
    html_entities: bool,
    has_returns: bool,
    limits: XmlLimits,
    size: DomCharge,
    count: u64,
    /// The open elements, each after the earlier children of its parent.
    nodes: Vec<XmlNode>,
    open: Vec<Open<'t>>,
    /// The declarations that are in use.
    bindings: Vec<Binding<'t>>,
    /// The attributes of the tag, and the index and the prefix of those with a prefix.
    attrs: Vec<(QName, Text)>,
    prefixed: Vec<(usize, &'t str)>,
    has_root: bool,
    has_doctype: bool,
}

/// Tells whether `name` is a name of XML. The check of the usual characters uses less fuel.
fn is_xml_name(name: &str) -> bool {
    let is_usual = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-');
    let starts = |byte: &u8| byte.is_ascii_alphabetic();
    name.as_bytes().first().is_some_and(starts) && name.bytes().all(is_usual) || is_name(name)
}

fn check(is_correct: bool) -> Result<(), Failure> {
    is_correct.then_some(()).ok_or(Failure::Malformed)
}

/// Asks for `units` of fuel for each byte or item of a long part.
fn check_long(len: usize, units: u64) -> Result<(), Failure> {
    if len <= USUAL_LEN {
        return Ok(());
    }
    check_fuel(len as u64 * units)
}

/// Asks for the memory of a long part of `bytes`.
fn check_memory(bytes: usize) -> Result<(), Failure> {
    const USUAL_BYTES: usize = 1 << 16;
    let has_memory = bytes <= USUAL_BYTES || can_hold(bytes);
    has_memory.then_some(()).ok_or(Failure::Limit)
}

/// The tag, comment, reference or other mark at the start of `text`, and its length. This
/// looks for the end in longer and longer parts, and then in all of the text.
fn first_token(text: &str) -> Result<(Token, usize), Failure> {
    /// The measured fuel to find the end of a mark.
    const UNITS_PER_BYTE: u64 = 50;
    let read = |bytes| {
        let mut scanner = Scanner::new(bytes);
        let token = scanner.read().map_err(|_| Failure::Malformed)?;
        Ok((token, scanner.position()))
    };
    let bytes = text.as_bytes();
    let mut len = USUAL_LEN;
    while let Some(part) = bytes.get(..len) {
        check_long(len, UNITS_PER_BYTE)?;
        if let Ok(found) = read(part)
            && found.0.kind != Kind::Text
        {
            return Ok(found);
        }
        len *= 4;
    }
    check_long(bytes.len(), UNITS_PER_BYTE)?;
    read(bytes)
}

impl<'t> Builder<'t> {
    /// Reads the parts of `text` to its end. The result is `false` when only the parser can
    /// read the text.
    fn read(&mut self, text: &'t str) -> Result<bool, Failure> {
        const UNITS_PER_TAG_BYTE: u64 = 200;
        const UNITS_PER_COMMENT_BYTE: u64 = 30;
        let mut rest = text;
        loop {
            check_fuel(0)?;
            let (plain, after) = rest.split_at(plain_len(rest)?);
            if !plain.is_empty() {
                self.lines(plain)?;
            }
            if let Some(after) = self.after_end_tag(after) {
                rest = after;
                self.close()?;
                continue;
            }
            let (token, len) = first_token(after)?;
            let body = after.get(token.body).unwrap_or_default();
            rest = after.get(len..).unwrap_or_default();
            match token.kind {
                Kind::Start | Kind::Empty => {
                    check_long(body.len(), UNITS_PER_TAG_BYTE)?;
                    self.start(body)?;
                    if token.kind == Kind::Empty {
                        self.close()?;
                    }
                }
                Kind::End => {
                    check_long(body.len(), UNITS_PER_TAG_BYTE)?;
                    let name = self.open.last().map(|open| open.name);
                    check(name == Some(end_name(body)))?;
                    self.close()?;
                }
                // The scanner gives a reference with no end as a text.
                Kind::Text => return Err(Failure::Malformed),
                Kind::CData => self.text(body)?,
                Kind::Reference => {
                    let mut buffer = [0; 4];
                    let text = self.referenced(body, &mut buffer)?;
                    self.text(text)?;
                }
                Kind::Comment => {
                    check_long(body.len(), UNITS_PER_COMMENT_BYTE)?;
                    check(!body.contains("--") && !body.ends_with('-'))?;
                }
                Kind::Doctype => {
                    check(!self.has_doctype && !self.has_root)?;
                    self.has_doctype = true;
                    if body.contains('[') {
                        return Ok(false);
                    }
                }
                Kind::Pi | Kind::Declaration => {}
                Kind::Eof => {
                    check(self.open.is_empty())?;
                    return Ok(true);
                }
            }
        }
    }

    /// The text after the usual end tag of the last open element, when `text` starts with
    /// this tag. To find the end of a tag uses more fuel.
    fn after_end_tag(&self, text: &'t str) -> Option<&'t str> {
        let rest = text.strip_prefix("</")?;
        let name = self.open.last()?.name;
        let is_usual = name.len() < USUAL_LEN && rest.as_bytes().get(name.len()) == Some(&b'>');
        rest.strip_prefix(name)
            .filter(|_| is_usual)?
            .strip_prefix('>')
    }

    /// Adds nodes to the size of the tree, and asks for their memory.
    fn charge(&mut self, nodes: usize, bytes: usize) -> Result<(), Failure> {
        check_memory(bytes)?;
        self.count += nodes as u64;
        let size = self.size.charge_nodes(nodes, bytes);
        size.map_err(|_| Failure::Limit)
    }

    /// Adds a text whose lines end as in the file.
    fn lines(&mut self, text: &str) -> Result<(), Failure> {
        const UNITS_PER_RETURN: u64 = 500;
        const UNITS_PER_BYTE: u64 = 12;
        if !self.has_returns {
            return self.text(text);
        }
        check_long(text.len(), UNITS_PER_BYTE)?;
        let returns = text.bytes().filter(|&byte| byte == b'\r').count();
        check_long(returns, UNITS_PER_RETURN)?;
        check_memory(text.len())?;
        self.text(&normalize_text(text))
    }

    fn text(&mut self, text: &str) -> Result<(), Failure> {
        if self.open.is_empty() {
            const UNITS_PER_SPACE: u64 = 40;
            check_long(text.len(), UNITS_PER_SPACE)?;
            return check(text.bytes().all(is_space));
        }
        if text.is_empty() {
            return Ok(());
        }
        if let Some(XmlNode::Text(before)) = self.nodes.last_mut() {
            check_memory(2 * (before.len() + text.len()))?;
            before.push_str(text);
            return self.charge(0, text.len());
        }
        self.charge(1, size_of::<XmlNode>() + text.len())?;
        push(&mut self.nodes, XmlNode::Text(text_from(text)))
    }

    /// The text of the reference `&name;`.
    fn referenced<'b>(&self, name: &str, buffer: &'b mut [u8; 4]) -> Result<&'b str, Failure> {
        const UNITS_PER_NAME_BYTE: u64 = 125;
        check_long(name.len(), UNITS_PER_NAME_BYTE)?;
        if let Some(c) = predefined_or_char_reference(name) {
            let c = c.map_err(|_| Failure::Malformed)?;
            return Ok(c.encode_utf8(buffer));
        }
        check(self.html_entities && name.len() < entity::MAX_LEN)?;
        entity::named(&format!("{name};")).ok_or(Failure::Malformed)
    }

    /// The text of the value `raw` of an attribute.
    fn value(&self, raw: &str) -> Result<Text, Failure> {
        check_memory(raw.len())?;
        let is_mark = |byte: &u8| matches!(byte, b'<' | b'&');
        if !raw.as_bytes().iter().any(is_mark) && raw.len() <= self.limits.max_attr_bytes {
            return Ok(text_from(raw));
        }
        check(!raw.contains('<'))?;
        let (first, rest) = raw.split_once('&').unwrap_or((raw, ""));
        let mut value = text_from(first);
        if first.len() < raw.len() {
            for part in rest.split('&') {
                check_fuel(0)?;
                let (name, after) = part.split_once(';').ok_or(Failure::Malformed)?;
                value.push_str(self.referenced(name, &mut [0; 4])?);
                value.push_str(after);
            }
        }
        if value.len() > self.limits.max_attr_bytes {
            return Err(Failure::Limit);
        }
        Ok(value)
    }

    /// Opens the element of the start tag `body`.
    fn start(&mut self, body: &'t str) -> Result<(), Failure> {
        check(!self.open.is_empty() || !self.has_root)?;
        self.has_root = true;
        if self.open.len() >= self.limits.max_depth {
            return Err(Failure::Limit);
        }
        let (name, _) = split_name(body);
        check(is_xml_name(name))?;
        let open = Open {
            name,
            node: self.nodes.len(),
            bindings: self.bindings.len(),
        };
        self.attributes(body, name.len())?;
        self.names_of_attributes()?;
        let declared = self.bindings.get(open.bindings..).unwrap_or_default();
        check_memory(size_of_val(declared))?;
        let ns_decls = declared.iter().map(|binding| {
            let prefix = binding.prefix.as_ref().map(|(_, prefix)| prefix.clone());
            (prefix, binding.uri.clone())
        });
        let ns_decls = ns_decls.collect();
        check_memory(name.len())?;
        let name = self.element_name(name)?;
        self.charge(1, size_of::<XmlNode>() + name.local.len())?;
        check_memory(size_of_val(self.attrs.as_slice()))?;
        let mut attrs = Vec::with_capacity(self.attrs.len());
        attrs.append(&mut self.attrs);
        let element = XmlElement {
            name,
            attrs,
            ns_decls,
            children: Vec::new(),
        };
        push(&mut self.nodes, XmlNode::Element(element))?;
        push(&mut self.open, open)
    }

    /// Reads the attributes and the declarations of the tag `body`. The attributes have no
    /// namespace yet, because a declaration can come after them.
    fn attributes(&mut self, body: &'t str, name_end: usize) -> Result<(), Failure> {
        /// The measured fuel to compare a name with the other names of its tag.
        const UNITS_PER_NAME_BYTE: u64 = 1_800;
        /// The list of the names moves all of them when it is full.
        const UNITS_PER_EARLIER_NAME: u64 = 700;
        let mut earlier = 0;
        let mut attributes = Attributes::new(body, name_end);
        let mut names = AttributeNames::new(body);
        self.prefixed.clear();
        while let Some(attribute) = attributes.read().map_err(|_| Failure::Malformed)? {
            let name = attribute.name;
            let units = name.len() as u64 * UNITS_PER_NAME_BYTE;
            check_fuel(units + earlier * UNITS_PER_EARLIER_NAME)?;
            earlier += 1;
            check(names.insert(&attribute).is_none() && is_xml_name(name))?;
            let value = self.value(attribute.value)?;
            let prefix = match name.strip_prefix("xmlns") {
                Some("") => None,
                Some(rest) if rest.starts_with(':') => rest.get(1..),
                _ => {
                    self.attribute(name, value)?;
                    continue;
                }
            };
            check(check_xmlns_binding(prefix, &value).is_ok())?;
            let bytes = prefix.map_or(0, str::len) + value.len();
            self.charge(1, size_of::<Binding>() + bytes)?;
            let binding = Binding {
                prefix: prefix.map(|prefix| (prefix, prefix.into())),
                uri: value.as_str().into(),
            };
            push(&mut self.bindings, binding)?;
        }
        Ok(())
    }

    fn attribute(&mut self, name: &'t str, value: Text) -> Result<(), Failure> {
        let mut local = name;
        if let Some((prefix, after)) = name.split_once(':') {
            check(!after.is_empty() && !after.contains(':'))?;
            push(&mut self.prefixed, (self.attrs.len(), prefix))?;
            local = after;
        }
        let bytes = name.len() + value.len();
        self.charge(1, size_of::<(QName, Text)>() + bytes)?;
        let name = QName {
            ns: None,
            prefix: None,
            local: text_from(local),
        };
        push(&mut self.attrs, (name, value))
    }

    /// Finds the namespaces of the attributes. Two attributes of a tag cannot have the same
    /// name in the same namespace.
    fn names_of_attributes(&mut self) -> Result<(), Failure> {
        for (count, &(index, prefix)) in self.prefixed.iter().enumerate() {
            let (prefix, uri) = find(&self.bindings, prefix)?;
            let (before, attribute) = self.attrs.split_at_mut(index);
            let (name, _) = attribute.first_mut().ok_or(Failure::Malformed)?;
            check_fuel(count as u64 * units_to_compare(name.local.len() + uri.len()))?;
            let mut others = self.prefixed.iter().take(count);
            let is_known = others.any(|&(other, _)| {
                let other = before.get(other);
                other.is_some_and(|(other, _)| {
                    other.local == name.local && other.ns.as_ref() == Some(&uri)
                })
            });
            check(!is_known)?;
            name.prefix = Some(prefix);
            name.ns = Some(uri);
        }
        Ok(())
    }

    /// The name of an element, which has the default namespace when it has no prefix.
    fn element_name(&self, name: &str) -> Result<QName, Failure> {
        let Some((prefix, local)) = name.split_once(':') else {
            let mut bindings = self.bindings.iter().rev();
            let default = bindings.find(|binding| binding.prefix.is_none());
            return Ok(QName {
                ns: default.and_then(Binding::uri),
                prefix: None,
                local: text_from(name),
            });
        };
        check(!local.is_empty() && !local.contains(':'))?;
        let (prefix, uri) = find(&self.bindings, prefix)?;
        Ok(QName {
            ns: Some(uri),
            prefix: Some(prefix),
            local: text_from(local),
        })
    }

    /// Ends the last open element, and gives it the nodes after it.
    fn close(&mut self) -> Result<(), Failure> {
        const UNITS_PER_ITEM: u64 = 60;
        let open = self.open.pop().ok_or(Failure::Malformed)?;
        check_long(self.bindings.len() - open.bindings, UNITS_PER_ITEM)?;
        self.bindings.truncate(open.bindings);
        let first = open.node + 1;
        let children = self.nodes.get(first..).unwrap_or_default();
        if children.is_empty() {
            return Ok(());
        }
        check_memory(size_of_val(children))?;
        let children = self.nodes.split_off(first);
        if let Some(XmlNode::Element(element)) = self.nodes.last_mut() {
            element.children = children;
        }
        Ok(())
    }
}

impl Binding<'_> {
    fn uri(&self) -> Option<Arc<str>> {
        Some(&self.uri).filter(|uri| !uri.is_empty()).cloned()
    }
}

/// The fuel to compare a name with a name that starts with the same `bytes` bytes.
fn units_to_compare(bytes: usize) -> u64 {
    const UNITS_PER_NAME: u64 = 60;
    const UNITS_PER_EQUAL_BYTE: u64 = 26;
    UNITS_PER_NAME + bytes as u64 * UNITS_PER_EQUAL_BYTE
}

/// The prefix and the namespace that `prefix` has in the last of `bindings` for it.
fn find(bindings: &[Binding<'_>], prefix: &str) -> Result<(Arc<str>, Arc<str>), Failure> {
    check_fuel(bindings.len() as u64 * units_to_compare(prefix.len()))?;
    let found = bindings.iter().rev().find_map(|binding| {
        let (name, shared) = binding.prefix.as_ref()?;
        (*name == prefix).then_some((shared, binding))
    });
    let (shared, binding) = found.ok_or(Failure::Malformed)?;
    Ok((shared.clone(), binding.uri().ok_or(Failure::Malformed)?))
}
