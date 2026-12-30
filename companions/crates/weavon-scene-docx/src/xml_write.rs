//! A writer whose output is well formed.
//!
//! Element and attribute names are string constants of this crate, and each value
//! goes through [`Escaped`]. So a value from a document can never be markup.

use std::fmt::{self, Display, Write};

/// Whether XML 1.0 lets a file have the character (production 2 of the standard).
pub(crate) const fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
        && !matches!(c, '\u{FFFE}' | '\u{FFFF}')
}

/// Escapes what goes through it, and removes each character that XML 1.0 does not
/// have.
struct Escaped<'a>(&'a mut String, usize);

impl Write for Escaped<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for c in text.chars() {
            if self.0.len() > self.1 {
                return Err(fmt::Error);
            }
            match c {
                '\'' => self.0.push_str("&apos;"),
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                // A parser changes these characters in an attribute to a space.
                '\t' => self.0.push_str("&#9;"),
                '\n' => self.0.push_str("&#10;"),
                '\r' => self.0.push_str("&#13;"),
                c if is_xml_char(c) => self.0.push(c),
                _ => {}
            }
        }
        Ok(())
    }
}

/// A part of the package while the writer makes it.
#[derive(Debug)]
pub(crate) struct XmlWriter {
    out: String,
    open: Vec<&'static str>,
    limit: usize,
}

/// The attributes of an element.
pub(crate) type Attributes<'a> = &'a [(&'static str, &'a dyn Display)];

impl XmlWriter {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            out: String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n"),
            open: Vec::new(),
            limit,
        }
    }

    /// A writer of elements that go into a different part.
    pub(crate) fn fragment() -> Self {
        Self {
            out: String::new(),
            open: Vec::new(),
            limit: usize::MAX,
        }
    }

    pub(crate) fn into_fragment(self) -> String {
        self.out
    }

    fn tag(&mut self, name: &'static str, attributes: Attributes<'_>, close: &str) {
        self.out.push('<');
        self.out.push_str(name);
        for (key, value) in attributes {
            self.out.push(' ');
            self.out.push_str(key);
            self.out.push_str("=\"");
            if write!(Escaped(&mut self.out, self.limit), "{value}").is_err() {
                return;
            }
            self.out.push('"');
        }
        self.out.push_str(close);
    }

    /// Whether the part is larger than its limit. Later content is left out, and
    /// [`XmlWriter::finish`] then gives no part.
    fn is_full(&self) -> bool {
        self.out.len() > self.limit
    }

    pub(crate) fn start(&mut self, name: &'static str, attributes: Attributes<'_>) {
        if !self.is_full() {
            self.tag(name, attributes, ">");
        }
        self.open.push(name);
    }

    pub(crate) fn end(&mut self) {
        if let Some(name) = self.open.pop()
            && !self.is_full()
        {
            self.out.push_str("</");
            self.out.push_str(name);
            self.out.push('>');
        }
    }

    pub(crate) fn empty(&mut self, name: &'static str, attributes: Attributes<'_>) {
        if !self.is_full() {
            self.tag(name, attributes, "/>");
        }
    }

    /// An empty element with the attribute `w:val`.
    pub(crate) fn value(&mut self, name: &'static str, value: &dyn Display) {
        self.empty(name, &[("w:val", value)]);
    }

    /// The element of an on or off property.
    pub(crate) fn toggle(&mut self, name: &'static str, on: Option<bool>) {
        match on {
            Some(true) => self.empty(name, &[]),
            Some(false) => self.value(name, &"0"),
            None => {}
        }
    }

    pub(crate) fn text(&mut self, text: &str) {
        if !self.is_full() {
            let _ = Escaped(&mut self.out, self.limit).write_str(text);
        }
    }

    /// Adds XML that is known to be well formed.
    pub(crate) fn raw(&mut self, xml: &crate::model::Omml) {
        if !self.is_full() {
            let remaining = self.limit - self.out.len();
            if xml.as_str().len() > remaining {
                self.limit = 0;
            } else {
                self.out.push_str(xml.as_str());
            }
        }
    }

    /// Writes an element only when `content` writes something in it.
    pub(crate) fn group(&mut self, name: &'static str, content: impl FnOnce(&mut Self)) {
        let before = self.out.len();
        self.start(name, &[]);
        let inside = self.out.len();
        content(self);
        if self.out.len() == inside && !self.is_full() {
            self.open.pop();
            self.out.truncate(before);
        } else {
            self.end();
        }
    }

    /// The part, or `None` when it is larger than its limit.
    pub(crate) fn finish(mut self) -> Option<Vec<u8>> {
        while !self.open.is_empty() {
            self.end();
        }
        (!self.is_full()).then(|| self.out.into_bytes())
    }
}
