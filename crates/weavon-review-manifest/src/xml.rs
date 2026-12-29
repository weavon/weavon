//! A small XML scanner for the parts that a manifest touches.

use std::borrow::Cow;
use std::ops::Range;

use crate::json::SyntaxError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Token<'a> {
    Start {
        name: &'a str,
        attributes: &'a str,
        is_empty: bool,
        span: Range<usize>,
    },
    End {
        name: &'a str,
        span: Range<usize>,
    },
    Text(&'a str),
    CData(&'a str),
}

/// Splits `text` into tokens. A comment, a processing instruction and the XML
/// declaration give no token. A document type declaration is an error.
pub(crate) fn tokens(text: &str) -> Result<Vec<Token<'_>>, SyntaxError> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let error = |detail| SyntaxError { offset: at, detail };
        let until = |end: &str, detail| {
            rest.find(end)
                .map(|found| found + end.len())
                .ok_or(error(detail))
        };
        let len = if !rest.starts_with('<') {
            let len = rest.find('<').unwrap_or(rest.len());
            out.push(Token::Text(&rest[..len]));
            len
        } else if rest.starts_with("<!--") {
            until("-->", "a comment with no end")?
        } else if rest.starts_with("<?") {
            until("?>", "a processing instruction with no end")?
        } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let len = until("]]>", "a CDATA section with no end")?;
            out.push(Token::CData(&body[..len - "<![CDATA[]]>".len()]));
            len
        } else if rest.starts_with("<!") {
            return Err(error("a document type declaration"));
        } else {
            let len = tag_len(rest).ok_or(error("a tag with no end"))?;
            out.push(tag(&rest[1..len - 1], at..at + len).ok_or(error("a tag with no name"))?);
            len
        };
        at += len;
    }
    Ok(out)
}

/// Returns the length of the tag at the start of `text`. A `>` in a quoted
/// attribute value does not end the tag.
fn tag_len(text: &str) -> Option<usize> {
    let mut quote = None;
    for (at, b) in text.bytes().enumerate() {
        match (quote, b) {
            (Some(open), b) if b == open => quote = None,
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(at + 1),
            _ => {}
        }
    }
    None
}

fn tag(body: &str, span: Range<usize>) -> Option<Token<'_>> {
    if let Some(name) = body.strip_prefix('/') {
        let name = name.trim_ascii();
        return (!name.is_empty()).then_some(Token::End { name, span });
    }
    let (body, is_empty) = match body.strip_suffix('/') {
        Some(body) => (body, true),
        None => (body, false),
    };
    let name_len = body
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(body.len());
    let (name, attributes) = body.split_at(name_len);
    (!name.is_empty()).then_some(Token::Start {
        name,
        attributes,
        is_empty,
        span,
    })
}

/// Splits a qualified name into its prefix and its local name.
pub(crate) fn split_name(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
}

/// Returns the decoded value of the attribute with the qualified name `name`.
pub(crate) fn attribute(attributes: &str, name: &str) -> Option<String> {
    let mut rest = attributes;
    loop {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_ascii_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, next) = after[1..].split_once(quote)?;
        if key.trim_ascii() == name {
            return decode_entities(value);
        }
        rest = next;
    }
}

/// Replaces each character and predefined entity reference. Returns `None`
/// when a reference is not valid.
pub(crate) fn decode_entities(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        let (reference, next) = after.split_once(';')?;
        out.push_str(before);
        out.push(match reference {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = reference.strip_prefix('#')?;
                let code = match number.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => number.parse(),
                };
                char::from_u32(code.ok()?)?
            }
        });
        rest = next;
    }
    out.push_str(rest);
    Some(out)
}

pub(crate) fn escape_custom_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Decodes the bytes of a part as UTF-8, or as UTF-16 when they start as
/// UTF-16. Returns `None` when the bytes are not valid.
pub(crate) fn decode_bytes(bytes: &[u8]) -> Option<Cow<'_, str>> {
    let utf16 = |read: fn([u8; 2]) -> u16| {
        let (units, rest) = bytes.as_chunks::<2>();
        let units: Vec<u16> = units.iter().map(|unit| read(*unit)).collect();
        let text = String::from_utf16(&units).ok()?;
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned();
        rest.is_empty().then_some(Cow::Owned(text))
    };
    match bytes {
        [0xFF, 0xFE, ..] | [b'<', 0, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] | [0, b'<', ..] => utf16(u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => std::str::from_utf8(rest).ok().map(Cow::Borrowed),
        _ => std::str::from_utf8(bytes).ok().map(Cow::Borrowed),
    }
}
