//! The text replacement of `weavon_docx::edit`.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod edit_support;

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use edit_support::{Story, docx, fixture, paragraph, text_box_paragraph};
use weavon_archive::ooxml::ReplaceError;
use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_core::locator::Loc;
use weavon_core::revision::{EditChange, Sha256Digest};
use weavon_core::{Context, Reader, ReaderOptions, SourceMap, render_diagnostics_envelope};
use weavon_docx::edit::{
    DocxEditError, DocxEditOutput, DocxIndex, EditScope, EditTarget, StaleAddress, TextEdit,
    edit_docx_text, index_docx,
};

const SOURCE: &str = "deal.docx";
const CLAUSE: &str = "Notice shall be given in writing.";

fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
    let footnote = r#"<w:footnote w:id="1"><w:p w14:paraId="000000E1"><w:r><w:t>Alpha note Delta</w:t></w:r></w:p></w:footnote>"#;
    vec![
        (
            "text-repeated-clause.docx",
            docx(
                &[paragraph("000000A1", CLAUSE), paragraph("000000A2", CLAUSE)].concat(),
                &[],
            ),
        ),
        (
            "text-repeated-clause-inserted.docx",
            docx(
                &[
                    paragraph("000000A0", CLAUSE),
                    paragraph("000000A1", CLAUSE),
                    paragraph("000000A2", CLAUSE),
                ]
                .concat(),
                &[],
            ),
        ),
        (
            "text-duplicate-para-id.docx",
            docx(
                &[
                    paragraph("000000A1", CLAUSE),
                    paragraph("000000A2", CLAUSE),
                    paragraph("000000A1", CLAUSE),
                ]
                .concat(),
                &[],
            ),
        ),
        (
            "text-cross-run.docx",
            docx(
                concat!(
                    r#"<w:p w14:paraId="000000C1">"#,
                    r#"<w:r><w:rPr><w:b/></w:rPr><w:t>Hel</w:t></w:r>"#,
                    r#"<w:r><w:rPr><w:i/></w:rPr><w:t>lo World</w:t></w:r></w:p>"#,
                ),
                &[],
            ),
        ),
        (
            "text-stories.docx",
            docx(
                &[
                    paragraph("000000B1", "Alpha and Alpha in the body."),
                    paragraph("000000B2", "Second paragraph."),
                ]
                .concat(),
                &[
                    Story::Header(&paragraph("000000D1", "Alpha header Gamma")),
                    Story::Footer(&paragraph("000000D2", "Alpha footer")),
                    Story::Footnotes(footnote),
                ],
            ),
        ),
    ]
}

#[test]
fn each_tracked_fixture_is_the_output_of_its_builder() {
    edit_support::check_fixtures(&fixtures());
}

fn limits() -> ArchiveLimits {
    ArchiveLimits::default()
}

fn index(bytes: &[u8]) -> DocxIndex {
    index_docx(bytes, SOURCE, limits()).unwrap()
}

fn edit(bytes: &[u8], edit: &TextEdit) -> Result<DocxEditOutput, DocxEditError> {
    edit_docx_text(bytes, SOURCE, edit, limits())
}

fn block(number: u32) -> EditTarget {
    EditTarget::Block(NonZeroU32::new(number).unwrap())
}

fn texts(bytes: &[u8]) -> Vec<(String, String)> {
    index(bytes)
        .paragraphs
        .iter()
        .map(|p| (p.locator.to_string(), p.text.clone()))
        .collect()
}

fn read_part(bytes: &[u8], path: &str) -> String {
    let data = Archive::open(bytes, limits())
        .unwrap()
        .read(path)
        .unwrap()
        .unwrap();
    String::from_utf8(data).unwrap()
}

fn rows(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(locator, text)| ((*locator).to_owned(), (*text).to_owned()))
        .collect()
}

