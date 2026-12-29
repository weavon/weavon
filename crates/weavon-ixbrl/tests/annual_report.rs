#![allow(
    clippy::expect_used,
    reason = "Invalid fixture data must stop the test"
)]
//! Checks a made-up annual report with two years, two segments and two
//! statements.

mod common;

use common::{counts, discrepancies, total};
use weavon_ixbrl::{
    Calculations, Cause, Document, Filing, NumberGraph, SignConvention, Status, TruthFinding,
};

const PAGE: &str = include_str!("data/annual.htm");
const LINKBASE: &str = include_str!("data/annual_cal.xml");

fn check<T>(page: &str, test: impl FnOnce(&NumberGraph<'_>) -> T) -> T {
    let filing = common::read(page);
    let documents =
        [Document::new("annual_cal.xml", LINKBASE.as_bytes()).expect("valid filing fixture")];
    let calculations = Calculations::read(&documents).expect("valid filing fixture");
    let graph = NumberGraph::check(&filing, &calculations).expect("valid filing fixture");
    common::export(&graph);
    test(&graph)
}

#[test]
fn proves_each_declared_total_in_each_year_and_segment() {
    check(PAGE, |graph| {
        // Five totals of income and six of the balance sheet in two years, and
        // gross profit in two segments.
        assert_eq!(counts(graph), [24, 0, 2]);
        assert!(graph.unbound().is_empty());
        assert!(graph.filing().rejected().is_empty());
        assert!(
            graph
                .filing()
                .facts()
                .iter()
                .all(|fact| fact.reading.is_ok())
        );
    });
}

#[test]
fn makes_no_claim_about_a_segment_with_no_operating_expenses() {
    check(PAGE, |graph| {
        let refused = graph
            .relations()
            .iter()
            .filter_map(|relation| match &relation.status {
                Status::Refused(obstacles) => Some((total(graph, relation), obstacles[0].clone())),
                _ => None,
            });
        for (total, obstacle) in refused {
            assert_eq!(total, "OperatingIncomeLoss");
            assert_eq!(obstacle.concept, "us-gaap:OperatingExpenses");
            assert_eq!(obstacle.cause, Cause::Dimensions);
        }
    });
}

#[test]
fn reads_the_printed_form_of_each_number() {
    let filing = common::read(PAGE);
    let find = |concept: &str, period: &str| {
        let fact = filing.facts().iter().find(|fact| {
            let context = filing.context(fact).expect("valid filing fixture");
            fact.concept.local() == concept
                && context.period.to_string() == period
                && context.dimensions.members.is_empty()
        });
        let fact = fact.expect("valid filing fixture");
        (
            fact.raw_text.as_str(),
            fact.reading.clone().expect("valid filing fixture"),
        )
    };
    let year = "2025-01-01/2025-12-31";

    let (text, other) = find("OtherNonoperatingIncomeExpense", year);
    assert_eq!(
        (text, other.value.to_string().as_str()),
        ("37", "-37,000,000")
    );
    assert_eq!(other.sign, SignConvention::AccountingParens);

    let (text, interest) = find("InterestExpense", year);
    assert_eq!(
        (text, interest.value.to_string().as_str()),
        ("118", "118,000,000")
    );
    assert_eq!(interest.sign, SignConvention::Explicit);

    let (text, dash) = find("RestructuringCharges", year);
    assert_eq!(text, "\u{2014}");
    assert!(dash.value.is_zero());

    let (_, earnings) = find("EarningsPerShareBasic", year);
    assert_eq!(earnings.value.to_string(), "1.63");
}

#[test]
fn reports_a_planted_error_in_each_total_that_uses_the_number() {
    let printed = r#"format="ixt:num-dot-decimal">5,545<"#;
    assert_eq!(PAGE.matches(printed).count(), 1);
    let page = PAGE.replace(printed, r#"format="ixt:num-dot-decimal">5,550<"#);
    check(&page, |graph| {
        let wrong: Vec<(&str, String)> = graph
            .relations()
            .iter()
            .filter_map(|relation| match relation.status {
                Status::Discrepancy { residual, .. } => {
                    Some((total(graph, relation), residual.to_string()))
                }
                _ => None,
            })
            .collect();
        let expected = [
            ("AssetsCurrent", "5,000,000".to_owned()),
            ("Assets", "-5,000,000".to_owned()),
        ];
        assert_eq!(wrong, expected);
    });
}

#[test]
fn reports_a_planted_error_of_five_million_in_each_fact_of_a_calculation() {
    let baseline = common::read(PAGE);
    let mut planted = 0;
    for fact in baseline.facts() {
        let number = fact.reading.clone().expect("valid filing fixture");
        let is_checked = LINKBASE.contains(&format!("#us-gaap_{}\"", fact.concept.local()));
        let is_statement = baseline
            .context(fact)
            .expect("valid filing fixture")
            .dimensions
            .members
            .is_empty();
        let Some(id) = fact
            .id
            .as_deref()
            .filter(|_| is_checked && is_statement && number.scale == 6)
        else {
            continue;
        };
        let old: i64 = fact
            .raw_text
            .replace(',', "")
            .replace('\u{2014}', "0")
            .parse()
            .expect("valid filing fixture");
        let start = PAGE
            .find(&format!("id=\"{id}\""))
            .expect("valid filing fixture");
        let text_start = start + PAGE[start..].find('>').expect("valid filing fixture") + 1;
        let text_end = text_start + PAGE[text_start..].find('<').expect("valid filing fixture");
        let tag = PAGE[start..text_start].replace("ixt:fixed-zero", "ixt:num-dot-decimal");
        let page = format!("{}{tag}{}{}", &PAGE[..start], old + 5, &PAGE[text_end..]);
        planted += 1;
        // Net income has a second fact, in billions, that still agrees.
        check(&page, |graph| {
            assert!(discrepancies(graph) >= 1, "{} ({id})", fact.concept);
        });
    }
    assert_eq!(planted, 68);
}

#[test]
fn a_filing_with_no_linkbase_has_no_relation() {
    let filing = common::read(PAGE);
    let calculations = Calculations::read(&[]).expect("valid filing fixture");
    let graph = NumberGraph::check(&filing, &calculations).expect("valid filing fixture");
    assert!(graph.relations().is_empty());
    assert!(graph.findings().is_empty());
}

#[test]
fn shares_contexts_between_the_documents_of_one_filing() {
    let start = PAGE
        .find("    <h2>Consolidated balance sheets")
        .expect("valid filing fixture");
    let end = PAGE
        .find("    <ix:nonNumeric")
        .expect("valid filing fixture");
    let head = &PAGE[PAGE.find("<html").expect("valid filing fixture")
        ..=PAGE.find("en-US\">").expect("valid filing fixture") + 6];
    let first = format!("{}{}", &PAGE[..start], &PAGE[end..]);
    let second = format!("{head}<body>{}</body></html>", &PAGE[start..end]);
    let documents = [
        Document::new("income.htm", first.as_bytes()).expect("valid filing fixture"),
        Document::new("balance.htm", second.as_bytes()).expect("valid filing fixture"),
    ];
    let filing = Filing::read(&documents).expect("valid filing fixture");
    let linkbase =
        [Document::new("annual_cal.xml", LINKBASE.as_bytes()).expect("valid filing fixture")];
    let calculations = Calculations::read(&linkbase).expect("valid filing fixture");
    let graph = NumberGraph::check(&filing, &calculations).expect("valid filing fixture");
    assert_eq!(counts(&graph), [24, 0, 2]);
}

#[test]
fn names_the_facts_and_the_period_in_a_finding() {
    let page = PAGE.replace(">5,265<", ">5,275<");
    let message = check(&page, |graph| {
        graph
            .findings()
            .into_iter()
            .find_map(|finding| match finding {
                TruthFinding::Discrepancy { message, .. } => Some(message),
                TruthFinding::Abstained { .. } => None,
            })
    });
    assert_eq!(
        message.as_deref(),
        Some(
            "us-gaap:GrossProfit is 5,275,000,000 iso4217:USD for 2025-01-01/2025-12-31. \
             Its parts add up to 5,265,000,000. The difference is 10,000,000, \
             and rounding explains at most 1,500,000."
        )
    );
}
