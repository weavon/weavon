//! Typed Office operations over document bytes.

mod checkout;
use crate::document_tools::{AddressedDocument, ExtractError, TextSpan};
use crate::locator::{PageNo, Part};
use crate::revision::{Receipt, Sha256Digest};
use crate::{Context, Error};
pub use checkout::{checkout, commit_ops};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use weavon_archive::zip::ArchiveLimits;
use weavon_docx::edit::{
    Attribution, CommentAnchor, DocxComment, DocxEditError, DocxEditOutput, DocxInsert, EditScope,
    EditTarget, FillOptions, MissingKeyPolicy, ParaIdMatch, ParagraphAnchor, TemplateValue,
    TextEdit, comment_docx, edit_docx_text, fill_docx_template, index_docx, insert_docx,
    set_docx_paragraph_text,
};
use weavon_office::charts::{ChartSpec, embed_pptx_chart, embed_xlsx_range_chart};
use weavon_office::edit::{
    CellTarget, EditError, EditOptions, EditOutcome, PptxEdit, XlsxEdit, edit_pptx,
    edit_xlsx_calculated,
};

use calculation::Calculation;
pub use weavon_office::edit::{CellValue, calculation};

/// One workbook cell or range, using a sheet name and A1 coordinates.
///
/// # Errors
///
/// Returns an error if the address is missing or malformed.
pub fn cell_target(at: &str) -> Result<CellTarget, Error> {
    let range = match at.rsplit_once('/') {
        Some((sheet, cells)) => {
            let sheet = sheet.replace('#', "%23");
            if cells.contains(':') {
                format!("{sheet}/{cells}")
            } else {
                format!("{sheet}/{cells}:{cells}")
            }
        }
        None => at.to_owned(),
    };
    let (_, Some(part @ Part::Range { .. })) = crate::locator::parse_locator("-", Some(&range))
        .map_err(|error| crate::error::unresolved(at, &error.to_string()))?
    else {
        return Err(crate::error::unresolved(
            at,
            "Give a sheet and cell such as Sales/B2.",
        ));
    };
    Ok(CellTarget::Part(part))
}

/// One typed cell write.
///
/// # Errors
///
/// Returns an error if the address is invalid.
pub fn cell_op(address: &str, value: CellValue) -> Result<Op, Error> {
    Ok(Op::Xlsx(XlsxEdit::SetCells {
        target: cell_target(address)?,
        values: vec![vec![value]],
    }))
}

/// A paragraph address in the original DOCX.
pub enum Paragraph {
    /// One based native paragraph number.
    Block(NonZeroU32),
    /// Paragraphs under a numbered heading.
    Section(Part),
    /// Word paragraph identifier.
    ParaId(u32),
}

/// The part of a Word document to search.
pub enum DocxTarget {
    /// The main document story.
    Body,
    /// A named package member.
    Part(String),
    /// An addressed paragraph or section.
    Paragraph(Paragraph),
}

/// The range to which a comment attaches.
pub enum CommentOn {
    /// An addressed paragraph or section.
    Paragraph(Paragraph),
    /// One occurrence of literal text.
    Text {
        /// Selection to search.
        target: DocxTarget,
        /// Literal text to mark.
        find: String,
    },
}

/// One typed operation in an ordered edit.
pub enum Op {
    /// Replace literal text in native runs.
    DocxReplace {
        /// Search only this selection.
        target: DocxTarget,
        /// Literal text to match.
        find: String,
        /// Replacement text.
        replace: String,
        /// Replace every match within the selection.
        all: bool,
        /// Attribution for tracked changes.
        track: Option<Attribution>,
    },
    /// Attach a Word comment.
    DocxComment {
        /// Comment anchor.
        on: CommentOn,
        /// Text to insert.
        text: String,
        /// Author and creation time.
        by: Attribution,
    },
    /// Replace the full text of one addressed Word paragraph, including an empty paragraph.
    DocxSetText {
        /// The addressed paragraph.
        target: Paragraph,
        /// The replacement text.
        text: String,
    },
    /// Insert a paragraph.
    DocxParagraph {
        /// The preceding paragraph.
        after: Paragraph,
        /// Text to insert.
        text: String,
    },
    /// Insert a row into a Word table.
    DocxRow(DocxInsert),
    /// Fill a Word template.
    DocxFill {
        /// Values keyed by placeholder name.
        data: BTreeMap<String, TemplateValue>,
        /// Policy for unresolved placeholders.
        missing: MissingKeyPolicy,
    },
    /// Edit a spreadsheet.
    Xlsx(XlsxEdit),
    /// Embed a chart in a workbook.
    XlsxChart {
        /// Data range for the chart.
        range: CellTarget,
        /// Chart definition.
        spec: ChartSpec,
    },
    /// Edit a presentation.
    Pptx(PptxEdit),
    /// Embed a chart on a slide.
    PptxChart {
        /// Destination slide.
        slide: PageNo,
        /// Chart definition.
        spec: ChartSpec,
    },
}

