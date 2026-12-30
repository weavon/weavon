//! Identities for the paragraphs, cells, slides and other objects of a package.
//!
//! An identity belongs to its part. Its node ID refers to the XML tree of the
//! extraction.

use crate::{
    Error, Fuel, Result, Session, charge_sort, join,
    opc::{Package, Relationships, Target, input_xml},
    utf8,
    xml_ns::{Element, Node, NodeId, XmlDoc},
};
use alloc::{string::String, vec::Vec};
use weavon_base::{
    BoundedVec,
    hash::{Digest32, Sha256},
};

mod alignment;
mod fingerprint;
mod notes;
pub use alignment::{align, align_renamed_part};
use fingerprint::fingerprint;

const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";

/// The digest and the size of an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentPin {
    /// The SHA-256 digest of all the bytes.
    pub digest_sha256: Digest32,
    /// The number of bytes.
    pub byte_size: u64,
}
impl DocumentPin {
    /// Returns the pin of `bytes`.
    pub fn from_bytes(bytes: &[u8], fuel: &mut Fuel) -> Result<Self> {
        if bytes.is_empty() {
            return Err(Error::Zip);
        }
        fuel.step(bytes.len())?;
        Ok(Self {
            digest_sha256: Sha256::digest(bytes),
            byte_size: bytes.len() as u64,
        })
    }
}

/// Where the ID of a [`StableId`] comes from.
///
/// Only native IDs mean the same object in two extractions. Use [`align`] to match the
/// others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// An ID that Office wrote, or a cell reference.
    Native,
    /// The place of the object in its parent.
    Derived,
    /// The ID of the matching object of the base.
    Aligned,
    /// A new ID, because the base has no such object.
    Inserted,
    /// More than one object of the base can match.
    Ambiguous,
}

/// The identity of an object. Two identities are equal when the kind, the ID and the
/// part are equal, also when the node is at another place.
#[derive(Debug)]
pub struct StableId<'a> {
    /// The kind of the object, for example `docx_paragraph`.
    pub kind: &'static str,
    /// The ID, which starts with the kind.
    pub id: String,
    /// The part that has the object.
    pub part_path: &'a str,
    /// The XML node, or `None` for a part.
    pub node: Option<NodeId>,
    /// Where the ID comes from.
    pub origin: Origin,
    /// A digest of the content without proofing marks and revision IDs.
    pub fingerprint: Option<Digest32>,
    parent: Option<NodeId>,
    /// Whether the object is a cell with a formula.
    pub formula: bool,
}
impl PartialEq for StableId<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.id == other.id
            && crate::zip::cmp(self.part_path, other.part_path).is_eq()
    }
}
impl Eq for StableId<'_> {}

/// An identity in the form that RFC 9 permits.
#[derive(Debug, PartialEq, Eq)]
pub struct ReportIdentity<'a> {
    /// One of the kinds of RFC 9.
    pub kind: &'static str,
    /// The ID, which starts with the original kind.
    pub id: &'a str,
    /// The part that has the object.
    pub part_path: &'a str,
}

impl StableId<'_> {
    /// Returns the identity for a report. RFC 9 has a closed list of kinds, so each
    /// other kind becomes `package_part`.
    pub fn rfc9(&self) -> ReportIdentity<'_> {
        let kind = match self.kind {
            "docx_paragraph" | "docx_run" | "docx_table" | "docx_style" | "docx_footnote"
            | "docx_drawing" | "xlsx_sheet" | "xlsx_row" | "xlsx_column" | "xlsx_cell"
            | "xlsx_defined_name" | "xlsx_table" | "xlsx_chart" => self.kind,
            _ => "package_part",
        };
        ReportIdentity {
            kind,
            id: &self.id,
            part_path: self.part_path,
        }
    }
}

