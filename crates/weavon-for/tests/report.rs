//! The JSON report and the built-in packs.

mod support;

use support::json::Json;
use support::{TestResult, pack, v};
use weavon_for::CheckType as V;
use weavon_for::{
    BUILTIN_PACKS, DocumentFacts, ExtensionCheck, FactKey, FactValue, REPORT_SCHEMA,
    REPORT_SCHEMA_VERSION, Severity, Unit, builtin_pack, evaluate,
};

#[test]
fn the_report_is_json_with_the_schema_fields() -> TestResult {
    for pack in *BUILTIN_PACKS {
        let facts = DocumentFacts::new("a \"b\"\\\u{1}\n.pdf");
        let json = Json::parse(&evaluate(pack, &facts)?.to_json())?;
        assert_eq!(json.at(&["schema"])?.text(), Some(REPORT_SCHEMA));
        assert_eq!(
            json.at(&["schema_version"])?.text(),
            Some(REPORT_SCHEMA_VERSION)
        );
        assert_eq!(json.at(&["destination"])?.text(), Some(pack.id));
        assert_eq!(json.at(&["input"])?.text(), Some("a \"b\"\\\u{1}\n.pdf"));
        assert_eq!(json.at(&["status"])?.text(), Some("incomplete"));
        assert_eq!(json.at(&["rules"])?.list().len(), pack.rules().len());
        assert_eq!(json.at(&["sources"])?.list().len(), pack.sources.len());
    }
    Ok(())
}

#[test]
fn a_failed_rule_carries_its_clause_and_a_diagnostic() -> TestResult {
    let mut facts = DocumentFacts::new("paper.docx");
    let consolas = FactValue::Token("consolas".to_owned());
    facts.record(v(V::FontFamily), consolas, Some("paper.docx#p4".to_owned()))?;
    let json = Json::parse(&evaluate(pack("uspto-docx")?, &facts)?.to_json())?;
    assert_eq!(json.at(&["status"])?.text(), Some("fail"));
    assert_eq!(json.at(&["counts", "failed"])?, &Json::Number(1.0));

    let rule = json
        .at(&["rules"])?
        .list()
        .iter()
        .find(|rule| rule.get("outcome").and_then(Json::text) == Some("failed"))
        .ok_or("no failed rule")?;
    assert_eq!(rule.at(&["check_type"])?.text(), Some("font_family"));
    assert_eq!(rule.at(&["scope", "element"])?.text(), Some("body"));
    assert_eq!(rule.at(&["operator"])?.text(), Some("in_set"));
    assert_eq!(rule.at(&["clause_quote"])?.text(), Some("Invalid font"));
    let [violation] = rule.at(&["violations"])?.list() else {
        return Err("one violation must be present".into());
    };
    assert_eq!(violation.at(&["value"])?.text(), Some("consolas"));
    assert_eq!(violation.at(&["loc"])?.text(), Some("paper.docx#p4"));

    let diagnostic = json
        .at(&["diagnostics"])?
        .list()
        .iter()
        .find(|found| found.get("severity").and_then(Json::text) == Some("error"))
        .ok_or("no error")?;
    assert_eq!(
        diagnostic.keys(),
        [
            "code",
            "severity",
            "message",
            "rule_id",
            "loc",
            "fix",
            "location",
            "secondary",
            "help",
            "suggestion"
        ]
    );
    assert_eq!(diagnostic.at(&["code"])?.text(), Some("E_FOR_FONT_FAMILY"));
    assert_eq!(diagnostic.at(&["loc"])?.text(), Some("paper.docx#p4"));
    assert_eq!(diagnostic.at(&["fix", "text"])?, diagnostic.at(&["help"])?);
    assert_eq!(diagnostic.at(&["location"])?, &Json::Null);
    Ok(())
}

#[test]
fn a_broken_recommendation_is_a_warning() -> TestResult {
    let mut facts = DocumentFacts::new("book.pdf");
    let margin = FactKey::new(ExtensionCheck::MarginAllSides.into());
    facts.measure(margin, 0.3, Unit::Inch)?;
    let ingram = pack("ingramspark")?;
    let report = evaluate(ingram, &facts)?;
    assert_eq!(report.failed_rule_ids(), ["IS-11"]);
    let warning = report
        .diagnostics
        .iter()
        .find(|found| found.rule_id.as_deref() == Some("IS-11"))
        .ok_or("no diagnostic")?;
    assert_eq!(warning.severity, Severity::Warning);
    assert_eq!(warning.code, "W_FOR_MARGIN_ALL_SIDES");
    Ok(())
}

#[test]
fn the_built_in_packs_are_valid_and_leave_out_the_sec() -> TestResult {
    let counts: Vec<(&str, usize)> = BUILTIN_PACKS
        .iter()
        .map(|pack| (pack.id, pack.rules().len()))
        .collect();
    assert_eq!(
        counts,
        [
            ("ingramspark", 13),
            ("kdp", 18),
            ("uspto-docx", 23),
            ("scotus-rule-33", 60),
            ("frap-rule-32", 47),
            ("plos-one", 36),
            ("factur-x", 0),
            ("xrechnung", 0),
            ("peppol-bis3", 0),
            ("verapdf-pdfa", 0),
            ("epubcheck", 0),
        ]
    );
    for pack in *BUILTIN_PACKS {
        pack.validate()?;
        assert_eq!(builtin_pack(pack.id), Some(pack));
        for source in pack.sources {
            assert!(source.url.starts_with("https://"), "{}", pack.id);
            assert!(!source.url.contains("sec.gov"), "{}", pack.id);
        }
        for rule in pack.rules() {
            assert!(
                pack.sources
                    .iter()
                    .any(|source| source.url == rule.source_url),
                "{} cites an address that the pack does not list",
                rule.id
            );
        }
    }
    assert_eq!(builtin_pack("sec-edgar"), None);
    Ok(())
}

#[test]
fn the_largest_finite_length_has_a_numeric_json_value() -> TestResult {
    let mut facts = DocumentFacts::new("paper.pdf");
    facts.measure(v(V::ImageHeight), f64::MAX, Unit::Inch)?;
    let text = evaluate(pack("plos-one")?, &facts)?.to_json();
    let json = Json::parse(&text)?;
    let rule = json
        .at(&["rules"])?
        .list()
        .iter()
        .find(|rule| rule.get("check_type").and_then(Json::text) == Some("image_height"))
        .ok_or("missing height")?;
    let [violation] = rule.at(&["violations"])?.list() else {
        return Err("missing height violation".into());
    };
    assert_eq!(violation.at(&["value"])?, &Json::Number(f64::MAX));
    assert!(!text.contains("inf in"));
    Ok(())
}

#[test]
fn a_nonfinite_rule_supplied_directly_to_a_report_is_json_null() -> TestResult {
    let facts = DocumentFacts::new("paper.pdf");
    let pack = pack("plos-one")?;
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut rule = pack.rules()[0];
        rule.value = weavon_for::RuleValue::Number(value);
        let mut report = evaluate(pack, &facts)?;
        report.rules[0].rule = &rule;
        let json = Json::parse(&report.to_json())?;
        assert_eq!(json.at(&["rules"])?.list()[0].at(&["value"])?, &Json::Null);
    }
    Ok(())
}
