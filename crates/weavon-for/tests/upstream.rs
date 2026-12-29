//! A destination with an official validator never passes without its output.

mod support;

use support::json::Json;
use weavon_base::hash::Sha256;
use weavon_for::invoice::{APPLICABILITY, InvoiceBinding, PUBLICATION, Stage};

fn binding(id: &str) -> Option<InvoiceBinding> {
    let edition = match id {
        "factur-x" => "Factur-X-1.10",
        "xrechnung" => "XRechnung-3.0.2/KoSIT-2026-08-31",
        "peppol-bis3" => "3.1.0",
        _ => return None,
    };
    Some(InvoiceBinding {
        outer_sha256: Sha256::digest(b"outer"),
        xml_sha256: Sha256::digest(b"xml"),
        xmp_sha256: Some(Sha256::digest(b"xmp")),
        declared_profile: "BASIC".into(),
        policy_date: APPLICABILITY.into(),
        edition_id: edition.into(),
        closure_sha256: Sha256::digest(b"closure"),
        engine_build: Sha256::digest(b"build"),
        scenario: "basic".into(),
        syntax: "CII".into(),
        stages: vec![
            Stage::Xsd("schema".into()),
            Stage::Schematron {
                member: "rules".into(),
                phase: "all".into(),
            },
        ],
    })
}
use support::{TestResult, pack};
use weavon_for::{
    BUILTIN_PACKS, DestinationPack, DocumentFacts, ForReport, PackBacking, Severity, Status,
    UpstreamFinding, UpstreamReport, UpstreamVerdict, evaluate,
};

fn validators() -> Vec<(&'static DestinationPack<'static>, UpstreamReport)> {
    BUILTIN_PACKS
        .iter()
        .filter_map(|pack| match pack.backing {
            PackBacking::SpecOnly { .. } => None,
            PackBacking::UpstreamValidator {
                upstream_tool,
                edition,
                ..
            } => Some((
                pack,
                UpstreamReport {
                    tool: upstream_tool.to_owned(),
                    binding: binding(pack.id),
                    edition: edition.to_owned(),
                    verdict: UpstreamVerdict::Accepted,
                    findings: Vec::new(),
                },
            )),
        })
        .collect()
}

fn finding(severity: Severity) -> UpstreamFinding {
    UpstreamFinding {
        rule_id: "BR-DE-15".to_owned(),
        severity,
        message: "The buyer reference is missing.".to_owned(),
        loc: Some("invoice.xml#/Invoice".to_owned()),
    }
}

fn with(report: UpstreamReport) -> DocumentFacts {
    let mut facts = DocumentFacts::new("invoice.xml");
    if let Some(expected) = report.binding.clone() {
        facts.expect_invoice(expected);
    }
    facts.attach_upstream(report);
    facts
}

fn codes<'a>(report: &'a ForReport<'_>) -> Vec<&'a str> {
    report.diagnostics.iter().map(|d| d.code.as_str()).collect()
}

#[test]
fn the_validator_packs_hold_no_rules() {
    let ids: Vec<&str> = validators().iter().map(|(pack, _)| pack.id).collect();
    assert_eq!(
        ids,
        [
            "factur-x",
            "xrechnung",
            "peppol-bis3",
            "verapdf-pdfa",
            "epubcheck"
        ]
    );
    assert!(validators().iter().all(|(pack, _)| pack.rules().is_empty()));
}

#[test]
fn a_missing_validator_report_is_not_a_pass() -> TestResult {
    for (pack, _) in validators() {
        let facts = DocumentFacts::new("invoice.xml");
        let report = evaluate(pack, &facts)?;
        assert_eq!(report.status, Status::Incomplete, "{}", pack.id);
        assert_eq!(codes(&report), ["E_FOR_UPSTREAM_MISSING"]);
        assert_eq!(report.diagnostics[0].severity, Severity::Error);
    }
    Ok(())
}

#[test]
fn a_report_of_a_different_validator_is_not_a_pass() -> TestResult {
    for (pack, accepted) in validators() {
        let facts = with(UpstreamReport {
            tool: "other".to_owned(),
            ..accepted
        });
        let report = evaluate(pack, &facts)?;
        assert_eq!(report.status, Status::Incomplete, "{}", pack.id);
        assert_eq!(codes(&report), ["E_FOR_UPSTREAM_MISMATCH"]);
        assert_eq!(report.upstream, None);
    }
    Ok(())
}