#[derive(PartialEq, Eq)]
enum Family {
    Word,
    Sheet,
    Slides,
    Other,
}
fn family(e: &Element<'_>) -> Family {
    match e.expanded.namespace.as_ref() {
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        | "http://purl.oclc.org/ooxml/wordprocessingml/main" => Family::Word,
        "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
        | "http://purl.oclc.org/ooxml/spreadsheetml/main" => Family::Sheet,
        "http://schemas.openxmlformats.org/presentationml/2006/main"
        | "http://purl.oclc.org/ooxml/presentationml/main" => Family::Slides,
        _ => Family::Other,
    }
}
fn hex<'a>(bytes: &[u8], buf: &'a mut [u8; 64]) -> Result<&'a str> {
    let digits = b"0123456789abcdef";
    for (b, pair) in bytes.iter().zip(buf.as_chunks_mut::<2>().0) {
        pair[0] = digits[(b >> 4) as usize];
        pair[1] = digits[(b & 15) as usize];
    }
    utf8(&buf[..2 * bytes.len()])
}
fn token(kind: &str, keys: &[&str], fuel: &mut Fuel) -> Result<String> {
    let mut n = kind.len();
    let mut readable = true;
    for key in keys {
        fuel.step(key.len())?;
        n = n.saturating_add(1 + key.len());
        readable &= !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
    }
    if readable && n <= 100 {
        let mut out = String::new();
        fuel.reserve(n)?;
        out.try_reserve_exact(n)
            .map_err(|_| crate::BudgetError::BytesExhausted)?;
        out.push_str(kind);
        for k in keys {
            out.push(':');
            out.push_str(k);
        }
        return Ok(out);
    }
    let mut hash = Sha256::new();
    for key in keys {
        hash.update(&(key.len() as u64).to_be_bytes());
        hash.update(key.as_bytes());
    }
    digest_id(kind, hash.finalize(), fuel)
}
fn digest_id(kind: &str, digest: Digest32, fuel: &mut Fuel) -> Result<String> {
    join(
        &[kind, ":sha256:", hex(digest.as_bytes(), &mut [0; 64])?],
        fuel,
    )
}
fn relationship<'a>(e: &'a Element<'_>) -> Option<&'a str> {
    e.attr(REL, "id").or_else(|| e.attr(STRICT_REL, "id"))
}
fn para_id(e: &Element<'_>) -> Option<u32> {
    e.attr(W14, "paraId")
        .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .filter(|n| *n != 0)
}
fn word(e: &Element<'_>, fuel: &mut Fuel) -> Result<Candidate> {
    let ns = &e.expanded.namespace;
    let (kind, key) = match e.expanded.local {
        "p" | "tr" => {
            let kind = if e.expanded.local == "p" {
                "docx_paragraph"
            } else {
                "docx_row"
            };
            let value = para_id(e);
            let key = match value {
                Some(n) => Some(token(kind, &[hex(&n.to_be_bytes(), &mut [0; 64])?], fuel)?),
                None => None,
            };
            return Ok(Some((kind, key)));
        }
        "r" => ("docx_run", None),
        "tbl" => ("docx_table", None),
        "tc" => ("docx_cell", None),
        "comment" => ("docx_comment", None),
        "footnote" => ("docx_footnote", None),
        "endnote" => ("docx_endnote", None),
        "bookmarkStart" => (
            "docx_bookmark",
            e.attr(ns, "name").or_else(|| e.attr(ns, "id")),
        ),
        "hdr" => ("docx_header", Some("root")),
        "ftr" => ("docx_footer", Some("root")),
        "style" => ("docx_style", e.attr(ns, "styleId")),
        "drawing" => ("docx_drawing", None),
        _ => return Ok(None),
    };
    single(kind, key, fuel)
}

