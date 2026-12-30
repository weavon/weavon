//! The parts of the file, their relationships and their content types.

use std::collections::BTreeMap;

use super::EmitError;
use crate::xml_write::XmlWriter;

const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// A part of a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The name, for example `word/document.xml`.
    pub name: String,
    /// The content type.
    pub content_type: String,
    /// The bytes.
    pub bytes: Vec<u8>,
}

/// The parts of a DOCX file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Package {
    parts: Vec<Part>,
    roots: Relationships,
}

impl Package {
    /// All parts except the package relationships and content types.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The bytes of a part.
    pub fn part(&self, name: &str) -> Option<&[u8]> {
        self.parts
            .iter()
            .find(|part| part.name == name)
            .map(|part| part.bytes.as_slice())
    }

    /// Adds a part that belongs to the package itself, for example
    /// `docProps/core.xml` with its relationship type.
    ///
    /// # Errors
    ///
    /// Rejects duplicate or invalid part names, invalid XML and missing metadata.
    pub fn add_root_part(&mut self, part: Part, relationship: &str) -> Result<(), EmitError> {
        let name = &part.name;
        let kind = part.content_type.to_ascii_lowercase();
        let xml = kind.ends_with("+xml")
            || kind.ends_with("/xml")
            || name.to_ascii_lowercase().ends_with(".xml");
        let invalid_xml = xml
            && !std::str::from_utf8(&part.bytes)
                .is_ok_and(|text| crate::xml_read::Reader::new(text).validate().is_ok());
        let invalid_name = name.len() > usize::from(u16::MAX)
            || name.split('/').any(|s| s.is_empty() || s.ends_with('.'))
            || name
                .bytes()
                .any(|c| !c.is_ascii_alphanumeric() && !b"/-._~".contains(&c))
            || name.to_ascii_lowercase().ends_with(".rels")
            || self.parts.iter().any(|p| p.name.eq_ignore_ascii_case(name));
        if invalid_name
            || invalid_xml
            || !part.content_type.contains('/')
            || [relationship, &part.content_type]
                .iter()
                .any(|s| s.is_empty() || !s.bytes().all(|c| c.is_ascii_graphic()))
            || relationship == "officeDocument"
            || relationship == format!("{OFFICE}officeDocument")
        {
            return Err(EmitError::InvalidPart { part: part.name });
        }
        self.roots.add(relationship, name, false);
        self.parts.push(part);
        Ok(())
    }

    pub(super) fn push(&mut self, part: Part) {
        self.parts.push(part);
    }

    /// Moves the main document to the start, and makes it the main part.
    pub(super) fn document_first(&mut self, name: &str, limit: usize) -> Result<(), EmitError> {
        self.parts.sort_by_key(|part| part.name != name);
        self.roots.add("officeDocument", name, false);
        super::finish(self.content_types(limit), "[Content_Types].xml")?;
        super::finish(self.roots.xml(limit), "_rels/.rels")?;
        Ok(())
    }

    /// The files of the ZIP archive, in order. `[Content_Types].xml` is the first
    /// one.
    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        self.entries()
            .map(|(name, data)| (name.to_owned(), data.into_owned()))
            .collect()
    }

    /// Writes the DOCX bytes in a deterministic ZIP archive without compression.
    ///
    /// # Errors
    ///
    /// Returns an error if the package has no document or exceeds classic ZIP limits.
    pub fn to_docx(&self) -> Result<Vec<u8>, EmitError> {
        if self
            .roots
            .0
            .first()
            .is_none_or(|root| root.kind != format!("{OFFICE}officeDocument"))
        {
            return Err(EmitError::MissingDocument);
        }
        super::zip::archive(self.entries())
    }

    fn entries(&self) -> impl Iterator<Item = (&str, std::borrow::Cow<'_, [u8]>)> {
        use std::borrow::Cow;
        let manifest = [
            (
                "[Content_Types].xml",
                Cow::Owned(self.content_types(usize::MAX).finish().unwrap_or_default()),
            ),
            (
                "_rels/.rels",
                Cow::Owned(self.roots.xml(usize::MAX).finish().unwrap_or_default()),
            ),
        ];
        manifest.into_iter().chain(
            self.parts
                .iter()
                .map(|part| (part.name.as_str(), Cow::Borrowed(part.bytes.as_slice()))),
        )
    }

    fn content_types(&self, limit: usize) -> XmlWriter {
        let mut xml = XmlWriter::new(limit);
        xml.start("Types", &[("xmlns", &CONTENT_TYPES)]);
        let mut defaults = BTreeMap::from([("rels", RELS_TYPE), ("xml", "application/xml")]);
        let mut overrides = Vec::new();
        for part in &self.parts {
            match part.name.rsplit_once('.') {
                Some((_, extension))
                    if part.content_type.starts_with("image/")
                        && defaults
                            .get(extension)
                            .is_none_or(|&kind| kind == part.content_type) =>
                {
                    defaults.insert(extension, &part.content_type);
                }
                Some((_, "rels")) => {}
                _ => overrides.push(part),
            }
        }
        for (extension, kind) in defaults {
            xml.empty(
                "Default",
                &[("Extension", &extension), ("ContentType", &kind)],
            );
        }
        for part in overrides {
            let name = format!("/{}", part.name);
            xml.empty(
                "Override",
                &[("PartName", &name), ("ContentType", &part.content_type)],
            );
        }
        xml
    }
}

