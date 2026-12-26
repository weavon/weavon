use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use weavon_archive::xml::{self, XmlError};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};
use weavon_core::Context;

use crate::reader::Body;

#[derive(Clone, Copy)]
enum DeclaredEncoding {
    Latin1,
    Ascii,
}

pub(crate) fn decode_xml_bytes(bytes: &[u8]) -> Result<Cow<'_, str>, XmlError> {
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return xml::decode_utf8(bytes).map(Cow::Borrowed);
    }
    if bytes.starts_with(b"\xFF\xFE") {
        return decode_utf16(&bytes[2..], false, 2).map(Cow::Owned);
    }
    if bytes.starts_with(b"\xFE\xFF") {
        return decode_utf16(&bytes[2..], true, 2).map(Cow::Owned);
    }
    if let Some(big_endian) = detect_utf16_no_bom(bytes) {
        return decode_utf16(bytes, big_endian, 0).map(Cow::Owned);
    }
    match xml_decl_encoding(bytes) {
        Some(DeclaredEncoding::Latin1) => {
            if bytes.is_ascii() {
                return xml::decode_utf8(bytes).map(Cow::Borrowed);
            }
            let mut out = String::with_capacity(bytes.len() + bytes.len() / 8);
            for &b in bytes {
                out.push(char::from(b));
            }
            return Ok(Cow::Owned(out));
        }
        Some(DeclaredEncoding::Ascii) => {
            if let Some(offset) = bytes.iter().position(|&b| b >= 0x80) {
                return Err(XmlError::NotUtf8 {
                    byte: bytes[offset],
                    offset,
                });
            }
            return xml::decode_utf8(bytes).map(Cow::Borrowed);
        }
        None => {}
    }
    xml::decode_utf8(bytes).map(Cow::Borrowed)
}

pub(crate) fn transcode_package(bytes: &[u8], body: Body, context: &Context) -> Option<Vec<u8>> {
    let limits = ArchiveLimits::from_limits(&context.limits);
    let mut archive = Archive::open_in_mode(bytes, limits, context.compat_mode()).ok()?;
    let targets: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|&name| is_package_xml(name, body))
        .map(str::to_owned)
        .collect();
    let mut transcoded: HashMap<String, Vec<u8>> = HashMap::new();
    for name in targets {
        let Ok(Some(part)) = archive.read(&name) else {
            continue;
        };
        if !xml_needs_transcoding(&part) {
            continue;
        }
        let decoded = decode_xml_bytes(&part).ok()?;
        transcoded.insert(name, decoded.into_owned().into_bytes());
    }
    if transcoded.is_empty() {
        return None;
    }
    let mut writer = ArchiveWriter::with_input_limit(context.limits.max_archive_size);
    if archive.raw_entry(0).is_ok() {
        for raw in archive.raw_entries() {
            let raw = raw.ok()?;
            let replaced = std::str::from_utf8(raw.name())
                .ok()
                .and_then(|name| transcoded.get(name).map(|data| (name, data.as_slice())));
            if let Some((name, data)) = replaced {
                writer.write_stored(name, data).ok()?;
            } else {
                writer.copy_raw(&raw).ok()?;
            }
        }
    } else {
        let mut seen = HashSet::new();
        let all_names: Vec<String> = archive
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        for name in all_names {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(data) = transcoded.get(&name) {
                writer.write_stored(&name, data).ok()?;
            } else if let Ok(Some(data)) = archive.read(&name) {
                writer.write_stored(&name, &data).ok()?;
            }
        }
    }
    writer.finish().ok()
}

fn is_package_xml(name: &str, body: Body) -> bool {
    name == "content.xml"
        || name == "styles.xml"
        || (body != Body::Text && name == "meta.xml")
        || name.ends_with("/content.xml")
}

fn xml_needs_transcoding(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return false;
    }
    bytes.starts_with(b"\xFF\xFE")
        || bytes.starts_with(b"\xFE\xFF")
        || detect_utf16_no_bom(bytes).is_some()
        || xml_decl_encoding(bytes).is_some()
}

