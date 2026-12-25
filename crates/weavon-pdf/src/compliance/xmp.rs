use weavon_cos::{CosLimits, Xmp};

use super::*;

const DC: &str = "http://purl.org/dc/elements/1.1/";
const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";

pub(super) type Packet = std::result::Result<Xmp, String>;

const PACKET_KEYS: [(&str, &str); 2] = [("Type", "Metadata"), ("Subtype", "XML")];

/// The keys of the stream must say that it is a packet (ISO 32000-1, 14.3.2).
pub(super) fn extract_xmp(doc: &mut Document<'_>, catalog: &Dict) -> Packet {
    let Ok(Object::Stream(stream)) = doc.lookup(catalog, "Metadata") else {
        return Err("Catalog is missing readable /Metadata XMP stream.".to_owned());
    };
    for (key, name) in PACKET_KEYS {
        let value = doc.lookup(&stream.dict, key);
        if value
            .ok()
            .and_then(|value| value.as_name().map(|it| it == name))
            != Some(true)
        {
            return Err(weavon_ast::join_text!(
                "The /Metadata stream has no /",
                key,
                " /",
                name,
                "."
            ));
        }
    }
    let data = doc.decode_stream(&stream);
    let Some(text) = data
        .ok()
        .and_then(|data| String::from_utf8(data.ok()?).ok())
    else {
        return Err("Catalog is missing readable /Metadata XMP stream.".to_owned());
    };
    parse_xmp(&text)
}

pub(super) fn parse_xmp(packet: &str) -> Packet {
    Xmp::parse(packet, &CosLimits::default())
        .map_err(|error| weavon_ast::join_text!("The XMP metadata cannot be read: ", error))
}

/// Returns the first reason why PDF/A-2 does not permit the metadata of an
/// object that is not the catalog.
pub(super) fn metadata_defect(doc: &mut Document<'_>, dict: &Dict) -> Option<String> {
    let Ok(Object::Stream(stream)) = doc.lookup(dict, "Metadata") else {
        return None;
    };
    let data = doc.decode_stream(&stream).ok().and_then(|data| data.ok());
    let Some(text) = data.and_then(|data| String::from_utf8(data).ok()) else {
        return Some("the packet is not UTF-8 text".to_owned());
    };
    match parse_xmp(&text) {
        Ok(xmp) => xmp.archive_defect(),
        Err(reason) => Some(reason),
    }
}

pub(super) fn check_pdfa_xmp(xmp: &Packet, level: ArchiveLevel) -> (bool, String) {
    let xmp = match xmp {
        Ok(xmp) => xmp,
        Err(reason) => return (false, reason.clone()),
    };
    let claims = |local, value: &str| xmp.is_exact(PDFA_ID, "pdfaid", local, value);
    if !claims("part", "2") {
        return (false, "XMP metadata is missing pdfaid:part=2.".to_owned());
    }
    let conformances = level.conformances();
    if !conformances
        .iter()
        .any(|value| claims("conformance", value))
    {
        let message = weavon_ast::join_text!(
            "XMP metadata is missing pdfaid:conformance=",
            conformances[0],
            "."
        );
        return (false, message);
    }
    if let Some(defect) = xmp.archive_defect() {
        return (
            false,
            weavon_ast::join_text!("PDF/A does not permit the XMP metadata: ", defect, "."),
        );
    }
    let message = weavon_ast::join_text!(
        "XMP metadata declares pdfaid:part=2 and pdfaid:conformance satisfying ",
        conformances[0],
        "."
    );
    (true, message)
}

pub(super) fn check_pdfua_xmp(xmp: &Packet) -> (bool, String) {
    let xmp = match xmp {
        Ok(xmp) => xmp,
        Err(reason) => return (false, reason.clone()),
    };
    if let Some(defect) = xmp.defect() {
        let message = weavon_ast::join_text!("The XMP metadata is not valid: ", defect, ".");
        return (false, message);
    }
    if !xmp.is_exact(PDFUA_ID, "pdfuaid", "part", "1") {
        return (false, "XMP metadata is missing pdfuaid:part=1.".to_owned());
    }
    (true, "XMP metadata declares pdfuaid:part=1.".to_owned())
}

pub(super) fn check_xmp_title(xmp: &Packet) -> (bool, String) {
    let xmp = match xmp {
        Ok(xmp) => xmp,
        Err(reason) => return (false, reason.clone()),
    };
    match xmp.get(DC, "title") {
        None => (false, "XMP metadata is missing <dc:title>.".to_owned()),
        Some("") => (false, "XMP <dc:title> is empty.".to_owned()),
        Some(_) if !xmp.has_language_title() => (
            false,
            "XMP <dc:title> is not a text in a language.".to_owned(),
        ),
        Some(title) => (
            true,
            weavon_ast::join_text!("XMP metadata contains non-empty dc:title (", title, ")."),
        ),
    }
}

pub(super) fn extract_stream_xmp(
    doc: &mut Document<'_>,
    dict: &Dict,
    loc: &str,
    surface: &mut PdfAuditSurface,
) {
    let meta_obj = match doc.lookup(dict, "Metadata") {
        Ok(Object::Null) => return,
        Ok(obj) => obj,
        Err(err) => {
            surface.incomplete_reasons.push(weavon_ast::join_text!(
                loc,
                ": could not resolve /Metadata: ",
                err
            ));
            return;
        }
    };
    let Object::Stream(stream) = meta_obj else {
        return;
    };
    let decoded = match doc.decode_stream(&stream) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(msg)) => {
            surface.incomplete_reasons.push(weavon_ast::join_text!(
                loc,
                ": /Metadata stream decode failed: ",
                msg
            ));
            return;
        }
        Err(err) => {
            surface.incomplete_reasons.push(weavon_ast::join_text!(
                loc,
                ": /Metadata stream budget error: ",
                err
            ));
            return;
        }
    };
    match decode_xmp_text(&decoded) {
        Some(xml) if !xml.is_empty() => surface.extra_xmp.push((loc.to_owned(), xml)),
        Some(_) => {}
        None => surface.incomplete_reasons.push(weavon_ast::join_text!(
            loc,
            ": /Metadata stream is not valid UTF-8 or UTF-16"
        )),
    }
}

pub(super) fn decode_xmp_text(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        if rest.len() % 2 != 0 {
            return None;
        }
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        return String::from_utf16(&units).ok();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        if rest.len() % 2 != 0 {
            return None;
        }
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return String::from_utf16(&units).ok();
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    std::str::from_utf8(body).ok().map(str::to_owned)
}
