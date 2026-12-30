//! The bytes of a resolution, and the edits that cannot be made at all.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a broken fixture stops the test"
)]

mod common;

use common::*;
use weavon_resolve::resolution::{
    AmbiguityCode, AskResolution, BlockKind, Candidate, CellNumber, CellValue, CheckboxValue,
    CommandKind, EditOp, Envelope, FillField, FillFieldValue, Precondition, RefusalReason,
    RefusedResolution, Resolution, ResolutionError, SourceBlockFormat, UniqueResolution,
};
use weavon_resolve::{
    CellSelection, Evidence, LocatorError, NonEmpty, QuoteExcerpt, RuleId, SingleCellRef,
};

fn quote(locator: &str, words: &str) -> NonEmpty<Evidence> {
    let at = at(locator, 0x0f);
    NonEmpty::new(Evidence {
        source_digest: at.revision().digest,
        at,
        rule: RuleId::new("fill.geometry_label_exact").unwrap(),
        quote_excerpt: QuoteExcerpt::new(words).unwrap(),
        note: None,
    })
}

fn fill(name: &str, value: FillFieldValue) -> Result<FillField, ResolutionError> {
    FillField::new(at("w9.pdf#p1/b4", 0x0f), value, Some(text(name)))
}

fn unchanged(locator: &str) -> NonEmpty<Precondition> {
    NonEmpty::new(Precondition::unchanged(&at(locator, 0x0f)))
}

