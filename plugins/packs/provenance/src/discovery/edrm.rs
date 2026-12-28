//! EDRM XML load files, versions 1 and 2. The root element `Root` has batches
//! of documents. A document has files, tags, and locations with a custodian.
//! Relationships and folders name the documents by their identifiers.

use std::collections::{BTreeMap, HashMap, HashSet};

use weavon_archive::xml::XmlElement;
use weavon_plugin_kit::doc::{Cell, concat, copy, join};
use weavon_plugin_kit::text::{has_part, parse_number};
use weavon_plugin_kit::work::{Kept, can_find_name, check_fuel, collect};
use weavon_plugin_sdk::{Failure, Output, proceed};

use super::concordance::Role;
use crate::digest::Digest;
use crate::finding::Findings;
use crate::names::check_texts;
use crate::page::{Page, Value};
use crate::xml::{Writer, check_read, child_text, descendants};

/// The measured fuel to read an element that is in a document, a folder, or a
/// relationship.
const UNITS_PER_ELEMENT: u64 = 1_000;

/// A load file. Its texts are parts of the XML document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Package<'e> {
    /// The description of the load file.
    pub description: &'e str,
    /// The kind of interchange, for example `Update`.
    pub interchange: &'e str,
    /// The version of the schema, for example `1` and `2`.
    pub version: (&'e str, &'e str),
    /// The batches.
    pub batches: Vec<Batch<'e>>,
}

/// A batch of documents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Batch<'e> {
    /// The name of the batch.
    pub name: &'e str,
    /// The documents.
    pub documents: Vec<Document<'e>>,
    /// The relationships between the documents.
    pub relationships: Vec<Relationship<'e>>,
    /// The folders.
    pub folders: Vec<Folder<'e>>,
}

/// A document of a batch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document<'e> {
    /// The identifier of the document.
    pub id: &'e str,
    /// The type, for example `Message` or `File`.
    pub kind: &'e str,
    /// The media type.
    pub mime: &'e str,
    /// The names and the values of the tags.
    pub tags: Vec<(&'e str, &'e str)>,
    /// The files.
    pub files: Vec<File<'e>>,
    /// The places that had the document.
    pub locations: Vec<Location<'e>>,
}

/// A place that had a document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Location<'e> {
    /// The custodian.
    pub custodian: &'e str,
    /// The address of the place.
    pub uri: &'e str,
}

/// A file of a document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct File<'e> {
    /// The type, for example `Native`, `Text`, or `Image`.
    pub kind: &'e str,
    /// The folder of the file.
    pub path: &'e str,
    /// The name of the file.
    pub name: &'e str,
    /// The size in bytes.
    pub size: &'e str,
    /// The digest of the file in hexadecimal digits. Its length tells the
    /// algorithm.
    pub hash: &'e str,
}

/// A relationship between two documents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Relationship<'e> {
    /// The type, for example `Attachment` or `Container`.
    pub kind: &'e str,
    /// The identifier of the parent.
    pub parent: &'e str,
    /// The identifier of the child.
    pub child: &'e str,
}

/// A folder with documents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder<'e> {
    /// The names of the folders around this folder and of this folder. A
    /// parent comes before its children in [`Batch::folders`].
    pub path: Vec<&'e str>,
    /// The identifiers of the documents.
    pub documents: Vec<&'e str>,
}

fn attr_ignoring_case<'e>(element: &'e XmlElement, names: &[&str]) -> &'e str {
    let mut attrs = element.attrs.iter();
    attrs
        .find(|(name, _)| {
            names
                .iter()
                .any(|known| name.local.eq_ignore_ascii_case(known))
        })
        .map_or("", |(_, value)| value.trim())
}

fn document(element: &XmlElement) -> Result<Document<'_>, Failure> {
    check_read(element, UNITS_PER_ELEMENT)?;
    let mut locations: Vec<Location<'_>> = descendants(element, "Location")
        .into_iter()
        .map(|location| Location {
            custodian: child_text(location, "Custodian"),
            uri: child_text(location, "LocationURI"),
        })
        .collect();
    let custodian = attr_ignoring_case(element, &["Custodian"]);
    if locations.is_empty() && !custodian.is_empty() {
        locations.push(Location { custodian, uri: "" });
    }
    Ok(Document {
        id: attr_ignoring_case(element, &["DocID"]),
        kind: attr_ignoring_case(element, &["DocType"]),
        mime: attr_ignoring_case(element, &["MimeType"]),
        tags: descendants(element, "Tag")
            .into_iter()
            .map(|tag| {
                (
                    attr_ignoring_case(tag, &["TagName"]),
                    attr_ignoring_case(tag, &["TagValue"]),
                )
            })
            .collect(),
        files: descendants(element, "File")
            .into_iter()
            .flat_map(|file| {
                let kind = attr_ignoring_case(file, &["FileType"]);
                let external = file.children_local("ExternalFile");
                external.map(move |external| File {
                    kind,
                    path: attr_ignoring_case(external, &["FilePath"]),
                    name: attr_ignoring_case(external, &["FileName"]),
                    size: attr_ignoring_case(external, &["FileSize"]),
                    hash: attr_ignoring_case(external, &["Hash", "MD5Hash", "SHA1Hash"]),
                })
            })
            .collect(),
        locations,
    })
}

