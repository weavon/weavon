use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::ops::Range;

use weavon_archive::ooxml::{Dialect, RunTextError, extract_run_text};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_core::locator::{BlockNo, Locator, LocatorError, Part};
use weavon_core::revision::{AnalysisId, Revision, Sha256Digest};

use super::SEGMENTATION_VERSION;
use super::error::DocxEditError;
use super::scan::{PartTree, ScanError, scan_part};

/// The path of the main document part.
pub(super) const DOCUMENT: &str = "word/document.xml";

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
    /// [`extract_run_text`] gives it for [`Dialect::Word`].
    pub text: String,
    /// The SHA-256 of the UTF-8 bytes of [`DocxParagraph::text`].
    pub text_sha256: Sha256Digest,
    /// The locator of the paragraph. A paragraph of the main document is
    /// `SOURCE#bN`, and a paragraph of another part is `SOURCE/PART#bN`.
    pub locator: Locator,
}

/// The paragraphs of the text parts of a DOCX package.
///
/// The text parts are `word/document.xml`, then each `word/header*.xml`,
/// each `word/footer*.xml`, `word/footnotes.xml`, `word/endnotes.xml`, and
/// `word/comments.xml` that the package has. Headers and footers come in the
/// order of their numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocxIndex {
    /// The revision of the package.
    pub revision: Revision,
    /// The paragraphs of each text part, in part order and then in document
    /// order.
    pub paragraphs: Vec<DocxParagraph>,
    para_ids: BTreeMap<u32, Vec<usize>>,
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
            para_ids: BTreeMap::new(),
        }
    }

    fn push_part(&mut self, paragraphs: Vec<DocxParagraph>) -> Range<usize> {
        let start = self.paragraphs.len();
        for (at, paragraph) in paragraphs.iter().enumerate() {
            if let Some(para_id) = paragraph.para_id {
                self.para_ids.entry(para_id).or_default().push(start + at);
            }
        }
        self.paragraphs.extend(paragraphs);
        start..self.paragraphs.len()
    }

    /// Returns each paragraph with the `w14:paraId` `para_id`.
    pub fn para_id(&self, para_id: u32) -> ParaIdMatch<'_> {
        let found: Vec<_> = self
            .para_ids
            .get(&para_id)
            .into_iter()
            .flatten()
            .filter_map(|&at| self.paragraphs.get(at))
            .collect();
        match found.as_slice() {
            [] => ParaIdMatch::Missing,
            [paragraph] => ParaIdMatch::Unique(paragraph),
            _ => ParaIdMatch::Duplicate(found),
        }
    }

    /// Returns each `w14:paraId` that two or more paragraphs have, in
    /// ascending order.
    pub fn duplicate_para_ids(&self) -> Vec<u32> {
        self.para_ids
            .iter()
            .filter(|(_, paragraphs)| paragraphs.len() > 1)
            .map(|(&para_id, _)| para_id)
            .collect()
    }
}

/// Lists the paragraphs of the text parts of the DOCX package `bytes`.
/// `source_id` names the package in the revision and in each locator, for
/// example its path.
///
/// # Errors
///
/// The package is not a ZIP archive within `limits`, it has no
/// `word/document.xml`, a text part is not well-formed XML, or `source_id`
/// cannot be the path of a locator.
pub fn index_docx(
    bytes: &[u8],
    source_id: &str,
    limits: ArchiveLimits,
) -> Result<DocxIndex, DocxEditError> {
    Package::open(bytes, source_id, limits).map(|package| package.index)
}

/// The kinds of text parts, in the order of the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PartKind {
    Document,
    Header,
    Footer,
    Footnotes,
    Endnotes,
    Comments,
    /// A part that an edit names and that is not a text part.
    Other,
}

impl PartKind {
    /// Returns the kind of a text part, and the number of a header or a
    /// footer.
    fn of_path(path: &str) -> Option<(Self, Option<u64>)> {
        let numbered = |prefix: &str| {
            let middle = path.strip_prefix(prefix)?.strip_suffix(".xml")?;
            (!middle.contains('/')).then(|| middle.parse::<u64>().ok())
        };
        match path {
            DOCUMENT => Some((PartKind::Document, None)),
            "word/footnotes.xml" => Some((PartKind::Footnotes, None)),
            "word/endnotes.xml" => Some((PartKind::Endnotes, None)),
            "word/comments.xml" => Some((PartKind::Comments, None)),
            _ => numbered("word/header")
                .map(|number| (PartKind::Header, number))
                .or_else(|| numbered("word/footer").map(|number| (PartKind::Footer, number))),
        }
    }
}

/// The bytes and the elements of one part of a [`Package`].
pub(super) struct PackagePart {
    pub(super) kind: PartKind,
    pub(super) path: String,
    pub(super) bytes: Vec<u8>,
    pub(super) tree: PartTree,
    /// The paragraphs of the part in [`DocxIndex::paragraphs`].
    pub(super) paragraphs: Range<usize>,
}

