//! The `customXml` parts of an embedded manifest.

use crate::crypto::Sha256Digest;
use crate::json::SyntaxError;
use crate::manifest::{EmbeddedCustomXmlManifest, ManifestError, ManifestProblem};
use crate::wire::MANIFEST_NAMESPACE;
use crate::xml::{decode_bytes, escape_custom_xml, split_name};
use weavon_base::Fuel;
use weavon_base::xml::{XmlAttribute, XmlEvent, XmlReader};

const ROOT_NAME: &str = "reviewManifest";
const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const PROPS_NAMESPACE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/customXml";
const RELS_NAMESPACE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const PROPS_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXmlProps";

/// The relationship type from the main document part to a `customXml` item.
pub const CUSTOM_XML_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml";

/// The content type of an `itemProps` part. It needs an `Override` in
/// `[Content_Types].xml`.
pub const CUSTOM_XML_PROPS_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";

/// One part of an Office package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagePart {
    /// The name of the ZIP entry, for example `word/document.xml`.
    pub name: String,
    /// The bytes of the part.
    pub data: Vec<u8>,
}

/// The parts that put a manifest in a DOCX package.
///
/// The writer also adds a relationship of the type
/// [`CUSTOM_XML_RELATIONSHIP`] from the main document part to `item`, and an
/// `Override` with [`CUSTOM_XML_PROPS_CONTENT_TYPE`] for `item_props`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomXmlParts {
    /// The part `customXml/itemN.xml` with the manifest.
    pub item: PackagePart,
    /// The part `customXml/itemPropsN.xml`.
    pub item_props: PackagePart,
    /// The part `customXml/_rels/itemN.xml.rels`.
    pub item_rels: PackagePart,
}

impl EmbeddedCustomXmlManifest {
    /// Returns the XML of the `customXml` item. The root element holds the
    /// canonical JSON as text.
    pub fn to_custom_xml(&self) -> String {
        format!(
            "{DECLARATION}\n<{ROOT_NAME} xmlns=\"{MANIFEST_NAMESPACE}\">{}</{ROOT_NAME}>",
            escape_custom_xml(&self.to_json())
        )
    }

    /// Returns the parts of the package that hold the manifest.
    pub fn custom_xml_parts(&self) -> CustomXmlParts {
        let number = self.packaging().item();
        let part = |name: String, xml: String| PackagePart {
            name,
            data: xml.into_bytes(),
        };
        CustomXmlParts {
            item: part(format!("customXml/item{number}.xml"), self.to_custom_xml()),
            item_props: part(
                format!("customXml/itemProps{number}.xml"),
                format!(
                    "{DECLARATION}\n<ds:datastoreItem ds:itemID=\"{}\" xmlns:ds=\"{PROPS_NAMESPACE}\">\
                     <ds:schemaRefs><ds:schemaRef ds:uri=\"{MANIFEST_NAMESPACE}\"/></ds:schemaRefs>\
                     </ds:datastoreItem>",
                    item_id(self.review_id().as_str())
                ),
            ),
            item_rels: part(
                format!("customXml/_rels/item{number}.xml.rels"),
                format!(
                    "{DECLARATION}\n<Relationships xmlns=\"{RELS_NAMESPACE}\">\
                     <Relationship Id=\"rId1\" Type=\"{PROPS_RELATIONSHIP}\" \
                     Target=\"itemProps{number}.xml\"/></Relationships>"
                ),
            ),
        }
    }

    /// Reads a manifest from the bytes of a `customXml` item.
    ///
    /// The reader accepts what an editor can change when it saves the file:
    /// another namespace prefix, a CDATA section, comments, UTF-16 and other
    /// character references.
    ///
    /// # Errors
    ///
    /// Returns an error when the part is not the XML of a valid manifest.
    pub fn from_custom_xml(bytes: &[u8]) -> Result<Self, ManifestError> {
        let syntax = |SyntaxError { offset, detail }| {
            ManifestError::new("customXml", ManifestProblem::Syntax { offset, detail })
        };
        let failure = |detail| syntax(SyntaxError { offset: 0, detail });
        let text = decode_bytes(bytes).ok_or(failure("bytes that are not UTF-8 or UTF-16"))?;
        let mut fuel = Fuel::new(
            text.len().saturating_mul(4).saturating_add(256 << 10),
            text.len().saturating_mul(16).saturating_add(1_000_000),
            16,
        );
        let mut reader = XmlReader::new(&text, &mut fuel);
        let mut json = String::new();
        let mut open: Option<&str> = None;
        let mut is_closed = false;
        while let Some(event) = reader
            .read_event()
            .map_err(|_| failure("invalid custom XML syntax"))?
        {
            match event {
                XmlEvent::Declaration { .. }
                | XmlEvent::Comment(_)
                | XmlEvent::ProcessingInstruction { .. } => {}
                XmlEvent::Start {
                    name,
                    attributes,
                    empty: false,
                } if open.is_none() && !is_closed && is_manifest_root(name, &attributes) => {
                    open = Some(name);
                }
                XmlEvent::End(name) if open == Some(name) => {
                    open = None;
                    is_closed = true;
                }
                XmlEvent::Text(raw) | XmlEvent::Cdata(raw) if open.is_some() => {
                    json.push_str(&raw);
                }
                XmlEvent::Text(raw) if raw.trim_ascii().is_empty() => {}
                _ => return Err(failure("content that is not one manifest element")),
            }
        }
        if !is_closed {
            return Err(failure("no complete manifest element"));
        }
        Self::from_json(&json)
    }
}

fn is_manifest_root(name: &str, attributes: &[XmlAttribute<'_>]) -> bool {
    let (prefix, local) = split_name(name);
    let declaration = if prefix.is_empty() {
        "xmlns".to_owned()
    } else {
        format!("xmlns:{prefix}")
    };
    local == ROOT_NAME
        && attributes
            .iter()
            .any(|attr| attr.name == declaration && attr.value == MANIFEST_NAMESPACE)
}

/// Returns the GUID of the data store item. It comes from the review
/// identifier, so the same manifest always gives the same parts.
fn item_id(review_id: &str) -> String {
    let digits = Sha256Digest::of(review_id.as_bytes())
        .to_string()
        .to_ascii_uppercase();
    let [a, b, c, d, e] = [0..8, 8..12, 12..16, 16..20, 20..32].map(|range| &digits[range]);
    format!("{{{a}-{b}-{c}-{d}-{e}}}")
}

impl EmbeddedCustomXmlManifest {
    /// Reads the one review item in a package. Other custom XML remains private to its producer.
    pub fn from_package(
        names: &[String],
        read: &mut dyn FnMut(usize) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        let mut result = None;
        for (i, name) in names.iter().enumerate() {
            let Some(number) = name
                .strip_prefix("customXml/item")
                .and_then(|n| n.strip_suffix(".xml"))
            else {
                continue;
            };
            if number.is_empty() || !number.bytes().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let data = read(i)?;
            let item = match Self::from_custom_xml(&data) {
                Ok(item) => item,
                Err(e)
                    if std::str::from_utf8(&data).is_ok_and(|s| s.contains(MANIFEST_NAMESPACE)) =>
                {
                    return Err(e.to_string());
                }
                Err(_) => continue,
            };
            if item.packaging().item() != number || result.replace(item).is_some() {
                return Err("Ambiguous review metadata.".into());
            }
        }
        result.ok_or_else(|| "The Word file has no embedded review.".into())
    }
}