type Candidate = Option<(&'static str, Option<String>)>;

fn single(kind: &'static str, value: Option<&str>, fuel: &mut Fuel) -> Result<Candidate> {
    Ok(Some((
        kind,
        value
            .filter(|s| !s.is_empty())
            .map(|v| token(kind, &[v], fuel))
            .transpose()?,
    )))
}

fn sheet(
    doc: &XmlDoc<'_>,
    n: &Node<'_>,
    e: &Element<'_>,
    links: Option<&Relationships>,
    fuel: &mut Fuel,
) -> Result<Candidate> {
    let attr = |key| e.attr("", key);
    let mut key = |kind: &'static str, values: &[&str]| -> Result<Candidate> {
        Ok(Some((kind, Some(token(kind, values, fuel)?))))
    };
    match e.expanded.local {
        "sheet" => single("xlsx_sheet", attr("sheetId"), fuel),
        "row" | "c" | "col" => {
            let mut parent = n.parent;
            let path: &[&str] = match e.expanded.local {
                "row" => &["sheetData", "worksheet"],
                "c" => &["row", "sheetData", "worksheet"],
                _ => &["cols", "worksheet"],
            };
            for &name in path {
                let Some(node) = parent.and_then(|id| doc.node(id)) else {
                    return Ok(None);
                };
                if !node
                    .element()
                    .is_some_and(|x| x.is(&e.expanded.namespace, name))
                {
                    return Ok(None);
                }
                parent = node.parent;
            }
            if parent.is_some() {
                return Ok(None);
            }
            match e.expanded.local {
                "row" => single("xlsx_row", attr("r"), fuel),
                "c" => single("xlsx_cell", attr("r"), fuel),
                _ => key(
                    "xlsx_column",
                    &[
                        attr("min").unwrap_or_default(),
                        attr("max").unwrap_or_default(),
                    ],
                ),
            }
        }
        "definedName" => key(
            "xlsx_defined_name",
            &[
                attr("localSheetId").unwrap_or("global"),
                attr("name").unwrap_or_default(),
            ],
        ),
        "tablePart" => {
            let target =
                relationship(e)
                    .and_then(|id| links?.get(id))
                    .and_then(|r| match &r.resolved {
                        Target::Internal(name) => Some(name.as_str()),
                        _ => None,
                    });
            single("xlsx_table", target, fuel)
        }
        "table" => single("xlsx_table", attr("id"), fuel),
        "si" => Ok(Some(("xlsx_shared_string", None))),
        _ => Ok(None),
    }
}

fn slide(
    doc: &XmlDoc<'_>,
    n: &Node<'_>,
    e: &Element<'_>,
    groups: &mut BoundedVec<(usize, String)>,
    fuel: &mut Fuel,
) -> Result<Candidate> {
    let kind = match e.expanded.local {
        "sldId" => "pptx_slide",
        "sldLayoutId" | "sldLayout" => "pptx_slide_layout",
        "sldMasterId" | "sldMaster" => "pptx_slide_master",
        "cNvPr" => {
            let Some(id) = e.attr("", "id") else {
                return Ok(Some(("pptx_shape", None)));
            };
            let parent = n.parent.and_then(|id| doc.node(id));
            let container = parent.and_then(|n| n.parent).and_then(|id| doc.node(id));
            let path = match groups.last() {
                Some((_, prefix)) => join(&[prefix, "/", id], fuel)?,
                None => join(&[id], fuel)?,
            };
            let identity =
                if path.len() <= 88 && path.bytes().all(|x| x.is_ascii_digit() || x == b'/') {
                    join(&["pptx_shape:", &path], fuel)?
                } else {
                    token("pptx_shape", &[&path], fuel)?
                };
            if let Some(g) = container.filter(|g| {
                g.element()
                    .is_some_and(|x| family(x) == Family::Slides && x.expanded.local == "grpSp")
            }) {
                groups.push((g.span.end, path), fuel)?;
            }
            return Ok(Some(("pptx_shape", Some(identity))));
        }
        _ => return Ok(None),
    };
    let key = e
        .attr("", "id")
        .or_else(|| relationship(e))
        .unwrap_or("root");
    Ok(Some((kind, Some(token(kind, &[key], fuel)?))))
}

