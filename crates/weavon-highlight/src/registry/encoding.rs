//! XML byte decoding for syntax definitions matching Pandoc 3.15.

pub(super) fn decode_xml_bytes(bytes: &[u8]) -> Result<String, String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        if let Some(enc) = declared_encoding_bytes(rest)
            && !matches!(enc.as_str(), "utf-8" | "utf8")
        {
            return Err(format!(
                "1:1: byte order mark contradicts declared encoding {enc}"
            ));
        }
        return decode_utf8(rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16_with_decl(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16_with_decl(rest, false);
    }
    if bytes.starts_with(&[0x3C, 0x00, 0x3F, 0x00]) {
        return decode_utf16_with_decl(bytes, true);
    }
    if bytes.starts_with(&[0x00, 0x3C, 0x00, 0x3F]) {
        return decode_utf16_with_decl(bytes, false);
    }
    match declared_encoding_bytes(bytes).as_deref() {
        None | Some("utf-8" | "utf8") => decode_utf8(bytes),
        Some("iso-8859-1" | "iso_8859-1" | "latin1" | "latin-1") => {
            Ok(bytes.iter().map(|&b| char::from(b)).collect())
        }
        Some("us-ascii" | "ascii") => decode_ascii(bytes),
        Some(enc @ ("utf-16" | "utf-16le" | "utf-16be")) => Err(format!(
            "1:1: byte order or encoding contradicts declared encoding {enc}"
        )),
        Some(enc) => Err(format!("1:1: unsupported encoding: {enc}")),
    }
}

pub(super) fn validate_declared_encoding(text: &str) -> Result<(), String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if let Some(enc) = declared_encoding_bytes(text.as_bytes())
        && !is_supported_encoding(&enc)
    {
        return Err(format!("1:1: unsupported encoding: {enc}"));
    }
    Ok(())
}

fn decode_utf16_with_decl(bytes: &[u8], little_endian: bool) -> Result<String, String> {
    if let Some(enc) = declared_encoding_utf16(bytes, little_endian) {
        let allowed = if little_endian {
            matches!(enc.as_str(), "utf-16" | "utf-16le")
        } else {
            matches!(enc.as_str(), "utf-16" | "utf-16be")
        };
        if !allowed {
            return Err(format!(
                "1:1: byte order or encoding contradicts declared encoding {enc}"
            ));
        }
    }
    decode_utf16(bytes, little_endian)
}

fn is_supported_encoding(enc: &str) -> bool {
    matches!(
        enc,
        "utf-8"
            | "utf8"
            | "iso-8859-1"
            | "iso_8859-1"
            | "latin1"
            | "latin-1"
            | "us-ascii"
            | "ascii"
            | "utf-16"
            | "utf-16le"
            | "utf-16be"
    )
}

fn line_col(prefix: &str) -> (usize, usize) {
    let line = 1 + prefix.matches('\n').count();
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let column = 1 + prefix
        .get(line_start..)
        .unwrap_or("")
        .chars()
        .filter(|&c| c != '\r')
        .count();
    (line, column)
}

fn decode_utf8(bytes: &[u8]) -> Result<String, String> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_owned()),
        Err(error) => {
            let valid = std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or("");
            let (line, col) = line_col(valid);
            Err(format!("{line}:{col}: invalid UTF-8 byte sequence"))
        }
    }
}

