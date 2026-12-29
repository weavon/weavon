//! A destination with an official validator never passes without its output.

mod support;

use support::json::Json;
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
    Ok(())
}
