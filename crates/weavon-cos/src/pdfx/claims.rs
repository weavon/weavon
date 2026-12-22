use super::xml::Xmp;
use crate::doc::CosDoc;
use crate::error::Result;

pub(super) const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";

/// Returns `true` when the XMP metadata of `doc` claims a part of PDF/A or
/// PDF/UA. Both standards need each font of the text in the file.
pub(crate) fn needs_embedded_fonts(doc: &CosDoc<'_>) -> Result<bool> {
    let xmp = Xmp::of(doc, &doc.catalog()?)?.unwrap_or_default();
    Ok([PDFA_ID, PDFUA_ID]
        .iter()
        .any(|namespace| xmp.get(namespace, "part").is_some()))
}

/// Returns `true` when the XMP metadata of `doc` claims PDF/UA-1. A packet
/// that cannot be read makes no claim.
///
/// # Errors
///
/// The errors of [`CosDoc::get_object`] and [`CosDoc::decode_stream`]. A
/// stream with damaged data makes no claim.
pub fn claims_pdfua1(doc: &CosDoc<'_>) -> Result<bool> {
    let xmp = Xmp::of(doc, &doc.catalog()?)?.unwrap_or_default();
    Ok(xmp.get(PDFUA_ID, "part") == Some("1"))
}
