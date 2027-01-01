//! Typed Office operations over document bytes.

use crate::document_tools::{AddressedDocument, SelectionError, TextSpan};
use crate::locator::{PageNo, Part};
use crate::revision::{Receipt, Sha256Digest};
use crate::{Context, Error};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use weavon_archive::zip::ArchiveLimits;
use weavon_docx::edit::{
    Attribution, CommentAnchor, DocxComment, DocxEditError, DocxEditOutput, DocxInsert, EditScope,
    EditTarget, FillOptions, MissingKeyPolicy, ParaIdMatch, ParagraphAnchor, TemplateValue,
    TextEdit, comment_docx, edit_docx_text, fill_docx_template, index_docx, insert_docx,
};
use weavon_office::charts::{ChartSpec, embed_pptx_chart, embed_xlsx_range_chart};
use weavon_office::edit::{
    CellTarget, EditError, EditErrorKind, EditOptions, EditOutcome, PptxEdit, XlsxEdit, edit_pptx,
    edit_xlsx,
};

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

#[inline(never)]
fn docx(source: &str, result: Result<DocxEditOutput, DocxEditError>) -> Result<Edited, Error> {
    result
        .map(|out| Edited {
            bytes: out.bytes,
            receipt: out.receipt,
        })
        .map_err(|error| match error {
            DocxEditError::Stale(_) => crate::error::stale_address(),
            DocxEditError::NoMatch => crate::error::no_match_with(source, &error.to_string()),
            DocxEditError::ManyMatches { .. } => {
                crate::error::ambiguous(source, &error.to_string())
            }
            other => app(other),
        })
}

#[inline(never)]
fn office(source: &str, result: Result<EditOutcome, EditError>) -> Result<Edited, Error> {
    let (bytes, receipt) = result
        .map_err(|error| {
            let loc = error.loc().map(ToString::to_string);
            let address = loc.as_deref().unwrap_or(source);
            let text = error.to_string();
            match error.kind() {
                EditErrorKind::Stale => crate::error::stale_address_with(address, &text),
                EditErrorKind::AmbiguousLocator => crate::error::ambiguous(address, &text),
                EditErrorKind::NotFound => crate::error::no_match_with(address, &text),
                EditErrorKind::InvalidLocator => crate::error::unresolved(address, &text),
                _ => app(error),
            }
        })?
        .into_bytes_and_receipt();
    Ok(Edited { bytes, receipt })
}

#[inline(never)]
fn paragraph(id: u32, bytes: &[u8], source: &str) -> Result<Sha256Digest, Error> {
    let index = index_docx(bytes, source, ArchiveLimits::default()).map_err(app)?;
    match index.para_id(id) {
        ParaIdMatch::Unique(p) => Ok(p.text_sha256),
        _ => Err(crate::error::stale_address()),
    }
}

#[inline(never)]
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

#[inline(never)]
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