fn assert_raw_copies(source: &[u8], output: &DocxEditOutput) -> usize {
    let old = Archive::open(source, limits()).unwrap();
    let new = Archive::open(&output.bytes, limits()).unwrap();
    assert_eq!(old.len(), new.len());
    let mut copies = 0;
    for at in 0..old.len() {
        let (a, b) = (old.raw_entry(at).unwrap(), new.raw_entry(at).unwrap());
        assert_eq!(a.name(), b.name());
        let name = String::from_utf8(a.name().to_vec()).unwrap();
        if output.modified_parts.contains(&name) {
            assert_ne!(a.data(), b.data(), "{name} is a modified part");
            continue;
        }
        assert_eq!(a.local_header(), b.local_header(), "local header of {name}");
        assert_eq!(a.data(), b.data(), "data of {name}");
        assert_eq!(
            a.data_descriptor(),
            b.data_descriptor(),
            "data descriptor of {name}"
        );
        copies += 1;
    }
    assert_eq!(copies, output.untouched_entries);
    copies
}

fn stale(error: DocxEditError) -> StaleAddress {
    match error {
        DocxEditError::Stale(stale) => *stale,
        other => panic!("expected a stale address, got {other:?}"),
    }
}

#[test]
fn a_para_id_edits_only_its_clause_also_after_a_clause_is_inserted_above() {
    let source = fixture("text-repeated-clause.docx");
    let clause_digest = Sha256Digest::of(CLAUSE.as_bytes());
    let target = EditTarget::ParaId {
        para_id: 0xA2,
        expect_text_sha256: clause_digest,
    };
    let output = edit(
        &source,
        &TextEdit::new(target.clone(), "in writing", "by email"),
    )
    .unwrap();
    assert_eq!(
        texts(&output.bytes),
        rows(&[
            ("deal.docx#b1", CLAUSE),
            ("deal.docx#b2", "Notice shall be given by email."),
        ])
    );

    let inserted = fixture("text-repeated-clause-inserted.docx");
    let output = edit(
        &inserted,
        &TextEdit::new(target, "in writing", "by email")
            .with_expected_source(Sha256Digest::of(&source)),
    )
    .unwrap();
    assert_eq!(
        texts(&output.bytes),
        rows(&[
            ("deal.docx#b1", CLAUSE),
            ("deal.docx#b2", CLAUSE),
            ("deal.docx#b3", "Notice shall be given by email."),
        ])
    );
    assert_eq!(
        output.receipt.changes,
        vec![EditChange::Replaced {
            locator: "deal.docx#b3".parse().unwrap(),
            before: clause_digest,
            after: Sha256Digest::of(b"Notice shall be given by email."),
        }]
    );
    assert!(output.receipt.moves.is_empty());
}