fn decode_ascii(bytes: &[u8]) -> Result<String, String> {
    if let Some(pos) = bytes.iter().position(|&b| b >= 0x80) {
        let valid = std::str::from_utf8(&bytes[..pos]).unwrap_or("");
        let (line, col) = line_col(valid);
        return Err(format!(
            "{line}:{col}: non-ASCII byte in a document declared US-ASCII"
        ));
    }
    Ok(bytes.iter().map(|&b| char::from(b)).collect())
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, String> {
    let mut out = String::with_capacity(bytes.len() / 2);
    let mut line = 1usize;
    let mut col = 1usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        let unit = if little_endian {
            u16::from_le_bytes([bytes[i], bytes[i + 1]])
        } else {
            u16::from_be_bytes([bytes[i], bytes[i + 1]])
        };
        i += 2;
        let ch = if (0xD800..=0xDBFF).contains(&unit) {
            if i + 1 >= bytes.len() {
                return Err(format!(
                    "{line}:{col}: invalid UTF-16 input: unpaired surrogate"
                ));
            }
            let low = if little_endian {
                u16::from_le_bytes([bytes[i], bytes[i + 1]])
            } else {
                u16::from_be_bytes([bytes[i], bytes[i + 1]])
            };
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(format!(
                    "{line}:{col}: invalid UTF-16 input: unpaired surrogate"
                ));
            }
            i += 2;
            let cp = 0x10000 + (((u32::from(unit) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
            char::from_u32(cp).unwrap_or('\u{FFFD}')
        } else if (0xDC00..=0xDFFF).contains(&unit) {
            return Err(format!(
                "{line}:{col}: invalid UTF-16 input: unpaired surrogate"
            ));
        } else {
            char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}')
        };
        if ch == '\n' {
            line += 1;
            col = 1;
        } else if ch != '\r' {
            col += 1;
        }
        out.push(ch);
    }
    if i < bytes.len() {
        return Err(format!(
            "{line}:{col}: invalid UTF-16 input: odd number of bytes"
        ));
    }
    Ok(out)
}

fn declared_encoding_bytes(bytes: &[u8]) -> Option<String> {
    let rest = bytes.strip_prefix(b"<?xml")?;
    if !matches!(rest.first(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        return None;
    }
    let end = rest.windows(2).position(|w| w == b"?>")?;
    let decl: String = rest[..end].iter().map(|&b| char::from(b)).collect();
    declared_encoding_in_decl(&decl)
}

fn declared_encoding_utf16(bytes: &[u8], little_endian: bool) -> Option<String> {
    let mut header = String::new();
    let mut i = 0usize;
    while i + 1 < bytes.len() && header.len() < 1024 {
        let unit = if little_endian {
            u16::from_le_bytes([bytes[i], bytes[i + 1]])
        } else {
            u16::from_be_bytes([bytes[i], bytes[i + 1]])
        };
        i += 2;
        if (0xD800..=0xDFFF).contains(&unit) {
            return None;
        }
        let ch = char::from_u32(u32::from(unit))?;
        header.push(ch);
        if header.len() == 5 && header != "<?xml" {
            return None;
        }
        if header.len() == 6 && !matches!(ch, ' ' | '\t' | '\r' | '\n') {
            return None;
        }
        if header.ends_with("?>") {
            let body = header.strip_prefix("<?xml")?.strip_suffix("?>")?;
            return declared_encoding_in_decl(body);
        }
    }
    None
}

fn declared_encoding_in_decl(mut rest: &str) -> Option<String> {
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        if rest.is_empty() {
            return None;
        }
        let name_end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.' | ':'))
            .unwrap_or(rest.len());
        if name_end == 0 {
            return None;
        }
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start_matches([' ', '\t', '\r', '\n']);
        rest = rest.strip_prefix('=')?;
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        let quote = rest.chars().next().filter(|&c| c == '"' || c == '\'')?;
        rest = &rest[quote.len_utf8()..];
        let val_end = rest.find(quote)?;
        let value = &rest[..val_end];
        if name == "encoding" {
            return Some(value.to_ascii_lowercase());
        }
        rest = &rest[val_end + quote.len_utf8()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_xml_encodings_matching_pandoc_3_15() {
        let body = "<language name=\"Q\"><!-- café --></language>";
        let utf16_le = |s: &str, bom: bool| {
            let mut out = if bom { vec![0xFF, 0xFE] } else { Vec::new() };
            for u in s.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        };
        let utf16_be = |s: &str, bom: bool| {
            let mut out = if bom { vec![0xFE, 0xFF] } else { Vec::new() };
            for u in s.encode_utf16() {
                out.extend_from_slice(&u.to_be_bytes());
            }
            out
        };

        let utf16_decl = format!("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n{body}");
        assert_eq!(
            decode_xml_bytes(&utf16_le(&utf16_decl, true)),
            Ok(utf16_decl.clone())
        );
        assert_eq!(
            decode_xml_bytes(&utf16_be(&utf16_decl, true)),
            Ok(utf16_decl.clone())
        );
        assert_eq!(
            decode_xml_bytes(&utf16_le(&utf16_decl, false)),
            Ok(utf16_decl.clone())
        );
        assert_eq!(
            decode_xml_bytes(&utf16_be(&utf16_decl, false)),
            Ok(utf16_decl.clone())
        );
        assert_eq!(decode_xml_bytes(&utf16_le(body, true)), Ok(body.to_owned()));
        assert_eq!(decode_xml_bytes(&utf16_be(body, true)), Ok(body.to_owned()));

        let emoji_decl = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n<!-- 😀 --><a/>";
        assert_eq!(
            decode_xml_bytes(&utf16_le(emoji_decl, true)),
            Ok(emoji_decl.to_owned())
        );

        let latin1_bytes = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n<a v=\"caf\xe9\"/>";
        assert_eq!(
            decode_xml_bytes(latin1_bytes),
            Ok("<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n<a v=\"café\"/>".to_owned())
        );

        let ascii_ok = b"<?xml version=\"1.0\" encoding=\"US-ASCII\"?>\n<a/>";
        assert_eq!(
            decode_xml_bytes(ascii_ok),
            Ok("<?xml version=\"1.0\" encoding=\"US-ASCII\"?>\n<a/>".to_owned())
        );
        let ascii_bad = b"<?xml version=\"1.0\" encoding=\"US-ASCII\"?>\n<!-- \xe9 --><a/>";
        assert_eq!(
            decode_xml_bytes(ascii_bad),
            Err("2:6: non-ASCII byte in a document declared US-ASCII".to_owned())
        );

        let utf8_bom_ok = format!("\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n{body}");
        assert!(decode_xml_bytes(utf8_bom_ok.as_bytes()).is_ok());

        for (raw, expected) in [
            (
                b"<!-- \xff --><a/>".as_slice(),
                "1:6: invalid UTF-8 byte sequence",
            ),
            (
                b"<?xml version=\"1.0\" encoding=\"windows-1252\"?><a/>".as_slice(),
                "1:1: unsupported encoding: windows-1252",
            ),
            (
                b"<?xml version=\"1.0\" encoding=\"x-zz\"?><a/>".as_slice(),
                "1:1: unsupported encoding: x-zz",
            ),
            (
                b"\xef\xbb\xbf<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a/>".as_slice(),
                "1:1: byte order mark contradicts declared encoding iso-8859-1",
            ),
            (
                b"\xef\xbb\xbf<?xml version=\"1.0\" encoding=\"windows-1252\"?><a/>".as_slice(),
                "1:1: byte order mark contradicts declared encoding windows-1252",
            ),
            (
                b"<?xml version=\"1.0\" encoding=\"UTF-16\"?><a/>".as_slice(),
                "1:1: byte order or encoding contradicts declared encoding utf-16",
            ),
        ] {
            assert_eq!(
                decode_xml_bytes(raw),
                Err(expected.to_owned()),
                "{expected}"
            );
        }

        let bom_mismatch = utf16_le("<?xml version=\"1.0\" encoding=\"UTF-16BE\"?><a/>", true);
        assert_eq!(
            decode_xml_bytes(&bom_mismatch),
            Err("1:1: byte order or encoding contradicts declared encoding utf-16be".to_owned())
        );
        let no_bom_mismatch = utf16_le("<?xml version=\"1.0\" encoding=\"utf-8\"?><a/>", false);
        assert_eq!(
            decode_xml_bytes(&no_bom_mismatch),
            Err("1:1: byte order or encoding contradicts declared encoding utf-8".to_owned())
        );

        let mut odd = utf16_le("<?xml version=\"1.0\"?>\n", true);
        odd.push(b'a');
        assert_eq!(
            decode_xml_bytes(&odd),
            Err("2:1: invalid UTF-16 input: odd number of bytes".to_owned())
        );
        let mut surrogate = utf16_le("<?xml version=\"1.0\"?>\n<a/>", true);
        surrogate.extend_from_slice(&[0x00, 0xD8]);
        assert_eq!(
            decode_xml_bytes(&surrogate),
            Err("2:5: invalid UTF-16 input: unpaired surrogate".to_owned())
        );
    }
}
