//! Checks the resolution rules for amendment clauses.

mod common;

use common::{
    amendment, base, date, document, numbered, outline, quote, quote_in, redesignate, refusal,
    remove, replace_attachment, revise, revise_part, run, text_of,
};
use weavon_current_engine::{
    Consolidation, EditOp, Extent, Occurrences, Outcome, Reference, Removal, consolidate,
};

const TERMS: &str = "1. Price. The fee is ten.\r\n2. Term. One year.\r\n";

fn replacement(clause: &str) -> weavon_current_engine::Instruction {
    quote(clause, "Section 1", "ten", "twenty")
}

fn cases() -> Vec<(Consolidation, &'static str)> {
    let mut results = Vec::new();
    let normal = "Replace \"ten\" with \"twenty\".";
    let make = |name, clause| amendment(name, "2026-01-02", vec![replacement(clause)]);
    let resolve = |name, change| consolidate(&base(name, TERMS), &[change], date("2026-02-01"));
    for prompt in [
        "dateSigned",
        "PDFSignature1",
        "DATESIGNED",
        "certifier_signature",
        "Jane /S/ Doe",
        "initial each page",
        "acknowledge and agree",
        "agree to these terms",
        "certified by",
        "accept the conditions",
        "please initial",
        "initial 2 here",
        "SiGnaTure",
        "sworn",
    ] {
        let clause = format!("{prompt}. {normal}");
        results.push((
            run(TERMS, vec![replacement(&clause)]),
            "E_SIGNATURE_FORBIDDEN",
        ));
    }
    for allowed in [
        "Middle initial",
        "Certified Mail",
        "Certified Summary of Federal Service",
        "assignment",
    ] {
        results.push((
            run(TERMS, vec![replacement(&format!("{allowed}. {normal}"))]),
            "unique",
        ));
    }
    for field in ["initial", "consent", "attestation", "-/s/ Ann"] {
        let clause = format!("Replace \"ten\" with \"{field}\".");
        results.push((
            run(TERMS, vec![quote(&clause, "Section 1", "ten", field)]),
            "E_SIGNATURE_FORBIDDEN",
        ));
    }
    let two = "1. Fee. Pay ten.\nEXHIBIT A\n1. Fee. Pay ten.\n";
    results.push((
        run(
            two,
            vec![replacement("Witness. Replace \"ten\" with \"twenty\".")],
        ),
        "E_SIGNATURE_FORBIDDEN",
    ));
    results.push((run(two, vec![replacement(normal)]), "E_AMBIGUOUS"));
    results.push((
        resolve("mySignature.txt", make("new.txt", normal)),
        "E_SIGNATURE_FORBIDDEN",
    ));
    results.push((
        resolve("base.txt", make("base.txt", normal)),
        "E_AMENDMENT_ORDER",
    ));
    results.push((
        resolve("base.txt", numbered(2, make("new.txt", normal))),
        "E_AMENDMENT_ORDER",
    ));
    results.push((
        run(
            TERMS,
            vec![replacement("Replace \"often\" with \"twenty\".")],
        ),
        "E_SOURCE_MISSING",
    ));
    results.push((
        run(
            TERMS,
            vec![replacement("Replace \"ten\" with \"twenty-five\".")],
        ),
        "E_SOURCE_MISSING",
    ));
    let mut unrelated = make("change.txt", "Replace \"ten\" with \"eleven\".");
    unrelated.document = document(
        "change.txt",
        "Replace \"ten\" with \"eleven\".\nSection 2 has twenty days.",
    );
    results.push((resolve("base.txt", unrelated), "E_SOURCE_MISSING"));
    for notice in [
        "could not be incorporated",
        "inaccurate amendatory instruction",
    ] {
        results.push((
            run(TERMS, vec![replacement(&format!("{notice}. {normal}"))]),
            "E_NO_MATCH",
        ));
    }
    let closing =
        "1. Term. Two years.\nIN WITNESS WHEREOF, the parties execute this agreement.\nJane Doe\n";
    let instruction = quote_in(
        "Replace \"Jane\" with \"John\".",
        Reference::Document,
        Occurrences::One,
        "Jane",
        "John",
    );
    results.push((run(closing, vec![instruction]), "E_SIGNATURE_FORBIDDEN"));
    let article = replace_attachment(
        "Replace Exhibit A.",
        "Exhibit A",
        "ARTICLE II\n2. New terms.",
    );
    results.push((run(two, vec![article]), "E_NO_MATCH"));
    let baseline = base(
        "base.txt",
        "1. Fees. See Schedule A.\r\nSCHEDULE A\r\n1. Rate. €10.\r\n",
    );
    let schedule = replace_attachment(
        "Replace Schedule A.",
        "Schedule A",
        "SCHEDULE A\n1. Rate. €20.",
    );
    let change = quote(
        "Replace “€20” with “€30”.",
        "Section 1 of Schedule A",
        "€20",
        "€30",
    );
    let chain = [
        numbered(1, amendment("one.txt", "2025-01-01", vec![schedule])),
        numbered(2, amendment("two.txt", "2026-01-01", vec![change])),
    ];
    let result = consolidate(&baseline, &chain, date("2026-02-01"));
    assert_eq!(
        text_of(&result),
        "1. Fees. See Schedule A.\r\nSCHEDULE A\r\n1. Rate. €30.\r\n"
    );
    results.push((result, "unique"));
    results
}