fn is_xml_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn detect_utf16_no_bom(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 4 || (bytes[0] != 0 && bytes[1] != 0) {
        return None;
    }
    let mut pos = 0usize;
    while pos + 4 <= bytes.len() && bytes[pos + 1] == 0 && is_xml_ws(bytes[pos]) {
        pos += 2;
    }
    if pos + 4 <= bytes.len()
        && bytes[pos] == b'<'
        && bytes[pos + 1] == 0
        && bytes[pos + 3] == 0
        && bytes[pos + 2].is_ascii()
    {
        return Some(false);
    }
    pos = 0;
    while pos + 4 <= bytes.len() && bytes[pos] == 0 && is_xml_ws(bytes[pos + 1]) {
        pos += 2;
    }
    if pos + 4 <= bytes.len()
        && bytes[pos] == 0
        && bytes[pos + 1] == b'<'
        && bytes[pos + 2] == 0
        && bytes[pos + 3].is_ascii()
    {
        return Some(true);
    }
    None
}

fn decode_utf16(slice: &[u8], big_endian: bool, base_offset: usize) -> Result<String, XmlError> {
    let (pairs, rem) = slice.as_chunks::<2>();
    if let Some(&byte) = rem.first() {
        return Err(XmlError::NotUtf8 {
            byte,
            offset: base_offset + slice.len() - 1,
        });
    }
    let iter = pairs.iter().map(|&pair| {
        if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    });
    let mut out = String::with_capacity(slice.len() / 2);
    for (idx, decoded) in char::decode_utf16(iter).enumerate() {
        match decoded {
            Ok(ch) => {
                if !(idx == 0 && ch == '\u{FEFF}') {
                    out.push(ch);
                }
            }
            Err(_) => {
                let offset = idx * 2;
                return Err(XmlError::NotUtf8 {
                    byte: slice.get(offset).copied().unwrap_or(0),
                    offset: base_offset + offset,
                });
            }
        }
    }
    Ok(out)
}

fn xml_decl_encoding(bytes: &[u8]) -> Option<DeclaredEncoding> {
    if bytes.len() < 7 || !bytes.starts_with(b"<?xml") || !is_xml_ws(bytes[5]) {
        return None;
    }
    let scan = &bytes[..bytes.len().min(256)];
    let end = scan.windows(2).position(|w| w == b"?>")?;
    let mut pos = 5usize;
    while pos < end {
        while pos < end && is_xml_ws(scan[pos]) {
            pos += 1;
        }
        let name_start = pos;
        while pos < end && (scan[pos].is_ascii_alphanumeric() || scan[pos] == b'-') {
            pos += 1;
        }
        let name = &scan[name_start..pos];
        if name.is_empty() {
            return None;
        }
        while pos < end && is_xml_ws(scan[pos]) {
            pos += 1;
        }
        if pos >= end || scan[pos] != b'=' {
            return None;
        }
        pos += 1;
        while pos < end && is_xml_ws(scan[pos]) {
            pos += 1;
        }
        if pos >= end || !matches!(scan[pos], b'"' | b'\'') {
            return None;
        }
        let quote = scan[pos];
        pos += 1;
        let val_start = pos;
        while pos < end && scan[pos] != quote {
            pos += 1;
        }
        if pos >= end {
            return None;
        }
        let value = &scan[val_start..pos];
        pos += 1;
        if name == b"encoding" {
            let enc = std::str::from_utf8(value).ok()?;
            return classify_encoding(enc);
        }
    }
    None
}

fn classify_encoding(enc: &str) -> Option<DeclaredEncoding> {
    if enc.eq_ignore_ascii_case("iso-8859-1")
        || enc.eq_ignore_ascii_case("iso_8859-1")
        || enc.eq_ignore_ascii_case("iso8859-1")
        || enc.eq_ignore_ascii_case("iso88591")
        || enc.eq_ignore_ascii_case("iso_8859-1:1987")
        || enc.eq_ignore_ascii_case("iso-ir-100")
        || enc.eq_ignore_ascii_case("latin1")
        || enc.eq_ignore_ascii_case("latin-1")
        || enc.eq_ignore_ascii_case("l1")
        || enc.eq_ignore_ascii_case("ibm819")
        || enc.eq_ignore_ascii_case("cp819")
        || enc.eq_ignore_ascii_case("csisolatin1")
    {
        Some(DeclaredEncoding::Latin1)
    } else if enc.eq_ignore_ascii_case("us-ascii")
        || enc.eq_ignore_ascii_case("ascii")
        || enc.eq_ignore_ascii_case("ansi_x3.4-1968")
        || enc.eq_ignore_ascii_case("iso-ir-6")
        || enc.eq_ignore_ascii_case("us")
        || enc.eq_ignore_ascii_case("ibm367")
        || enc.eq_ignore_ascii_case("cp367")
        || enc.eq_ignore_ascii_case("csascii")
    {
        Some(DeclaredEncoding::Ascii)
    } else {
        None
    }
}
