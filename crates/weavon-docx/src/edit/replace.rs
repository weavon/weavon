use std::num::NonZeroU32;
use std::ops::Range;

use weavon_archive::ooxml::{
    Dialect, ReplaceError, ReplacePlan, RunText, RunTextError, extract_run_text,
};
use weavon_archive::zip::ArchiveLimits;
use weavon_core::locator::Locator;
use weavon_core::revision::Sha256Digest;

use super::error::{DocxEditError, StaleAddress};
use super::index::{DOCUMENT, Package, PackagePart, ParaIdMatch, PartKind};
use super::publish::{DocxEditOutput, ExpectedText, PartEdit, TextScope, publish};

/// The text parts that an [`EditTarget::WholeDocument`] edit searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum EditScope {
    /// `word/document.xml`.
    #[default]
    Body,
    /// `word/document.xml`, each `word/header*.xml`, and each
    /// `word/footer*.xml`.
    BodyHeadersFooters,
    /// Each text part of [`DocxIndex`](super::DocxIndex).
    AllParts,
}

/// The place of a [`TextEdit`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditTarget {
    /// The text parts of the scope, in the order of the index.
    WholeDocument(EditScope),
    /// One XML part of the package, by its path.
    Part(String),
    /// One paragraph of `word/document.xml`, by its block number.
    Block(NonZeroU32),
    /// The one paragraph with this `w14:paraId`, by rules 10 to 13 of
    /// `docs/adr/0012-revisions-and-anchors.md`. The edit refuses the target
    /// when no paragraph or two or more paragraphs have the `w14:paraId`, or
    /// when the text of the paragraph has another SHA-256.
    ParaId {
        /// The `w14:paraId`.
        para_id: u32,
        /// The SHA-256 of the text of the paragraph when the caller read it,
        /// as [`DocxParagraph::text_sha256`](super::DocxParagraph::text_sha256)
        /// gives it.
        expect_text_sha256: Sha256Digest,
    },
}

/// A replacement of text in one target.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextEdit {
    /// The place of the edit.
    pub target: EditTarget,
    /// The text to find. A match can cross run boundaries but not paragraph
    /// boundaries.
    pub old: String,
    /// The new text. A `\t` is a `w:tab`, and a `\n` is a `w:br`.
    pub new: String,
    /// Replace each match. When `false`, the text must occur exactly once in
    /// the target.
    pub replace_all: bool,
    /// The SHA-256 that the source must have. A [`EditTarget::ParaId`]
    /// target does not use it, because its anchor names the paragraph in a
    /// changed source (rule 12 of `docs/adr/0012-revisions-and-anchors.md`).
    pub expect_source_sha256: Option<Sha256Digest>,
}

impl TextEdit {
    /// Returns the edit that replaces the one match of `old` in `target`
    /// with `new`, in a source with any SHA-256.
    pub fn new(target: EditTarget, old: impl Into<String>, new: impl Into<String>) -> Self {
        TextEdit {
            target,
            old: old.into(),
            new: new.into(),
            replace_all: false,
            expect_source_sha256: None,
        }
    }

    /// Sets whether the edit replaces each match.
    #[must_use]
    pub fn with_replace_all(mut self, replace_all: bool) -> Self {
        self.replace_all = replace_all;
        self
    }

    /// Sets the SHA-256 that the source must have.
    #[must_use]
    pub fn with_expected_source(mut self, digest: Sha256Digest) -> Self {
        self.expect_source_sha256 = Some(digest);
        self
    }
}

/// Replaces text in the DOCX package `bytes`, and returns the edited package
/// after the check before publish.
///
/// The new text takes the formatting of the run where each match starts.
/// Each ZIP entry other than the edited parts is a byte copy of the source
/// entry. `source_id` names the package in the receipt and in each locator.
///
/// # Errors
///
/// The package or a part is not valid, the target is stale, the text to
/// replace does not occur exactly once when `replace_all` is `false`, or the
/// written package fails the check.
pub fn edit_docx_text(
    bytes: &[u8],
    source_id: &str,
    edit: &TextEdit,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    let mut package = Package::open(bytes, source_id, limits)?;
    let actual = package.index.revision.digest;
    if let Some(expected) = edit.expect_source_sha256
        && expected != actual
        && !matches!(edit.target, EditTarget::ParaId { .. })
    {
        return Err(StaleAddress::SourceDigest { expected, actual }.into());
    }
    if let EditTarget::Part(path) = &edit.target {
        package.part_position(path)?;
    }
    let found = resolve(&package, &edit.target)?
        .into_iter()
        .filter_map(|scope| find(scope, edit).transpose())
        .collect::<Result<Vec<_>, _>>()?;
    match found.iter().map(|found| found.plan.matches.len()).sum() {
        0 => return Err(DocxEditError::NoMatch),
        count if count > 1 && !edit.replace_all => {
            return Err(DocxEditError::ManyMatches {
                count,
                candidates: candidates(&package, &found),
            });
        }
        _ => {}
    }
    let edits = found
        .into_iter()
        .map(|found| part_edit(&package, found, &edit.new))
        .collect::<Result<Vec<_>, _>>()?;
    publish(package.source, &package.index.revision, edits, limits)
}

/// A byte range of one part that an edit searches.
struct Scope<'p> {
    part: &'p PackagePart,
    range: Range<usize>,
    text: TextScope,
}

/// The matches of an edit in one scope.
struct Found<'p> {
    scope: Scope<'p>,
    run_text: RunText,
    plan: ReplacePlan,
}

