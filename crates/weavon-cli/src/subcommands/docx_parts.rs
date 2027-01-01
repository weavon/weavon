use crate::Result;
use weavon::Context;
use weavon_archive::xml::{XmlBudget, XmlDoc, XmlElement, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits};

pub(super) fn is_wml_element(elem: &XmlElement, locals: &str) -> bool {
    if !locals
        .split_ascii_whitespace()
        .any(|n| n == elem.name.local)
    {
        return false;
    }
    match elem.name.ns.as_deref() {
        Some(ns) => {
            ns == cold!("http://schemas.openxmlformats.org/wordprocessingml/2006/main")
                || ns == cold!("http://purl.oclc.org/ooxml/wordprocessingml/main")
        }
        None => elem.name.prefix.as_deref() == Some("w"),
    }
}

/// Decodes XML/HTML/text bytes supporting UTF-8 (with optional BOM) and
/// UTF-16LE / UTF-16BE (with BOM or standard XML declaration byte patterns).
#[cold]
#[inline(never)]
pub(super) fn decode_xml_bytes(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest).ok().map(str::to_owned);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16_bytes(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16_bytes(rest, false);
    }
    if bytes.len() >= 4 && bytes.len().is_multiple_of(2) {
        if bytes.starts_with(b"<\0?\0") || bytes.starts_with(b"<\0") {
            return decode_utf16_bytes(bytes, true);
        }
        if bytes.starts_with(b"\0<\0?") || bytes.starts_with(b"\0<") {
            return decode_utf16_bytes(bytes, false);
        }
    }
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

#[cold]
#[inline(never)]
fn decode_utf16_bytes(bytes: &[u8], little_endian: bool) -> Option<String> {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let units = chunks.iter().map(|&pair| {
        if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    let mut out = String::with_capacity(chunks.len());
    for ch in char::decode_utf16(units) {
        out.push(ch.ok()?);
    }
    Some(out)
}

pub(super) fn open_docx<'a>(bytes: &'a [u8], context: &Context) -> Result<Archive<'a>> {
    Archive::open(bytes, ArchiveLimits::from_limits(&context.limits))
        .map_err(|err| app_err!("Cannot open DOCX archive: {}", display: err))
}

#[cold]
#[inline(never)]
pub(super) fn read_xml_part(
    archive: &mut Archive,
    name: &str,
    budget: &XmlBudget,
) -> Result<XmlDoc> {
    let data = archive
        .read(name)
        .map_err(|err| app_err!("Cannot read DOCX entry {}: {}", display: name, err))?
        .ok_or_else(|| app_err!("Missing DOCX entry {}.", name))?;
    let text = decode_xml_bytes(&data)
        .ok_or_else(|| app_err!("DOCX XML part {} is not valid UTF-8 or UTF-16.", name))?;
    budget
        .parse(&text, XmlOptions::default())
        .map_err(|err| app_err!("Cannot parse DOCX entry {}: {}", display: name, err))
}
