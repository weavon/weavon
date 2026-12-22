use weavon_cos::{CosLimits, Xmp};

use super::*;

const DC: &str = "http://purl.org/dc/elements/1.1/";
const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";

/// The packet of the catalog, or the reason why the checks cannot read it.
pub(super) type Packet = std::result::Result<Xmp, String>;

pub(super) fn extract_xmp(doc: &mut Document<'_>, catalog: &Dict) -> Packet {
    let text = packet_text(doc, catalog)
        .ok_or_else(|| "Catalog is missing readable /Metadata XMP stream.".to_owned())?;
    parse_xmp(&text)
}

pub(super) fn parse_xmp(packet: &str) -> Packet {
    Xmp::parse(packet, &CosLimits::default())
        .map_err(|error| weavon_ast::join_text!("The XMP metadata cannot be read: ", error))
}

fn packet_text(doc: &mut Document<'_>, catalog: &Dict) -> Option<String> {
    let Ok(Object::Stream(stream)) = doc.lookup(catalog, "Metadata") else {
        return None;
    };
    let decoded = match doc.decode_stream(&stream) {
        Ok(Ok(bytes)) => bytes,
        _ => doc.encoded_stream_bytes(&stream).ok()??.into_owned(),
    };
    String::from_utf8(decoded).ok()
}

pub(super) fn check_pdfa_xmp(xmp: &Packet, level: char) -> (bool, String) {
    let xmp = match xmp {
        Ok(xmp) => xmp,
        Err(reason) => return (false, reason.clone()),
    };
    if xmp.get(PDFA_ID, "part") != Some("2") {
        return (false, "XMP metadata is missing pdfaid:part=2.".to_owned());
    }
    let conformance = xmp.get(PDFA_ID, "conformance").unwrap_or_default();
    if !matches!((level, conformance), (_, "U" | "A") | ('B', "B")) {
        let message =
            weavon_ast::join_text!("XMP metadata is missing pdfaid:conformance=", level, ".");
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
        level,
        "."
    );
    (true, message)
}

pub(super) fn check_pdfua_xmp(xmp: &Packet) -> (bool, String) {
    match xmp {
        Ok(xmp) if xmp.get(PDFUA_ID, "part") == Some("1") => {
            (true, "XMP metadata declares pdfuaid:part=1.".to_owned())
        }
        Ok(_) => (false, "XMP metadata is missing pdfuaid:part=1.".to_owned()),
        Err(reason) => (false, reason.clone()),
    }
}

pub(super) fn check_xmp_title(xmp: &Packet) -> (bool, String) {
    match xmp.as_ref().map(|xmp| xmp.get(DC, "title")) {
        Ok(None) => (false, "XMP metadata is missing <dc:title>.".to_owned()),
        Ok(Some("")) => (false, "XMP <dc:title> is empty.".to_owned()),
        Ok(Some(title)) => (
            true,
            weavon_ast::join_text!("XMP metadata contains non-empty dc:title (", title, ")."),
        ),
        Err(reason) => (false, reason.clone()),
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
