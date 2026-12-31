use std::num::NonZeroU32;
use std::ops::Range;

use weavon_archive::opc::{Relationship, parse_relationships, rels_part_for, resolve_target};
use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::SortCold as _;
use weavon_core::locator::{BlockNo, Loc, Locator, LocatorError, Part, PlainPath};
use weavon_core::revision::{AnalysisId, Revision, Sha256Digest};

use super::SEGMENTATION_VERSION;
use super::error::{DocxEditError, EditResult};
use super::output::concat_parts;
use super::runs::{Runs, groups};
use super::scan::{MAX_ANNOTATION_ID, PartTree, ScanError, scan_part};

const FALLBACK_MAIN_PART: &str = "word/document.xml";
const PACKAGE_RELATIONSHIPS: &str = "_rels/.rels";

/// The largest `w14:paraId`. The `paraId` attribute of MS-DOCX requires a
/// value above 0 and below `0x80000000`.
const MAX_PARA_ID: u32 = 0x7FFF_FFFF;

/// One `w:p` paragraph of a text part.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocxParagraph {
    /// The path of the part in the package, for example `word/document.xml`.
    pub part_path: String,
    /// The position of the paragraph in its part, counted from 1. A
    /// paragraph in a table or a text box counts.
    pub block_number: NonZeroU32,
    /// The bytes of the `w:p` element in the part.
    pub xml_range: Range<usize>,
    /// The `w14:paraId` of the paragraph, when it has 8 hexadecimal digits.
    pub para_id: Option<u32>,
    /// The text of the runs of the paragraph, as
    /// [`extract_run_text`](weavon_archive::ooxml::extract_run_text) gives
    /// it for [`Dialect::Word`](weavon_archive::ooxml::Dialect::Word). The
    /// text of a `w:p` in the paragraph, for example in a text box, is not
    /// part of it. A `\n` separates the text before and after such a `w:p`.
    pub text: String,
    /// The SHA-256 of the UTF-8 bytes of [`DocxParagraph::text`].
    pub text_sha256: Sha256Digest,
    /// The locator of the paragraph. A paragraph of the main document part
    /// is `SOURCE#bN`, and a paragraph of another part is `SOURCE/PART#bN`.
    pub locator: Locator,
}

/// The paragraphs of the text parts of a DOCX package.
///
/// The text parts are the main document part, then each header, footer,
/// footnotes, endnotes, and comments part that a relationship of the main
/// document part names. The `officeDocument` relationship of `_rels/.rels`
/// names the main document part. A package with no `_rels/.rels` has the
/// main document part `word/document.xml`. Headers and footers come in the
/// order of the number at the end of their names.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocxIndex {
    /// The revision of the package.
    pub revision: Revision,
    /// The paragraphs of each text part, in part order and then in document
    /// order.
    pub paragraphs: Vec<DocxParagraph>,
    para_ids: Vec<(u32, usize)>,
}

/// The paragraphs that have one `w14:paraId`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParaIdMatch<'a> {
    /// No paragraph has the `w14:paraId`.
    Missing,
    /// One paragraph has the `w14:paraId`.
    Unique(&'a DocxParagraph),
    /// Two or more paragraphs have the `w14:paraId`, in index order.
    Duplicate(Vec<&'a DocxParagraph>),
}

impl DocxIndex {
    fn new(revision: Revision) -> Self {
        DocxIndex {
            revision,
            paragraphs: Vec::new(),
            para_ids: Vec::new(),
        }
    }

    fn push_part(&mut self, paragraphs: Vec<DocxParagraph>) -> Range<usize> {
        let start = self.paragraphs.len();
        let before = self.para_ids.len();
        for (at, paragraph) in paragraphs.iter().enumerate() {
            if let Some(para_id) = paragraph.para_id {
                self.para_ids.push((para_id, start + at));
            }
        }
        if self.para_ids.len() > before {
            self.para_ids.sort_cold();
        }
        self.paragraphs.extend(paragraphs);
        start..self.paragraphs.len()
    }

    /// Returns each paragraph with the `w14:paraId` `para_id`.
    pub fn para_id(&self, para_id: u32) -> ParaIdMatch<'_> {
        let first = self.para_ids.partition_point(|&(id, _)| id < para_id);
        let mut found = Vec::new();
        for &(id, at) in self.para_ids.get(first..).unwrap_or_default() {
            if id != para_id {
                break;
            }
            if let Some(paragraph) = self.paragraphs.get(at) {
                found.push(paragraph);
            }
        }
        match found.as_slice() {
            [] => ParaIdMatch::Missing,
            [paragraph] => ParaIdMatch::Unique(paragraph),
            _ => ParaIdMatch::Duplicate(found),
        }
    }

    pub(super) fn fresh_para_ids(&self) -> FreshParaIds {
        let mut used: Vec<u32> = self.para_ids.iter().map(|&(id, _)| id).collect();
        used.dedup();
        FreshParaIds { used, next: 1 }
    }

    /// Returns each `w14:paraId` that two or more paragraphs have, in
    /// ascending order.
    pub fn duplicate_para_ids(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for pair in self.para_ids.windows(2) {
            if pair[0].0 == pair[1].0 && out.last() != Some(&pair[0].0) {
                out.push(pair[0].0);
            }
        }
        out
    }
}