fn assign_keys(ids: &mut [StableId<'_>], fuel: &mut Fuel) -> Result<()> {
    let mut order = BoundedVec::new();
    for i in 0..ids.len() {
        order.push(i, fuel)?;
    }
    charge_sort(ids.len(), ids.len().saturating_mul(128), fuel)?;
    weavon_base::sort::sort_usize_by(&mut order, &|a, b| ids[a].id.cmp(&ids[b].id));
    for pair in order.windows(2) {
        if ids[pair[0]].id == ids[pair[1]].id {
            ids[pair[0]].origin = Origin::Derived;
            ids[pair[1]].origin = Origin::Derived;
        }
    }
    weavon_base::sort::sort_usize_by(&mut order, &|a, b| {
        (ids[a].parent, ids[a].kind, a).cmp(&(ids[b].parent, ids[b].kind, b))
    });
    let mut rest = &order[..];
    while let Some(&head) = rest.first() {
        let key = (ids[head].parent, ids[head].kind);
        let count = rest.partition_point(|&i| (ids[i].parent, ids[i].kind) == key);
        let (group, next) = rest.split_at(count);
        rest = next;
        let parent = ids[group[0]]
            .parent
            .map(|node| {
                ids.binary_search_by_key(&Some(node), |id| id.node)
                    .map_err(|_| Error::InvalidEdit)
            })
            .transpose()?;
        let mut previous = None;
        let mut ordinal = 0u64;
        for &i in group {
            if ids[i].origin == Origin::Native {
                previous = Some(i);
                ordinal = 0;
                continue;
            }
            ordinal += 1;
            let mut hash = Sha256::new();
            for anchor in [parent, previous] {
                if let Some(j) = anchor {
                    hash.update(ids[j].id.as_bytes());
                }
                hash.update(&[0]);
            }
            hash.update(&ordinal.to_be_bytes());
            let digest = hash.finalize();
            ids[i].id = join(
                &[ids[i].kind, ":at:", hex(digest.as_bytes(), &mut [0; 64])?],
                fuel,
            )?;
        }
    }
    Ok(())
}

/// Returns the identity of each object of a part with no package. It cannot follow a
/// relationship.
pub fn extract<'p>(
    part_path: &'p str,
    doc: &XmlDoc<'_>,
    fuel: &mut Fuel,
) -> Result<Vec<StableId<'p>>> {
    extract_with_links(part_path, doc, None, &[], fuel)
}

/// `references` has the number of each note and the paragraph that refers to it.
fn extract_with_links<'p>(
    part_path: &'p str,
    doc: &XmlDoc<'_>,
    links: Option<&Relationships>,
    references: &[(String, String)],
    fuel: &mut Fuel,
) -> Result<Vec<StableId<'p>>> {
    crate::opc::check_part(part_path)?;
    fuel.step(doc.source().len())?;
    let mut ids = BoundedVec::new();
    let mut groups = BoundedVec::new();
    let mut ancestors = BoundedVec::<(usize, NodeId)>::new();
    for n in doc.nodes() {
        let Some(e) = n.element() else {
            continue;
        };
        while groups.last().is_some_and(|(end, _)| *end <= n.span.start) {
            groups.pop();
        }
        let candidate = match family(e) {
            Family::Word => word(e, fuel)?,
            Family::Sheet => sheet(doc, n, e, links, fuel)?,
            Family::Slides => slide(doc, n, e, &mut groups, fuel)?,
            Family::Other
                if matches!(
                    e.expanded.namespace.as_ref(),
                    "http://schemas.openxmlformats.org/drawingml/2006/chart"
                        | "http://purl.oclc.org/ooxml/drawingml/chart"
                ) && matches!(e.expanded.local, "chartSpace" | "chart")
                    && n.id == doc.root()
                    && part_path.starts_with("xl/") =>
            {
                single("xlsx_chart", Some("root"), fuel)?
            }
            Family::Other => None,
        };
        let Some((kind, mut key)) = candidate else {
            continue;
        };
        if matches!(kind, "docx_footnote" | "docx_endnote" | "docx_comment")
            && let Some(number) = e.attr(&e.expanded.namespace, "id")
            && let Ok(i) = references.binary_search_by(|(id, _)| id.as_str().cmp(number))
            && references.get(i + 1).is_none_or(|r| r.0 != number)
            && (i == 0 || references[i - 1].0 != number)
        {
            key = Some(token(kind, &["reference", &references[i].1], fuel)?);
        }
        if kind == "docx_drawing" {
            fuel.step(n.span.len())?;
            let doc_pr = doc
                .subtree(n.id)
                .iter()
                .filter_map(Node::element)
                .find(|el| {
                    el.expanded.local == "docPr"
                        && matches!(
                            el.expanded.namespace.as_ref(),
                            "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                                | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"
                        )
                });
            if let Some(id) = doc_pr
                .and_then(|pr| pr.attr("", "id"))
                .filter(|s| !s.is_empty() && *s != "0")
            {
                key = Some(token(kind, &[id], fuel)?);
            }
        }
        let formula = kind == "xlsx_cell"
            && doc.children(n.id).any(|c| {
                c.element()
                    .is_some_and(|e| family(e) == Family::Sheet && e.expanded.local == "f")
            });
        while ancestors
            .last()
            .is_some_and(|(end, _)| *end <= n.span.start)
        {
            ancestors.pop();
        }
        let parent = ancestors.last().map(|x| x.1);
        ancestors.push((n.span.end, n.id), fuel)?;
        let origin = if key.is_some() {
            Origin::Native
        } else {
            Origin::Derived
        };
        let fingerprint = if key.is_none() || family(e) == Family::Word {
            Some(fingerprint(doc, n, links, fuel)?)
        } else {
            None
        };
        ids.push(
            StableId {
                kind,
                id: key.unwrap_or_default(),
                origin,
                fingerprint,
                part_path,
                node: Some(n.id),
                parent,
                formula,
            },
            fuel,
        )?;
    }
    assign_keys(&mut ids, fuel)?;
    Ok(ids.into_vec())
}