#[test]
fn the_validator_decides() -> TestResult {
    let rejected = UpstreamVerdict::Rejected;
    let accepted = UpstreamVerdict::Accepted;
    let (error, warning) = (Severity::Error, Severity::Warning);
    let cases = [
        (accepted, vec![], Status::Pass, vec![]),
        (
            accepted,
            vec![warning],
            Status::PassWithWarnings,
            vec!["W_FOR_UPSTREAM_FINDING"],
        ),
        (
            rejected,
            vec![error],
            Status::Fail,
            vec!["E_FOR_UPSTREAM_FINDING"],
        ),
        (
            accepted,
            vec![error],
            Status::Fail,
            vec!["E_FOR_UPSTREAM_FINDING"],
        ),
        (
            rejected,
            vec![],
            Status::Fail,
            vec!["E_FOR_UPSTREAM_REJECTED"],
        ),
        (
            rejected,
            vec![warning],
            Status::Fail,
            vec!["W_FOR_UPSTREAM_FINDING", "E_FOR_UPSTREAM_REJECTED"],
        ),
    ];
    for (pack, base) in validators() {
        for (verdict, severities, status, expected) in &cases {
            let facts = with(UpstreamReport {
                verdict: *verdict,
                findings: severities.iter().copied().map(finding).collect(),
                ..base.clone()
            });
            let report = evaluate(pack, &facts)?;
            assert_eq!(report.status, *status, "{}: {expected:?}", pack.id);
            assert_eq!(codes(&report), *expected, "{}", pack.id);
        }
    }
    Ok(())
}

#[test]
fn an_unverified_edition_gives_a_warning() -> TestResult {
    for (pack, accepted) in validators() {
        let facts = with(UpstreamReport {
            edition: "0.9".to_owned(),
            ..accepted
        });
        let report = evaluate(pack, &facts)?;
        if binding(pack.id).is_some() {
            assert_eq!(report.status, Status::Incomplete);
            assert_eq!(codes(&report), ["E_FOR_UPSTREAM_MISMATCH"]);
            continue;
        }
        assert_eq!(report.status, Status::PassWithWarnings, "{}", pack.id);
        assert_eq!(codes(&report), ["W_FOR_UPSTREAM_EDITION"]);
    }
    Ok(())
}

#[test]
fn the_json_carries_the_verdict_and_the_words_of_the_validator() -> TestResult {
    let (_, accepted) = validators()
        .into_iter()
        .find(|(pack, _)| pack.id == "xrechnung")
        .ok_or("no xrechnung")?;
    let facts = with(UpstreamReport {
        verdict: UpstreamVerdict::Rejected,
        findings: vec![finding(Severity::Error)],
        ..accepted
    });
    let json = Json::parse(&evaluate(pack("xrechnung")?, &facts)?.to_json())?;
    assert_eq!(
        json.at(&["backing", "kind"])?.text(),
        Some("upstream_validator")
    );
    assert_eq!(json.at(&["upstream", "verdict"])?.text(), Some("rejected"));
    assert_eq!(json.at(&["rules"])?.list(), []);
    let [diagnostic] = json.at(&["diagnostics"])?.list() else {
        return Err("one diagnostic must be present".into());
    };
    assert_eq!(diagnostic.at(&["rule_id"])?.text(), Some("BR-DE-15"));
    assert_eq!(
        diagnostic.at(&["message"])?.text(),
        Some("The buyer reference is missing.")
    );
    assert_eq!(
        diagnostic.at(&["loc"])?.text(),
        Some("invoice.xml#/Invoice")
    );
    let expected = binding("xrechnung").ok_or("missing xrechnung binding")?;
    assert_eq!(
        json.at(&["upstream", "binding", "outer_sha256"])?.text(),
        Some(expected.outer_sha256.to_string().as_str())
    );
    assert_eq!(
        json.at(&["upstream", "binding", "xml_sha256"])?.text(),
        Some(expected.xml_sha256.to_string().as_str())
    );
    assert_eq!(
        json.at(&["upstream", "binding", "edition_id"])?.text(),
        Some("XRechnung-3.0.2/KoSIT-2026-08-31")
    );
    assert_eq!(json.at(&["upstream", "binding", "stages"])?.list().len(), 2);
    Ok(())
}