#[test]
fn each_clause_has_the_rfc_outcome() {
    let cases = cases();
    let mut wrong = Vec::new();
    let mut lines = String::new();
    for (i, (result, expected)) in cases.iter().enumerate() {
        for resolution in result.resolutions() {
            lines.push_str(&resolution.to_json());
            lines.push('\n');
        }
        let outcomes = outline(result);
        if outcomes.is_empty() || outcomes.iter().any(|line| !line.starts_with(expected)) {
            wrong.push(format!("{i} expected {expected}, got {outcomes:?}"));
        }
    }
    std::fs::write(concat!(env!("CARGO_TARGET_TMPDIR"), "/rfc.jsonl"), lines).unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn both_occurrences_have_evidence_even_in_one_block() {
    for text in [
        "1. Price. Pay ten or ten.\n",
        "1. Price. Pay ten.\n2. Tax. Pay ten.\n",
    ] {
        let instruction = quote_in(
            "Replace \"ten\" with \"twenty\".",
            Reference::Document,
            Occurrences::One,
            "ten",
            "twenty",
        );
        let result = run(text, vec![instruction]);
        let Outcome::Refused(reason) = &result.resolutions()[0].outcome else {
            panic!("{result:?}")
        };
        assert_eq!(reason.reason.error_code(), "E_AMBIGUOUS");
        assert_eq!(reason.related.len(), 2);
    }
}

#[test]
fn replay_checks_overlaps_and_signature_fields() {
    let text = "1. Price. Pay ten. ababa\n";
    let result = run(text, vec![replacement("Replace \"ten\" with \"twenty\".")]);
    let Outcome::Unique(edit) = &result.resolutions()[0].outcome else {
        panic!("{result:?}")
    };
    let before = document("base.txt", text);
    for (find, replace, code) in [
        ("aba", "x", "E_ADDRESS_STALE"),
        ("ten", "/s/ John", "E_SIGNATURE_FORBIDDEN"),
    ] {
        let op = EditOp::ReplaceText {
            at: edit.op.target().clone(),
            find: find.into(),
            replace: replace.into(),
        };
        assert_eq!(op.apply(&before).unwrap_err().reason.error_code(), code);
    }
    assert!(edit.op.apply(&document("other.txt", text)).is_err());
}

#[test]
fn a_signature_line_is_protected_when_the_quote_is_a_name() {
    let instruction = quote_in(
        "Replace \"Jane\" with \"John\".",
        Reference::Document,
        Occurrences::One,
        "Jane",
        "John",
    );
    let result = run(
        "1. Terms. Two years.\r\nSignature: Jane Doe\r\n",
        vec![instruction],
    );
    assert!(
        common::refusal(&result).starts_with("E_SIGNATURE_FORBIDDEN"),
        "{:?}",
        outline(&result)
    );
}

#[test]
fn an_exact_quote_cannot_split_a_line_ending() {
    let instruction = quote_in(
        "Replace \"ten\r\" with \"five\".",
        Reference::Document,
        Occurrences::One,
        "ten\r",
        "five",
    );
    let result = run("Pay ten\r\nfrancs.\r\n", vec![instruction]);
    assert!(
        common::refusal(&result).starts_with("E_NO_MATCH"),
        "{:?}",
        outline(&result)
    );
}

#[test]
fn one_possible_target_cannot_hide_other_duplicate_quotes() {
    let text = "1. Price. Pay ten or ten.\nEXHIBIT A\n1. Price. Pay ten.\n";
    let result = run(text, vec![replacement("Replace \"ten\" with \"twenty\".")]);
    assert!(
        common::refusal(&result).starts_with("E_AMBIGUOUS"),
        "{:?}",
        outline(&result)
    );
}

const PENALTY: &str = "\
1. Penalty. The authorized officer sets the penalty.
(a) First. An authorized person must certify the report.
(1) By mail.
(b) Second. No penalty applies.
";

#[test]
fn a_structural_edit_can_change_text_about_a_signature() {
    let clause = "Revise paragraph (a) introductory text on the certification:";
    let new = "(a) First. An authorized person must sign the report.";
    let revised = run(
        PENALTY,
        vec![revise_part(
            clause,
            "paragraph (a)",
            Extent::IntroductoryText,
            new,
        )],
    );
    let old = "(a) First. An authorized person must certify the report.";
    assert_eq!(text_of(&revised), PENALTY.replace(old, new));
    let moved = run(
        PENALTY,
        vec![redesignate(
            "Redesignate (b) as (c).",
            "paragraph (b)",
            "paragraph (c)",
        )],
    );
    assert_eq!(text_of(&moved), PENALTY.replace("(b)", "(c)"));
    for result in [revised, moved] {
        let Outcome::Unique(edit) = &result.resolutions()[0].outcome else {
            panic!("{:?}", outline(&result));
        };
        assert!(
            matches!(edit.op, EditOp::ReplaceBlock { .. }),
            "{:?}",
            edit.op
        );
    }
}

#[test]
fn words_near_a_quote_do_not_make_a_signature_line() {
    for line in [
        "1. Offices. L/S/EX and L/EX have ten days.",
        "1. Consent: The tenant has ten days.",
        "1. Penalty: ten francs.",
        "1. Duties. An authorized officer does the following in ten days: reads and writes.",
    ] {
        let result = run(line, vec![replacement("Replace \"ten\" with \"twenty\".")]);
        assert_eq!(text_of(&result), line.replace("ten ", "twenty "));
    }
    for line in [
        "Signature: ten",
        "Authorized Signature: ten",
        "Signed by: ten",
        "Witness: ten",
        "Date signed: ten",
        "By: /s/ ten",
        "By/s/ ten",
        "-/S/ ten",
    ] {
        let instruction = quote_in(
            "Replace \"ten\" with \"twenty\".",
            Reference::Document,
            Occurrences::One,
            "ten",
            "twenty",
        );
        let result = run(&format!("1. Term. Two years.\n{line}\n"), vec![instruction]);
        let refused = refusal(&result);
        assert!(
            refused.starts_with("E_SIGNATURE_FORBIDDEN"),
            "{line}: {refused}"
        );
    }
}

#[test]
fn a_structural_edit_does_not_write_or_remove_a_signature() {
    let signed = "1. Term. Two years.\n2. Notice. In writing.\n(a) By mail.\n(b) /s/ Jane Doe\n";
    for instruction in [
        revise(
            "Revise 1:",
            "Section 1",
            "1. Term. Three years. /s/ Jane Doe",
        ),
        revise("Revise 2:", "Section 2", "2. Notice. By mail."),
        remove("Remove 2(b).", "Section 2(b)", Removal::Delete),
        redesignate("Redesignate 2(b) as 2(c).", "Section 2(b)", "Section 2(c)"),
    ] {
        let line = refusal(&run(signed, vec![instruction]));
        assert!(line.starts_with("E_SIGNATURE_FORBIDDEN"), "{line}");
    }
}

#[test]
fn a_quote_in_the_clause_can_wrap_or_end_in_a_point() {
    let text = "1. Notice. The notice period is ten calendar days.\n";
    let expected = "1. Notice. The notice period is two weeks.\n";
    for clause in [
        "In Section 1, delete \"ten\n   calendar days\" and insert \"two weeks\".",
        "In Section 1, delete \u{201c}ten calendar days,\u{201d} and insert \u{201c}two weeks.\u{201d}",
    ] {
        let result = run(
            text,
            vec![quote(clause, "Section 1", "ten calendar days", "two weeks")],
        );
        assert_eq!(text_of(&result), expected);
    }
}

#[test]
fn regulatory_introductory_text_and_office_symbols_are_not_attestations() {
    let mut lines = String::new();
    for (section, target, old, new) in [
        (
            "87.479",
            "paragraph (a)",
            "(a) Military or other Government stations have been authorized to establish wide-band systems:",
            "(a) Authorization for a Joint Tactical Information Distribution Systems (JTIDS) is permitted:",
        ),
        (
            "9.19",
            "paragraph (c)",
            "(c) Each provider must certify the following:",
            "(c) The certification must include the following:",
        ),
    ] {
        let preceding = if section == "9.19" {
            "(a) Scope.\n(b) Terms.\n"
        } else {
            ""
        };
        let text =
            format!("§ {section} Requirements.\n{preceding}{old}\n(1) Other requirements.\n");
        let clause = format!("Revise {target} introductory text to read as follows:");
        let result = run(
            &text,
            vec![revise_part(&clause, target, Extent::IntroductoryText, new)],
        );
        assert_eq!(text_of(&result), text.replace(old, new));
        lines.push_str(&result.resolutions()[0].to_json());
        lines.push('\n');
    }
    let text = "§ 172.3 Service of subpoenas.\n(a) Only L/EX is authorized to receive and accept subpoenas for:\n(1) Material.\n(b) Service.\n(c) Exceptions.\n(d) Acceptance of such documents by L/EX does not constitute a waiver of any defenses.\n";
    for (target, old) in [("paragraph (a)", "Only L/EX"), ("paragraph (d)", "by L/EX")] {
        let clause = "Remove “L/EX” and add in its place “S/ES-EX”.";
        let result = run(text, vec![quote(clause, target, "L/EX", "S/ES-EX")]);
        assert_eq!(
            text_of(&result),
            text.replace(old, &old.replace("L/EX", "S/ES-EX"))
        );
        lines.push_str(&result.resolutions()[0].to_json());
        lines.push('\n');
    }
    std::fs::write(
        concat!(env!("CARGO_TARGET_TMPDIR"), "/regulatory.jsonl"),
        lines,
    )
    .unwrap();
}