#[test]
fn a_resolution_has_one_canonical_form() {
    let digest = "0f".repeat(32);
    let revision = format!(
        r#"{{"source_id":"w9.pdf","digest":"{digest}","analysis":{{"segmentation_version":"understand-3"}}}}"#
    );
    let at_field = format!(r#"{{"locator":"w9.pdf#p1/b4","revision":{revision}}}"#);
    let op = fill("EIN", FillFieldValue::Text("12-3456789".into())).unwrap();
    let unique = UniqueResolution::new(
        op.into(),
        quote("w9.pdf#p1/b4", "EIN"),
        unchanged("w9.pdf#p1/b4"),
    );
    let envelope = Envelope {
        command: Some(CommandKind::Fill),
        request_id: Some(text("req-1")),
    };
    let json = Resolution::Unique(Box::new(unique.unwrap())).to_json(&envelope);
    let expected = format!(
        concat!(
            r#"{{"schema":"weavon.resolution","schema_version":"1.0","outcome":"unique","#,
            r#""command":"fill","request_id":"req-1","op":{{"op":"fill-field","at":{at},"#,
            r#""field_kind":"text","field_name":"EIN","value":"12-3456789"}},"#,
            r#""evidence":[{{"at":{at},"rule":"fill.geometry_label_exact","#,
            r#""quote_excerpt":"EIN","source_digest":"{digest}"}}],"preconditions":[{revision}]}}"#,
            "\n"
        ),
        at = at_field,
        digest = digest,
        revision = revision,
    );
    assert_eq!(json, expected);

    let refused = RefusedResolution::new(RefusalReason::NoMatch, text("No field"), None);
    assert_eq!(
        Resolution::Refused(Box::new(refused)).to_json(&Envelope::default()),
        concat!(
            r#"{"schema":"weavon.resolution","schema_version":"1.0","outcome":"refused","#,
            r#""reason":"no_match","error_code":"E_NO_MATCH","message":"No field"}"#,
            "\n"
        )
    );
}

#[test]
fn a_range_is_not_a_cell() {
    for range in ["sheet.xlsx#Data/B5:F900", "sheet.xlsx#Data/B5:B5"] {
        let error = range.parse::<SingleCellRef>().unwrap_err();
        assert_eq!(error, LocatorError::NotASingleCell);
    }
    let cell: SingleCellRef = "sheet.xlsx#Data/B5".parse().unwrap();
    assert!(CellSelection::new(&cell, revision("sheet.xlsx", 1)).is_ok());
    assert!(CellSelection::new(&cell, revision("other.xlsx", 1)).is_err());
    assert!(CellNumber::new(f64::NAN).is_none());
    assert!(CellNumber::new(f64::INFINITY).is_none());
}

#[test]
fn a_checkbox_is_checked_or_unchecked() {
    assert_eq!("checked".parse(), Ok(CheckboxValue::Checked));
    assert_eq!("unchecked".parse(), Ok(CheckboxValue::Unchecked));
    for bad in ["maybe", "true", "Checked", "", " checked"] {
        assert!(bad.parse::<CheckboxValue>().is_err(), "{bad}");
    }
}

#[test]
fn no_edit_can_sign() {
    let text_value = || FillFieldValue::Text("/s/ Jane Doe".into());
    for (name, value) in [
        ("Signature of taxpayer", text_value()),
        (
            "Signature of taxpayer",
            FillFieldValue::Text("Jane Doe".into()),
        ),
        (
            "I authorize the release of records",
            FillFieldValue::Checkbox(CheckboxValue::Checked),
        ),
        ("Initial here", FillFieldValue::Text("JD".into())),
        ("Date signed", FillFieldValue::Date(text("2026-12-25"))),
    ] {
        let error = fill(name, value).unwrap_err();
        assert!(
            matches!(error, ResolutionError::AttestationTarget { .. }),
            "{name}"
        );
    }
    assert_eq!(
        fill("Line 9", text_value()),
        Err(ResolutionError::SignatureValue)
    );

    let harmless = fill("Field 12", FillFieldValue::Text("Yes".into())).unwrap();
    let oath = quote(
        "w9.pdf#p1/b4",
        "I declare under penalty of perjury that this is true.",
    );
    let error = UniqueResolution::new(
        harmless.clone().into(),
        oath.clone(),
        unchanged("w9.pdf#b1"),
    );
    assert!(matches!(
        error,
        Err(ResolutionError::AttestationTarget { .. })
    ));
    let error = Candidate::new(text("a"), harmless.into(), oath, text("Yes"));
    assert!(matches!(
        error,
        Err(ResolutionError::AttestationTarget { .. })
    ));
}

fn delete() -> EditOp {
    EditOp::DeleteBlock {
        at: at("w9.pdf#b4", 0x0f),
    }
}

#[test]
fn an_edit_names_the_state_of_its_file() {
    let evidence = || quote("w9.pdf#b4", "Old clause");
    let unrelated = NonEmpty::new(Precondition(revision("other.pdf", 1)));
    assert_eq!(
        UniqueResolution::new(delete(), evidence(), unrelated.clone()),
        Err(ResolutionError::UnrelatedPrecondition)
    );
    let extra = unchanged("w9.pdf#b4").and(unrelated.first().clone());
    assert_eq!(
        UniqueResolution::new(delete(), evidence(), extra),
        Err(ResolutionError::UnrelatedPrecondition)
    );
    let older = NonEmpty::new(Precondition(revision("w9.pdf", 1)));
    assert_eq!(
        UniqueResolution::new(delete(), evidence(), older),
        Err(ResolutionError::TargetRevisionConflict)
    );
}

#[test]
fn an_edit_runs_only_on_an_unchanged_file() {
    let unique = UniqueResolution::new(
        delete(),
        quote("w9.pdf#b4", "Old clause"),
        unchanged("w9.pdf#b4"),
    )
    .unwrap();
    let live = [revision("w9.pdf", 0x0f)];
    assert_eq!(unique.verify(&live).unwrap().op(), unique.op());
    for changed in [vec![revision("w9.pdf", 1)], Vec::new()] {
        let refusal = unique.verify(&changed).unwrap_err();
        assert_eq!(refusal.reason, RefusalReason::StaleRevision);
    }
}

#[test]
fn a_question_has_different_candidates() {
    let candidate = |id: &str| {
        let evidence = quote("w9.pdf#b4", "Old clause");
        Candidate::new(text(id), delete(), evidence, text("Delete it")).unwrap()
    };
    let ask = |candidates: Vec<Candidate>| {
        let candidates = NonEmpty::from_vec(candidates).unwrap();
        let code = Some(AmbiguityCode::MultipleMatches);
        AskResolution::new(text("Which one"), code, candidates)
    };
    let same = ask(vec![candidate("a"), candidate("a")]);
    assert_eq!(same, Err(ResolutionError::DuplicateCandidate));
    for other in ["a", "c"] {
        let conflicting = candidate("a").with_conflicts([text(other)]);
        let result = ask(vec![conflicting, candidate("b")]);
        assert_eq!(result, Err(ResolutionError::UnknownConflict));
    }
    let conflicting = candidate("a").with_conflicts([text("b")]);
    assert!(ask(vec![conflicting, candidate("b")]).is_ok());
}

#[test]
fn each_refusal_has_its_own_code() {
    let codes: std::collections::BTreeSet<&str> = RefusalReason::ALL
        .iter()
        .map(|reason| reason.error_code())
        .collect();
    assert_eq!(codes.len(), 12);
    assert_eq!(RefusalReason::StaleCache.as_str(), "stale_cache");
    assert_eq!(RefusalReason::StaleCache.error_code(), "E_STALE_CACHE");
    assert_eq!(BlockKind::ALL.len(), 14);
    assert_eq!(SourceBlockFormat::ALL.len(), 10);
    assert_eq!(BlockKind::Figure.as_str(), "figure");
}

#[test]
fn a_cell_value_is_written_with_its_type() {
    let cell: SingleCellRef = "sheet.xlsx#Data/B5".parse().unwrap();
    for (value, expected) in [
        (CellValue::Empty, r#""value_type":"empty"}"#),
        (
            CellValue::Bool(true),
            r#""value_type":"bool","value":true}"#,
        ),
        (
            CellValue::Number(CellNumber::new(42.5).unwrap()),
            r#""value_type":"number","value":42.5}"#,
        ),
        (
            CellValue::Text("a\"b".into()),
            r#""value_type":"text","value":"a\"b"}"#,
        ),
    ] {
        let op = EditOp::SetCell {
            at: CellSelection::new(&cell, revision("sheet.xlsx", 0x0f)).unwrap(),
            value,
            number_format: None,
            quantity_id: None,
        };
        let evidence = quote("sheet.xlsx#Data/B5", "0");
        let unique = UniqueResolution::new(op, evidence, unchanged("sheet.xlsx#Data/B5"));
        let json = Resolution::Unique(Box::new(unique.unwrap())).to_json(&Envelope::default());
        assert!(json.contains(expected), "{json}");
    }
}

fn replace(locator: &str, find: &str, replacement: &str) -> EditOp {
    EditOp::ReplaceText {
        at: at(locator, 0x0f),
        find: text(find),
        replace: replacement.into(),
        track_changes: None,
    }
}

#[test]
fn all_edit_paths_reject_attestation_prompts() {
    let page = "w9.pdf#p1";
    let reject = |op: EditOp, words: &str| {
        let evidence = quote(page, words);
        let pre = NonEmpty::new(Precondition::unchanged(op.target()));
        let errors = [
            UniqueResolution::new(op.clone(), evidence.clone(), pre).unwrap_err(),
            Candidate::new(text("a"), op, evidence, text("Update")).unwrap_err(),
        ];
        for error in errors {
            assert!(matches!(
                error,
                ResolutionError::AttestationTarget { .. } | ResolutionError::SignatureValue
            ));
        }
    };
    for prompt in [
        "Sign here",
        "/s/ Jane",
        "Jane /S/ Doe",
        "-/s/ Ann",
        "signaturedate[0]",
        "SiGnAtUrE",
        "certified2by",
        "DATESIGNED",
        "Authorized by",
        "Certified by",
        "Certified that",
        "Initial each page",
        "Initial",
        "Please initial",
        "I accept the terms and conditions",
        "agree to these conditions",
        "signaturer",
        "certifier",
        "declare",
        "penalty",
        "attesting",
        "acknowledge and agree",
        "SSNSignature2",
        "éSign",
    ] {
        reject(replace(page, prompt, "Ann"), "Name");
        reject(replace(page, "Name", prompt), "Name");
        reject(replace(page, "Name", "Ann"), prompt);
        reject(
            fill("Name", FillFieldValue::Text("Ann".into()))
                .unwrap()
                .into(),
            prompt,
        );
        assert!(
            fill("Name", FillFieldValue::Text(prompt.into())).is_err(),
            "{prompt}"
        );
        assert!(
            fill(prompt, FillFieldValue::Text("Ann".into())).is_err(),
            "{prompt}"
        );
    }
    let loc = "taxpayer_signature.pdf#p1";
    reject(replace(loc, "Name", "Ann"), "Name");
    assert!(FillField::new(at(loc, 1), FillFieldValue::Text("Ann".into()), None).is_err());
}

#[test]
fn ordinary_titles_and_middle_initials_are_editable() {
    let page = "Certified_Mail.pdf#p1";
    for label in [
        "Certified Summary of Federal Service",
        "Certified Mail",
        "Middle initial",
    ] {
        let op = replace(page, label, "Ann");
        let evidence = quote(page, label);
        let unique = UniqueResolution::new(op.clone(), evidence.clone(), unchanged(page)).unwrap();
        assert!(
            unique
                .verify(&[revision("Certified_Mail.pdf", 0x0f)])
                .is_ok()
        );
        assert!(Candidate::new(text("a"), op, evidence, text("Update")).is_ok());
        assert!(fill(label, FillFieldValue::Text("Ann".into())).is_ok());
    }
}

#[test]
fn evidence_preconditions_bind_the_file_and_digest_of_the_selection() {
    let mut evidence = quote("data.pdf#p1", "Name").first().clone();
    evidence.source_digest = revision("other.pdf", 9).digest;
    for (name, digest) in [("data.pdf", 9), ("other.pdf", 9), ("other.pdf", 0x0f)] {
        let pre = unchanged("w9.pdf#b4").and(Precondition(revision(name, digest)));
        assert_eq!(
            UniqueResolution::new(delete(), NonEmpty::new(evidence.clone()), pre),
            Err(ResolutionError::UnrelatedPrecondition)
        );
    }
    let pre = unchanged("w9.pdf#b4").and(Precondition(revision("data.pdf", 0x0f)));
    assert!(UniqueResolution::new(delete(), NonEmpty::new(evidence), pre).is_ok());
}

#[test]
fn escaped_file_names_match_the_wire_source() {
    for name in ["a%23b.pdf", "a%2523b.pdf", "100%25.pdf"] {
        let loc = format!("{name}#p1");
        let edit = UniqueResolution::new(
            replace(&loc, "Name", "Ann"),
            quote(&loc, "Name"),
            unchanged(&loc),
        )
        .unwrap();
        let json = Resolution::Unique(Box::new(edit)).to_json(&Envelope::default());
        assert!(json.contains(&format!(r#""source_id":"{name}""#)));
        assert!(json.contains(&format!(r#""locator":"{loc}""#)));
    }
    assert!(
        weavon_resolve::Selection::new("a%23b.pdf#p1".parse().unwrap(), revision("a#b.pdf", 1))
            .is_err()
    );
}