/// One unresolved choice. Both IDs depend on the original revision and operation.
#[derive(Debug)]
pub struct Ask {
    /// Question identifier for this operation and revision.
    pub id: String,
    /// Digest of the input before any operations.
    pub expected_revision: Sha256Digest,
    /// Candidate identifiers paired with their addresses.
    pub candidates: Vec<(String, String)>,
}

/// The edited package and the changes that produced it.
pub struct Edited {
    /// Complete output package.
    pub bytes: Vec<u8>,
    /// Changes in operation order.
    pub receipt: Receipt,
}

/// Outcome before publication.
pub enum Decision {
    /// A choice is required before any change.
    Questions(Vec<Ask>),
    /// All operations succeeded.
    Complete(Box<Edited>),
}

fn app(error: impl std::fmt::Display) -> Error {
    Error::App(error.to_string().into())
}

fn docx_err(error: DocxEditError) -> Error {
    match error {
        DocxEditError::Stale(stale) => {
            crate::error::coded_app("E_ADDRESS_STALE", &stale.to_string(), None)
        }
        DocxEditError::NoMatch => crate::error::coded_app("E_NO_MATCH", &error.to_string(), None),
        DocxEditError::ManyMatches { .. } => {
            crate::error::coded_app("E_AMBIGUOUS", &error.to_string(), None)
        }
        DocxEditError::Verify { .. } => {
            crate::error::coded_app("E_VERIFY_FAILED", &error.to_string(), None)
        }
        DocxEditError::Archive(
            weavon_archive::zip::ArchiveError::InputTooLarge { .. }
            | weavon_archive::zip::ArchiveError::TooManyEntries { .. }
            | weavon_archive::zip::ArchiveError::EntryTooLarge { .. }
            | weavon_archive::zip::ArchiveError::TotalTooLarge { .. }
            | weavon_archive::zip::ArchiveError::CompressionRatioExceeded { .. },
        ) => crate::error::coded_app("E_LIMIT", &error.to_string(), None),
        other => app(other),
    }
}

fn docx(result: Result<DocxEditOutput, DocxEditError>) -> Result<Edited, Error> {
    result
        .map(|out| Edited {
            bytes: out.bytes,
            receipt: out.receipt,
        })
        .map_err(docx_err)
}

fn office_err(error: EditError) -> Error {
    let address = error.loc().map(ToString::to_string);
    crate::error::coded_app(error.code(), &error.to_string(), address.as_deref())
}

fn office(result: Result<EditOutcome, EditError>) -> Result<Edited, Error> {
    let (bytes, receipt) = result.map_err(office_err)?.into_bytes_and_receipt();
    Ok(Edited { bytes, receipt })
}

fn paragraph(id: u32, bytes: &[u8], source: &str) -> Result<Sha256Digest, Error> {
    let index = index_docx(bytes, source, ArchiveLimits::default()).map_err(docx_err)?;
    match index.para_id(id) {
        ParaIdMatch::Unique(p) => Ok(p.text_sha256),
        _ => Err(crate::error::stale_address()),
    }
}

fn anchor(p: &Paragraph, bytes: &[u8], source: &str) -> Result<ParagraphAnchor, Error> {
    match *p {
        Paragraph::Block(block) => Ok(ParagraphAnchor::Block(block)),
        Paragraph::ParaId(para_id) => Ok(ParagraphAnchor::ParaId {
            para_id,
            expect_text_sha256: paragraph(para_id, bytes, source)?,
        }),
        Paragraph::Section(_) => Err(crate::error::stale_address()),
    }
}

fn target(t: &DocxTarget, bytes: &[u8], source: &str) -> Result<EditTarget, Error> {
    Ok(match t {
        DocxTarget::Body => EditTarget::WholeDocument(EditScope::Body),
        DocxTarget::Part(part) => EditTarget::Part(part.clone()),
        DocxTarget::Paragraph(Paragraph::Block(block)) => EditTarget::Block(*block),
        DocxTarget::Paragraph(Paragraph::ParaId(id)) => EditTarget::ParaId {
            para_id: *id,
            expect_text_sha256: paragraph(*id, bytes, source)?,
        },
        DocxTarget::Paragraph(Paragraph::Section(_)) => return Err(crate::error::stale_address()),
    })
}

