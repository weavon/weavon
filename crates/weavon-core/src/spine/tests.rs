use serde_json::{Value, json};

use super::*;
use crate::diagnostics::render_diagnostics_envelope;
use crate::revision::{AnalysisId, Receipt};
use crate::spans::SourceMap;

const NOTICE: &str = "Notice shall be given in writing.";

fn locator(text: &str) -> Locator {
    text.parse().unwrap()
}

fn text_sha(text: &str) -> Sha256Digest {
    Sha256Digest::of(text.as_bytes())
}

fn paragraph(para_id: u32) -> NativeAnchor {
    NativeAnchor::DocxParagraph { para_id }
}

fn revision(source: &str, bytes: &str) -> Revision {
    Revision::new(
        source,
        Sha256Digest::of(bytes.as_bytes()),
        AnalysisId::new("1"),
    )
}

fn spine(revision: Revision, parts: Vec<(&str, NativeAnchor, &str)>) -> Spine {
    let source = revision.source_id.clone();
    let mut spine = Spine::new(revision);
    for (part, anchor, text) in parts {
        let entry = SpineEntry::new(locator(&format!("{source}#{part}")), text_sha(text));
        spine.push(entry.with_anchor(anchor)).unwrap();
    }
    spine
}

fn contract(revision: Revision, paragraphs: &[(u32, &str)]) -> Spine {
    let parts = ["b1", "b2", "b3", "b4"].into_iter().zip(paragraphs);
    spine(
        revision,
        parts
            .map(|(part, &(para_id, text))| (part, paragraph(para_id), text))
            .collect(),
    )
}

fn first_revision() -> Spine {
    contract(
        revision("contract.docx", "revision 1"),
        &[(101, NOTICE), (102, NOTICE)],
    )
}

fn second_revision() -> Spine {
    contract(
        revision("contract.docx", "revision 2"),
        &[(103, NOTICE), (101, NOTICE), (102, NOTICE)],
    )
}

fn select_b2_of_the_first_revision() -> Selection {
    Selection::new(
        revision("contract.docx", "revision 1"),
        locator("contract.docx#b2"),
    )
}

fn diagnostic(error: &ResolveError) -> Value {
    let text = render_diagnostics_envelope(&[error.to_diagnostic_entry()], &SourceMap::new());
    let root: Value = serde_json::from_str(&text).unwrap();
    root["diagnostics"][0].clone()
}

fn secondary_locs(diagnostic: &Value) -> Vec<&str> {
    let items = diagnostic["secondary"].as_array().unwrap();
    items
        .iter()
        .map(|item| item["loc"].as_str().unwrap())
        .collect()
}

#[test]
fn a_stale_locator_of_a_repeated_clause_is_refused_with_both_digests() {
    let before = first_revision();
    let after = second_revision();
    let b2 = locator("contract.docx#b2");
    assert_eq!(after.get(&b2).unwrap().content_sha256, text_sha(NOTICE));
    assert_eq!(after.get(&b2).unwrap().anchor, Some(paragraph(101)));

    let error = after
        .resolve(&select_b2_of_the_first_revision(), None)
        .unwrap_err();
    assert!(matches!(*error, ResolveError::StaleRevision { .. }));
    let diagnostic = diagnostic(&error);
    assert_eq!(diagnostic["code"], "E_ADDRESS_STALE");
    assert_eq!(diagnostic["loc"], "contract.docx#b2");
    let message = diagnostic["message"].as_str().unwrap();
    assert!(message.contains(&before.revision().digest.to_string()));
    assert!(message.contains(&after.revision().digest.to_string()));
}