fn folders<'e>(
    element: &'e XmlElement,
    path: &[&'e str],
    found: &mut Vec<Folder<'e>>,
) -> Result<(), Failure> {
    for folder in element.children_local("Folder") {
        check_read(folder, UNITS_PER_ELEMENT)?;
        let mut path = path.to_vec();
        path.push(attr_ignoring_case(folder, &["FolderName", "Name"]));
        found.push(Folder {
            path: path.clone(),
            documents: folder
                .children_local("Document")
                .map(|document| attr_ignoring_case(document, &["DocID"]))
                .collect(),
        });
        folders(folder, &path, found)?;
    }
    Ok(())
}

fn batch(element: &XmlElement) -> Result<Batch<'_>, Failure> {
    let documents = element.children_local("Documents");
    let documents = documents.flat_map(|list| list.children_local("Document"));
    let relationships = element.children_local("Relationships");
    let relationships = relationships.flat_map(|list| list.children_local("Relationship"));
    // After a failure the run ends, so it uses no fuel to release the batch.
    let mut batch = Kept::new(Batch {
        name: attr_ignoring_case(element, &["Name"]),
        documents: collect(documents.map(document))?,
        ..Batch::default()
    });
    batch.relationships = collect(relationships.map(|relationship| {
        check_read(relationship, UNITS_PER_ELEMENT)?;
        Ok(Relationship {
            kind: attr_ignoring_case(relationship, &["Type"]),
            parent: attr_ignoring_case(relationship, &["ParentDocID"]),
            child: attr_ignoring_case(relationship, &["ChildDocID"]),
        })
    }))?;
    for list in element.children_local("Folders") {
        folders(list, &[], &mut batch.folders)?;
    }
    Ok(Kept::into_inner(batch))
}

impl<'e> Package<'e> {
    /// Reads the root element of a load file.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when the host does not have the fuel to read the element.
    pub fn parse(root: &'e XmlElement) -> Result<Package<'e>, Failure> {
        Ok(Package {
            description: attr_ignoring_case(root, &["Description"]),
            interchange: attr_ignoring_case(root, &["DataInterchangeType"]),
            version: (
                attr_ignoring_case(root, &["MajorVersion"]),
                attr_ignoring_case(root, &["MinorVersion"]),
            ),
            batches: collect(root.children_local("Batch").map(batch))?,
        })
    }

    /// Checks the identifiers of the documents, the references to them, and
    /// the digests and the sizes of the files.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when the host does not have the fuel for the checks.
    pub fn check(&self) -> Result<Findings, Failure> {
        let mut findings = Findings::default();
        let documents = self.batches.iter().map(|batch| batch.documents.len());
        // A set that grows computes the hash of each text again, and it cannot ask the
        // host for this fuel.
        let mut ids = HashSet::with_capacity(documents.sum());
        for document in self.batches.iter().flat_map(|batch| &batch.documents) {
            check_texts(&[document.id])?;
            if document.id.is_empty() {
                findings.error("Document", "A document has no identifier.");
            } else if !ids.insert(document.id) {
                findings.error(document.id, "Two documents have the same identifier.");
            }
            if document.files.is_empty() {
                findings.warning(document.id, "The document has no file.");
            }
            for file in &document.files {
                let item = if file.name.is_empty() {
                    document.id
                } else {
                    file.name
                };
                check_texts(&[item, file.hash, file.size])?;
                if file.hash.is_empty() {
                    findings.warning(item, "The file has no digest.");
                } else if file.algorithm().is_none() {
                    findings.error(item, "The digest of the file is not valid.");
                }
                if !file.size.is_empty() && parse_number::<u64>(file.size).is_none() {
                    findings.error(item, "The size of the file is not a number.");
                }
            }
        }
        for batch in &self.batches {
            for relationship in &batch.relationships {
                for id in [relationship.parent, relationship.child] {
                    check_texts(&[id])?;
                    if !ids.contains(id) {
                        findings.error(
                            id,
                            "A relationship names a document that is not in the file.",
                        );
                    }
                }
            }
            for folder in &batch.folders {
                for id in &folder.documents {
                    check_texts(&[id])?;
                    if !ids.contains(id) {
                        findings.error(*id, "A folder names a document that is not in the file.");
                    }
                }
            }
        }
        Ok(findings)
    }

    /// Writes the load file as an XML document.
    pub fn to_xml(&self) -> String {
        let mut xml = Writer::new();
        let (major, minor) = self.version;
        xml.open(
            "Root",
            &[
                ("MajorVersion", major),
                ("MinorVersion", minor),
                ("Description", self.description),
                ("DataInterchangeType", self.interchange),
            ],
        );
        for batch in &self.batches {
            batch.write(&mut xml);
        }
        xml.finish()
    }
}

impl File<'_> {
    fn algorithm(&self) -> Option<crate::digest::Algorithm> {
        crate::digest::Algorithm::from_len(Digest::from_hex(self.hash)?.0.len())
    }
}

