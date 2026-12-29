use std::collections::{BTreeMap, HashMap};
use std::ops::{Deref, DerefMut};
use weavon_ast::slicing::SliceExt as _;

use crate::CrateResult as Result;
use crate::gather::Gather as _;
use weavon_archive::opc::{self, Relationship};
use weavon_archive::xml::{
    self, XmlBudget, XmlDoc, XmlElement, XmlError, XmlOptions, XmlParseError,
};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveOpenError};
use weavon_ast::{Block, ColSpec, Row, Table, TableBody, TableHead, Text};
use weavon_core::{Context, Error, Limits, PathKind, SourcePackage};

pub(crate) const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(crate) const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

pub(crate) struct Package<'a> {
    source: PackageSource<'a>,
    pub xml_budget: XmlBudget,
    format: &'static str,
}

enum PackageSource<'a> {
    Zip(Box<Archive<'a>>),
    Indexed(Box<weavon_archive::zip::SourceArchive<'a>>),
    Shadow(&'a SourcePackage),
}

impl<'a> Package<'a> {
    pub(crate) fn open(bytes: &'a [u8], context: &Context, format: &'static str) -> Result<Self> {
        let mode = context.compat_mode();
        Self::open_with_error(bytes, &context.limits, context, format, |error| {
            error.native_refusal(format, mode).unwrap_or_else(|| {
                crate::parse_err_fmt(format_args!("Failed to unpack {format} archive: {error}"))
            })
        })
    }

    /// Opens a ZIP package with the archive limits `limits` and the XML
    /// memory of `context`.
    pub(crate) fn open_with_error(
        bytes: &'a [u8],
        limits: &Limits,
        context: &Context,
        format: &'static str,
        on_error: impl FnOnce(ArchiveOpenError) -> Error,
    ) -> Result<Self> {
        let archive = Archive::open_in_mode(
            bytes,
            ArchiveLimits::from_limits(limits),
            context.compat_mode(),
        )
        .map_err(on_error)?;
        Ok(Self {
            source: PackageSource::Zip(Box::new(archive)),
            xml_budget: XmlBudget::for_document(context),
            format,
        })
    }

    pub(crate) fn indexed(
        archive: weavon_archive::zip::SourceArchive<'a>,
        context: &Context,
        format: &'static str,
    ) -> Self {
        Self {
            source: PackageSource::Indexed(Box::new(archive)),
            xml_budget: XmlBudget::for_document(context),
            format,
        }
    }

    pub(crate) fn from_shadow(source: &'a SourcePackage, context: &Context) -> Self {
        Self::from_entries(source, context, "PPTX")
    }

    /// Opens the entries of `source` as a package of `format`.
    pub(crate) fn from_entries(
        source: &'a SourcePackage,
        context: &Context,
        format: &'static str,
    ) -> Self {
        Self {
            source: PackageSource::Shadow(source),
            xml_budget: XmlBudget::for_document(context),
            format,
        }
    }

    /// Reads each entry of the package.
    pub(crate) fn entries(&mut self) -> Result<BTreeMap<String, Vec<u8>>> {
        let names: Vec<String> = self.entry_names().into_iter().map(str::to_owned).gather();
        let mut entries = BTreeMap::new();
        for name in names {
            let bytes = self.read(&name)?;
            entries.insert(name, bytes);
        }
        Ok(entries)
    }

    pub(crate) fn entry_names(&self) -> Vec<&str> {
        match &self.source {
            PackageSource::Zip(archive) => archive.entry_names(),
            PackageSource::Indexed(archive) => archive.entry_names(),
            PackageSource::Shadow(package) => package.entries.keys().map(String::as_str).gather(),
        }
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        match &self.source {
            PackageSource::Zip(archive) => archive.contains(name),
            PackageSource::Indexed(archive) => archive.contains(name),
            PackageSource::Shadow(package) => package.entries.contains_key(name),
        }
    }

    pub(crate) fn error(&self, message: impl std::fmt::Display) -> Error {
        self.error_fmt(format_args!("{message}"))
    }

    #[cold]
    #[inline(never)]
    fn error_fmt(&self, message: std::fmt::Arguments<'_>) -> Error {
        crate::parse_err_fmt(format_args!("Failed to parse {}: {message}", self.format))
    }

    pub(crate) fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let entry = match &mut self.source {
            PackageSource::Zip(archive) => archive.read(name).map_err(|error| self.error(error))?,
            PackageSource::Indexed(archive) => {
                archive.read(name).map_err(|error| self.error(error))?
            }
            PackageSource::Shadow(package) => package.entries.get(name).cloned(),
        };
        (entry.ok_or_else(|| self.error(format_args!("Entry not found: {name}"))))
            .map_err(Into::into)
    }

    pub(crate) fn xml(&mut self, name: &str) -> Result<PartXml> {
        let bytes = self.read(name)?;
        self.parse(&bytes)
    }

    pub(crate) fn parse(&self, bytes: &[u8]) -> Result<PartXml> {
        (PartXml::from_bytes(bytes, &self.xml_budget).map_err(|error| {
            error
                .native_refusal(self.format)
                .unwrap_or_else(|| self.error(error.format_pandoc()))
        }))
        .map_err(Into::into)
    }

    /// Reads the part `name`, or returns `None` when it is missing or is not
    /// well-formed XML. A limit of the reader stays an error.
    pub(crate) fn optional_xml(&mut self, name: &str) -> Result<Option<PartXml>> {
        if !self.contains(name) {
            return Ok(None);
        }
        let bytes = self.read(name)?;
        match PartXml::from_bytes(&bytes, &self.xml_budget) {
            Err(XmlParseError::Xml(
                XmlError::Syntax { .. } | XmlError::UnknownEntity { .. } | XmlError::NotUtf8 { .. },
            )) => Ok(None),
            Err(_) => self.parse(&bytes).map(Some),
            Ok(part) => Ok(Some(part)),
        }
    }

    pub(crate) fn relationships(&mut self, part: &str) -> Result<Vec<Relationship>> {
        let path = opc::rels_part_for(part);
        if !self.contains(&path) {
            return Ok(Vec::new());
        }
        let document = self.xml(&path)?;
        Ok(opc::parse_relationships(&document))
    }
}

/// Well-known OOXML extension namespace prefixes that producers such as
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> occasionally emit without a root `xmlns:*` declaration
/// (for example `<a14:m>` math wrappers inside PPTX table cells).
const OOXML_DEFAULT_NAMESPACES: &[(&str, &str)] = &[
    (
        "a14",
        "http://schemas.microsoft.com/office/drawing/2010/main",
    ),
    (
        "a15",
        "http://schemas.microsoft.com/office/drawing/2012/main",
    ),
    (
        "a16",
        "http://schemas.microsoft.com/office/drawing/2014/main",
    ),
    (
        "p14",
        "http://schemas.microsoft.com/office/powerpoint/2010/main",
    ),
    (
        "p15",
        "http://schemas.microsoft.com/office/powerpoint/2012/main",
    ),
    (
        "mc",
        "http://schemas.openxmlformats.org/markup-compatibility/2006",
    ),
    (
        "m",
        "http://schemas.openxmlformats.org/officeDocument/2006/math",
    ),
];

pub(crate) struct PartXml(XmlDoc);

impl PartXml {
    pub(crate) fn from_bytes(
        bytes: &[u8],
        budget: &XmlBudget,
    ) -> std::result::Result<Self, XmlParseError> {
        let text = decode_xml_bytes(bytes)?;
        Self::parse(&text, budget)
    }

    pub(crate) fn parse(
        text: &str,
        budget: &XmlBudget,
    ) -> std::result::Result<Self, XmlParseError> {
        budget
            .parse_with_namespaces(text, XmlOptions::default(), OOXML_DEFAULT_NAMESPACES)
            .map(Self)
    }
}

pub(crate) fn xml_needs_transcoding(bytes: &[u8]) -> bool {
    use weavon_core::shared::xml_scan::{Attributes, Kind, Scanner};

    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return false;
    }
    if bytes.starts_with(b"\xFF\xFE")
        || bytes.starts_with(b"\xFE\xFF")
        || (bytes.len() >= 4 && (bytes[0] == 0 || bytes[1] == 0))
    {
        return true;
    }
    if bytes.starts_with(b"<?xml")
        && let Ok(tok) = Scanner::new(bytes).read()
        && tok.kind == Kind::Declaration
        && let Ok(body) = std::str::from_utf8(&bytes[tok.body])
    {
        let mut attrs = Attributes::new(body, 3);
        while let Ok(Some(attr)) = attrs.read() {
            if attr.name == "encoding" {
                return !attr.value.eq_ignore_ascii_case("utf-8")
                    && !attr.value.eq_ignore_ascii_case("utf8");
            }
        }
    }
    false
}