#[test]
fn an_anchor_hint_finds_the_clause_that_moved_and_gives_its_move() {
    let before = first_revision();
    let after = second_revision();
    let hint = before.anchor_hint(&locator("contract.docx#b2")).unwrap();
    assert_eq!(hint, AnchorHint::new(paragraph(102), text_sha(NOTICE)));

    let resolved = after
        .resolve(&select_b2_of_the_first_revision(), Some(&hint))
        .unwrap();
    assert_eq!(resolved.entry.locator, locator("contract.docx#b3"));
    assert_eq!(resolved.entry.anchor, Some(paragraph(102)));
    assert!(resolved.relocated);
    assert_eq!(
        resolved.address_move(),
        Some(AddressMove::new(
            locator("contract.docx#b2"),
            locator("contract.docx#b3")
        ))
    );
}

#[test]
fn an_anchor_hint_is_refused_when_the_text_of_its_clause_changed() {
    let after = contract(
        revision("contract.docx", "revision 2"),
        &[
            (103, NOTICE),
            (101, NOTICE),
            (102, "Notice may be given by email."),
        ],
    );
    let hint = AnchorHint::new(paragraph(102), text_sha(NOTICE));
    let error = after
        .resolve(&select_b2_of_the_first_revision(), Some(&hint))
        .unwrap_err();
    assert!(matches!(
        &*error,
        ResolveError::AnchorContentChanged { anchored, revisions: Some(_), .. }
            if *anchored == locator("contract.docx#b3")
    ));
    let diagnostic = diagnostic(&error);
    assert_eq!(diagnostic["code"], "E_ADDRESS_STALE");
    assert_eq!(diagnostic["loc"], "contract.docx#b2");
    assert_eq!(secondary_locs(&diagnostic), ["contract.docx#b3"]);
}

#[test]
fn a_duplicate_anchor_is_refused_and_the_diagnostic_lists_each_candidate() {
    let after = contract(
        revision("contract.docx", "revision 2"),
        &[(103, NOTICE), (101, NOTICE), (102, NOTICE), (102, NOTICE)],
    );
    let hint = AnchorHint::new(paragraph(102), text_sha(NOTICE));
    let error = after
        .resolve(&select_b2_of_the_first_revision(), Some(&hint))
        .unwrap_err();
    let expected = [locator("contract.docx#b3"), locator("contract.docx#b4")];
    assert!(matches!(
        &*error,
        ResolveError::AnchorDuplicate { candidates, .. } if *candidates == expected
    ));
    let diagnostic = diagnostic(&error);
    assert_eq!(diagnostic["code"], "E_ADDRESS_STALE");
    assert_eq!(diagnostic["loc"], "contract.docx#b2");
    assert_eq!(
        secondary_locs(&diagnostic),
        ["contract.docx#b3", "contract.docx#b4"]
    );
}

#[test]
fn a_current_selection_is_refused_when_its_anchor_names_a_different_part() {
    let spine = second_revision();
    let b1 = locator("contract.docx#b1");
    let selection = Selection::new(spine.revision().clone(), b1.clone());

    let other = spine.anchor_hint(&locator("contract.docx#b3")).unwrap();
    let error = spine.resolve(&selection, Some(&other)).unwrap_err();
    assert!(matches!(
        &*error,
        ResolveError::AnchorMismatch { anchored, .. } if *anchored == locator("contract.docx#b3")
    ));
    assert_eq!(error.code(), "E_ADDRESS_STALE");
    assert_eq!(secondary_locs(&diagnostic(&error)), ["contract.docx#b3"]);

    let changed = AnchorHint::new(paragraph(103), text_sha("An older text."));
    let error = spine.resolve(&selection, Some(&changed)).unwrap_err();
    assert!(matches!(
        *error,
        ResolveError::AnchorContentChanged {
            revisions: None,
            ..
        }
    ));
    assert_eq!(secondary_locs(&diagnostic(&error)), Vec::<&str>::new());

    let own = spine.anchor_hint(&b1).unwrap();
    let resolved = spine.resolve(&selection, Some(&own)).unwrap();
    assert_eq!(resolved.entry.locator, b1);
    assert!(!resolved.relocated);
    assert_eq!(resolved.address_move(), None);
}

