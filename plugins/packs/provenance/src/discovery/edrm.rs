//! EDRM XML load files, versions 1 and 2. The root element `Root` has batches
//! of documents. A document has files, tags, and locations with a custodian.
//! Relationships and folders name the documents by their identifiers.

use std::collections::{BTreeMap, HashMap, HashSet};

use weavon_archive::xml::XmlElement;
use weavon_plugin_kit::doc::{text_cell, words};
use weavon_plugin_sdk::{Failure, Output};

use super::concordance::{Role, id_cell};
use crate::digest::Digest;
use crate::finding::Findings;
use crate::page::{Cell, Page};
use crate::xml::{Writer, child_text, descendants};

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

fn document(element: &XmlElement) -> Document<'_> {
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
    Document {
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
    }
}

fn folders<'e>(element: &'e XmlElement, path: &[&'e str], found: &mut Vec<Folder<'e>>) {
    for folder in element.children_local("Folder") {
        let mut path = path.to_vec();
        path.push(attr_ignoring_case(folder, &["FolderName", "Name"]));
        found.push(Folder {
            path: path.clone(),
            documents: folder
                .children_local("Document")
                .map(|document| attr_ignoring_case(document, &["DocID"]))
                .collect(),
        });
        folders(folder, &path, found);
    }
}

fn batch(element: &XmlElement) -> Batch<'_> {
    let mut found = Vec::new();
    for list in element.children_local("Folders") {
        folders(list, &[], &mut found);
    }
    Batch {
        name: attr_ignoring_case(element, &["Name"]),
        documents: element
            .children_local("Documents")
            .flat_map(|list| list.children_local("Document"))
            .map(document)
            .collect(),
        relationships: element
            .children_local("Relationships")
            .flat_map(|list| list.children_local("Relationship"))
            .map(|relationship| Relationship {
                kind: attr_ignoring_case(relationship, &["Type"]),
                parent: attr_ignoring_case(relationship, &["ParentDocID"]),
                child: attr_ignoring_case(relationship, &["ChildDocID"]),
            })
            .collect(),
        folders: found,
    }
}

