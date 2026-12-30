//! The element API of the XML DOM and the XML escape functions.

use crate::gather::one;
use weavon_ast::Text;
use weavon_ast::slicing::SliceExt as _;

use super::{QName, XmlElement, XmlNode, first_invalid_xml_char};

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
    #[inline(never)]
    pub fn children_ns<'a, 'b>(&'a self, ns: &'b str, local: &'b str) -> FilteredElements<'a, 'b> {
        FilteredElements {
            inner: self.children.iter(),
            ns: Some(ns),
            local,
        }
    }

    /// Iterates over all child elements with matching local name.
    #[inline(never)]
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
        let mut stack: Vec<&[XmlNode]> = one(&self.children);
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
        let mut stack = one(Step::Element(self));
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
    if first_invalid_xml_char(text).is_some() {
        text.retain(|c| !is_illegal_xml_1_0_char(c));
    }
}

/// Escapes character data for XML text content, stripping illegal XML 1.0 control characters.
pub fn escape_xml_text(text: &str, out: &mut String) {
    escape(text, b"", out);
}

/// Escapes character data for a double-quoted XML attribute value.
pub fn escape_xml_attr(text: &str, out: &mut String) {
    escape(text, b"\"", out);
}

/// Escapes XML text, including double quotation marks.
pub fn escape_xml_text_quot(text: &str, out: &mut String) {
    escape(text, b"\"", out);
}

/// Escapes XML text, including `"` as `&quot;` and `'` as `&#39;`, and strips
/// the characters that XML 1.0 forbids.
pub fn escape_xml_text_apos(text: &str, out: &mut String) {
    escape(text, b"\"'", out);
}

/// Escapes the markup characters and each quotation mark of `quotes`, and
/// strips the characters that XML 1.0 forbids.
fn escape(text: &str, quotes: &[u8], out: &mut String) {
    let bytes = text.as_bytes();
    let mut run = 0;
    for (at, &byte) in bytes.iter().enumerate() {
        let (length, replacement) = match byte {
            b'&' => (1, "&amp;"),
            b'<' => (1, "&lt;"),
            b'>' => (1, "&gt;"),
            b'"' if quotes.contains(&byte) => (1, "&quot;"),
            b'\'' if quotes.contains(&byte) => (1, "&#39;"),
            b'\t' | b'\n' | b'\r' => continue,
            0..0x20 => (1, ""),
            0xEF if matches!(bytes.get(at + 1..at + 3), Some([0xBF, 0xBE | 0xBF])) => (3, ""),
            _ => continue,
        };
        out.push_str(text.at(run..at));
        out.push_str(replacement);
        run = at + length;
    }
    out.push_str(text.at(run..));
}
