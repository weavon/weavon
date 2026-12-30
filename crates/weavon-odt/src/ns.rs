//! OASIS OpenDocument Format (ODF 1.3) namespace URIs and XML element helpers.

use weavon_archive::xml::XmlElement;

/// `xmlns:office`
pub(crate) const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
/// `xmlns:style`
pub(crate) const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
/// `xmlns:text`
pub(crate) const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
/// `xmlns:table`
pub(crate) const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
/// `xmlns:draw`
pub(crate) const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
/// `xmlns:presentation`
pub(crate) const PRESENTATION: &str = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0";
/// `xmlns:fo`
pub(crate) const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";
/// `xmlns:xlink`
pub(crate) const XLINK: &str = "http://www.w3.org/1999/xlink";
/// `xmlns:svg`
pub(crate) const SVG: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";
/// `xmlns:math`
pub(crate) const MATH: &str = "http://www.w3.org/1998/Math/MathML";
/// `xmlns:dc`
pub(crate) const DC: &str = "http://purl.org/dc/elements/1.1/";
/// `xmlns:meta`
pub(crate) const META: &str = "urn:oasis:names:tc:opendocument:xmlns:meta:1.0";
/// `xmlns:config`
pub(crate) const CONFIG: &str = "urn:oasis:names:tc:opendocument:xmlns:config:1.0";
/// `xmlns:manifest`
pub(crate) const MANIFEST: &str = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0";
/// `xmlns:xml`
pub(crate) const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// Returns `true` when `el` has the exact resolved namespace URI `ns` and local name `local`.
#[inline]
pub(crate) fn is_el(el: &XmlElement, ns: &str, local: &str) -> bool {
    el.name.local == local && el.name.ns.as_deref() == Some(ns)
}

/// The local name of an element of the text namespace, or an empty text.
pub(crate) fn text_name(el: &XmlElement) -> &str {
    if el.name.ns.as_deref() == Some(TEXT) {
        &el.name.local
    } else {
        ""
    }
}
