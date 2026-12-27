//! METS documents (Library of Congress, version 1). A METS document describes
//! the files of one digital object, their metadata, and their structure.

use std::collections::{HashMap, HashSet};

use weavon_archive::xml::XmlElement;
use weavon_plugin_kit::doc::{Cell, Item, concat};
use weavon_plugin_kit::text::lower_case;
use weavon_plugin_kit::work::{Kept, collect, push, sort_by_name};
use weavon_plugin_sdk::{Failure, Output};

use super::premis::{NAMESPACE, Premis, check_digest};
use crate::digest::Algorithm;
use crate::finding::Findings;
use crate::names::check_texts;
use crate::page::{Page, Value};
use crate::xml::{Writer, check_read, child_text, descendants, plain_text, value};

/// The measured fuel to read an element, without the PREMIS metadata.
const UNITS_PER_ELEMENT: u64 = 700;

/// A file of the file section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct File<'e> {
    /// The identifier in the document.
    pub id: &'e str,
    /// The use of the group of the file, for example `preservation`.
    pub usage: &'e str,
    /// The media type, for example `image/tiff`.
    pub mime: &'e str,
    /// The size in bytes.
    pub size: &'e str,
    /// The name of the digest algorithm, for example `SHA-256`.
    pub algorithm: &'e str,
    /// The digest in hexadecimal digits.
    pub digest: &'e str,
    /// The address of the file.
    pub href: &'e str,
}

/// A part of the structural map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Division<'e> {
    /// The type, for example `chapter`.
    pub kind: &'e str,
    /// The value of `LABEL`.
    pub label: &'e str,
    /// The identifiers of the files.
    pub files: Vec<&'e str>,
    /// The divisions in this division.
    pub children: Vec<Division<'e>>,
}

/// A METS document. Its texts are parts of the XML document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mets<'e> {
    /// The identifier of the digital object.
    pub object_id: &'e str,
    /// The label of the digital object.
    pub label: &'e str,
    /// The type of the digital object.
    pub kind: &'e str,
    /// The date of the document.
    pub created: &'e str,
    /// The role, the type, and the name of each agent of the document.
    pub agents: Vec<(&'e str, &'e str, &'e str)>,
    /// The names and the values of the Dublin Core elements.
    pub description: Vec<(&'e str, &'e str)>,
    /// The preservation metadata.
    pub premis: Premis<'e>,
    /// The files of the file section.
    pub files: Vec<File<'e>>,
    /// The top divisions of the structural maps.
    pub structure: Vec<Division<'e>>,
}

impl<'e> Division<'e> {
    fn parse(element: &'e XmlElement) -> Result<Division<'e>, Failure> {
        let children = element.children_local("div").map(Division::parse);
        Ok(Division {
            kind: value(element, "TYPE"),
            label: value(element, "LABEL"),
            files: element
                .children_local("fptr")
                .flat_map(|pointer| {
                    let whole = Some(value(pointer, "FILEID")).filter(|id| !id.is_empty());
                    let areas = descendants(pointer, "area");
                    whole
                        .into_iter()
                        .chain(areas.into_iter().map(|area| value(area, "FILEID")))
                })
                .collect(),
            children: collect(children)?,
        })
    }

    fn collect_files(&self, found: &mut Vec<&'e str>) {
        found.extend(&self.files);
        for child in &self.children {
            child.collect_files(found);
        }
    }
}

fn files<'e>(
    element: &'e XmlElement,
    usage: &'e str,
    found: &mut Vec<File<'e>>,
) -> Result<(), Failure> {
    for child in element.elements() {
        match child.name.local.as_str() {
            "fileGrp" => {
                let usage = match value(child, "USE") {
                    "" => usage,
                    usage => usage,
                };
                files(child, usage, found)?;
            }
            "file" => {
                let file = File {
                    id: value(child, "ID"),
                    usage,
                    mime: value(child, "MIMETYPE"),
                    size: value(child, "SIZE"),
                    algorithm: value(child, "CHECKSUMTYPE"),
                    digest: value(child, "CHECKSUM"),
                    href: child.child_local("FLocat").map_or("", |locat| {
                        locat.attr_local("href").unwrap_or_default().trim()
                    }),
                };
                push(found, file)?;
                files(child, usage, found)?;
            }
            _ => {}
        }
    }
    Ok(())
}