impl<'e> Package<'e> {
    /// Reads the root element of a load file.
    pub fn parse(root: &'e XmlElement) -> Package<'e> {
        Package {
            description: attr_ignoring_case(root, &["Description"]),
            interchange: attr_ignoring_case(root, &["DataInterchangeType"]),
            version: (
                attr_ignoring_case(root, &["MajorVersion"]),
                attr_ignoring_case(root, &["MinorVersion"]),
            ),
            batches: root.children_local("Batch").map(batch).collect(),
        }
    }

    /// Checks the identifiers of the documents, the references to them, and
    /// the digests and the sizes of the files.
    pub fn check(&self) -> Findings {
        let mut findings = Findings::default();
        let mut ids = HashSet::new();
        for document in self.batches.iter().flat_map(|batch| &batch.documents) {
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
                if file.hash.is_empty() {
                    findings.warning(item, "The file has no digest.");
                } else if file.algorithm().is_none() {
                    findings.error(item, "The digest of the file is not valid.");
                }
                if !file.size.is_empty() && file.size.parse::<u64>().is_err() {
                    findings.error(item, "The size of the file is not a number.");
                }
            }
        }
        for batch in &self.batches {
            for relationship in &batch.relationships {
                for id in [relationship.parent, relationship.child] {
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
                    if !ids.contains(id) {
                        findings.error(*id, "A folder names a document that is not in the file.");
                    }
                }
            }
        }
        findings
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

    fn tag(&self, role: Role) -> Option<&str> {
        let mut tags = self.tags.iter();
        tags.find(|(name, value)| !value.is_empty() && Role::of(name) == Some(role))
            .map(|(_, value)| *value)
    }

    fn custodian(&self) -> &str {
        let mut names = self.locations.iter().map(|location| location.custodian);
        names
            .find(|name| !name.is_empty())
            .or_else(|| self.tag(Role::Custodian))
            .unwrap_or_default()
    }
}

/// Tells whether `head`, the start of an XML document, is an EDRM load file.
/// Other XML formats also use the root element `Root`.
pub(crate) fn is_load_file(head: &[u8]) -> bool {
    [&b"DataInterchangeType"[..], b"<Batch"]
        .iter()
        .any(|mark| head.windows(mark.len()).any(|window| window == *mark))
}

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let package = Package::parse(root);
    let documents: Vec<_> = package.batches.iter().flat_map(|b| &b.documents).collect();
    let title = match package.description {
        "" => "EDRM load file",
        description => description,
    };
    let (major, minor) = package.version;
    let version = [major, minor].map(str::to_owned).join(".");
    let mut page = Page::start(output, title)?;
    page.facts([
        (
            "Format",
            words(&format!("EDRM XML {}", version.trim_matches('.'))),
        ),
        ("Interchange", words(package.interchange)),
        ("Documents", words(&documents.len().to_string())),
    ])?;
    page.findings(&package.check())?;
    let mut custodians: BTreeMap<&str, usize> = BTreeMap::new();
    for document in &documents {
        *custodians.entry(document.custodian()).or_default() += 1;
    }
    custodians.remove("");
    if !custodians.is_empty() {
        page.heading(1, "Custodians")?;
        let rows = custodians
            .iter()
            .map(|(name, number)| vec![text_cell(name), text_cell(&number.to_string())]);
        page.table(&["Custodian", "Documents"], rows.collect())?;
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
    let rows: Vec<Vec<Cell>> = documents
        .iter()
        .filter_map(|document| {
            let privilege = document
                .tag(Role::Privilege)
                .filter(|text| is_claim(text))?;
            Some(vec![
                id_cell(document.id),
                text_cell(document.custodian()),
                text_cell(privilege),
            ])
        })
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    page.heading(1, "Privilege log")?;
    page.table(&["Document", "Custodian", "Privilege"], rows)
}

fn write_batch(batch: &Batch<'_>, page: &mut Page<'_>) -> Result<(), Failure> {
    page.heading(
        1,
        &match batch.name {
            "" => "Batch".to_owned(),
            name => format!("Batch {name}"),
        },
    )?;
    let mut parents: HashMap<&str, Vec<&Relationship<'_>>> = HashMap::new();
    for relationship in &batch.relationships {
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
        let mut facts = vec![
            ("Type", words(document.kind)),
            ("Media type", words(document.mime)),
            ("Custodian", words(document.custodian())),
        ];
        for location in &document.locations {
            facts.push(("Location", words(location.uri)));
        }
        for relationship in parents.get(document.id).into_iter().flatten() {
            let text = format!("{} ({})", relationship.parent, relationship.kind);
            facts.push(("Parent", words(&text)));
        }
        facts.extend(
            document
                .tags
                .iter()
                .map(|(name, value)| (*name, words(value))),
        );
        page.facts(facts)?;
        let rows = document.files.iter().map(|file| {
            let path = match (file.path, file.name) {
                ("", name) => name.to_owned(),
                (path, name) => {
                    let mark = if path.contains('\\') { '\\' } else { '/' };
                    format!("{}{mark}{name}", path.trim_end_matches(mark))
                }
            };
            vec![
                id_cell(&path),
                text_cell(file.kind),
                text_cell(file.size),
                text_cell(file.algorithm().map_or("", |algorithm| algorithm.name())),
                id_cell(file.hash),
            ]
        });
        page.table(
            &["File", "Type", "Bytes", "Algorithm", "Digest"],
            rows.collect(),
        )?;
    }
    if !batch.folders.is_empty() {
        page.heading(2, "Folders")?;
        let rows = batch.folders.iter().map(|folder| {
            vec![
                text_cell(&folder.path.join(" / ")),
                text_cell(&folder.documents.join(", ")),
            ]
        });
        page.table(&["Folder", "Documents"], rows.collect())?;
    }
    Ok(())
}
