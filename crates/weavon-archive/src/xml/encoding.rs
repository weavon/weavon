//! Character encodings of XML parts in Office and OpenDocument packages.

use std::borrow::Cow;

use super::{XmlError, decode_utf8};
use weavon_core::shared::xml_scan::{Attributes, Kind, Scanner, is_space};
use weavon_core::{DecodeTextError, TextEncoding, decode_text};

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

fn wide(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xFF\xFE")
        || bytes.starts_with(b"\xFE\xFF")
        || matches!(bytes, [0, _, _, _, ..] | [_, 0, _, _, ..])
}

fn non_utf8_encoding(bytes: &[u8]) -> Option<&str> {
    if !bytes.starts_with(b"<?xml") {
        return None;
    }
    let token = Scanner::new(bytes).read().ok()?;
    if token.kind != Kind::Declaration {
        return None;
    }
    let body = std::str::from_utf8(bytes.get(token.body)?).ok()?;
    let mut attrs = Attributes::new(body, 3);
    while let Ok(Some(attr)) = attrs.read() {
        if attr.name == "encoding" {
            let name = attr.value;
            return (!name.eq_ignore_ascii_case("utf-8") && !name.eq_ignore_ascii_case("utf8"))
                .then_some(name);
        }
    }
    None
}

/// Whether a UTF-8 scanner needs to check the encoding before reading the part.
pub fn needs_transcoding(bytes: &[u8]) -> bool {
    wide(bytes) || non_utf8_encoding(bytes).is_some()
}

fn implied_bom(bytes: &[u8]) -> Option<[u8; 2]> {
    if matches!(
        bytes,
        [0, 0, ..] | [_, _, 0, 0, ..] | [0xff, 0xfe, ..] | [0xfe, 0xff, ..]
    ) {
        return None;
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    let little = bytes.first() != Some(&0);
    for &[a, b] in pairs {
        let (low, high) = if little { (a, b) } else { (b, a) };
        if high != 0 {
            return None;
        }
        if !is_space(low) {
            return (low == b'<').then_some(if little { [0xff, 0xfe] } else { [0xfe, 0xff] });
        }
    }
    None
}

fn decode_wide(bytes: Cow<'_, [u8]>) -> Result<String, usize> {
    let (input, shift) = match implied_bom(&bytes) {
        Some(bom) => {
            let mut input = Vec::with_capacity(bytes.len().saturating_add(2));
            input.extend_from_slice(&bom);
            input.extend_from_slice(&bytes);
            (input, 2)
        }
        None => (bytes.into_owned(), 0),
    };
    match decode_text(input) {
        Ok(decoded)
            if matches!(
                decoded.encoding,
                TextEncoding::Utf16Le | TextEncoding::Utf16Be
            ) =>
        {
            Ok(decoded.text)
        }
        Err(
            DecodeTextError::Truncated { offset, .. } | DecodeTextError::Invalid { offset, .. },
        ) => Err(offset.saturating_sub(shift)),
        _ => Err(0),
    }
}

fn legacy(bytes: &[u8]) -> Result<Option<String>, XmlError> {
    let Some(name) = non_utf8_encoding(bytes) else {
        return Ok(None);
    };
    weavon_ast::match_name! { name.to_ascii_lowercase().as_str(),
        "iso-8859-1" | "iso_8859-1" | "iso8859-1" | "iso88591" | "iso_8859-1:1987"
        | "iso-ir-100" | "latin1" | "latin-1" | "l1" | "ibm819" | "cp819" | "csisolatin1" => {
            if !bytes.is_ascii() {
                let mut text = String::with_capacity(bytes.len() + bytes.len() / 8);
                text.extend(bytes.iter().copied().map(char::from));
                return Ok(Some(text));
            }
        },
        "us-ascii" | "ascii" | "ansi_x3.4-1968" | "iso-ir-6" | "us" | "ibm367" | "cp367" | "csascii" => {
            if let Some((offset, &byte)) = bytes.iter().enumerate().find(|(_, b)| !b.is_ascii()) {
                return Err(XmlError::NotUtf8 { byte, offset });
            }
        },
        _ => (),
    }
    Ok(None)
}

/// Borrows UTF-8 after its byte order mark and transcodes other encodings.
pub fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, XmlError> {
    if wide(bytes) {
        return decode_wide(Cow::Borrowed(bytes))
            .map(Cow::Owned)
            .map_err(|offset| XmlError::NotUtf8 {
                byte: bytes.get(offset).copied().unwrap_or(0),
                offset,
            });
    }
    match legacy(bytes)? {
        Some(text) => Ok(Cow::Owned(text)),
        None => decode_utf8(bytes).map(Cow::Borrowed),
    }
}

/// Reuses the DOCX part buffer and returns its UTF-8 content offset.
pub fn decode_owned(bytes: Vec<u8>) -> Result<(String, usize), XmlError> {
    if wide(&bytes) {
        let byte = bytes.first().copied().unwrap_or(0);
        return decode_wide(Cow::Owned(bytes))
            .map(|text| (text, 0))
            .map_err(|offset| XmlError::NotUtf8 { byte, offset });
    }
    if let Some(text) = legacy(&bytes)? {
        return Ok((text, 0));
    }
    let start = if bytes.starts_with(UTF8_BOM) {
        UTF8_BOM.len()
    } else {
        0
    };
    String::from_utf8(bytes)
        .map(|text| (text, start))
        .map_err(|err| {
            let offset = err.utf8_error().valid_up_to();
            XmlError::NotUtf8 {
                byte: err.as_bytes().get(offset).copied().unwrap_or(0),
                offset,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_the_source_offset_and_reader_specific_error_byte() {
        for (input, offset, byte) in [
            (&b"\xff\xfe<\0x"[..], 4, b'x'),
            (&b" \0<\0x"[..], 4, b'x'),
            (&b"\0\t\0<\xd8\0"[..], 4, 0xd8),
        ] {
            assert_eq!(decode(input), Err(XmlError::NotUtf8 { byte, offset }));
            assert_eq!(
                decode_owned(input.to_vec()),
                Err(XmlError::NotUtf8 {
                    byte: input[0],
                    offset
                })
            );
        }
    }

    #[test]
    fn utf8_mark_precedes_the_encoding_declaration() {
        let input = b"\xef\xbb\xbf<?xml encoding='latin1'?><p>\xc3\xa9</p>";
        assert!(!needs_transcoding(input));
        let (text, start) = decode_owned(input.to_vec()).unwrap();
        assert_eq!(start, 3);
        assert_eq!(decode(input).unwrap(), &text[start..]);
        assert!(text.ends_with("<p>é</p>"));
    }
}