#[test]
fn a_duplicate_para_id_is_refused_with_each_candidate() {
    let source = fixture("text-duplicate-para-id.docx");
    let target = EditTarget::ParaId {
        para_id: 0xA1,
        expect_text_sha256: Sha256Digest::of(CLAUSE.as_bytes()),
    };
    let stale = stale(edit(&source, &TextEdit::new(target, "writing", "email")).unwrap_err());
    let StaleAddress::DuplicateParaId {
        para_id,
        candidates,
        ..
    } = &stale
    else {
        panic!("expected a duplicate w14:paraId, got {stale:?}");
    };
    assert_eq!(*para_id, 0xA1);
    let candidates: Vec<_> = candidates.iter().map(ToString::to_string).collect();
    assert_eq!(candidates, ["deal.docx#b1", "deal.docx#b3"]);
    let diagnostic = stale.to_diagnostic();
    assert_eq!(diagnostic.diagnostic().code, StaleAddress::CODE);
    assert_eq!(StaleAddress::CODE, "E_ADDRESS_STALE");
    let json = render_diagnostics_envelope(&[diagnostic], &SourceMap::default());
    for candidate in candidates {
        assert!(
            json.contains(&format!(r#""loc":"{candidate}""#)),
            "{candidate} is not a secondary item of {json}"
        );
    }
}

#[test]
fn a_missing_para_id_is_refused() {
    let source = fixture("text-repeated-clause.docx");
    let target = EditTarget::ParaId {
        para_id: 0xB0,
        expect_text_sha256: Sha256Digest::of(CLAUSE.as_bytes()),
    };
    let stale = stale(edit(&source, &TextEdit::new(target, "writing", "email")).unwrap_err());
    assert_eq!(
        stale,
        StaleAddress::MissingParaId {
            para_id: 0xB0,
            loc: loc("deal.docx"),
        }
    );
    assert_eq!(stale.to_diagnostic().diagnostic().code, "E_ADDRESS_STALE");
}

#[test]
fn a_para_id_with_another_text_digest_is_refused() {
    let source = fixture("text-repeated-clause.docx");
    let expected = Sha256Digest::of(b"Notice shall be given orally.");
    let target = EditTarget::ParaId {
        para_id: 0xA2,
        expect_text_sha256: expected,
    };
    let stale = stale(edit(&source, &TextEdit::new(target, "writing", "email")).unwrap_err());
    assert_eq!(
        stale,
        StaleAddress::TextDigest {
            para_id: 0xA2,
            locator: "deal.docx#b2".parse().unwrap(),
            expected,
            actual: Sha256Digest::of(CLAUSE.as_bytes()),
        }
    );
    let diagnostic = stale.to_diagnostic();
    assert_eq!(diagnostic.diagnostic().code, "E_ADDRESS_STALE");
    assert_eq!(
        diagnostic.loc().map(ToString::to_string).as_deref(),
        Some("deal.docx#b2")
    );
}

#[test]
fn a_block_target_needs_the_expected_source_digest() {
    let source = fixture("text-repeated-clause.docx");
    let expected = Sha256Digest::of(b"another source");
    let request = TextEdit::new(block(1), "writing", "email");
    let stale = stale(edit(&source, &request.clone().with_expected_source(expected)).unwrap_err());
    assert_eq!(
        stale,
        StaleAddress::SourceDigest {
            expected,
            actual: Sha256Digest::of(&source),
            loc: loc("deal.docx#b1"),
        }
    );
    assert_eq!(stale.to_diagnostic().diagnostic().code, "E_ADDRESS_STALE");
    let output = edit(
        &source,
        &request.with_expected_source(Sha256Digest::of(&source)),
    )
    .unwrap();
    assert_eq!(texts(&output.bytes)[0].1, "Notice shall be given in email.");
}

#[test]
fn a_match_across_runs_takes_the_formatting_of_its_first_run() {
    let source = fixture("text-cross-run.docx");
    let output = edit(&source, &TextEdit::new(block(1), "Hello", "Greetings")).unwrap();
    let document = read_part(&output.bytes, "word/document.xml");
    assert!(
        document.contains(concat!(
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>Greetings</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve"> World</w:t></w:r>"#,
        )),
        "{document}"
    );
    parse(&document, &XmlLimits::default(), XmlOptions::default()).unwrap();
    assert_eq!(texts(&output.bytes)[0].1, "Greetings World");
}

#[test]
fn a_replacement_of_text_with_itself_gives_the_source_bytes() {
    let source = fixture("text-cross-run.docx");
    let same = TextEdit::new(block(1), "Hello", "Hello");
    let output = edit(&source, &same).unwrap();
    assert_eq!(output.bytes, source);
    assert!(output.modified_parts.is_empty());
    assert!(output.receipt.changes.is_empty());
    assert_eq!(output.receipt.base, output.receipt.result);
    let missing = TextEdit::new(block(1), "Howdy", "Howdy");
    assert_eq!(edit(&source, &missing), Err(DocxEditError::NoMatch));
}

#[test]
fn a_tab_and_a_line_feed_in_the_new_text_are_word_elements() {
    let source = fixture("text-repeated-clause.docx");
    let output = edit(
        &source,
        &TextEdit::new(block(1), "in writing", "in\twriting\nby post"),
    )
    .unwrap();
    let document = read_part(&output.bytes, "word/document.xml");
    assert!(document.contains("<w:tab/>") && document.contains("<w:br/>"));
    assert_eq!(
        texts(&output.bytes),
        rows(&[
            (
                "deal.docx#b1",
                "Notice shall be given in\twriting\nby post."
            ),
            ("deal.docx#b2", CLAUSE),
        ])
    );
}

#[test]
fn each_entry_outside_the_edit_is_a_raw_byte_copy() {
    let source = fixture("text-stories.docx");
    let output = edit(
        &source,
        &TextEdit::new(block(2), "Second", "Next").with_expected_source(Sha256Digest::of(&source)),
    )
    .unwrap();
    assert_eq!(output.modified_parts, ["word/document.xml"]);
    let entries = Archive::open(&source, limits()).unwrap().len();
    assert_eq!(assert_raw_copies(&source, &output), entries - 1);
    let receipt = &output.receipt;
    assert_eq!(receipt.base, index(&source).revision);
    assert_eq!(receipt.result.source_id, SOURCE);
    assert_eq!(receipt.result.digest, Sha256Digest::of(&output.bytes));
    assert_eq!(receipt.result.analysis, receipt.base.analysis);
    assert_eq!(
        receipt.changes,
        vec![EditChange::Replaced {
            locator: "deal.docx#b2".parse().unwrap(),
            before: Sha256Digest::of(b"Second paragraph."),
            after: Sha256Digest::of(b"Next paragraph."),
        }]
    );
    assert!(receipt.moves.is_empty());
}

#[test]
fn a_whole_document_edit_searches_the_parts_of_its_scope() {
    let source = fixture("text-stories.docx");
    let whole = |scope| EditTarget::WholeDocument(scope);

    let output = edit(
        &source,
        &TextEdit::new(whole(EditScope::Body), "Second", "Next"),
    )
    .unwrap();
    assert_eq!(output.modified_parts, ["word/document.xml"]);

    let output = edit(
        &source,
        &TextEdit::new(whole(EditScope::BodyHeadersFooters), "Gamma", "Omega"),
    )
    .unwrap();
    assert_eq!(output.modified_parts, ["word/header1.xml"]);
    assert_raw_copies(&source, &output);
    assert!(read_part(&output.bytes, "word/header1.xml").contains("Alpha header Omega"));

    let request = |scope| TextEdit::new(whole(scope), "Delta", "Epsilon");
    assert_eq!(
        edit(&source, &request(EditScope::BodyHeadersFooters)).unwrap_err(),
        DocxEditError::NoMatch
    );
    let output = edit(&source, &request(EditScope::AllParts)).unwrap();
    assert_eq!(output.modified_parts, ["word/footnotes.xml"]);
    assert_raw_copies(&source, &output);
    assert!(texts(&output.bytes).contains(&(
        "deal.docx/word/footnotes.xml#b1".to_owned(),
        "Alpha note Epsilon".to_owned()
    )));
}

#[test]
fn replace_all_changes_each_match_in_each_part() {
    let source = fixture("text-stories.docx");
    let output = edit(
        &source,
        &TextEdit::new(
            EditTarget::WholeDocument(EditScope::AllParts),
            "Alpha",
            "Beta",
        )
        .with_replace_all(true),
    )
    .unwrap();
    assert_eq!(
        output.modified_parts,
        [
            "word/document.xml",
            "word/header1.xml",
            "word/footer1.xml",
            "word/footnotes.xml"
        ]
    );
    assert_raw_copies(&source, &output);
    assert_eq!(
        texts(&output.bytes),
        rows(&[
            ("deal.docx#b1", "Beta and Beta in the body."),
            ("deal.docx#b2", "Second paragraph."),
            ("deal.docx/word/header1.xml#b1", "Beta header Gamma"),
            ("deal.docx/word/footer1.xml#b1", "Beta footer"),
            ("deal.docx/word/footnotes.xml#b1", "Beta note Delta"),
        ])
    );
    assert_eq!(output.receipt.changes.len(), 4);
}

#[test]
fn many_matches_are_refused_with_each_paragraph_once() {
    let source = fixture("text-stories.docx");
    let error = edit(
        &source,
        &TextEdit::new(
            EditTarget::WholeDocument(EditScope::AllParts),
            "Alpha",
            "Beta",
        ),
    )
    .unwrap_err();
    let DocxEditError::ManyMatches { count, candidates } = error else {
        panic!("expected many matches, got {error:?}");
    };
    assert_eq!(count, 5);
    let candidates: Vec<_> = candidates.iter().map(ToString::to_string).collect();
    assert_eq!(
        candidates,
        [
            "deal.docx#b1",
            "deal.docx/word/header1.xml#b1",
            "deal.docx/word/footer1.xml#b1",
            "deal.docx/word/footnotes.xml#b1",
        ]
    );
}

#[test]
fn a_part_target_edits_only_that_part() {
    let source = fixture("text-stories.docx");
    let output = edit(
        &source,
        &TextEdit::new(EditTarget::Part("word/header1.xml".into()), "Alpha", "Beta"),
    )
    .unwrap();
    assert_eq!(output.modified_parts, ["word/header1.xml"]);
    assert_raw_copies(&source, &output);
    assert_eq!(
        output.receipt.changes,
        vec![EditChange::Replaced {
            locator: "deal.docx/word/header1.xml#b1".parse().unwrap(),
            before: Sha256Digest::of(b"Alpha header Gamma"),
            after: Sha256Digest::of(b"Beta header Gamma"),
        }]
    );
    let error = edit(
        &source,
        &TextEdit::new(EditTarget::Part("word/header9.xml".into()), "Alpha", "Beta"),
    )
    .unwrap_err();
    assert_eq!(
        error,
        DocxEditError::MissingPart {
            part: "word/header9.xml".into()
        }
    );
}

#[test]
fn a_block_target_edits_only_that_paragraph() {
    let source = fixture("text-stories.docx");
    let output = edit(
        &source,
        &TextEdit::new(block(1), "Alpha", "Beta").with_replace_all(true),
    )
    .unwrap();
    assert_eq!(texts(&output.bytes)[0].1, "Beta and Beta in the body.");
    assert_eq!(texts(&output.bytes)[2].1, "Alpha header Gamma");
    assert_eq!(
        edit(&source, &TextEdit::new(block(2), "Alpha", "Beta")).unwrap_err(),
        DocxEditError::NoMatch
    );
    let stale = stale(edit(&source, &TextEdit::new(block(3), "Alpha", "Beta")).unwrap_err());
    assert_eq!(
        stale,
        StaleAddress::MissingBlock {
            block: NonZeroU32::new(3).unwrap(),
            blocks: 2,
            loc: loc("deal.docx#b3"),
        }
    );
}

#[test]
fn an_empty_old_text_and_a_carriage_return_are_refused() {
    let source = fixture("text-stories.docx");
    let body = EditTarget::WholeDocument(EditScope::Body);
    assert_eq!(
        edit(&source, &TextEdit::new(body.clone(), "", "Beta")).unwrap_err(),
        DocxEditError::Replace(ReplaceError::EmptyOld)
    );
    assert_eq!(
        edit(&source, &TextEdit::new(body.clone(), "Second", "Next\r")).unwrap_err(),
        DocxEditError::Replace(ReplaceError::InvalidChar { offset: 4 })
    );
    assert_eq!(
        edit(&source, &TextEdit::new(body, "Zeta", "Beta")).unwrap_err(),
        DocxEditError::NoMatch
    );
}

fn loc(text: &str) -> Loc {
    text.parse().unwrap()
}

fn changed_blocks(output: &DocxEditOutput) -> Vec<String> {
    output
        .receipt
        .changes
        .iter()
        .map(|change| match change {
            EditChange::Replaced { locator, .. } => format!("replaced {locator}"),
            EditChange::Inserted { locator, .. } => format!("inserted {locator}"),
            EditChange::Removed { locator, .. } => format!("removed {locator}"),
            _ => "other".to_owned(),
        })
        .collect()
}

#[test]
fn emptying_a_paragraph_keeps_each_other_paragraph() {
    let source = docx(
        &[
            paragraph("00000001", "First"),
            paragraph("00000002", "Middle"),
            paragraph("00000003", "Last"),
            text_box_paragraph("00000004", "Outer", &paragraph("00000005", "Boxed")),
        ]
        .concat(),
        &[],
    );
    let all = ["First", "Middle", "Last", "Outer", "Boxed"];
    for target in [
        EditTarget::WholeDocument(EditScope::Body),
        EditTarget::Part("word/document.xml".into()),
    ] {
        for (at, old) in all.iter().enumerate() {
            let output = edit(&source, &TextEdit::new(target.clone(), *old, ""))
                .unwrap_or_else(|error| panic!("{target:?} {old}: {error}"));
            let expected: Vec<(String, String)> = all
                .iter()
                .enumerate()
                .map(|(block, text)| {
                    let text = if block == at { "" } else { *text };
                    (format!("deal.docx#b{}", block + 1), text.to_owned())
                })
                .collect();
            assert_eq!(texts(&output.bytes), expected, "{target:?} {old}");
            assert_eq!(
                changed_blocks(&output),
                [format!("replaced deal.docx#b{}", at + 1)]
            );
        }
    }
}

#[test]
fn a_paragraph_that_holds_a_text_box_has_only_its_own_text() {
    let source = docx(
        &text_box_paragraph(
            "00000001",
            "Draft outer",
            &paragraph("00000002", "Draft box"),
        ),
        &[],
    );
    assert_eq!(
        texts(&source),
        rows(&[
            ("deal.docx#b1", "Draft outer"),
            ("deal.docx#b2", "Draft box")
        ])
    );
    let target = |para_id: u32, text: &str| EditTarget::ParaId {
        para_id,
        expect_text_sha256: Sha256Digest::of(text.as_bytes()),
    };
    let once = edit(
        &source,
        &TextEdit::new(target(1, "Draft outer"), "Draft", "Final"),
    )
    .unwrap();
    assert_eq!(
        texts(&once.bytes),
        rows(&[
            ("deal.docx#b1", "Final outer"),
            ("deal.docx#b2", "Draft box")
        ])
    );
    assert_eq!(changed_blocks(&once), ["replaced deal.docx#b1"]);
    let each = edit(
        &source,
        &TextEdit::new(target(1, "Draft outer"), "Draft", "Final").with_replace_all(true),
    )
    .unwrap();
    assert_eq!(texts(&each.bytes), texts(&once.bytes));
    let inner = edit(
        &source,
        &TextEdit::new(target(2, "Draft box"), "Draft", "Final"),
    )
    .unwrap();
    assert_eq!(
        texts(&inner.bytes),
        rows(&[
            ("deal.docx#b1", "Draft outer"),
            ("deal.docx#b2", "Final box")
        ])
    );
    assert_eq!(
        index(&inner.bytes).paragraphs[0].text_sha256,
        index(&source).paragraphs[0].text_sha256
    );
    assert_eq!(changed_blocks(&inner), ["replaced deal.docx#b2"]);
}

#[test]
fn each_stale_address_has_the_loc_of_its_address() {
    let clauses = fixture("text-repeated-clause.docx");
    let duplicate = fixture("text-duplicate-para-id.docx");
    let stories = fixture("text-stories.docx");
    let other = Sha256Digest::of(b"another source");
    let clause = Sha256Digest::of(CLAUSE.as_bytes());
    let para_id = |para_id, expect_text_sha256| EditTarget::ParaId {
        para_id,
        expect_text_sha256,
    };
    let cases = [
        (&clauses, block(1), Some(other), "deal.docx#b1"),
        (
            &clauses,
            EditTarget::WholeDocument(EditScope::Body),
            Some(other),
            "deal.docx",
        ),
        (
            &stories,
            EditTarget::Part("word/header1.xml".into()),
            Some(other),
            "deal.docx/word/header1.xml",
        ),
        (&clauses, block(9), None, "deal.docx#b9"),
        (&clauses, para_id(0xB0, clause), None, "deal.docx"),
        (&duplicate, para_id(0xA1, clause), None, "deal.docx"),
        (&clauses, para_id(0xA2, other), None, "deal.docx#b2"),
    ];
    for (bytes, target, digest, loc) in cases {
        let mut request = TextEdit::new(target.clone(), "writing", "email");
        if let Some(digest) = digest {
            request = request.with_expected_source(digest);
        }
        let stale = stale(edit(bytes, &request).unwrap_err());
        assert_eq!(
            stale
                .to_diagnostic()
                .loc()
                .map(ToString::to_string)
                .as_deref(),
            Some(loc),
            "{target:?} {stale:?}"
        );
    }
}

#[test]
fn many_matches_in_many_paragraphs_name_each_paragraph_once_in_order() {
    const PARAGRAPHS: usize = 3_000;
    let body: String = (1..=PARAGRAPHS)
        .map(|at| paragraph(&format!("{at:08X}"), "x and x"))
        .collect();
    let source = docx(&body, &[]);
    let error = edit(
        &source,
        &TextEdit::new(EditTarget::WholeDocument(EditScope::Body), "x", "y"),
    )
    .unwrap_err();
    let DocxEditError::ManyMatches { count, candidates } = error else {
        panic!("expected many matches, got {error:?}");
    };
    assert_eq!(count, 2 * PARAGRAPHS);
    let expected: Vec<String> = (1..=PARAGRAPHS)
        .map(|at| format!("deal.docx#b{at}"))
        .collect();
    let candidates: Vec<String> = candidates.iter().map(ToString::to_string).collect();
    assert_eq!(candidates, expected);
}

#[test]
fn a_refused_edit_counts_only_the_matches_inside_one_segment() {
    let two_lines = |para_id: &str| {
        format!(
            r#"<w:p w14:paraId="{para_id}" w14:textId="77777777"><w:r><w:t>x</w:t><w:br/><w:t>x</w:t></w:r></w:p>"#
        )
    };
    let split = format!(
        concat!(
            r#"<w:p w14:paraId="00000003" w14:textId="77777777"><w:r><w:t>x</w:t></w:r>"#,
            r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml">"#,
            r#"<v:textbox><w:txbxContent>{}</w:txbxContent></v:textbox></v:shape></w:pict></w:r>"#,
            r#"<w:r><w:t>x</w:t></w:r></w:p>"#,
        ),
        paragraph("00000004", "y")
    );
    let body = [
        two_lines("00000001"),
        two_lines("00000002"),
        split,
        two_lines("00000005"),
    ];
    let source = docx(&body.concat(), &[]);
    assert_eq!(
        texts(&source),
        rows(&[
            ("deal.docx#b1", "x\nx"),
            ("deal.docx#b2", "x\nx"),
            ("deal.docx#b3", "x\nx"),
            ("deal.docx#b4", "y"),
            ("deal.docx#b5", "x\nx"),
        ])
    );
    let error = edit(
        &source,
        &TextEdit::new(EditTarget::WholeDocument(EditScope::Body), "x\nx", "z"),
    )
    .unwrap_err();
    let DocxEditError::ManyMatches { count, candidates } = error else {
        panic!("expected many matches, got {error:?}");
    };
    assert_eq!(count, 3);
    let candidates: Vec<String> = candidates.iter().map(ToString::to_string).collect();
    assert_eq!(candidates, ["deal.docx#b1", "deal.docx#b2", "deal.docx#b5"]);
}

#[test]
fn new_text_across_an_escape_chunk_keeps_each_character() {
    let source = docx(&paragraph("00000001", "Clause"), &[]);
    for length in 4_093..=4_096 {
        for (tail, escaped) in [("]]>", "]]&gt;"), ("é]]>", "é]]&gt;"), ("<&", "&lt;&amp;")] {
            let lead = "a".repeat(length);
            let new = format!("{lead}{tail}");
            let output = edit(
                &source,
                &TextEdit::new(EditTarget::WholeDocument(EditScope::Body), "Clause", &new),
            )
            .unwrap();
            assert_eq!(texts(&output.bytes), rows(&[("deal.docx#b1", &new)]));
            let document = read_part(&output.bytes, "word/document.xml");
            assert!(
                document.contains(&format!(">{lead}{escaped}</w:t>")),
                "{length} {tail}"
            );
            assert!(!document.contains("]]>"), "{length} {tail}");
        }
    }
}

fn docx_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            docx_files(&path, files);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "docx")
        {
            files.push(path);
        }
    }
}