impl<'e> Mets<'e> {
    /// Reads the element `mets`.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when the host does not have the fuel to read the element, and
    /// the errors of [`Premis::parse`].
    pub fn parse(root: &'e XmlElement) -> Result<Mets<'e>, Failure> {
        check_read(root, UNITS_PER_ELEMENT)?;
        let header = root.child_local("metsHdr");
        let agents = header.into_iter().flat_map(|h| h.children_local("agent"));
        let agents = collect(agents.map(|agent| {
            Ok((
                value(agent, "ROLE"),
                value(agent, "TYPE"),
                child_text(agent, "name"),
            ))
        }))?;
        let maps = root.children_local("structMap");
        let divisions = maps.flat_map(|map| map.children_local("div"));
        // After a failure the run ends, so it uses no fuel to release the document.
        let mut mets = Kept::new(Mets {
            object_id: value(root, "OBJID"),
            label: value(root, "LABEL"),
            kind: value(root, "TYPE"),
            created: header.map_or("", |header| value(header, "CREATEDATE")),
            agents,
            structure: collect(divisions.map(Division::parse))?,
            ..Mets::default()
        });
        for section in root.children_local("dmdSec") {
            dublin_core(section, &mut mets.description)?;
        }
        for section in root.children_local("fileSec") {
            files(section, "", &mut mets.files)?;
        }
        for section in root.children_local("amdSec") {
            check_read(section, UNITS_PER_ELEMENT)?;
            for data in descendants(section, "xmlData") {
                mets.premis.read(data)?;
            }
        }
        Ok(Kept::into_inner(mets))
    }

    /// Checks the identifiers of the files, the digests, the structural map,
    /// and the preservation metadata.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when the host does not have the fuel for the checks.
    pub fn check(&self) -> Result<Findings, Failure> {
        let mut findings = Findings::default();
        let mut ids = HashSet::with_capacity(self.files.len());
        for file in &self.files {
            let item = file.name();
            check_texts(&[item, file.id])?;
            if !file.id.is_empty() && !ids.insert(file.id) {
                findings.error(item, "Two files have the same identifier.");
            }
            if file.href.is_empty() {
                findings.warning(item, "The file has no address.");
            }
            match (file.algorithm, file.digest) {
                (_, "") => findings.warning(item, "The file has no digest."),
                (algorithm, digest) => check_digest(item, algorithm, digest, &mut findings)?,
            }
        }
        if self.structure.is_empty() {
            findings.error("structMap", "The document has no structural map.");
        }
        let mut named = Vec::new();
        for division in &self.structure {
            division.collect_files(&mut named);
        }
        let mut used = HashSet::with_capacity(named.len());
        let mut unknown = Vec::new();
        for id in named {
            check_texts(&[id])?;
            if used.insert(id) && !ids.contains(id) {
                unknown.push(id);
            }
        }
        sort_by_name(&mut unknown, |id| id);
        for id in unknown {
            check_texts(&[id])?;
            findings.error(id, "The structural map names a file that does not exist.");
        }
        for file in &self.files {
            check_texts(&[file.name(), file.id])?;
            if !self.structure.is_empty() && !used.contains(file.id) {
                findings.warning(file.name(), "The structural map does not name the file.");
            }
        }
        self.premis.check_into(&mut findings)?;
        Ok(findings)
    }

    /// Writes the document as METS 1 with PREMIS 3 metadata.
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] when the document has no division, when the
    /// identifier of a file is not an XML name or is not unique, when the
    /// algorithm of a digest is not an [`Algorithm`], or for a description that
    /// is not a Dublin Core element.
    pub fn to_xml(&self) -> Result<String, Failure> {
        let mut ids = HashSet::new();
        let are_valid = self
            .files
            .iter()
            .all(|file| is_xml_id(file.id) && ids.insert(file.id));
        let have_algorithms = self
            .files
            .iter()
            .all(|file| file.digest.is_empty() || Algorithm::from_name(file.algorithm).is_some());
        if !are_valid || !have_algorithms || self.structure.is_empty() {
            return Err(Failure::Malformed);
        }
        let mut xml = Writer::new();
        xml.open(
            "mets:mets",
            &[
                ("xmlns:mets", "http://www.loc.gov/METS/"),
                ("xmlns:xlink", "http://www.w3.org/1999/xlink"),
                ("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance"),
                ("xmlns:dc", DUBLIN_CORE_NAMESPACE),
                ("xmlns:premis", NAMESPACE),
                ("OBJID", self.object_id),
                ("LABEL", self.label),
                ("TYPE", self.kind),
            ],
        );
        if !self.created.is_empty() || !self.agents.is_empty() {
            xml.open("mets:metsHdr", &[("CREATEDATE", self.created)]);
            for (role, kind, name) in &self.agents {
                xml.open("mets:agent", &[("ROLE", role), ("TYPE", kind)]);
                xml.text("mets:name", name);
                xml.close();
            }
            xml.close();
        }
        if !self.description.is_empty() {
            xml.open("mets:dmdSec", &[("ID", "dmd-1")]);
            open_metadata(&mut xml, "DC");
            for (name, text) in &self.description {
                let element = DUBLIN_CORE.iter().find(|(known, _)| known == name);
                let (_, element) = element.ok_or(Failure::Malformed)?;
                xml.text(element, text);
            }
            close_metadata(&mut xml);
            xml.close();
        }
        self.write_premis(&mut xml);
        self.write_files(&mut xml);
        for division in &self.structure {
            xml.open("mets:structMap", &[]);
            division.write(&mut xml);
            xml.close();
        }
        Ok(xml.finish())
    }