pub(super) struct FreshParaIds {
    used: Vec<u32>,
    next: u32,
}

impl FreshParaIds {
    pub(super) fn take(&mut self, part: &str) -> EditResult<u32> {
        while self.next <= MAX_PARA_ID {
            let id = self.next;
            self.next += 1;
            if self.used.binary_search(&id).is_err() {
                return Ok(id);
            }
        }
        Err(DocxEditError::verify_cold(
            Some(part),
            crate::cold::VER_NO_FREE_PARA_ID,
        ))
    }
}

pub(super) struct FreshIds {
    used: Vec<u32>,
    start: u32,
    next: u32,
    wrapped: bool,
}

impl FreshIds {
    pub(super) fn take(&mut self) -> EditResult<u32> {
        loop {
            let limit = if self.wrapped {
                self.start
            } else {
                MAX_ANNOTATION_ID.saturating_add(1)
            };
            while self.next < limit {
                let id = self.next;
                self.next += 1;
                if !self.wrapped || self.used.binary_search(&id).is_err() {
                    return Ok(id);
                }
            }
            if self.wrapped {
                return Err(DocxEditError::verify_cold(
                    None,
                    crate::cold::VER_NO_FREE_ID,
                ));
            }
            self.wrapped = true;
            self.next = 0;
        }
    }
}

/// Lists the paragraphs of the text parts of the DOCX package `bytes`.
/// `source_id` names the package in the revision and in each locator, for
/// example its path.
///
/// # Errors
///
/// The package is not a ZIP archive within `limits`, it has no main
/// document part, a text part or a relationship part is not well-formed
/// XML, or `source_id` cannot be the path of a locator.
pub fn index_docx(
    bytes: &[u8],
    source_id: &str,
    limits: ArchiveLimits,
) -> Result<DocxIndex, DocxEditError> {
    Package::open(bytes, source_id, limits)
        .map(|package| package.index)
        .map_err(|err| *err)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PartKind {
    Document,
    Header,
    Footer,
    Footnotes,
    Endnotes,
    Comments,
    Other,
    Binary,
}

impl PartKind {
    /// Returns the kind of the target of a relationship with the type
    /// `kind`, in the Transitional or the Strict URI.
    fn of_relationship(kind: &str) -> Option<Self> {
        let (_, name) = kind.rsplit_once('/')?;
        match name {
            "header" => Some(PartKind::Header),
            "footer" => Some(PartKind::Footer),
            "footnotes" => Some(PartKind::Footnotes),
            "endnotes" => Some(PartKind::Endnotes),
            "comments" => Some(PartKind::Comments),
            _ => None,
        }
    }
}

pub(super) struct PackagePart {
    pub(super) kind: PartKind,
    pub(super) path: String,
    pub(super) bytes: Vec<u8>,
    pub(super) tree: PartTree,
    pub(super) index_range: Range<usize>,
}

pub(super) struct Package<'a> {
    pub(super) source: &'a [u8],
    pub(super) source_loc: Loc,
    pub(super) index: DocxIndex,
    pub(super) parts: Vec<PackagePart>,
    archive: Archive<'a>,
    limits: ArchiveLimits,
}

