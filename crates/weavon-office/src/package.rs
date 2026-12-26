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
            PackageSource::Shadow(package) => package.entries.keys().map(String::as_str).gather(),
        }
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        match &self.source {
            PackageSource::Zip(archive) => archive.contains(name),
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

#[derive(Clone, Copy)]
enum DeclaredEncoding {
    Latin1,
    Ascii,
}

pub(crate) fn xml_needs_transcoding(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return false;
    }
    bytes.starts_with(b"\xFF\xFE")
        || bytes.starts_with(b"\xFE\xFF")
        || detect_utf16_no_bom(bytes).is_some()
        || xml_decl_encoding(bytes).is_some()
}

pub(crate) fn decode_xml_bytes(
    bytes: &[u8],
) -> std::result::Result<std::borrow::Cow<'_, str>, xml::XmlError> {
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return xml::decode_utf8(bytes).map(std::borrow::Cow::Borrowed);
    }
    if bytes.starts_with(b"\xFF\xFE") {
        return decode_utf16(&bytes[2..], false, 2).map(std::borrow::Cow::Owned);
    }
    if bytes.starts_with(b"\xFE\xFF") {
        return decode_utf16(&bytes[2..], true, 2).map(std::borrow::Cow::Owned);
    }
    if let Some(big_endian) = detect_utf16_no_bom(bytes) {
        return decode_utf16(bytes, big_endian, 0).map(std::borrow::Cow::Owned);
    }
    match xml_decl_encoding(bytes) {
        Some(DeclaredEncoding::Latin1) => {
            if bytes.is_ascii() {
                return xml::decode_utf8(bytes).map(std::borrow::Cow::Borrowed);
            }
            let mut out = String::with_capacity(bytes.len() + bytes.len() / 8);
            for &b in bytes {
                out.push(char::from(b));
            }
            return Ok(std::borrow::Cow::Owned(out));
        }
        Some(DeclaredEncoding::Ascii) => {
            if let Some(offset) = bytes.iter().position(|&b| b >= 0x80) {
                return Err(xml::XmlError::NotUtf8 {
                    byte: bytes[offset],
                    offset,
                });
            }
            return xml::decode_utf8(bytes).map(std::borrow::Cow::Borrowed);
        }
        None => {}
    }
    xml::decode_utf8(bytes).map(std::borrow::Cow::Borrowed)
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

fn decode_utf16(
    slice: &[u8],
    big_endian: bool,
    base_offset: usize,
) -> std::result::Result<String, xml::XmlError> {
    let (pairs, rem) = slice.as_chunks::<2>();
    if let Some(&byte) = rem.first() {
        return Err(xml::XmlError::NotUtf8 {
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
                return Err(xml::XmlError::NotUtf8 {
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