#[test]
fn peppol_bis3_enforces_effective_date_and_edition() -> TestResult {
    let (pack, accepted) = validators()
        .into_iter()
        .find(|(p, _)| p.id == "peppol-bis3")
        .ok_or("missing peppol-bis3")?;
    let mut b = binding("peppol-bis3").ok_or("missing peppol-bis3 binding")?;
    b.policy_date = "2026-12-01".into();
    let early = with(UpstreamReport {
        binding: Some(b.clone()),
        ..accepted.clone()
    });
    let early_report = evaluate(pack, &early)?;
    assert_eq!(early_report.status, Status::Incomplete);
    assert_eq!(codes(&early_report), ["E_FOR_UPSTREAM_MISMATCH"]);

    b.policy_date = "2026-12-02".into();
    let exact = with(UpstreamReport {
        binding: Some(b.clone()),
        ..accepted.clone()
    });
    let exact_report = evaluate(pack, &exact)?;
    assert_eq!(exact_report.status, Status::Pass);

    b.edition_id = "3.0.9".into();
    let wrong_edition = with(UpstreamReport {
        binding: Some(b),
        ..accepted
    });
    let wrong_report = evaluate(pack, &wrong_edition)?;
    assert_eq!(wrong_report.status, Status::Incomplete);
    assert_eq!(codes(&wrong_report), ["E_FOR_UPSTREAM_MISMATCH"]);
    Ok(())
}

#[test]
fn a_report_is_bound_to_the_invoice_and_validation_scenario() -> TestResult {
    let (pack, mut accepted) = validators()
        .into_iter()
        .find(|(p, _)| p.id == "factur-x")
        .ok_or("missing pack")?;
    assert_eq!(PUBLICATION, "2026-12-08");
    assert_eq!(pack.sources[0].effective_date, Some("2027-01-04"));
    accepted.findings = vec![finding(Severity::Info)];
    let original = binding(pack.id).ok_or("missing binding")?;
    let check = |expected: Option<InvoiceBinding>,
                 actual: Option<InvoiceBinding>,
                 status: Status|
     -> TestResult {
        let mut facts = DocumentFacts::new("invoice.pdf");
        if let Some(b) = expected {
            facts.expect_invoice(b);
        }
        facts.attach_upstream(UpstreamReport {
            binding: actual,
            ..accepted.clone()
        });
        let result = evaluate(pack, &facts)?;
        assert_eq!(result.status, status);
        if status == Status::Pass {
            assert_eq!(codes(&result), ["I_FOR_UPSTREAM_FINDING"]);
            assert_eq!(result.diagnostics[0].severity, Severity::Info);
        } else {
            assert_eq!(codes(&result), ["E_FOR_UPSTREAM_MISMATCH"]);
            assert!(result.upstream.is_none());
        }
        Ok(())
    };
    check(None, None, Status::Incomplete)?;
    check(Some(original.clone()), None, Status::Incomplete)?;
    for (date, status) in [
        (PUBLICATION, Status::Incomplete),
        ("2027-01-03", Status::Incomplete),
        ("2027-01-04", Status::Pass),
        ("2027-02-30", Status::Incomplete),
    ] {
        let mut b = original.clone();
        b.policy_date = date.into();
        check(Some(b.clone()), Some(b), status)?;
    }
    let changes: &[fn(&mut InvoiceBinding)] = &[
        |b| b.outer_sha256 = b.xml_sha256,
        |b| b.xml_sha256 = b.outer_sha256,
        |b| b.xmp_sha256 = None,
        |b| b.declared_profile = "MINIMUM".into(),
        |b| b.policy_date = "2027-02-01".into(),
        |b| b.edition_id = "ZUGFeRD-2.6".into(),
        |b| b.closure_sha256 = b.engine_build,
        |b| b.engine_build = b.closure_sha256,
        |b| b.scenario.clear(),
        |b| b.syntax.clear(),
        |b| b.stages.reverse(),
    ];
    for change in changes {
        let mut b = original.clone();
        change(&mut b);
        check(Some(original.clone()), Some(b), Status::Incomplete)?;
    }
    Ok(())
}