impl<'a> Package<'a> {
    pub(super) fn open(
        bytes: &'a [u8],
        source_id: &str,
        limits: ArchiveLimits,
    ) -> EditResult<Self> {
        let first =
            block_locator(source_id, None, NonZeroU32::MIN).map_err(DocxEditError::source_id)?;
        let source_loc = PlainPath::new(source_id).map_or(Loc::Locator(first), Loc::Path);
        let archive = Archive::open(bytes, limits)?;
        let revision = Revision::new(
            source_id,
            Sha256Digest::of(bytes),
            AnalysisId::new(SEGMENTATION_VERSION),
        );
        let mut package = Package {
            source: bytes,
            source_loc,
            index: DocxIndex::new(revision),
            parts: Vec::new(),
            archive,
            limits,
        };
        for (kind, name) in package.text_parts()? {
            package.read_part(kind, name)?;
        }
        Ok(package)
    }

    fn text_parts(&mut self) -> EditResult<Vec<(PartKind, String)>> {
        let main = match self.relationships(PACKAGE_RELATIONSHIPS)? {
            None => FALLBACK_MAIN_PART.to_owned(),
            Some(relationships) => relationships
                .iter()
                .find(|relationship| {
                    !relationship.external && relationship.kind.ends_with("/officeDocument")
                })
                .and_then(|relationship| resolve_target("", &relationship.target))
                .ok_or_else(|| {
                    DocxEditError::malformed(
                        PACKAGE_RELATIONSHIPS,
                        0,
                        crate::cold::get(crate::cold::VER_NO_OFFICE_REL),
                    )
                })?,
        };
        let relationships = self
            .relationships(&rels_part_for(&main))?
            .unwrap_or_default();
        if !self.archive.contains(&main) {
            return Err(DocxEditError::missing_part(&main));
        }
        let mut stories: Vec<_> = relationships
            .into_iter()
            .filter(|relationship| !relationship.external)
            .filter_map(|relationship| {
                let kind = PartKind::of_relationship(&relationship.kind)?;
                let path = resolve_target(&main, &relationship.target)?;
                let number = part_number(&path);
                self.archive
                    .contains(&path)
                    .then_some((kind, number.is_none(), number, path))
            })
            .collect();
        stories.sort_cold();
        let mut parts = vec![(PartKind::Document, main)];
        for (kind, _, _, path) in stories {
            if !parts.iter().any(|(_, seen)| seen == &path) {
                parts.push((kind, path));
            }
        }
        Ok(parts)
    }

    pub(super) fn relationships(&mut self, path: &str) -> EditResult<Option<Vec<Relationship>>> {
        let Some(bytes) = self.archive.read(path)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|error| {
            DocxEditError::malformed(path, error.valid_up_to(), "the bytes are not UTF-8")
        })?;
        let document = parse(text, &xml_limits(self.limits), XmlOptions::default())
            .map_err(|error| DocxEditError::malformed(path, 0, &error.to_string()))?;
        Ok(Some(parse_relationships(&document)))
    }

    pub(super) fn load_part(&mut self, path: &str) -> EditResult<usize> {
        match self.parts.iter().position(|part| part.path == path) {
            Some(position) => Ok(position),
            None => self.read_part(PartKind::Other, path.to_owned()),
        }
    }

    pub(super) fn main_part(&self) -> EditResult<&PackagePart> {
        self.parts
            .first()
            .filter(|part| part.kind == PartKind::Document)
            .ok_or_else(|| DocxEditError::verify_cold(None, crate::cold::VER_NO_MAIN_PART))
    }

    pub(super) fn fresh_ids(&self) -> FreshIds {
        let mut used: Vec<u32> = self
            .parts
            .iter()
            .flat_map(|part| part.tree.annotation_ids.iter().copied())
            .collect();
        used.sort_cold();
        used.dedup();
        let start = used.last().map_or(0, |last| last.saturating_add(1));
        FreshIds {
            start,
            next: start,
            used,
            wrapped: false,
        }
    }

    pub(super) fn read_entry(&mut self, path: &str) -> EditResult<Option<Vec<u8>>> {
        Ok(self.archive.read(path)?)
    }

    pub(super) fn has_entry(&self, path: &str) -> bool {
        self.archive.contains(path)
    }

    pub(super) fn entry_names(&self) -> Vec<String> {
        self.archive
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn load_unlinked_text_parts(&mut self) -> EditResult<()> {
        let names = self.entry_names();
        for name in names {
            let lower = name.to_ascii_lowercase();
            let kind = if lower.ends_with(".xml") && lower.starts_with("word/header") {
                Some(PartKind::Header)
            } else if lower.ends_with(".xml") && lower.starts_with("word/footer") {
                Some(PartKind::Footer)
            } else if lower == "word/footnotes.xml" {
                Some(PartKind::Footnotes)
            } else if lower == "word/endnotes.xml" {
                Some(PartKind::Endnotes)
            } else if lower == "word/comments.xml" {
                Some(PartKind::Comments)
            } else {
                None
            };
            if let Some(kind) = kind
                && !self
                    .parts
                    .iter()
                    .any(|part| part.path.eq_ignore_ascii_case(&name))
            {
                self.read_part(kind, name)?;
            }
        }
        Ok(())
    }

    pub(super) fn paragraphs(&self, part: &PackagePart) -> &[DocxParagraph] {
        self.index
            .paragraphs
            .get(part.index_range.clone())
            .unwrap_or_default()
    }

    fn read_part(&mut self, kind: PartKind, path: String) -> EditResult<usize> {
        let bytes = self
            .archive
            .read(&path)?
            .ok_or_else(|| DocxEditError::missing_part(&path))?;
        let (tree, paragraphs) = index_part(&self.index.revision.source_id, &path, kind, &bytes)?;
        let paragraphs = self.index.push_part(paragraphs);
        self.parts.push(PackagePart {
            kind,
            path,
            bytes,
            tree,
            index_range: paragraphs,
        });
        Ok(self.parts.len() - 1)
    }
}