    fn write_premis(&self, xml: &mut Writer) {
        let Premis {
            objects,
            events,
            agents,
        } = &self.premis;
        if objects.is_empty() && events.is_empty() && agents.is_empty() {
            return;
        }
        xml.open("mets:amdSec", &[]);
        for (index, object) in objects.iter().enumerate() {
            open_section(xml, "mets:techMD", "object", index, "PREMIS:OBJECT");
            object.write(xml);
            close_metadata(xml);
            xml.close();
        }
        for (index, event) in events.iter().enumerate() {
            open_section(xml, "mets:digiprovMD", "event", index, "PREMIS:EVENT");
            event.write(xml);
            close_metadata(xml);
            xml.close();
        }
        for (index, agent) in agents.iter().enumerate() {
            open_section(xml, "mets:digiprovMD", "agent", index, "PREMIS:AGENT");
            agent.write(xml);
            close_metadata(xml);
            xml.close();
        }
        xml.close();
    }

    fn write_files(&self, xml: &mut Writer) {
        if self.files.is_empty() {
            return;
        }
        xml.open("mets:fileSec", &[]);
        for group in self.files.chunk_by(|a, b| a.usage == b.usage) {
            let usage = group.first().map_or("", |file| file.usage);
            xml.open("mets:fileGrp", &[("USE", usage)]);
            for file in group {
                let algorithm = Algorithm::from_name(file.algorithm)
                    .filter(|_| !file.digest.is_empty())
                    .map_or("", Algorithm::name);
                xml.open(
                    "mets:file",
                    &[
                        ("ID", file.id),
                        ("MIMETYPE", file.mime),
                        ("SIZE", file.size),
                        ("CHECKSUM", file.digest),
                        ("CHECKSUMTYPE", algorithm),
                    ],
                );
                xml.empty(
                    "mets:FLocat",
                    &[("LOCTYPE", "URL"), ("xlink:href", file.href)],
                );
                xml.close();
            }
            xml.close();
        }
        xml.close();
    }
}

fn is_xml_id(id: &str) -> bool {
    id.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn open_section(xml: &mut Writer, name: &'static str, prefix: &str, index: usize, kind: &str) {
    xml.open(name, &[("ID", &format!("{prefix}-{}", index + 1))]);
    open_metadata(xml, kind);
}

fn open_metadata(xml: &mut Writer, kind: &str) {
    xml.open("mets:mdWrap", &[("MDTYPE", kind)]);
    xml.open("mets:xmlData", &[]);
}

fn close_metadata(xml: &mut Writer) {
    xml.close();
    xml.close();
}

impl Division<'_> {
    fn write(&self, xml: &mut Writer) {
        xml.open("mets:div", &[("TYPE", self.kind), ("LABEL", self.label)]);
        for id in &self.files {
            xml.empty("mets:fptr", &[("FILEID", id)]);
        }
        for child in &self.children {
            child.write(xml);
        }
        xml.close();
    }
}

/// An item of the list that shows the structural map.
#[derive(Clone, Copy)]
struct Part<'m> {
    content: PartContent<'m>,
    /// The name of each file, by its identifier.
    names: &'m HashMap<&'m str, &'m str>,
}

#[derive(Clone, Copy)]
enum PartContent<'m> {
    Division(&'m Division<'m>),
    File(&'m str),
}