/// Returns the scopes of `target`. The package must already hold the part
/// of an [`EditTarget::Part`] target.
fn resolve<'p>(
    package: &'p Package<'_>,
    target: &EditTarget,
) -> Result<Vec<Scope<'p>>, DocxEditError> {
    let whole = |part: &'p PackagePart| Scope {
        part,
        range: 0..part.bytes.len(),
        text: TextScope::Part,
    };
    match target {
        EditTarget::WholeDocument(scope) => Ok(package
            .parts
            .iter()
            .filter(|part| match scope {
                EditScope::Body => part.kind == PartKind::Document,
                EditScope::BodyHeadersFooters => matches!(
                    part.kind,
                    PartKind::Document | PartKind::Header | PartKind::Footer
                ),
                EditScope::AllParts => part.kind != PartKind::Other,
            })
            .map(whole)
            .collect()),
        EditTarget::Part(path) => Ok(vec![whole(part(package, path)?)]),
        EditTarget::Block(block) => {
            let document = part(package, DOCUMENT)?;
            let paragraphs = package.paragraphs(document);
            let paragraph = paragraphs
                .iter()
                .find(|paragraph| paragraph.block_number == *block)
                .ok_or(StaleAddress::MissingBlock {
                    block: *block,
                    blocks: paragraphs.len(),
                })?;
            Ok(vec![Scope {
                part: document,
                range: paragraph.xml_range.clone(),
                text: TextScope::Block(*block),
            }])
        }
        EditTarget::ParaId {
            para_id,
            expect_text_sha256,
        } => {
            let para_id = *para_id;
            let paragraph = match package.index.para_id(para_id) {
                ParaIdMatch::Missing => return Err(StaleAddress::MissingParaId { para_id }.into()),
                ParaIdMatch::Duplicate(found) => {
                    let candidates = found.iter().map(|p| p.locator.clone()).collect();
                    return Err(StaleAddress::DuplicateParaId {
                        para_id,
                        candidates,
                    }
                    .into());
                }
                ParaIdMatch::Unique(paragraph) => paragraph,
            };
            if paragraph.text_sha256 != *expect_text_sha256 {
                return Err(StaleAddress::TextDigest {
                    para_id,
                    locator: paragraph.locator.clone(),
                    expected: *expect_text_sha256,
                    actual: paragraph.text_sha256,
                }
                .into());
            }
            Ok(vec![Scope {
                part: part(package, &paragraph.part_path)?,
                range: paragraph.xml_range.clone(),
                text: TextScope::Block(paragraph.block_number),
            }])
        }
    }
}

fn part<'p>(package: &'p Package<'_>, path: &str) -> Result<&'p PackagePart, DocxEditError> {
    package
        .parts
        .iter()
        .find(|part| part.path == path)
        .ok_or_else(|| DocxEditError::MissingPart {
            part: path.to_owned(),
        })
}

/// Returns the matches of `edit` in `scope`, or `None` when the text does
/// not occur in the scope.
fn find<'p>(scope: Scope<'p>, edit: &TextEdit) -> Result<Option<Found<'p>>, DocxEditError> {
    let bytes = &scope.part.bytes;
    let run_text =
        extract_run_text(bytes, scope.range.clone(), Dialect::Word).map_err(|error| {
            let (offset, detail) = match error {
                RunTextError::Syntax { offset, detail } => (offset, detail.to_owned()),
                other => (scope.range.start, other.to_string()),
            };
            DocxEditError::MalformedPart {
                part: scope.part.path.clone(),
                offset,
                detail,
            }
        })?;
    match run_text.plan_replace(bytes, &edit.old, &edit.new, true) {
        Ok(plan) => Ok(Some(Found {
            scope,
            run_text,
            plan,
        })),
        Err(ReplaceError::NoMatch) => Ok(None),
        Err(error) => Err(DocxEditError::Replace(error)),
    }
}

/// Returns the locator of each paragraph with a match, once each, in
/// document order. A match belongs to the innermost paragraph that holds the
/// piece where the match starts.
fn candidates(package: &Package<'_>, found: &[Found<'_>]) -> Vec<Locator> {
    let mut candidates: Vec<Locator> = Vec::new();
    for found in found {
        let paragraphs = package.paragraphs(found.scope.part);
        for matched in &found.plan.matches {
            let pieces = found.run_text.pieces();
            let Some(piece) = pieces.iter().find(|p| p.text.contains(&matched.start)) else {
                continue;
            };
            let at = piece.xml_bytes.start;
            let paragraph = paragraphs
                .iter()
                .filter(|paragraph| paragraph.xml_range.contains(&at))
                .max_by_key(|paragraph| paragraph.xml_range.start);
            if let Some(paragraph) = paragraph
                && !candidates.contains(&paragraph.locator)
            {
                candidates.push(paragraph.locator.clone());
            }
        }
    }
    candidates
}

/// Returns the new bytes of the part of `found`, and the text that the check
/// before publish expects in its scope.
fn part_edit<'p>(
    package: &'p Package<'_>,
    found: Found<'p>,
    new: &str,
) -> Result<PartEdit<'p>, DocxEditError> {
    let Found {
        scope,
        run_text,
        plan,
    } = found;
    let base = package.paragraphs(scope.part);
    let bytes = plan
        .splices
        .apply(&scope.part.bytes)
        .map_err(|error| DocxEditError::Replace(ReplaceError::Conflict(error)))?;
    let text = run_text.text();
    let mut expected = String::with_capacity(text.len());
    let mut copied = 0;
    for matched in &plan.matches {
        expected.push_str(text.get(copied..matched.start).unwrap_or_default());
        expected.push_str(new);
        copied = matched.end;
    }
    expected.push_str(text.get(copied..).unwrap_or_default());
    Ok(PartEdit {
        path: scope.part.path.clone(),
        base_bytes: &scope.part.bytes,
        base,
        bytes,
        origins: (0..base.len()).map(Some).collect(),
        expected: vec![ExpectedText {
            scope: scope.text,
            text: expected,
        }],
    })
}