impl Package<'_> {
    /// Returns the pin of the bytes that [`Package::write_to`] writes, and keeps no copy
    /// of them.
    pub fn pin(&self, s: &mut Session<'_>) -> Result<DocumentPin> {
        let mut hash = Sha256::new();
        let mut byte_size = 0;
        self.write(s, &mut |chunk, fuel| {
            fuel.step(chunk.len())?;
            hash.update(chunk);
            byte_size += chunk.len() as u64;
            Ok(())
        })?;
        Ok(DocumentPin {
            digest_sha256: hash.finalize(),
            byte_size,
        })
    }

    /// Returns the identity of each object of a part, and last the identity of the part.
    pub fn part_identities(&self, name: &str, s: &mut Session<'_>) -> Result<Vec<StableId<'_>>> {
        let part = self.part(name).ok_or(Error::Dangling)?;
        let mut ids = Vec::new();
        if crate::opc::is_xml(part.name(), part.content_type)
            && !part.content_type.eq_ignore_ascii_case(crate::opc::REL_TYPE)
        {
            let bytes = part.read(s)?;
            if let Some(text) = input_xml(part.name(), bytes.xml_text(&mut s.fuel))?
                && let Some(doc) =
                    input_xml(part.name(), XmlDoc::parse(text.as_bytes(), &mut s.fuel))?
            {
                let references = notes::references(self, part.name(), &doc, s)?;
                let links = self.relationships(Some(part.name()));
                ids = extract_with_links(part.name(), &doc, links, &references, &mut s.fuel)?;
            }
        }
        weavon_base::reserve_bounded(&mut ids, 1, &mut s.fuel)?;
        ids.push(StableId {
            kind: "package_part",
            id: token("package_part", &[part.name()], &mut s.fuel)?,
            part_path: part.name(),
            node: None,
            origin: Origin::Native,
            parent: None,
            formula: false,
            fingerprint: None,
        });
        Ok(ids)
    }

    /// Returns the identities of each part in the order of the part names.
    pub fn identities(&self, s: &mut Session<'_>) -> Result<Vec<StableId<'_>>> {
        let mut out = BoundedVec::new();
        for part in self.parts() {
            for id in self.part_identities(part.name(), s)? {
                out.push(id, &mut s.fuel)?;
            }
        }
        Ok(out.into_vec())
    }
}