#[test]
fn a_missing_anchor_is_refused_and_no_neighbour_is_used() {
    let spine = second_revision();
    let hint = AnchorHint::new(paragraph(999), text_sha(NOTICE));

    let error = spine
        .resolve(&select_b2_of_the_first_revision(), Some(&hint))
        .unwrap_err();
    assert!(matches!(
        *error,
        ResolveError::AnchorMissing {
            revisions: Some(_),
            ..
        }
    ));
    assert_eq!(error.code(), "E_ADDRESS_STALE");

    let current = Selection::new(spine.revision().clone(), locator("contract.docx#b2"));
    let error = spine.resolve(&current, Some(&hint)).unwrap_err();
    assert!(matches!(
        *error,
        ResolveError::AnchorMissing {
            revisions: None,
            ..
        }
    ));
    let diagnostic = diagnostic(&error);
    assert_eq!(diagnostic["loc"], "contract.docx#b2");
    assert_eq!(secondary_locs(&diagnostic), Vec::<&str>::new());
}

#[test]
fn a_new_analysis_of_the_same_bytes_makes_the_locator_stale() {
    let digest = Sha256Digest::of(b"revision 1");
    let reanalyzed = Revision::new("contract.docx", digest, AnalysisId::new("2"));
    let spine = contract(reanalyzed, &[(101, NOTICE), (102, NOTICE)]);
    let selection = select_b2_of_the_first_revision();
    assert_eq!(selection.revision.digest, spine.revision().digest);

    let error = spine.resolve(&selection, None).unwrap_err();
    assert!(matches!(*error, ResolveError::StaleRevision { .. }));
    let message = error.to_string();
    assert!(message.contains("analysis 1,"), "{message}");
    assert!(message.contains("analysis 2."), "{message}");

    let changed = AnchorHint::new(paragraph(102), text_sha("An older text."));
    let error = spine.resolve(&selection, Some(&changed)).unwrap_err();
    assert!(matches!(*error, ResolveError::AnchorContentChanged { .. }));

    let hint = AnchorHint::new(paragraph(102), text_sha(NOTICE));
    let resolved = spine.resolve(&selection, Some(&hint)).unwrap();
    assert_eq!(resolved.entry.locator, locator("contract.docx#b2"));
    assert!(resolved.relocated);
    assert_eq!(resolved.address_move(), None);
}

#[test]
fn a_selection_of_an_unknown_locator_or_another_source_is_not_found() {
    let spine = second_revision();
    let unknown = Selection::new(spine.revision().clone(), locator("contract.docx#b9"));
    let error = spine.resolve(&unknown, None).unwrap_err();
    assert!(matches!(*error, ResolveError::NotFound { .. }));
    let diagnostic = diagnostic(&error);
    assert_eq!(diagnostic["code"], "E_LOCATOR_NOT_FOUND");
    assert_eq!(diagnostic["loc"], "contract.docx#b9");

    let other = Selection::new(
        revision("other.docx", "revision 1"),
        locator("other.docx#b2"),
    );
    let hint = AnchorHint::new(paragraph(102), text_sha(NOTICE));
    let error = spine.resolve(&other, Some(&hint)).unwrap_err();
    assert!(matches!(*error, ResolveError::NotFound { .. }));
}

#[test]
fn the_expected_digest_of_a_selection_must_match_the_text_of_its_part() {
    let spine = second_revision();
    let b2 = locator("contract.docx#b2");
    let selection = Selection::new(spine.revision().clone(), b2.clone());

    let wrong = selection
        .clone()
        .with_expected_digest(text_sha("Other text."));
    let error = spine.resolve(&wrong, None).unwrap_err();
    assert!(matches!(*error, ResolveError::ContentChanged { .. }));
    assert_eq!(error.code(), "E_ADDRESS_STALE");

    let right = selection.with_expected_digest(text_sha(NOTICE));
    assert_eq!(spine.resolve(&right, None).unwrap().entry.locator, b2);
}

