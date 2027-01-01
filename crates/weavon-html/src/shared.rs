//! Text layout, HTML escaping, image dimensions and the HTML5 attribute test,
//! which other writers can also use.

use std::borrow::Cow;

use weavon_html_core::escape_from;
use weavon_layout::{Doc, literal, literal_static, space};

pub use weavon_core::shared::{Dimension, Unit, is_html5_attribute, show_fixed};

/// Makes a document from text. Each newline in the text is a forced line break.
pub fn lit(text: &str) -> Doc {
    literal(text)
}

/// Makes a document from text in which a single space is a breakable space
/// and each newline is a forced line break. A run of two or more spaces stays
/// literal text, as in Pandoc.
pub fn words(text: &str) -> Doc {
    let mut doc = Doc::default();
    for (line_index, line) in text.split('\n').enumerate() {
        if line_index > 0 {
            doc += literal_static("\n");
        }
        let mut rest = line;
        while !rest.is_empty() {
            let run = rest.len() - rest.trim_start_matches(' ').len();
            let end = match run {
                0 => rest.find(' ').unwrap_or(rest.len()),
                1 => 0,
                _ => run,
            };
            if end == 0 {
                doc += space();
                rest = &rest[1..];
            } else {
                doc += literal(&rest[..end]);
                rest = &rest[end..];
            }
        }
    }
    doc
}

/// Escapes `&`, `<` and `>` for HTML text content.
pub fn escape_text(text: &str, ascii: bool) -> String {
    escape(text, ascii, false)
}

/// Escapes `&`, `<`, `>`, `"` and `'` for an HTML attribute value.
pub fn escape_attribute(text: &str, ascii: bool) -> String {
    escape(text, ascii, true)
}

/// Escapes text content as [`escape_text`] does without `ascii`. Text
/// without `&`, `<` and `>` needs no copy.
pub(crate) fn escape_text_borrowed(text: &str) -> Cow<'_, str> {
    match text
        .bytes()
        .position(|byte| matches!(byte, b'&' | b'<' | b'>'))
    {
        Some(first) => Cow::Owned(escape_from(text, first, false, false)),
        None => Cow::Borrowed(text),
    }
}

/// Copies each run of bytes that needs no escape in one step.
fn escape(text: &str, ascii: bool, attribute: bool) -> String {
    escape_from(text, 0, ascii, attribute)
}

/// Percent-encodes each byte of `text` other than ASCII letters, digits and
/// `-_.~`, as Pandoc does in a webtex URL.
pub fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_spaces_break_and_space_runs_stay() {
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> with --columns=5: "aaa   bbbZ" does not break; " lead" and "trail " break.
        assert_eq!(words("aaa   bbb").render(Some(5)), "aaa   bbb");
        assert_eq!(words("trail x").render(Some(5)), "trail\nx");
        assert_eq!(words("a\nb").render(None), "a\nb");
        assert_eq!(lit("x").render(None), "x");
    }

    #[test]
    fn escapes_text_and_attributes() {
        assert_eq!(escape_text("<a> & \"'", false), "&lt;a&gt; &amp; \"'");
        assert_eq!(
            escape_attribute("<a> & \"'", false),
            "&lt;a&gt; &amp; &quot;&#39;"
        );
        assert_eq!(escape_text("é©", true), "&#xE9;&#xA9;");
        assert_eq!(escape_attribute("é", true), "&#xE9;");
        assert_eq!(escape_attribute("é", false), "é");
    }
}