impl Batch<'_> {
    fn write(&self, xml: &mut Writer) {
        xml.open("Batch", &[("name", self.name)]);
        xml.open("Documents", &[]);
        for document in &self.documents {
            document.write(xml);
        }
        xml.close();
        if !self.relationships.is_empty() {
            xml.open("Relationships", &[]);
            for relationship in &self.relationships {
                xml.empty(
                    "Relationship",
                    &[
                        ("Type", relationship.kind),
                        ("ParentDocID", relationship.parent),
                        ("ChildDocID", relationship.child),
                    ],
                );
            }
            xml.close();
        }
        if !self.folders.is_empty() {
            xml.open("Folders", &[]);
            write_folders(&self.folders, xml);
            xml.close();
        }
        xml.close();
    }
}

/// Writes each folder in its parent.
fn write_folders(folders: &[Folder<'_>], xml: &mut Writer) {
    let mut depth = 0;
    for folder in folders {
        let level = folder.path.len().clamp(1, depth + 1);
        while depth >= level {
            xml.close();
            depth -= 1;
        }
        let name = folder.path.last().copied().unwrap_or_default();
        xml.open("Folder", &[("FolderName", name)]);
        depth += 1;
        for id in &folder.documents {
            xml.empty("Document", &[("DocID", id)]);
        }
    }
    for _ in 0..depth {
        xml.close();
    }
}

impl Document<'_> {
    fn write(&self, xml: &mut Writer) {
        xml.open(
            "Document",
            &[
                ("DocID", self.id),
                ("DocType", self.kind),
                ("MimeType", self.mime),
            ],
        );
        if !self.tags.is_empty() {
            xml.open("Tags", &[]);
            for (name, value) in &self.tags {
                xml.empty("Tag", &[("TagName", name), ("TagValue", value)]);
            }
            xml.close();
        }
        if !self.files.is_empty() {
            xml.open("Files", &[]);
            for file in &self.files {
                xml.open("File", &[("FileType", file.kind)]);
                xml.empty(
                    "ExternalFile",
                    &[
                        ("FilePath", file.path),
                        ("FileName", file.name),
                        ("FileSize", file.size),
                        ("Hash", file.hash),
                    ],
                );
                xml.close();
            }
            xml.close();
        }
        if !self.locations.is_empty() {
            xml.open("Locations", &[]);
            for location in &self.locations {
                xml.open("Location", &[]);
                xml.text("Custodian", location.custodian);
                xml.text("LocationURI", location.uri);
                xml.close();
            }
            xml.close();
        }
        xml.close();
    }

    fn tag(&self, role: Role) -> Result<Option<&str>, Failure> {
        for (name, value) in &self.tags {
            check_texts(&[name])?;
            if !value.is_empty() && Role::of(name) == Some(role) {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    fn custodian(&self) -> Result<&str, Failure> {
        const UNITS_PER_LOCATION: u64 = 20;
        check_fuel(self.locations.len() as u64 * UNITS_PER_LOCATION)?;
        let mut names = self.locations.iter().map(|location| location.custodian);
        match names.find(|name| !name.is_empty()) {
            Some(name) => Ok(name),
            None => Ok(self.tag(Role::Custodian)?.unwrap_or_default()),
        }
    }
}

/// Tells whether `head`, the start of an XML document, is an EDRM load file.
/// Other XML formats also use the root element `Root`.
pub(crate) fn is_load_file(head: &[u8]) -> bool {
    has_part(head, b"DataInterchangeType") || has_part(head, b"<Batch")
}

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let package = Kept::new(Package::parse(root)?);
    let documents: Vec<_> = package.batches.iter().flat_map(|b| &b.documents).collect();
    let title = match package.description {
        "" => "EDRM load file",
        description => description,
    };
    let (major, minor) = package.version;
    let version = concat(&[major, ".", minor]);
    let mut page = Page::start(output, title)?;
    page.facts([
        (
            "Format",
            Cell::text(&concat(&["EDRM XML ", version.trim_matches('.')])),
        ),
        ("Interchange", Cell::text(package.interchange)),
        ("Documents", Cell::text(&documents.len().to_string())),
    ])?;
    page.findings(&package.check()?)?;
    let mut custodians: BTreeMap<&str, usize> = BTreeMap::new();
    for document in &documents {
        let custodian = document.custodian()?;
        if !can_find_name(custodian.len()) {
            return Err(Failure::Limit);
        }
        *custodians.entry(custodian).or_default() += 1;
    }
    custodians.remove("");
    if !custodians.is_empty() {
        let custodians: Vec<_> = custodians.into_iter().collect();
        page.heading(1, "Custodians")?;
        let head = ["Custodian", "Documents"];
        page.table_of(head, &custodians, |(name, number)| {
            [Value::text(*name), Value::text(number.to_string())]
        })?;
    }
    write_privilege_log(&documents, &mut page)?;
    for batch in &package.batches {
        write_batch(batch, &mut page)?;
    }
    page.finish()
}

/// Tells whether the value of a privilege tag claims a privilege.
fn is_claim(text: &str) -> bool {
    const NO_CLAIM: [&str; 6] = ["no", "n", "false", "0", "none", "not privileged"];
    !NO_CLAIM.iter().any(|no| text.eq_ignore_ascii_case(no))
}

fn write_privilege_log(documents: &[&Document<'_>], page: &mut Page<'_>) -> Result<(), Failure> {
    let mut claims = Vec::new();
    for document in documents {
        let privilege = document.tag(Role::Privilege)?;
        if let Some(privilege) = privilege.filter(|text| is_claim(text)) {
            claims.push((document.id, document.custodian()?, privilege));
        }
    }
    if claims.is_empty() {
        return Ok(());
    }
    page.heading(1, "Privilege log")?;
    let head = ["Document", "Custodian", "Privilege"];
    page.table_of(head, &claims, |&(id, custodian, privilege)| {
        [
            Value::code(id.trim()),
            Value::text(custodian),
            Value::text(privilege),
        ]
    })
}

fn write_batch(batch: &Batch<'_>, page: &mut Page<'_>) -> Result<(), Failure> {
    page.heading(
        1,
        &match batch.name {
            "" => "Batch".to_owned(),
            name => concat(&["Batch ", name]),
        },
    )?;
    let mut parents: Kept<HashMap<&str, Vec<&Relationship<'_>>>> =
        Kept::new(HashMap::with_capacity(batch.relationships.len()));
    for relationship in &batch.relationships {
        check_texts(&[relationship.child])?;
        parents
            .entry(relationship.child)
            .or_default()
            .push(relationship);
    }
    for document in &batch.documents {
        page.heading(
            2,
            if document.id.is_empty() {
                "(no identifier)"
            } else {
                document.id
            },
        )?;
        let facts = [
            ("Type", Cell::text(document.kind)),
            ("Media type", Cell::text(document.mime)),
            ("Custodian", Cell::text(document.custodian()?)),
        ];
        let locations = document.locations.iter();
        let locations = locations.map(|location| ("Location", Cell::text(location.uri)));
        let parents = parents.get(document.id).into_iter().flatten();
        let parents = parents.map(|relationship| {
            let text = concat(&[relationship.parent, " (", relationship.kind, ")"]);
            ("Parent", Cell::text(&text))
        });
        let tags = document.tags.iter();
        let tags = tags.map(|(name, value)| (*name, Cell::text(value)));
        let facts = facts.into_iter().chain(locations).chain(parents);
        page.facts(facts.chain(tags))?;
        let head = ["File", "Type", "Bytes", "Algorithm", "Digest"];
        page.table_of(head, &document.files, |file| {
            const UNITS_PER_PATH_BYTE: usize = 55;
            let has_fuel = proceed((file.path.len() * UNITS_PER_PATH_BYTE) as u64);
            let path = match (file.path, file.name) {
                _ if !has_fuel => String::new(),
                ("", name) => copy(name),
                (path, name) => {
                    let mark = if path.contains('\\') { '\\' } else { '/' };
                    let folder = path.trim_end_matches(mark);
                    concat(&[folder, mark.encode_utf8(&mut [0; 4]), name])
                }
            };
            [
                Value::code(copy(path.trim())),
                Value::text(file.kind),
                Value::text(file.size),
                Value::text(file.algorithm().map_or("", |algorithm| algorithm.name())),
                Value::code(file.hash.trim()),
            ]
        })?;
    }
    if !batch.folders.is_empty() {
        page.heading(2, "Folders")?;
        page.table_of(["Folder", "Documents"], &batch.folders, |folder| {
            [
                Value::text(join(&folder.path, " / ")),
                Value::text(join(&folder.documents, ", ")),
            ]
        })?;
    }
    Ok(())
}