fn spans(bytes: &[u8], source: &str, part: Option<&Part>) -> Result<Vec<TextSpan>, Error> {
    let mut cx = Context::native();
    let doc = AddressedDocument::read(bytes, Some(source), Some("docx"), false, false, &mut cx)?;
    doc.word_spans(part, &cx).map_err(|e| match e {
        ExtractError::Address(reason) => crate::error::unresolved(
            &part.map_or_else(|| source.to_owned(), |p| format!("{source}#{p}")),
            &reason,
        ),
        ExtractError::Write(error) => error,
    })
}

#[inline(never)]
fn candidates(op: &Op, bytes: &[u8], source: &str) -> Result<Option<(Vec<TextSpan>, bool)>, Error> {
    let (paragraph, find, all) = match op {
        Op::DocxReplace { target, find, .. }
        | Op::DocxComment {
            on: CommentOn::Text { target, find },
            ..
        } => {
            let all = matches!(op, Op::DocxReplace { all: true, .. });
            let p = match target {
                DocxTarget::Body if !all => None,
                DocxTarget::Paragraph(p @ Paragraph::Section(_)) => Some(p),
                _ => return Ok(None),
            };
            (p, Some(find), all)
        }
        Op::DocxComment {
            on: CommentOn::Paragraph(p),
            ..
        }
        | Op::DocxSetText { target: p, .. }
        | Op::DocxParagraph { after: p, .. } => (Some(p), None, false),
        _ => return Ok(None),
    };
    let part = match paragraph {
        Some(Paragraph::Section(part)) => Some(part),
        None => None,
        _ => return Ok(None),
    };
    let mut found = spans(bytes, source, part)?;
    if let Some(find) = find {
        found.retain(|s| s.text.contains(find.as_str()));
    }
    if found.is_empty() {
        return Err(crate::error::coded_app(
            "E_NO_MATCH",
            &DocxEditError::NoMatch.to_string(),
            None,
        ));
    }
    Ok(Some((found, all)))
}

#[inline(never)]
fn apply(
    op: &Op,
    bytes: &[u8],
    source: &str,
    selected: Option<&TextSpan>,
    calculation: &mut Calculation<'_>,
) -> Result<Edited, Error> {
    let limits = ArchiveLimits::default();
    let options = EditOptions::new(source);
    let block = selected
        .map(|s| {
            let n = u32::try_from(s.block + 1)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or_else(crate::error::stale_address)?;
            let index = index_docx(bytes, source, limits).map_err(docx_err)?;
            if !index.paragraphs.get(s.block).is_some_and(|p| {
                p.text_sha256 == s.text_sha256
                    && p.para_id == s.paragraph_id
                    && p.locator.path() == source
            }) {
                return Err(crate::error::stale_address());
            }
            Ok(n)
        })
        .transpose()?;
    let place = |t: &DocxTarget| {
        block.map_or_else(|| target(t, bytes, source), |n| Ok(EditTarget::Block(n)))
    };
    let after = |p: &Paragraph| {
        block.map_or_else(
            || anchor(p, bytes, source),
            |n| Ok(ParagraphAnchor::Block(n)),
        )
    };
    match op {
        Op::DocxReplace {
            target,
            find,
            replace,
            all,
            track,
        } => {
            let mut edit = TextEdit::new(place(target)?, find, replace).with_replace_all(*all);
            edit.track.clone_from(track);
            docx(edit_docx_text(bytes, source, &edit, limits))
        }
        Op::DocxComment { on, text, by } => {
            let mark = match on {
                CommentOn::Paragraph(p) => CommentAnchor::Paragraph(after(p)?),
                CommentOn::Text { target, find } => CommentAnchor::Text {
                    target: place(target)?,
                    find: find.clone(),
                },
            };
            docx(comment_docx(
                bytes,
                source,
                &DocxComment::new(mark, text.as_str(), by.clone()),
                limits,
            ))
        }
        Op::DocxSetText { target: p, text } => docx(set_docx_paragraph_text(
            bytes,
            source,
            &after(p)?,
            text,
            limits,
        )),
        Op::DocxParagraph { after: p, text } => {
            let insert = DocxInsert::Paragraph {
                after: after(p)?,
                text: text.clone(),
            };
            docx(insert_docx(bytes, source, &insert, limits))
        }
        Op::DocxRow(insert) => docx(insert_docx(bytes, source, insert, limits)),
        Op::DocxFill { data, missing } => {
            let fill = FillOptions::default().with_missing(*missing);
            docx(fill_docx_template(bytes, source, data, &fill, limits))
        }
        Op::Xlsx(edit) => {
            let result = edit_xlsx_calculated(bytes, edit, &options, calculation);
            if matches!(edit, XlsxEdit::PatchCells(_))
                && let Err(error) = &result
                && let Some(crate::locator::Loc::Locator(loc)) = error.loc()
            {
                let loc_str = loc.to_string();
                return Err(crate::error::coded_app(
                    error.code(),
                    &format!("{loc}: {error}"),
                    Some(&loc_str),
                ));
            }
            office(result)
        }
        Op::XlsxChart { range, spec } => {
            office(embed_xlsx_range_chart(bytes, range, spec, &options))
        }
        Op::Pptx(edit) => office(edit_pptx(bytes, edit, &options)),
        Op::PptxChart { slide, spec } => {
            office(embed_pptx_chart(bytes, *slide, None, spec, &options))
        }
    }
}