#[test]
fn a_spine_refuses_a_second_part_at_a_locator_and_a_part_of_another_source() {
    let b1 = locator("contract.docx#b1");
    let mut spine = Spine::new(revision("contract.docx", "revision 1"));
    assert!(spine.is_empty());
    spine
        .push(SpineEntry::new(b1.clone(), text_sha(NOTICE)))
        .unwrap();

    assert_eq!(
        spine.push(SpineEntry::new(b1.clone(), text_sha("Other text."))),
        Err(SpineError::DuplicateLocator {
            locator: b1.clone()
        })
    );
    assert_eq!(
        spine.push(SpineEntry::new(locator("other.docx#b2"), text_sha(NOTICE))),
        Err(SpineError::OtherSource {
            locator: locator("other.docx#b2"),
            source_id: "contract.docx".to_owned(),
        })
    );
    assert_eq!(spine.len(), 1);
    assert_eq!(spine.get(&b1).unwrap().content_sha256, text_sha(NOTICE));
}

#[test]
fn a_spine_keeps_each_part_with_a_duplicate_anchor_and_gives_it_no_hint() {
    let spine = contract(
        revision("contract.docx", "revision 3"),
        &[(102, NOTICE), (101, "Other text."), (102, NOTICE)],
    );
    let anchored: Vec<String> = spine
        .entries_with_anchor(&paragraph(102))
        .iter()
        .map(|entry| entry.locator.to_string())
        .collect();
    assert_eq!(anchored, ["contract.docx#b1", "contract.docx#b3"]);
    assert_eq!(spine.anchor_hint(&locator("contract.docx#b1")), None);
    assert_eq!(
        spine.anchor_hint(&locator("contract.docx#b2")),
        Some(AnchorHint::new(paragraph(101), text_sha("Other text.")))
    );
    assert_eq!(spine.anchor_hint(&locator("contract.docx#b4")), None);
}

#[test]
fn an_id_in_two_documents_or_a_shape_on_two_slides_is_two_anchors() {
    let html = |document: &str| NativeAnchor::HtmlId {
        document: Some(document.to_owned()),
        id: "intro".to_owned(),
    };
    let book = spine(
        revision("book.epub", "v1"),
        vec![
            ("b1", html("ch1.xhtml"), "One"),
            ("b2", html("ch2.xhtml"), "Two"),
        ],
    );
    assert!(book.anchor_hint(&locator("book.epub#b1")).is_some());
    assert!(book.anchor_hint(&locator("book.epub#b2")).is_some());

    let shape = |slide_id| NativeAnchor::PptxShape {
        slide_id,
        shape_id: 2,
    };
    let deck = spine(
        revision("deck.pptx", "v1"),
        vec![
            ("p1/b1", shape(256), "Title"),
            ("p2/b1", shape(257), "Title"),
            ("p2/b2", shape(257), "Copy"),
        ],
    );
    assert!(deck.anchor_hint(&locator("deck.pptx#p1/b1")).is_some());
    assert_eq!(deck.anchor_hint(&locator("deck.pptx#p2/b1")), None);
}

