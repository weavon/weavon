use std::fmt::Write as _;

use crate::overlay::RenderError;
use crate::page::Color;

pub(crate) struct Svg {
    out: String,
    limit: usize,
    scratch: String,
}

impl Svg {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            out: String::new(),
            limit,
            scratch: String::new(),
        }
    }

    pub(crate) fn finish(self) -> String {
        self.out
    }

    pub(crate) fn raw(&mut self, text: &str) -> Result<(), RenderError> {
        let limit = self.limit;
        let needed = self
            .out
            .len()
            .checked_add(text.len())
            .filter(|&needed| needed <= limit)
            .ok_or(RenderError::OutputLimit { limit })?;
        if needed > self.out.capacity() {
            let target = needed.max(self.out.capacity().saturating_mul(2)).min(limit);
            self.out.reserve_exact(target - self.out.len());
        }
        self.out.push_str(text);
        Ok(())
    }

    fn scratch(&mut self, fill: impl FnOnce(&mut String)) -> Result<(), RenderError> {
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        fill(&mut scratch);
        let written = self.raw(&scratch);
        self.scratch = scratch;
        written
    }

    pub(crate) fn num(&mut self, value: f64) -> Result<(), RenderError> {
        self.scratch(|text| {
            let _infallible = write!(text, "{value:.3}");
            let kept = text.trim_end_matches('0').trim_end_matches('.').len();
            text.truncate(kept);
            if text == "-0" {
                text.remove(0);
            }
        })
    }

    pub(crate) fn int(&mut self, value: impl Into<u64>) -> Result<(), RenderError> {
        let value = value.into();
        self.scratch(|text| {
            let _infallible = write!(text, "{value}");
        })
    }

    pub(crate) fn text(&mut self, text: &str) -> Result<(), RenderError> {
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
            self.raw(&text[start..index])?;
            self.raw(escaped)?;
            start = index + character.len_utf8();
        }
        self.raw(&text[start..])
    }

    fn name(&mut self, name: &str) -> Result<(), RenderError> {
        self.raw(" ")?;
        self.raw(name)?;
        self.raw("=\"")
    }

    pub(crate) fn attr(&mut self, name: &str, value: &str) -> Result<(), RenderError> {
        self.name(name)?;
        self.raw(value)?;
        self.raw("\"")
    }

    pub(crate) fn attr_num(&mut self, name: &str, value: f64) -> Result<(), RenderError> {
        self.name(name)?;
        self.num(value)?;
        self.raw("\"")
    }

    pub(crate) fn attr_int(
        &mut self,
        name: &str,
        value: impl Into<u64>,
    ) -> Result<(), RenderError> {
        self.name(name)?;
        self.int(value)?;
        self.raw("\"")
    }

    pub(crate) fn attr_text(&mut self, name: &str, value: &str) -> Result<(), RenderError> {
        self.name(name)?;
        self.text(value)?;
        self.raw("\"")
    }

    pub(crate) fn paint(
        &mut self,
        name: &str,
        color: Color,
        opacity: f32,
    ) -> Result<(), RenderError> {
        let Some(([r, g, b], alpha)) = srgb(color) else {
            return self.attr(name, "none");
        };
        self.name(name)?;
        self.scratch(|text| {
            let _infallible = write!(text, "#{r:02x}{g:02x}{b:02x}");
        })?;
        self.raw("\"")?;
        let opacity = f64::from(opacity.clamp(0.0, 1.0)) * alpha;
        if opacity < 1.0 {
            self.raw(" ")?;
            self.raw(name)?;
            self.raw("-opacity=\"")?;
            self.num(opacity)?;
            self.raw("\"")?;
        }
        Ok(())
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