impl Item for Part<'_> {
    fn texts(&self) -> (Cell, Cell) {
        let division = match self.content {
            PartContent::Division(division) => division,
            PartContent::File(id) => {
                let name = self.names.get(id).copied().unwrap_or(id);
                return (Cell::code(name), Cell::default());
            }
        };
        let label = Cell::text(division.label);
        let kind = Cell::text(division.kind);
        match (label.is_empty(), kind.is_empty()) {
            (false, _) => (label, kind),
            (true, false) => (kind, label),
            (true, true) => (Cell::text("Division"), label),
        }
    }

    fn children(&self) -> Vec<Self> {
        let PartContent::Division(division) = self.content else {
            return Vec::new();
        };
        let files = division.files.iter().map(|id| PartContent::File(id));
        let divisions = division.children.iter().map(PartContent::Division);
        let contents = files.chain(divisions);
        let names = self.names;
        contents.map(|content| Part { content, names }).collect()
    }
}

impl<'e> File<'e> {
    fn name(&self) -> &'e str {
        [self.href, self.id]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or("File")
    }
}

const DUBLIN_CORE_NAMESPACE: &str = "http://purl.org/dc/elements/1.1/";

/// The elements of Dublin Core, with the names that [`Mets::to_xml`] writes.
const DUBLIN_CORE: [(&str, &str); 15] = [
    ("title", "dc:title"),
    ("creator", "dc:creator"),
    ("subject", "dc:subject"),
    ("description", "dc:description"),
    ("publisher", "dc:publisher"),
    ("contributor", "dc:contributor"),
    ("date", "dc:date"),
    ("type", "dc:type"),
    ("format", "dc:format"),
    ("identifier", "dc:identifier"),
    ("source", "dc:source"),
    ("language", "dc:language"),
    ("relation", "dc:relation"),
    ("coverage", "dc:coverage"),
    ("rights", "dc:rights"),
];

fn dublin_core<'e>(
    element: &'e XmlElement,
    found: &mut Vec<(&'e str, &'e str)>,
) -> Result<(), Failure> {
    for child in element.elements() {
        let name = child.name.local.as_str();
        let text = plain_text(child);
        let is_known = child.name.ns.as_deref() == Some(DUBLIN_CORE_NAMESPACE)
            && DUBLIN_CORE.iter().any(|(known, _)| *known == name);
        if is_known && !text.is_empty() {
            push(found, (name, text))?;
        }
        dublin_core(child, found)?;
    }
    Ok(())
}

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let mets = Kept::new(Mets::parse(root)?);
    let title = [mets.label, mets.object_id, "METS document"];
    let title = title.into_iter().find(|text| !text.is_empty());
    let mut page = Page::start(output, title.unwrap_or_default())?;
    let facts = [
        ("Object", Cell::code(mets.object_id)),
        ("Type", Cell::text(mets.kind)),
        ("Created", Cell::text(mets.created)),
        ("Files", Cell::text(&mets.files.len().to_string())),
    ];
    let agents = mets.agents.iter().map(|(role, kind, name)| {
        let kind = if kind.is_empty() {
            String::new()
        } else {
            concat(&[" (", &lower_case(kind), ")"])
        };
        let text = concat(&[name, ", ", &lower_case(role), &kind]);
        ("Agent", Cell::text(&text))
    });
    page.facts(facts.into_iter().chain(agents))?;
    page.findings(&mets.check()?)?;
    if !mets.description.is_empty() {
        page.heading(1, "Description")?;
        page.facts(
            mets.description
                .iter()
                .map(|(name, text)| (*name, Cell::text(text))),
        )?;
    }
    if !mets.files.is_empty() {
        page.heading(1, "Files")?;
        let head = ["File", "Use", "Media type", "Bytes", "Algorithm", "Digest"];
        page.table_of(head, &mets.files, |file| {
            [
                Value::code(file.name()),
                Value::text(file.usage),
                Value::text(file.mime),
                Value::text(file.size),
                Value::text(file.algorithm),
                Value::code(file.digest),
            ]
        })?;
    }
    if !mets.structure.is_empty() {
        page.heading(1, "Structure")?;
        let mut names = HashMap::with_capacity(mets.files.len());
        for file in &mets.files {
            check_texts(&[file.id])?;
            names.insert(file.id, file.name());
        }
        let parts = mets.structure.iter().map(|division| Part {
            content: PartContent::Division(division),
            names: &names,
        });
        page.nested_list(&parts.collect::<Vec<_>>())?;
    }
    mets.premis.write_tables(&mut page)?;
    page.finish()
}