#[inline(never)]
fn spans(bytes: &[u8], source: &str, part: Option<&Part>) -> Result<Vec<TextSpan>, Error> {
    let mut cx = Context::native();
    let doc = AddressedDocument::read(bytes, Some(source), Some("docx"), false, false, &mut cx)?;
    let addr = || {
        part.map_or_else(
            || source.to_owned(),
            |p| weavon_ast::join_text!(source, "#", p),
        )
    };
    doc.word_spans(part, &cx).map_err(|e| match e {
        SelectionError::Ambiguous(reason) => crate::error::ambiguous(&addr(), &reason),
        SelectionError::Address(reason) => crate::error::unresolved(&addr(), &reason),
        SelectionError::Write(error) => error,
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
        return Err(crate::error::no_match_with(
            source,
            &DocxEditError::NoMatch.to_string(),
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
) -> Result<Edited, Error> {
    let limits = ArchiveLimits::default();
    let options = EditOptions::new(source);
    let block = selected
        .map(|s| {
            let n = u32::try_from(s.block + 1)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or_else(crate::error::stale_address)?;
            let index = index_docx(bytes, source, limits).map_err(app)?;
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
            docx(source, edit_docx_text(bytes, source, &edit, limits))
        }
        Op::DocxComment { on, text, by } => {
            let mark = match on {
                CommentOn::Paragraph(p) => CommentAnchor::Paragraph(after(p)?),
                CommentOn::Text { target, find } => CommentAnchor::Text {
                    target: place(target)?,
                    find: find.clone(),
                },
            };
            docx(
                source,
                comment_docx(
                    bytes,
                    source,
                    &DocxComment::new(mark, text.as_str(), by.clone()),
                    limits,
                ),
            )
        }
        Op::DocxParagraph { after: p, text } => {
            let insert = DocxInsert::Paragraph {
                after: after(p)?,
                text: text.clone(),
            };
            docx(source, insert_docx(bytes, source, &insert, limits))
        }
        Op::DocxRow(insert) => docx(source, insert_docx(bytes, source, insert, limits)),
        Op::DocxFill { data, missing } => {
            let fill = FillOptions::default().with_missing(*missing);
            docx(
                source,
                fill_docx_template(bytes, source, data, &fill, limits),
            )
        }
        Op::Xlsx(edit) => office(source, edit_xlsx(bytes, edit, &options)),
        Op::XlsxChart { range, spec } => {
            office(source, embed_xlsx_range_chart(bytes, range, spec, &options))
        }
        Op::Pptx(edit) => office(source, edit_pptx(bytes, edit, &options)),
        Op::PptxChart { slide, spec } => office(
            source,
            embed_pptx_chart(bytes, *slide, None, spec, &options),
        ),
    }
}

/// Resolves all questions against the same revision before applying any edit.
#[inline(never)]
pub fn execute(
    bytes: &[u8],
    source: &str,
    ops: &[Op],
    answers: &BTreeMap<String, String>,
    intent: &str,
) -> Result<Decision, Error> {
    let numbered = |index: usize, error: Error| {
        if ops.len() == 1 {
            error
        } else {
            crate::error::prefix_message(
                error,
                &weavon_ast::join_text!("Operation ", index + 1, ": "),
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
            let id = Sha256Digest::of(
                weavon_data::concat_slices(&[
                    &expected_revision.to_string(),
                    "/",
                    &i.to_string(),
                    "/",
                    intent,
                ])
                .as_bytes(),
            )
            .to_string();
            let candidates: Vec<_> = found
                .iter()
                .map(|s| {
                    let address = weavon_ast::join_text!("b", s.block + 1);
                    (
                        Sha256Digest::of(weavon_ast::join_text!(id, "/", address).as_bytes())
                            .to_string(),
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
            let mut next =
                apply(op, current, source, targets.get(at)).map_err(|e| numbered(index, e))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_docx(paragraphs: &[&str]) -> Vec<u8> {
        let mut cx = Context::native();
        let blocks = paragraphs
            .iter()
            .map(|text| weavon_ast::Block::Para(vec![weavon_ast::Inline::Str((*text).into())]))
            .collect();
        let doc = weavon_ast::Pandoc {
            meta: weavon_ast::Meta::default(),
            blocks,
        };
        let Some(weavon_core::Writer::Binary(writer)) = weavon_docx::writer("docx") else {
            panic!("docx writer missing");
        };
        writer
            .write(&doc, &weavon_core::WriterOptions::default(), &mut cx)
            .unwrap()
    }

    fn replace(target: DocxTarget, find: &str, replace: &str) -> Op {
        Op::DocxReplace {
            target,
            find: find.to_owned(),
            replace: replace.to_owned(),
            all: false,
            track: None,
        }
    }

    #[test]
    fn multi_op_execute_preserves_structured_and_plain_errors_without_nul_markers() {
        let bytes = sample_docx(&["Alpha beta.", "Gamma gamma."]);
        let answers = BTreeMap::new();

        let no_match_ops = [
            replace(DocxTarget::Body, "Alpha", "One"),
            replace(DocxTarget::Body, "Missing", "Two"),
        ];
        let err = execute(&bytes, "doc.docx", &no_match_ops, &answers, "test")
            .err()
            .unwrap();
        let msg = err.message();
        let rec = err.record(&msg, None);
        assert_eq!(rec.code, "E_NO_MATCH");
        assert_eq!(rec.address, Some("doc.docx"));
        assert!(rec.fix.is_some());
        assert_eq!(err.exit_code(), 4);
        assert!(msg.starts_with("Operation 2: "), "{msg}");

        let ambiguous_ops = [
            replace(DocxTarget::Body, "Alpha", "One"),
            replace(
                DocxTarget::Paragraph(Paragraph::Block(NonZeroU32::new(2).unwrap())),
                "gamma",
                "delta",
            ),
        ];
        let bytes_dup = sample_docx(&["Alpha beta.", "gamma and gamma."]);
        let err = execute(&bytes_dup, "doc.docx", &ambiguous_ops, &answers, "test")
            .err()
            .unwrap();
        let msg = err.message();
        let rec = err.record(&msg, None);
        assert_eq!(rec.code, "E_AMBIGUOUS");
        assert_eq!(rec.address, Some("doc.docx"));
        assert!(rec.fix.is_some());
        assert_eq!(err.exit_code(), 6);
        assert!(msg.starts_with("Operation 2: "), "{msg}");

        let stale_ops = [
            replace(DocxTarget::Body, "Alpha", "One"),
            replace(
                DocxTarget::Paragraph(Paragraph::ParaId(999_999)),
                "One",
                "Two",
            ),
        ];
        let err = execute(&bytes, "doc.docx", &stale_ops, &answers, "test")
            .err()
            .unwrap();
        let msg = err.message();
        let rec = err.record(&msg, None);
        assert_eq!(rec.code, "E_ADDRESS_STALE");
        assert!(rec.fix.is_some());
        assert_eq!(err.exit_code(), 4);
        assert!(msg.starts_with("Operation 2: "), "{msg}");

        let plain_ops = [
            replace(DocxTarget::Body, "Alpha", "One"),
            Op::DocxFill {
                data: BTreeMap::new(),
                missing: MissingKeyPolicy::Error,
            },
        ];
        let tpl_bytes = sample_docx(&["Alpha {{missing}}."]);
        let err = execute(&tpl_bytes, "doc.docx", &plain_ops, &answers, "test")
            .err()
            .unwrap();
        let msg = err.message();
        let rec = err.record(&msg, None);
        assert_eq!(rec.code, "E_APP");
        assert_eq!(err.exit_code(), 4);
        assert!(msg.starts_with("Operation 2: "), "{msg}");
        let debug = format!("{err:?}");
        assert!(!debug.contains("\\0"), "{debug}");
        match err {
            Error::App(text) => {
                assert!(text.starts_with("Operation 2: "), "{text}");
                assert!(!text.contains('\0'), "{text:?}");
            }
            other => panic!("expected Error::App, got {other:?}"),
        }
    }

    fn zip_with_document_xml(document_xml: &[u8]) -> Vec<u8> {
        let mut zip = weavon_archive::zip::ArchiveWriter::new();
        zip.write_stored(
            "_rels/.rels",
            br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        )
        .unwrap();
        zip.write_stored("word/document.xml", document_xml).unwrap();
        zip.finish().unwrap()
    }

    #[test]
    fn multi_op_execute_numbers_malformed_docx_reader_errors_in_both_orders() {
        let deep_xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}{}</w:body></w:document>"#,
            "<a>".repeat(200),
            "</a>".repeat(200)
        );
        let fixtures = [
            (
                "invalid-docx",
                b"invalid docx".to_vec(),
                "E_SOME",
                63,
                false,
            ),
            (
                "malformed-xml",
                zip_with_document_xml(b"<w:document><unclosed"),
                "E_SOME",
                63,
                false,
            ),
            (
                "deep-xml",
                zip_with_document_xml(deep_xml.as_bytes()),
                "E_LIMIT",
                64,
                true,
            ),
            (
                "bad-utf8",
                zip_with_document_xml(b"<w:document>\xff</w:document>"),
                "E_FATAL",
                1,
                false,
            ),
        ];
        let answers = BTreeMap::new();
        let block_op = || {
            replace(
                DocxTarget::Paragraph(Paragraph::Block(NonZeroU32::new(1).unwrap())),
                "Hello",
                "Hi",
            )
        };
        let body_op = || replace(DocxTarget::Body, "Absent", "New");

        for (label, bytes, expected_code, expected_exit, expect_fix) in fixtures {
            let single = execute(&bytes, "bad.docx", &[body_op()], &answers, "test")
                .err()
                .unwrap();
            let single_msg = single.message();
            let single_rec = single.record(&single_msg, None);
            assert_eq!(single_rec.code, expected_code, "{label} single");
            assert_eq!(single.exit_code(), expected_exit, "{label} single");
            assert_eq!(single_rec.address, None, "{label} single");
            assert_eq!(single_rec.fix.is_some(), expect_fix, "{label} single");
            assert!(
                !single_msg.starts_with("Operation 1: "),
                "{label} single: {single_msg}"
            );

            for (ops, expected_prefix) in [
                ([block_op(), body_op()], "Operation 2: "),
                ([body_op(), block_op()], "Operation 1: "),
            ] {
                let err = execute(&bytes, "bad.docx", &ops, &answers, "test")
                    .err()
                    .unwrap();
                let msg = err.message();
                let rec = err.record(&msg, None);
                assert_eq!(rec.code, expected_code, "{label} {expected_prefix}");
                assert_eq!(err.exit_code(), expected_exit, "{label} {expected_prefix}");
                assert_eq!(rec.address, None, "{label} {expected_prefix}");
                assert_eq!(rec.fix.is_some(), expect_fix, "{label} {expected_prefix}");
                assert_eq!(
                    msg,
                    format!("{expected_prefix}{single_msg}"),
                    "{label} {expected_prefix}"
                );
                let debug = format!("{err:?}");
                assert!(!debug.contains("\\0"), "{label} {expected_prefix}: {debug}");
            }
        }
    }
}