fn read_docx(bytes: &[u8]) -> String {
    let Some(Reader::Binary(reader)) = weavon_docx::reader("docx") else {
        panic!("the DOCX reader is a binary reader");
    };
    let document = reader
        .read(bytes, &ReaderOptions::default(), &mut Context::pure())
        .unwrap();
    format!("{document:?}")
}

#[test]
fn each_tracked_docx_file_takes_a_paragraph_edit() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = crate_dir.ancestors().nth(2).unwrap();
    let mut files = Vec::new();
    for dir in [
        root.join("conformance/fixtures"),
        root.join("benchmarks/inputs"),
        crate_dir.to_path_buf(),
    ] {
        docx_files(&dir, &mut files);
    }
    files.sort();
    assert!(files.len() >= 14, "found {} DOCX files", files.len());
    let mut edited = 0;
    for path in &files {
        let name = path.strip_prefix(root).unwrap_or(path).display();
        let source = std::fs::read(path).unwrap();
        let entries = Archive::open(&source, limits()).unwrap().len();
        let found = index(&source)
            .paragraphs
            .into_iter()
            .filter(|p| p.part_path == "word/document.xml")
            .find_map(|p| {
                let first_line = p.text.split('\n').next()?.to_owned();
                (!first_line.is_empty()).then_some((p.block_number, first_line))
            });
        let Some((block, old)) = found else {
            println!("{name}\t{entries}\t-\tskipped, no paragraph with text");
            continue;
        };
        let new = format!("{old} WeavonEdited");
        let output = edit(
            &source,
            &TextEdit::new(EditTarget::Block(block), old.as_str(), new.as_str())
                .with_replace_all(true),
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(output.modified_parts, ["word/document.xml"], "{name}");
        let untouched = assert_raw_copies(&source, &output);
        assert_eq!(untouched, entries - 1, "{name}");
        read_docx(&source);
        let reread = read_docx(&output.bytes);
        if path.file_name().and_then(|n| n.to_str()) == Some("skippedcontent-warning.docx") {
            assert!(
                index(&output.bytes)
                    .paragraphs
                    .iter()
                    .any(|p| p.text.contains("WeavonEdited")),
                "{name}"
            );
        } else {
            assert!(reread.contains("WeavonEdited"), "{name}");
        }
        println!("{name}\t{entries}\t{untouched}\tedited b{block}");
        edited += 1;
    }
    assert!(edited >= 10, "edited {edited} files");
}
