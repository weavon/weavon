//! A writer whose output is well formed.
//!
//! Element and attribute names are string constants of this crate, and each value
//! goes through escaping. So a value from a document can never be markup.

use crate::units::{Color, ParaId};

/// Whether XML 1.0 lets a file have the character (production 2 of the standard).
pub(crate) const fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
        && !matches!(c, '\u{FFFE}' | '\u{FFFF}')
}

/// An attribute value written without `std::fmt::Display` dispatch.
#[derive(Clone, Copy)]
pub(crate) enum Attr<'a> {
    Str(&'a str),
    Int(i64),
    Uint(u64),
    Color(Color),
    Hex4(u16),
    Hex8(u32),
}

impl Attr<'_> {
    pub(crate) const fn para_id(id: ParaId) -> Self {
        Self::Hex8(id.get())
    }
}

fn push_escaped(out: &mut String, limit: usize, text: &str) {
    for c in text.chars() {
        if out.len() > limit {
            return;
        }
        match c {
            '\'' => out.push_str("&apos;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
}

fn push_int(out: &mut String, n: i64) {
    if n < 0 {
        out.push('-');
    }
    let mut digits = [0u8; 20];
    let mut pos = digits.len();
    let mut rem = n.unsigned_abs();
    while {
        pos -= 1;
        digits[pos] = b'0' + (rem % 10) as u8;
        rem /= 10;
        rem != 0
    } {}
    if let Ok(text) = std::str::from_utf8(&digits[pos..]) {
        out.push_str(text);
    }
}

fn push_uint(out: &mut String, value: u64) {
    if let Ok(signed) = i64::try_from(value) {
        push_int(out, signed);
        return;
    }
    let mut digits = [0u8; 20];
    let mut pos = digits.len();
    let mut rem = value;
    while {
        pos -= 1;
        digits[pos] = b'0' + (rem % 10) as u8;
        rem /= 10;
        rem != 0
    } {}
    if let Ok(text) = std::str::from_utf8(&digits[pos..]) {
        out.push_str(text);
    }
}

fn push_hex(out: &mut String, value: u32, digits: usize) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut buf = [0u8; 8];
    for (idx, slot) in buf.iter_mut().take(digits).enumerate() {
        let shift = (digits - 1 - idx) * 4;
        *slot = HEX[((value >> shift) & 0xF) as usize];
    }
    if let Ok(s) = std::str::from_utf8(&buf[..digits]) {
        out.push_str(s);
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
pub(crate) type Attributes<'a> = &'a [(&'static str, Attr<'a>)];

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

    /// Begins an element tag without closing it; follow with [`Self::attr`] and
    /// [`Self::close_start`] or [`Self::close_empty`].
    #[inline(never)]
    pub(crate) fn open_tag(&mut self, name: &'static str) {
        if !self.is_full() {
            self.out.push('<');
            self.out.push_str(name);
        }
    }

    #[inline(never)]
    pub(crate) fn attr(&mut self, key: &'static str, value: Attr<'_>) {
        if self.is_full() {
            return;
        }
        self.out.push(' ');
        self.out.push_str(key);
        self.out.push_str("=\"");
        match value {
            Attr::Str(s) => push_escaped(&mut self.out, self.limit, s),
            Attr::Int(n) => push_int(&mut self.out, n),
            Attr::Uint(n) => push_uint(&mut self.out, n),
            Attr::Color(Color::Auto) => self.out.push_str("auto"),
            Attr::Color(Color::Rgb(rgb)) => {
                let packed = (u32::from(rgb.0) << 16) | (u32::from(rgb.1) << 8) | u32::from(rgb.2);
                push_hex(&mut self.out, packed, 6);
            }
            Attr::Hex4(v) => push_hex(&mut self.out, u32::from(v), 4),
            Attr::Hex8(v) => push_hex(&mut self.out, v, 8),
        }
        if !self.is_full() {
            self.out.push('"');
        }
    }

    #[inline(never)]
    pub(crate) fn close_start(&mut self, name: &'static str) {
        if !self.is_full() {
            self.out.push('>');
        }
        self.open.push(name);
    }

    #[inline(never)]
    pub(crate) fn close_empty(&mut self) {
        if !self.is_full() {
            self.out.push_str("/>");
        }
    }

    fn tag(&mut self, name: &'static str, attributes: Attributes<'_>, close: &str) {
        self.open_tag(name);
        for &(key, value) in attributes {
            self.attr(key, value);
        }
        if !self.is_full() {
            self.out.push_str(close);
        }
    }

    /// Whether the part is larger than its limit. Later content is left out, and
    /// [`XmlWriter::finish`] then gives no part.
    fn is_full(&self) -> bool {
        self.out.len() > self.limit
    }

    #[inline(never)]
    pub(crate) fn start(&mut self, name: &'static str, attributes: Attributes<'_>) {
        if !self.is_full() {
            self.tag(name, attributes, ">");
        }
        self.open.push(name);
    }

    #[inline(never)]
    pub(crate) fn end(&mut self) {
        if let Some(name) = self.open.pop()
            && !self.is_full()
        {
            self.out.push_str("</");
            self.out.push_str(name);
            self.out.push('>');
        }
    }

    #[inline(never)]
    pub(crate) fn empty(&mut self, name: &'static str, attributes: Attributes<'_>) {
        if !self.is_full() {
            self.tag(name, attributes, "/>");
        }
    }

    /// An empty element with the attribute `w:val`.
    #[inline(never)]
    pub(crate) fn value(&mut self, name: &'static str, value: Attr<'_>) {
        self.empty(name, &[("w:val", value)]);
    }

    /// The element of an on or off property.
    #[inline(never)]
    pub(crate) fn toggle(&mut self, name: &'static str, on: Option<bool>) {
        match on {
            Some(true) => self.empty(name, &[]),
            Some(false) => self.value(name, Attr::Str("0")),
            None => {}
        }
    }

    #[inline(never)]
    pub(crate) fn text(&mut self, text: &str) {
        if !self.is_full() {
            push_escaped(&mut self.out, self.limit, text);
        }
    }

    /// Adds XML that is known to be well formed.
    #[inline(never)]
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
    #[inline(never)]
    pub(crate) fn finish(mut self) -> Option<Vec<u8>> {
        while !self.open.is_empty() {
            self.end();
        }
        (!self.is_full()).then(|| self.out.into_bytes())
    }
}
