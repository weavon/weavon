//! Encoding and entity helpers for custom XML manifest parts.

use std::borrow::Cow;

/// Splits a qualified name into its prefix and its local name.
pub(crate) fn split_name(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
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

/// Returns `true` when the XML prolog contains a `<!DOCTYPE` declaration.
pub(crate) fn has_doctype(source: &str) -> bool {
    let mut scanner = weavon_core::shared::xml_scan::Scanner::new(source.as_bytes());
    while let Ok(tok) = scanner.read() {
        match tok.kind {
            weavon_core::shared::xml_scan::Kind::Doctype => return true,
            weavon_core::shared::xml_scan::Kind::Text
                if source.get(tok.body).is_some_and(|t| t.contains("]]>")) =>
            {
                return true;
            }
            weavon_core::shared::xml_scan::Kind::Eof => return false,
            _ => {}
        }
    }
    false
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