const RELS_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Relationship {
    kind: String,
    target: String,
    external: bool,
}

/// The relationships of a part. Two equal ones have one identifier.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Relationships(Vec<Relationship>);

impl Relationships {
    /// Adds a relationship, and returns its identifier. A `kind` with no `:` is
    /// one of the kinds of Office.
    pub(super) fn add(&mut self, kind: &str, target: &str, external: bool) -> String {
        let kind = if kind.contains(':') {
            kind.to_owned()
        } else {
            format!("{OFFICE}{kind}")
        };
        let new = Relationship {
            kind,
            target: target.to_owned(),
            external,
        };
        let at = self.0.iter().position(|old| *old == new);
        let at = at.unwrap_or_else(|| {
            self.0.push(new);
            self.0.len() - 1
        });
        format!("rId{}", at + 1)
    }

    fn xml(&self, limit: usize) -> XmlWriter {
        let mut xml = XmlWriter::new(limit);
        xml.start("Relationships", &[("xmlns", &RELATIONSHIPS)]);
        for (at, relationship) in self.0.iter().enumerate() {
            let id = format!("rId{}", at + 1);
            let Relationship {
                kind,
                target,
                external,
            } = relationship;
            if *external {
                xml.empty(
                    "Relationship",
                    &[
                        ("Id", &id),
                        ("Type", kind),
                        ("Target", target),
                        ("TargetMode", &"External"),
                    ],
                );
            } else {
                xml.empty(
                    "Relationship",
                    &[("Id", &id), ("Type", kind), ("Target", target)],
                );
            }
        }
        xml
    }

    /// The part that has these relationships of `owner`, for example
    /// `word/_rels/document.xml.rels`.
    pub(super) fn part(&self, owner: &str, limit: usize) -> Result<Option<Part>, EmitError> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let (folder, name) = owner.rsplit_once('/').unwrap_or(("", owner));
        let name = format!("{folder}/_rels/{name}.rels");
        Ok(Some(Part {
            bytes: super::finish(self.xml(limit), &name)?,
            name,
            content_type: RELS_TYPE.to_owned(),
        }))
    }
}

/// A part with text, while the writer makes it.
#[derive(Debug)]
pub(super) struct PartWriter {
    pub(super) xml: XmlWriter,
    pub(super) relationships: Relationships,
    pub(super) kind: PartKind,
}

/// A part that has paragraphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PartKind {
    Document,
    Header,
    Footer,
    Footnotes,
    Endnotes,
    Comments,
}

impl PartKind {
    /// The root element, which also gives the name and the content type.
    pub(super) const fn names(self) -> [&'static str; 2] {
        match self {
            Self::Document => ["w:document", "document.main"],
            Self::Header => ["w:hdr", "header"],
            Self::Footer => ["w:ftr", "footer"],
            Self::Footnotes => ["w:footnotes", "footnotes"],
            Self::Endnotes => ["w:endnotes", "endnotes"],
            Self::Comments => ["w:comments", "comments"],
        }
    }
}

/// The content type of a WordprocessingML part.
pub(super) fn word_type(kind: &str) -> String {
    format!("application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml")
}