pub(crate) fn decode_xml_bytes(
    bytes: &[u8],
) -> std::result::Result<std::borrow::Cow<'_, str>, xml::XmlError> {
    use std::borrow::Cow;
    use weavon_core::shared::xml_scan::{Attributes, Kind, Scanner};
    use weavon_core::{DecodeTextError, TextEncoding, decode_text};

    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return xml::decode_utf8(bytes).map(Cow::Borrowed);
    }
    if bytes.starts_with(b"\xFF\xFE")
        || bytes.starts_with(b"\xFE\xFF")
        || (bytes.len() >= 4 && (bytes[0] == 0 || bytes[1] == 0))
    {
        let bom_prefix = if bytes.starts_with(b"\xFF\xFE")
            || bytes.starts_with(b"\xFE\xFF")
            || bytes.starts_with(b"\x00\x00")
            || (bytes.len() >= 4 && bytes[2] == 0 && bytes[3] == 0)
        {
            None
        } else {
            let mut le = 0;
            while le + 1 < bytes.len()
                && matches!(bytes[le], b' ' | b'\t' | b'\r' | b'\n')
                && bytes[le + 1] == 0
            {
                le += 2;
            }
            let mut be = 0;
            while be + 1 < bytes.len()
                && bytes[be] == 0
                && matches!(bytes[be + 1], b' ' | b'\t' | b'\r' | b'\n')
            {
                be += 2;
            }
            if le + 1 < bytes.len() && bytes[le] == b'<' && bytes[le + 1] == 0 {
                Some([0xFF, 0xFE])
            } else if be + 1 < bytes.len() && bytes[be] == 0 && bytes[be + 1] == b'<' {
                Some([0xFE, 0xFF])
            } else {
                None
            }
        };
        let (input, shift) = match bom_prefix {
            Some(bom) => {
                let mut prefixed = Vec::with_capacity(bytes.len().saturating_add(2));
                prefixed.extend_from_slice(&bom);
                prefixed.extend_from_slice(bytes);
                (prefixed, 2)
            }
            None => (bytes.to_vec(), 0),
        };
        return match decode_text(input) {
            Ok(decoded)
                if matches!(
                    decoded.encoding,
                    TextEncoding::Utf16Le | TextEncoding::Utf16Be
                ) =>
            {
                Ok(Cow::Owned(decoded.text))
            }
            Err(
                DecodeTextError::Truncated { offset, .. } | DecodeTextError::Invalid { offset, .. },
            ) => {
                let offset = offset.saturating_sub(shift);
                Err(xml::XmlError::NotUtf8 {
                    byte: bytes.get(offset).copied().unwrap_or(0),
                    offset,
                })
            }
            _ => Err(xml::XmlError::NotUtf8 {
                byte: bytes.first().copied().unwrap_or(0),
                offset: 0,
            }),
        };
    }
    if bytes.starts_with(b"<?xml")
        && let Ok(tok) = Scanner::new(bytes).read()
        && tok.kind == Kind::Declaration
        && let Ok(body) = std::str::from_utf8(&bytes[tok.body])
    {
        let mut attrs = Attributes::new(body, 3);
        while let Ok(Some(attr)) = attrs.read() {
            if attr.name == "encoding" {
                let enc = attr.value.to_ascii_lowercase();
                if matches!(
                    enc.as_str(),
                    "iso-8859-1"
                        | "iso_8859-1"
                        | "iso8859-1"
                        | "iso88591"
                        | "iso_8859-1:1987"
                        | "iso-ir-100"
                        | "latin1"
                        | "latin-1"
                        | "l1"
                        | "ibm819"
                        | "cp819"
                        | "csisolatin1"
                ) {
                    if bytes.is_ascii() {
                        return xml::decode_utf8(bytes).map(Cow::Borrowed);
                    }
                    let mut out = String::with_capacity(bytes.len() + bytes.len() / 8);
                    for &b in bytes {
                        out.push(char::from(b));
                    }
                    return Ok(Cow::Owned(out));
                }
                if matches!(
                    enc.as_str(),
                    "us-ascii"
                        | "ascii"
                        | "ansi_x3.4-1968"
                        | "iso-ir-6"
                        | "us"
                        | "ibm367"
                        | "cp367"
                        | "csascii"
                ) {
                    if let Some(offset) = bytes.iter().position(|&b| b >= 0x80) {
                        return Err(xml::XmlError::NotUtf8 {
                            byte: bytes[offset],
                            offset,
                        });
                    }
                    return xml::decode_utf8(bytes).map(Cow::Borrowed);
                }
                break;
            }
        }
    }
    xml::decode_utf8(bytes).map(Cow::Borrowed)
}