/// A DOCX package with the bytes, the elements, and the paragraphs of its
/// text parts.
pub(super) struct Package<'a> {
    pub(super) source: &'a [u8],
    pub(super) index: DocxIndex,
    pub(super) parts: Vec<PackagePart>,
    archive: Archive<'a>,
}

impl<'a> Package<'a> {
    /// Reads the text parts of `bytes`.
    pub(super) fn open(
        bytes: &'a [u8],
        source_id: &str,
        limits: ArchiveLimits,
    ) -> Result<Self, DocxEditError> {
        block_locator(source_id, DOCUMENT, NonZeroU32::MIN).map_err(DocxEditError::SourceId)?;
        let archive = Archive::open(bytes, limits)?;
        let mut names: Vec<_> = archive
            .entry_names()
            .into_iter()
            .filter_map(|name| {
                PartKind::of_path(name).map(|(kind, number)| (kind, number.is_none(), number, name))
            })
            .collect();
        names.sort_unstable();
        let names: Vec<_> = names
            .into_iter()
            .map(|(kind, _, _, name)| (kind, name.to_owned()))
            .collect();
        let revision = Revision::new(
            source_id,
            Sha256Digest::of(bytes),
            AnalysisId::new(SEGMENTATION_VERSION),
        );
        let mut package = Package {
            source: bytes,
            index: DocxIndex::new(revision),
            parts: Vec::new(),
            archive,
        };
        if names.first().map(|(kind, _)| *kind) != Some(PartKind::Document) {
            return Err(DocxEditError::MissingPart {
                part: DOCUMENT.to_owned(),
            });
        }
        for (kind, name) in names {
            package.read_part(kind, name)?;
        }
        Ok(package)
    }

    /// Returns the position in [`Package::parts`] of part `path`. Reads a
    /// part that is not a text part when the package has it.
    pub(super) fn part_position(&mut self, path: &str) -> Result<usize, DocxEditError> {
        match self.parts.iter().position(|part| part.path == path) {
            Some(position) => Ok(position),
            None => self.read_part(PartKind::Other, path.to_owned()),
        }
    }

    /// Returns the paragraphs of `part`.
    pub(super) fn paragraphs(&self, part: &PackagePart) -> &[DocxParagraph] {
        self.index
            .paragraphs
            .get(part.paragraphs.clone())
            .unwrap_or_default()
    }

    fn read_part(&mut self, kind: PartKind, path: String) -> Result<usize, DocxEditError> {
        let bytes = self
            .archive
            .read(&path)?
            .ok_or_else(|| DocxEditError::MissingPart { part: path.clone() })?;
        let (tree, paragraphs) = index_part(&self.index.revision.source_id, &path, &bytes)?;
        let paragraphs = self.index.push_part(paragraphs);
        self.parts.push(PackagePart {
            kind,
            path,
            bytes,
            tree,
            paragraphs,
        });
        Ok(self.parts.len() - 1)
    }
}

/// Reads the elements and the paragraphs of the part `path` with the bytes
/// `bytes`.
pub(super) fn index_part(
    source_id: &str,
    path: &str,
    bytes: &[u8],
) -> Result<(PartTree, Vec<DocxParagraph>), DocxEditError> {
    let tree =
        scan_part(bytes).map_err(|ScanError { offset, detail }| malformed(path, offset, detail))?;
    let paragraphs = tree
        .paragraphs()
        .enumerate()
        .map(|(at, node)| {
            let block_number = u32::try_from(at + 1)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or_else(|| {
                    malformed(path, node.range.start, "the part has too many paragraphs")
                })?;
            let text = extract_run_text(bytes, node.range.clone(), Dialect::Word)
                .map_err(|error| match error {
                    RunTextError::Syntax { offset, detail } => malformed(path, offset, detail),
                    other => malformed(path, node.range.start, &other.to_string()),
                })?
                .text()
                .to_owned();
            Ok(DocxParagraph {
                part_path: path.to_owned(),
                block_number,
                xml_range: node.range.clone(),
                para_id: node.para_id,
                text_sha256: Sha256Digest::of(text.as_bytes()),
                text,
                locator: block_locator(source_id, path, block_number)
                    .map_err(DocxEditError::SourceId)?,
            })
        })
        .collect::<Result<_, DocxEditError>>()?;
    Ok((tree, paragraphs))
}

/// Returns the locator of block `block` of part `part` of the source
/// `source_id`.
pub(super) fn block_locator(
    source_id: &str,
    part: &str,
    block: NonZeroU32,
) -> Result<Locator, LocatorError> {
    let path = if part == DOCUMENT {
        source_id.to_owned()
    } else {
        format!("{source_id}/{part}")
    };
    let block = BlockNo::new(block.get()).ok_or(LocatorError::EmptyPart)?;
    Locator::new(path, Part::DocBlock { block })
}

fn malformed(part: &str, offset: usize, detail: &str) -> DocxEditError {
    DocxEditError::MalformedPart {
        part: part.to_owned(),
        offset,
        detail: detail.to_owned(),
    }
}