#[test]
fn each_anchor_kind_writes_the_same_json_with_escaped_control_characters() {
    let digest = text_sha(NOTICE);
    let cases = [
        (
            paragraph(0x1A2B_3C4D),
            r#"{"kind":"docx_paragraph","value":{"para_id":439041101}"#,
        ),
        (
            NativeAnchor::PptxShape {
                slide_id: 256,
                shape_id: 4,
            },
            r#"{"kind":"pptx_shape","value":{"slide_id":256,"shape_id":4}"#,
        ),
        (
            NativeAnchor::HtmlId {
                document: Some("OEBPS/ch\u{7f}1.xhtml".to_owned()),
                id: "a\"b\\c\u{0}\u{1f}\n".to_owned(),
            },
            r#"{"kind":"html_id","value":{"document":"OEBPS/ch\u007f1.xhtml","id":"a\"b\\c\u0000\u001f\n"}"#,
        ),
        (
            NativeAnchor::HtmlId {
                document: None,
                id: "intro".to_owned(),
            },
            r#"{"kind":"html_id","value":{"id":"intro"}"#,
        ),
        (
            NativeAnchor::XlsxName {
                name: "Totals\u{85}".to_owned(),
            },
            r#"{"kind":"xlsx_name","value":{"name":"Totals\u0085"}"#,
        ),
    ];
    for (anchor, prefix) in cases {
        let hint = AnchorHint::new(anchor.clone(), digest);
        let text = hint.to_json();
        assert_eq!(text, format!(r#"{prefix},"content_sha256":"{digest}"}}"#));
        assert_eq!(text, hint.clone().to_json());
        let root: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(root["content_sha256"], digest.to_string());
        if let NativeAnchor::HtmlId { id, .. } = &anchor {
            assert_eq!(root["value"]["id"], id.as_str());
        }
    }
}

#[test]
fn the_moves_of_each_anchor_kind_go_into_a_receipt() {
    let html = NativeAnchor::HtmlId {
        document: None,
        id: "terms".to_owned(),
    };
    let shape = NativeAnchor::PptxShape {
        slide_id: 256,
        shape_id: 4,
    };
    let name = NativeAnchor::XlsxName {
        name: "Totals".to_owned(),
    };
    let pairs = [
        (first_revision(), second_revision()),
        (
            spine(
                revision("page.html", "v1"),
                vec![("b1", html.clone(), "Terms")],
            ),
            spine(
                revision("page.html", "v2"),
                vec![("b1", paragraph(1), "New"), ("b2", html, "Terms")],
            ),
        ),
        (
            spine(
                revision("deck.pptx", "v1"),
                vec![("p1/b1", shape.clone(), "Title")],
            ),
            spine(revision("deck.pptx", "v2"), vec![("p2/b1", shape, "Title")]),
        ),
        (
            spine(
                revision("book.xlsx", "v1"),
                vec![("Sales/A1:B2", name.clone(), "1")],
            ),
            spine(
                revision("book.xlsx", "v2"),
                vec![("Sales/A2:B3", name, "1")],
            ),
        ),
    ];
    let moves: Vec<Value> = pairs
        .iter()
        .map(|(before, after)| {
            let mut receipt = Receipt::new(before.revision().clone(), after.revision().clone());
            receipt.moves = before.diff_moves(after);
            let root: Value = serde_json::from_str(&receipt.to_json()).unwrap();
            root["moves"].clone()
        })
        .collect();
    assert_eq!(
        moves,
        [
            json!([
                {"old": "contract.docx#b1", "new": "contract.docx#b2"},
                {"old": "contract.docx#b2", "new": "contract.docx#b3"}
            ]),
            json!([{"old": "page.html#b1", "new": "page.html#b2"}]),
            json!([{"old": "deck.pptx#p1/b1", "new": "deck.pptx#p2/b1"}]),
            json!([{"old": "book.xlsx#Sales/A1:B2", "new": "book.xlsx#Sales/A2:B3"}]),
        ]
    );
}

#[test]
fn a_part_whose_anchor_is_repeated_on_either_side_has_no_move() {
    let before = first_revision();
    let after = contract(
        revision("contract.docx", "revision 2"),
        &[(103, NOTICE), (101, NOTICE), (102, NOTICE), (102, NOTICE)],
    );
    assert_eq!(
        before.diff_moves(&after),
        [AddressMove::new(
            locator("contract.docx#b1"),
            locator("contract.docx#b2")
        )]
    );
    assert_eq!(
        after.diff_moves(&before),
        [AddressMove::new(
            locator("contract.docx#b2"),
            locator("contract.docx#b1")
        )]
    );
}