impl Deref for PartXml {
    type Target = XmlDoc;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for PartXml {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for PartXml {
    fn drop(&mut self) {
        // The caller can set an XML depth greater than the default.
        xml::drop_nodes(std::mem::take(&mut self.0.root.children));
    }
}

pub(crate) struct RelIndex {
    entries: Vec<Relationship>,
    index: HashMap<Text, usize>,
}

impl RelIndex {
    pub(crate) fn get(&self, id: &str) -> Option<&Relationship> {
        self.index.get(id).and_then(|&idx| self.entries.get(idx))
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &Relationship> {
        self.entries.iter()
    }
}

pub(crate) fn rel_index(relationships: Vec<Relationship>) -> RelIndex {
    let mut entries: Vec<Relationship> = Vec::with_capacity(relationships.len());
    let mut index: HashMap<Text, usize> = HashMap::with_capacity(relationships.len());
    for rel in relationships {
        if let Some(&slot) = index.get(rel.id.as_str()) {
            *entries.at_mut(slot) = rel;
        } else {
            let slot = entries.len();
            index.insert(rel.id.clone(), slot);
            entries.push(rel);
        }
    }
    RelIndex { entries, index }
}

pub(crate) fn rel_kind(rel: &Relationship, kind: &str) -> bool {
    rel.kind.rsplit('/').next() == Some(kind)
}

pub(crate) fn internal_target(owner: &str, rel: &Relationship) -> Option<String> {
    if rel.external {
        return None;
    }
    opc::resolve_target(owner, &rel.target)
}

pub(crate) fn rel_attr<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element.attr(R, name).or_else(|| {
        element.attr(
            "http://purl.oclc.org/ooxml/officeDocument/relationships",
            name,
        )
    })
}

pub(crate) fn table(columns: usize, rows: impl IntoIterator<Item = Row>) -> Block {
    let mut rows = rows.into_iter();
    table_dyn(columns, &mut rows)
}

#[inline(never)]
fn table_dyn(columns: usize, rows: &mut dyn Iterator<Item = Row>) -> Block {
    Block::Table(Box::new(Table {
        col_specs: vec![ColSpec::default(); columns],
        head: TableHead {
            rows: rows.next().into_iter().collect(),
            ..TableHead::default()
        },
        bodies: vec![TableBody {
            body: rows.collect(),
            ..TableBody::default()
        }],
        ..Table::default()
    }))
}

pub(crate) fn resource_path(context: &mut Context, name: &str) -> Option<String> {
    if name.starts_with('/')
        || std::path::Path::new(name).is_absolute()
        || context.state.resource_path.is_empty()
    {
        return (context.host().path_kind(name, true).ok() == Some(PathKind::File))
            .then(|| name.into());
    }
    for dir in context.state.resource_path.clone() {
        let path = if dir == "." || dir.is_empty() {
            name.to_owned()
        } else {
            weavon_data::concat3(dir.trim_end_matches(['/', '\\']), "/", name)
        };
        if context.host().path_kind(&path, true).ok() == Some(PathKind::File) {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(id: &str, target: &str) -> Relationship {
        Relationship {
            id: Text::from(id),
            kind: Text::from("http://example.com/rel"),
            target: Text::from(target),
            external: false,
        }
    }

    #[test]
    fn rel_index_preserves_insertion_order_last_wins_and_is_linear() {
        let idx = rel_index(vec![
            rel("rId1", "first.xml"),
            rel("rId2", "second.xml"),
            rel("rId1", "override.xml"),
            rel("rId3", "third.xml"),
        ]);
        let ordered: Vec<(&str, &str)> = idx
            .values()
            .map(|r| (r.id.as_str(), r.target.as_str()))
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("rId1", "override.xml"),
                ("rId2", "second.xml"),
                ("rId3", "third.xml"),
            ]
        );
        assert_eq!(
            idx.get("rId1").map(|r| r.target.as_str()),
            Some("override.xml")
        );
        assert_eq!(
            idx.get("rId2").map(|r| r.target.as_str()),
            Some("second.xml")
        );
        assert!(idx.get("missing").is_none());

        let start = std::time::Instant::now();
        let many: Vec<_> = (0..50_000)
            .map(|i| rel(&format!("rId{i}"), &format!("part{i}.xml")))
            .collect();
        let big = rel_index(many);
        assert_eq!(
            big.get("rId49999").map(|r| r.target.as_str()),
            Some("part49999.xml")
        );
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                start.elapsed().as_secs() < 5,
                "50,000 relationships took too long: {:?}",
                start.elapsed()
            );
        }
    }
}