/// Resolves all questions against the same revision before applying any edit.
pub fn execute(
    bytes: &[u8],
    source: &str,
    ops: &[Op],
    answers: &BTreeMap<String, String>,
    intent: &str,
) -> Result<Decision, Error> {
    execute_calculated(
        bytes,
        source,
        ops,
        answers,
        intent,
        &mut Calculation::default(),
    )
}

/// Execute operations in order with the same host calculator and remaining budget.
///
/// # Errors
///
/// Returns no candidate on an invalid edit, missing required calculator or failed verification.
pub fn execute_calculated(
    bytes: &[u8],
    source: &str,
    ops: &[Op],
    answers: &BTreeMap<String, String>,
    intent: &str,
    calculation: &mut Calculation<'_>,
) -> Result<Decision, Error> {
    let numbered = |index: usize, error: Error| {
        if ops.len() == 1 {
            error
        } else {
            crate::error::coded_app(
                error.native_code(),
                &format!("Operation {}: {error}", index + 1),
                None,
            )
        }
    };
    let mut choices = Vec::new();
    let mut questions = Vec::new();
    let mut used = 0;
    for (i, op) in ops.iter().enumerate() {
        let Some((mut found, all)) = candidates(op, bytes, source).map_err(|e| numbered(i, e))?
        else {
            choices.push(Vec::new());
            continue;
        };
        if !all && found.len() > 1 {
            let expected_revision = Sha256Digest::of(bytes);
            let id = Sha256Digest::of(format!("{expected_revision}/{i}/{intent}").as_bytes())
                .to_string();
            let candidates: Vec<_> = found
                .iter()
                .map(|s| {
                    let address = format!("b{}", s.block + 1);
                    (
                        Sha256Digest::of(format!("{id}/{address}").as_bytes()).to_string(),
                        address,
                    )
                })
                .collect();
            if let Some(answer) = answers.get(&id) {
                let at = candidates
                    .iter()
                    .position(|(key, _)| key == answer)
                    .ok_or_else(crate::error::stale_address)?;
                found = vec![found.swap_remove(at)];
                used += 1;
            } else {
                questions.push(Ask {
                    id,
                    expected_revision,
                    candidates,
                });
            }
        }
        choices.push(found);
    }
    if used != answers.len() || !answers.is_empty() && !questions.is_empty() {
        return Err(crate::error::stale_address());
    }
    if !questions.is_empty() {
        return Ok(Decision::Questions(questions));
    }
    let mut edited: Option<Edited> = None;
    for (index, (op, targets)) in ops.iter().zip(&choices).enumerate() {
        for at in 0..targets.len().max(1) {
            let current = edited.as_ref().map_or(bytes, |out| &out.bytes);
            let mut next = apply(op, current, source, targets.get(at), calculation)
                .map_err(|e| numbered(index, e))?;
            if let Some(mut previous) = edited {
                previous.receipt.changes.append(&mut next.receipt.changes);
                previous.receipt.moves.append(&mut next.receipt.moves);
                previous.receipt.result = next.receipt.result;
                next.receipt = previous.receipt;
            }
            edited = Some(next);
        }
    }
    edited
        .map(Box::new)
        .map(Decision::Complete)
        .ok_or_else(|| app("No operations."))
}