fn part_number(path: &str) -> Option<u64> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let digits = stem.len() - stem.trim_end_matches(|ch: char| ch.is_ascii_digit()).len();
    stem.get(stem.len() - digits..)?.parse().ok()
}

pub(super) fn xml_limits(limits: ArchiveLimits) -> XmlLimits {
    let entry = usize::try_from(limits.max_entry).unwrap_or(usize::MAX);
    let total = usize::try_from(limits.max_total).unwrap_or(usize::MAX);
    let default = XmlLimits::default();
    XmlLimits {
        max_attr_bytes: default.max_attr_bytes.min(entry),
        max_entity_bytes: default.max_entity_bytes.min(entry),
        max_dom_bytes: default.max_dom_bytes.min(total),
        ..default
    }
}

pub(super) fn index_part(
    source_id: &str,
    path: &str,
    kind: PartKind,
    bytes: &[u8],
) -> EditResult<(PartTree, Vec<DocxParagraph>)> {
    let tree = scan_part(bytes)
        .map_err(|ScanError { offset, detail }| DocxEditError::malformed(path, offset, detail))?;
    let nodes: Vec<_> = tree.paragraphs().collect();
    let ranges: Vec<_> = nodes.iter().map(|node| node.range.clone()).collect();
    let mut paragraphs = Vec::with_capacity(nodes.len());
    for group in groups(&ranges) {
        let runs = Runs::read(bytes, path, &tree, &group)?;
        for (at, node) in nodes
            .get(group.paragraphs.clone())
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let block_number = u32::try_from(group.paragraphs.start + at + 1)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or_else(|| {
                    DocxEditError::malformed(
                        path,
                        node.range.start,
                        crate::cold::get(crate::cold::VER_TOO_MANY_PARAS),
                    )
                })?;
            let text = runs.text(at).to_owned();
            paragraphs.push(DocxParagraph {
                part_path: path.to_owned(),
                block_number,
                xml_range: node.range.clone(),
                para_id: node.para_id,
                text_sha256: Sha256Digest::of(text.as_bytes()),
                text,
                locator: block_locator(
                    source_id,
                    (kind != PartKind::Document).then_some(path),
                    block_number,
                )
                .map_err(DocxEditError::source_id)?,
            });
        }
    }
    Ok((tree, paragraphs))
}

pub(super) fn block_locator(
    source_id: &str,
    part: Option<&str>,
    block: NonZeroU32,
) -> Result<Locator, LocatorError> {
    let path = match part {
        None => source_id.to_owned(),
        Some(part) => concat_parts(&[source_id, "/", part]),
    };
    let block = BlockNo::new(block.get()).ok_or(LocatorError::EmptyPart)?;
    Locator::new(path, Part::DocBlock { block })
}
