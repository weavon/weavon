use std::fmt::Write as _;

use crate::overlay::RenderError;
use crate::page::Color;

/// An SVG text of at most `limit` bytes. After the first part that does not
/// fit, it takes no more text, and [`Svg::finish`] gives the error.
pub(crate) struct Svg {
    out: String,
    limit: usize,
    is_full: bool,
    number: String,
}

impl Svg {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            out: String::new(),
            limit,
            is_full: false,
            number: String::new(),
        }
    }

    pub(crate) fn finish(self) -> Result<String, RenderError> {
        if self.is_full {
            return Err(RenderError::OutputLimit { limit: self.limit });
        }
        Ok(self.out)
    }

    pub(crate) fn raw(&mut self, text: &str) {
        let needed = self.out.len().saturating_add(text.len());
        self.is_full |= needed > self.limit;
        if self.is_full {
            return;
        }
        if needed > self.out.capacity() {
            let double = self.out.capacity().saturating_mul(2);
            let target = needed.max(double).min(self.limit);
            self.out.reserve_exact(target - self.out.len());
        }
        self.out.push_str(text);
    }

    pub(crate) fn num(&mut self, value: f64) {
        if self.is_full {
            return;
        }
        let mut number = std::mem::take(&mut self.number);
        number.clear();
        let whole = value as i32;
        let _infallible = if f64::from(whole) == value {
            write!(number, "{whole}")
        } else {
            write!(number, "{value:.3}")
        };
        let kept = if number.contains('.') {
            number.trim_end_matches('0').trim_end_matches('.')
        } else {
            &number
        };
        self.raw(if kept == "-0" { "0" } else { kept });
        self.number = number;
    }

    /// Writes the template with one of the values in place of each `~`.
    pub(crate) fn fill(&mut self, template: &str, values: &[f64]) {
        let mut values = values.iter();
        for (index, part) in template.split('~').enumerate() {
            if index > 0
                && let Some(&value) = values.next()
            {
                self.num(value);
            }
            self.raw(part);
        }
    }

    pub(crate) fn text(&mut self, text: &str) {
        let mut start = 0;
        for (index, character) in text.char_indices() {
            let escaped = match character {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&#39;",
                '\t' => "&#9;",
                '\n' => "&#10;",
                '\r' => "&#13;",
                other if xml_forbids(other) => "\u{FFFD}",
                _ => continue,
            };
            self.raw(&text[start..index]);
            self.raw(escaped);
            start = index + character.len_utf8();
        }
        self.raw(&text[start..]);
    }

    pub(crate) fn attr(&mut self, name: &str, value: &str) {
        self.raw(" ");
        self.raw(name);
        self.raw("=\"");
        self.text(value);
        self.raw("\"");
    }

    pub(crate) fn paint(&mut self, name: &str, color: Color, opacity: f32) {
        let Some(([r, g, b], alpha)) = srgb(color) else {
            return self.attr(name, "none");
        };
        self.attr(name, &format!("#{r:02x}{g:02x}{b:02x}"));
        let opacity = f64::from(opacity.clamp(0.0, 1.0)) * alpha;
        if opacity < 1.0 {
            self.raw(" ");
            self.raw(name);
            self.fill("-opacity=\"~\"", &[opacity]);
        }
    }
}

/// Whether XML 1.0 forbids the character in a document, even as a
/// character reference.
pub(crate) fn xml_forbids(character: char) -> bool {
    matches!(
        character,
        '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}'
    )
}

fn srgb(color: Color) -> Option<([u8; 3], f64)> {
    match color {
        Color::Transparent | Color::Rgba { a: 0, .. } => None,
        Color::Gray { level } => Some(([level; 3], 1.0)),
        Color::Rgba { r, g, b, a } => Some(([r, g, b], f64::from(a) / 255.0)),
        Color::Cmyk { c, m, y, k } => {
            let channel = |ink: u8| {
                let value = (u32::from(255 - ink) * u32::from(255 - k) + 127) / 255;
                u8::try_from(value).unwrap_or(u8::MAX)
            };
            Some(([channel(c), channel(m), channel(y)], 1.0))
        }
    }
}
