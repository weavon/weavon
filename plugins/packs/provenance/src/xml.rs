//! An XML writer for the builders, and the parts of the XML reader that the
//! format modules share.

use weavon_archive::xml::{XmlElement, escape_xml_attr, escape_xml_text};
use weavon_plugin_kit::xml::attr;

/// Writes XML elements into a string. An attribute with an empty value is not
/// written.
pub(crate) struct Writer {
    out: String,
    open: Vec<&'static str>,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Writer {
            out: String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"),
            open: Vec::new(),
        }
    }

    fn start(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.out.push('<');
        self.out.push_str(name);
        for (name, value) in attrs {
            if value.is_empty() {
                continue;
            }
            self.out.push(' ');
            self.out.push_str(name);
            self.out.push_str("=\"");
            escape_xml_attr(value, &mut self.out);
            self.out.push('"');
        }
    }

    pub(crate) fn open(&mut self, name: &'static str, attrs: &[(&str, &str)]) {
        self.start(name, attrs);
        self.out.push('>');
        self.open.push(name);
    }

    pub(crate) fn close(&mut self) {
        if let Some(name) = self.open.pop() {
            self.out.push_str("</");
            self.out.push_str(name);
            self.out.push('>');
        }
    }

    pub(crate) fn empty(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.start(name, attrs);
        self.out.push_str("/>");
    }

    /// Writes an element with text, or nothing when `text` is empty.
    pub(crate) fn text(&mut self, name: &'static str, text: &str) {
        if text.is_empty() {
            return;
        }
        self.open(name, &[]);
        escape_xml_text(text, &mut self.out);
        self.close();
    }

    pub(crate) fn finish(mut self) -> String {
        while !self.open.is_empty() {
            self.close();
        }
        self.out.push('\n');
        self.out
    }
}

/// The text of `element` when it has one piece of text and no element.
pub(crate) fn plain_text(element: &XmlElement) -> &str {
    use weavon_archive::xml::XmlNode;
    match element.children.as_slice() {
        [XmlNode::Text(text)] => text.trim(),
        _ => "",
    }
}

pub(crate) fn child_text<'e>(element: &'e XmlElement, local: &str) -> &'e str {
    element.child_local(local).map_or("", plain_text)
}

/// The value of the attribute `local`, or an empty text.
pub(crate) fn value<'e>(element: &'e XmlElement, local: &str) -> &'e str {
    attr(element, local).map_or("", str::trim)
}

/// The descendants of `element` with the local name `local`, in document
/// order. It does not look in an element that it finds.
pub(crate) fn descendants<'e>(element: &'e XmlElement, local: &str) -> Vec<&'e XmlElement> {
    fn visit<'e>(element: &'e XmlElement, local: &str, found: &mut Vec<&'e XmlElement>) {
        for child in element.elements() {
            if child.name.local == *local {
                found.push(child);
            } else {
                visit(child, local, found);
            }
        }
    }
    let mut found = Vec::new();
    visit(element, local, &mut found);
    found
}
