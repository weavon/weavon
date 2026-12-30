//! How the evaluator compares, converts and refuses.

mod support;

use support::Value::{self, Flag, Name, Number};
use support::{Doc, TestResult, v, x};
use weavon_for::CheckType as V;
use weavon_for::ExtensionCheck as X;
use weavon_for::{
    Case, Check, Condition, DestinationPack, DocumentFacts, Element, FactError, FactKey, FileKind,
    ForReport, Limit, Operator, Outcome, PackBacking, PackError, Quantity, Rule, RuleValue, Source,
    Status, Unit, evaluate,
};

fn rule(id: &'static str, check: impl Into<Check>, limit: Limit<'static>) -> Rule<'static> {
    let clause = "The page must be 8 in wide.";
    Rule::new(
        id,
        check.into(),
        limit,
        clause,
        "https://example.org/rules",
        "Change it.",
    )
}

fn pack<'a>(rules: &'a [Rule<'a>], type_choices: &'a [&'a [&'a str]]) -> DestinationPack<'a> {
    DestinationPack {
        id: "example",
        title: "Example",
        sources: &[Source {
            title: "Example rules",
            url: "https://example.org/rules",
            publication_date: None,
            effective_date: None,
        }],
        verified_date: "2026-12-25",
        backing: PackBacking::SpecOnly {
            rules,
            type_choices,
        },
    }
}

/// The status of a document with one fact against one rule.
fn status(
    rule: Rule<'_>,
    key: FactKey,
    value: Value,
) -> Result<Status, Box<dyn std::error::Error>> {
    let facts = Doc::new(&[(key, value)]).facts()?;
    let rules = [rule];
    Ok(evaluate(&pack(&rules, &[]), &facts)?.status)
}

fn outcome<'a>(report: &ForReport<'a>, id: &str) -> Option<Outcome<'a>> {
    let found = report.rules.iter().find(|result| result.rule.id == id);
    found.map(|result| result.outcome.clone())
}

#[test]
fn lengths_convert_through_the_inch() -> TestResult {
    let cases = [
        (1.0, Unit::Inch, Unit::Point, 72.0),
        (1.0, Unit::Inch, Unit::Millimeter, 25.4),
        (25.4, Unit::Millimeter, Unit::Inch, 1.0),
        (0.125, Unit::Inch, Unit::Point, 9.0),
        (210.0, Unit::Millimeter, Unit::Point, 75600.0 / 127.0),
        (612.0, Unit::Point, Unit::Millimeter, 215.9),
    ];
    for (value, from, to, expected) in cases {
        let converted = Quantity::new(value, from)?.to(to).ok_or("no conversion")?;
        assert_eq!(converted.unit(), to);
        assert!(
            (converted.value() - expected).abs() < 1e-12,
            "{value} {from} is {converted}"
        );
    }
    assert_eq!(Quantity::new(1.0, Unit::Inch)?.to(Unit::Dpi), None);
    assert_eq!(Quantity::from_bytes(10 * 1024 * 1024).value(), 10.0);
    Ok(())
}

#[test]
fn a_comparison_absorbs_the_rounding_of_file_formats_only() -> TestResult {
    let a4 = || rule("A4", V::PageWidth, Limit::exactly(210.0, Unit::Millimeter));
    let trim = || rule("TRIM", X::TrimWidth, Limit::exactly(5.0, Unit::Inch));
    let type_14 = || rule("TYPE", V::FontSize, Limit::at_least(14.0, Unit::Point));
    let words = || rule("WORDS", V::WordLimit, Limit::at_most(300.0, Unit::Words));
    let dpi = || rule("DPI", V::ResolutionDpi, Limit::at_least(300.0, Unit::Dpi));
    let cases = [
        (a4(), Number(595.0, Unit::Point), true),
        (a4(), Number(596.0, Unit::Point), false),
        (trim(), Number(5.005, Unit::Inch), true),
        (trim(), Number(5.06, Unit::Inch), false),
        (type_14(), Number(14.0 * 72.0 / 72.27, Unit::Point), true),
        (type_14(), Number(13.9, Unit::Point), false),
        (words(), Number(300.0, Unit::Words), true),
        (words(), Number(301.0, Unit::Words), false),
        (dpi(), Number(299.9994, Unit::Dpi), true),
        (dpi(), Number(299.0, Unit::Dpi), false),
    ];
    for (rule, value, holds) in cases {
        let expected = if holds { Status::Pass } else { Status::Fail };
        assert_eq!(status(rule, rule.key(), value)?, expected, "{value:?}");
    }
    Ok(())
}

#[test]
fn an_interval_includes_its_ends() -> TestResult {
    let limit = Limit::between(300.0, 600.0, Unit::Dpi);
    for (dpi, expected) in [
        (299.0, Status::Fail),
        (300.0, Status::Pass),
        (600.0, Status::Pass),
        (601.0, Status::Fail),
    ] {
        let found = status(
            rule("DPI", V::ResolutionDpi, limit),
            v(V::ResolutionDpi),
            Number(dpi, Unit::Dpi),
        )?;
        assert_eq!(found, expected, "{dpi} dpi");
    }
    Ok(())
}

#[test]
fn sets_and_flags_read_in_both_directions() -> TestResult {
    let fonts = &["arial", "times_new_roman"];
    let cases = [
        (
            V::FontFamily,
            Limit::one_of(fonts),
            Name("Times-New Roman"),
            true,
        ),
        (V::FontFamily, Limit::one_of(fonts), Name("Consolas"), false),
        (V::FontFamily, Limit::none_of(fonts), Name("Consolas"), true),
        (V::FontFamily, Limit::none_of(fonts), Name("ARIAL"), false),
        (V::PageNumbers, Limit::REQUIRED, Flag(true), true),
        (V::PageNumbers, Limit::REQUIRED, Flag(false), false),
        (V::PageNumbers, Limit::PROHIBITED, Flag(true), false),
        (V::PageNumbers, Limit::PROHIBITED, Flag(false), true),
        (
            V::MarginContentPolicy,
            Limit::is("prohibited"),
            Flag(true),
            false,
        ),
        (
            V::MarginContentPolicy,
            Limit::is("required"),
            Flag(true),
            true,
        ),
        (
            V::MarginContentPolicy,
            Limit::is("permitted"),
            Flag(true),
            true,
        ),
    ];
    for (check, limit, value, holds) in cases {
        let expected = if holds { Status::Pass } else { Status::Fail };
        let found = status(rule("R", check, limit), v(check), value)?;
        assert_eq!(found, expected, "{check} {limit:?} {value:?}");
    }
    Ok(())
}

#[test]
fn one_bad_page_breaks_a_rule_and_each_place_is_in_the_report() -> TestResult {
    let mut facts = DocumentFacts::new("book.pdf");
    for (page, margin) in [(1, 1.0), (2, 0.5), (3, 0.1)] {
        let value = weavon_for::FactValue::Measure(Quantity::new(margin, Unit::Inch)?);
        facts.record(v(V::MarginTop), value, Some(format!("book.pdf#p{page}")))?;
    }
    let rules = [rule("TOP", V::MarginTop, Limit::at_least(1.0, Unit::Inch))];
    let pack = pack(&rules, &[]);
    let report = evaluate(&pack, &facts)?;
    assert_eq!(report.failed_rule_ids(), ["TOP"]);
    let [diagnostic] = report.diagnostics.as_slice() else {
        return Err("one diagnostic must be present".into());
    };
    assert_eq!(diagnostic.loc.as_deref(), Some("book.pdf#p2"));
    assert_eq!(
        diagnostic.message,
        "The measured `margin_top` is 0.5 in. Example requires at least 1 in. \
         1 more measurement breaks the rule."
    );
    assert_eq!(
        diagnostic.secondary,
        [(
            "The measured `margin_top` is 0.1 in.".to_owned(),
            Some("book.pdf#p3".to_owned())
        )]
    );
    Ok(())
}

#[test]
fn a_rule_with_no_measurement_leaves_the_report_incomplete() -> TestResult {
    for pack in *weavon_for::BUILTIN_PACKS {
        let facts = DocumentFacts::new("empty.pdf");
        let report = evaluate(pack, &facts)?;
        assert_eq!(report.status, Status::Incomplete, "{}", pack.id);
        assert!(!report.diagnostics.is_empty(), "{}", pack.id);
        let passed = report
            .rules
            .iter()
            .filter(|result| result.outcome == Outcome::Passed);
        assert_eq!(passed.count(), 0, "{}", pack.id);
    }
    Ok(())
}

#[test]
fn a_broken_requirement_outranks_a_missing_measurement() -> TestResult {
    let rules = [
        rule("WIDE", V::PageWidth, Limit::exactly(8.0, Unit::Inch)),
        rule("HIGH", V::PageHeight, Limit::exactly(10.0, Unit::Inch)),
    ];
    let facts = Doc::new(&[(v(V::PageWidth), Number(9.0, Unit::Inch))]).facts()?;
    let pack = pack(&rules, &[]);
    let report = evaluate(&pack, &facts)?;
    assert_eq!(report.status, Status::Fail);
    assert_eq!(report.unmeasured_rule_ids(), ["HIGH"]);
    Ok(())
}

#[test]
fn a_condition_turns_a_rule_on_and_off() -> TestResult {
    let bleed = Condition::Measured(x(X::BleedElements), Limit::REQUIRED);
    let rules = [rule(
        "BLEED",
        X::BleedTrimEdges,
        Limit::exactly(0.125, Unit::Inch),
    )
    .when(bleed)];
    let pack = pack(&rules, &[]);
    let edges = (x(X::BleedTrimEdges), Number(0.0, Unit::Inch));
    let cases = [
        (Some(true), Status::Fail),
        (Some(false), Status::Pass),
        (None, Status::Incomplete),
    ];
    for (has_bleed, expected) in cases {
        let mut doc = Doc::new(&[edges]);
        if let Some(present) = has_bleed {
            doc = doc.with(x(X::BleedElements), Flag(present));
        }
        let facts = doc.facts()?;
        assert_eq!(evaluate(&pack, &facts)?.status, expected, "{has_bleed:?}");
    }
    Ok(())
}

#[test]
fn a_table_with_no_entry_for_the_document_breaks_the_rule() -> TestResult {
    let cases = [Case {
        when: Condition::Measured(v(V::PageLimit), Limit::between(24.0, 150.0, Unit::Pages)),
        value: 0.375,
    }];
    let limit = Limit::at_least_by(&cases, Unit::Inch);
    let rules = [Rule::new(
        "GUTTER",
        X::MarginInside.into(),
        limit,
        "By page count.",
        "https://example.org/rules",
        "Widen it.",
    )];
    let pack = pack(&rules, &[]);
    let wide = (x(X::MarginInside), Number(2.0, Unit::Inch));
    let pages = |count| (v(V::PageLimit), Number(count, Unit::Pages));
    for (doc, expected) in [
        (Doc::new(&[wide, pages(24.0)]), Status::Pass),
        (Doc::new(&[wide, pages(900.0)]), Status::Fail),
        (Doc::new(&[wide]), Status::Incomplete),
    ] {
        let facts = doc.facts()?;
        assert_eq!(evaluate(&pack, &facts)?.status, expected);
    }
    let facts = Doc::new(&[wide, pages(900.0)]).facts()?;
    let report = evaluate(&pack, &facts)?;
    assert_eq!(
        report.diagnostics[0].message,
        "The measured `page_limit` is 900 pages. Example requires one value that its table lists."
    );
    Ok(())
}

#[test]
fn one_alternative_that_holds_excuses_the_others() -> TestResult {
    let rules = [
        rule("WORDS", V::WordLimit, Limit::at_most(100.0, Unit::Words)).any_of("length"),
        rule("PAGES", V::PageLimit, Limit::at_most(2.0, Unit::Pages)).any_of("length"),
    ];
    let pack = pack(&rules, &[]);
    let words = |count| (v(V::WordLimit), Number(count, Unit::Words));
    let pages = |count| (v(V::PageLimit), Number(count, Unit::Pages));
    let cases = [
        (vec![words(100.0), pages(3.0)], Status::Pass),
        (vec![words(101.0), pages(2.0)], Status::Pass),
        (vec![pages(2.0)], Status::Pass),
        (vec![words(101.0), pages(3.0)], Status::Fail),
        (vec![words(101.0)], Status::Incomplete),
    ];
    for (doc, expected) in cases {
        let facts = Doc::new(&doc).facts()?;
        let report = evaluate(&pack, &facts)?;
        assert_eq!(report.status, expected, "{doc:?}");
        let failed = if expected == Status::Fail {
            vec!["WORDS"]
        } else {
            vec![]
        };
        assert_eq!(report.failed_rule_ids(), failed, "{doc:?}");
    }
    Ok(())
}

#[test]
fn a_body_rule_governs_other_text_until_that_text_has_its_own_rule() -> TestResult {
    let body = rule("BODY", V::FontSize, Limit::at_least(14.0, Unit::Point));
    let notes =
        rule("NOTES", V::FontSize, Limit::at_least(10.0, Unit::Point)).on(Element::Footnote);
    let facts = Doc::new(&[
        (v(V::FontSize), Number(14.0, Unit::Point)),
        (
            v(V::FontSize).on(Element::Footnote),
            Number(10.0, Unit::Point),
        ),
    ])
    .facts()?;
    let only_body = [body];
    let with_notes = [body, notes];
    assert_eq!(
        evaluate(&pack(&only_body, &[]), &facts)?.failed_rule_ids(),
        ["BODY"]
    );
    assert_eq!(
        evaluate(&pack(&with_notes, &[]), &facts)?.status,
        Status::Pass
    );
    Ok(())
}

#[test]
fn an_undeclared_document_type_leaves_the_report_incomplete() -> TestResult {
    let rules = [
        rule("REPLY", V::PageLimit, Limit::at_most(15.0, Unit::Pages)).for_type("reply_brief"),
        rule("MAIN", V::PageLimit, Limit::at_most(30.0, Unit::Pages)).for_type("principal_brief"),
    ];
    let choices: &[&[&str]] = &[&["principal_brief", "reply_brief"]];
    let pack = pack(&rules, choices);
    let doc = Doc::new(&[(v(V::PageLimit), Number(20.0, Unit::Pages))]);

    let undeclared = doc.facts()?;
    let report = evaluate(&pack, &undeclared)?;
    assert_eq!(report.status, Status::Incomplete);
    assert_eq!(report.unmeasured_rule_ids(), ["REPLY", "MAIN"]);
    assert_eq!(report.diagnostics[0].code, "W_FOR_DOCUMENT_TYPE");

    let principal = doc.clone().typed(&["Principal Brief"]).facts()?;
    assert_eq!(evaluate(&pack, &principal)?.status, Status::Pass);
    let reply = doc.typed(&["reply_brief"]).facts()?;
    assert_eq!(evaluate(&pack, &reply)?.failed_rule_ids(), ["REPLY"]);
    Ok(())
}

#[test]
fn rules_on_an_absent_element_or_file_do_not_apply() -> TestResult {
    let rules = [
        rule("NOTES", V::FontSize, Limit::exactly(10.0, Unit::Point)).on(Element::Footnote),
        rule("LAYERS", V::ImageLayers, Limit::PROHIBITED).in_file(FileKind::TiffFigure),
    ];
    let pack = pack(&rules, &[]);
    let doc = Doc::default().without(Element::Footnote);
    let facts = doc.clone().without_file(FileKind::Figure).facts()?;
    let report = evaluate(&pack, &facts)?;
    assert_eq!(report.status, Status::Pass);
    for id in ["NOTES", "LAYERS"] {
        let found = outcome(&report, id);
        assert!(matches!(found, Some(Outcome::NotApplicable(_))), "{id}");
    }
    let facts = doc.without_file(FileKind::EpsFigure).facts()?;
    assert_eq!(evaluate(&pack, &facts)?.unmeasured_rule_ids(), ["LAYERS"]);
    Ok(())
}

#[test]
fn a_figure_rule_reads_tiff_and_eps_files_and_not_the_reverse() -> TestResult {
    let tiff = (
        v(V::ResolutionDpi).in_file(FileKind::TiffFigure),
        Number(72.0, Unit::Dpi),
    );
    let facts = Doc::new(&[tiff]).facts()?;
    let limit = Limit::at_least(300.0, Unit::Dpi);
    let figure = [rule("FIGURE", V::ResolutionDpi, limit)];
    let eps = [rule("EPS", V::ResolutionDpi, limit).in_file(FileKind::EpsFigure)];
    assert_eq!(
        evaluate(&pack(&figure, &[]), &facts)?.failed_rule_ids(),
        ["FIGURE"]
    );
    assert_eq!(
        evaluate(&pack(&eps, &[]), &facts)?.status,
        Status::Incomplete
    );
    Ok(())
}

#[test]
fn a_fact_that_does_not_fit_its_check_is_refused() -> TestResult {
    let mut facts = DocumentFacts::new("x.pdf");
    assert_eq!(
        facts.measure(v(V::WordLimit), -1.0, Unit::Words),
        Err(FactError::InvalidNumber(-1.0))
    );
    assert!(matches!(
        facts.measure(v(V::PageWidth), f64::NAN, Unit::Inch),
        Err(FactError::InvalidNumber(_))
    ));
    assert!(matches!(
        facts.measure(v(V::PageWidth), 8.0, Unit::Dpi),
        Err(FactError::WrongValue(..))
    ));
    assert!(matches!(
        facts.name(v(V::PageWidth), "wide"),
        Err(FactError::WrongValue(..))
    ));
    assert!(matches!(
        facts.flag(v(V::PageNumbers).on(Element::Cover), true),
        Err(FactError::WrongScope(_))
    ));
    assert_eq!(
        facts.name(v(V::FontFamily), " - "),
        Err(FactError::EmptyToken(" - ".to_owned()))
    );
    assert_eq!(facts, DocumentFacts::new("x.pdf"));
    Ok(())
}

#[test]
fn a_pack_outside_the_vocabulary_does_not_run() {
    let width = rule("R", V::PageWidth, Limit::exactly(8.0, Unit::Inch));
    let broken = [
        vec![],
        vec![width, width],
        vec![Rule { id: " ", ..width }],
        vec![Rule {
            clause_quote: "",
            ..width
        }],
        vec![Rule {
            source_url: "file:///rules",
            ..width
        }],
        vec![width.on(Element::Cover)],
        vec![width.in_file(FileKind::Figure)],
        vec![width.for_type("Reply Brief")],
        vec![width.any_of("alone")],
        vec![Rule {
            unit: Unit::Dpi,
            ..width
        }],
        vec![Rule {
            operator: Operator::Required,
            ..width
        }],
        vec![Rule {
            value: RuleValue::Token("wide"),
            ..width
        }],
        vec![Rule {
            value: RuleValue::Number(f64::NAN),
            ..width
        }],
        vec![rule(
            "R",
            V::PageWidth,
            Limit::between(9.0, 8.0, Unit::Inch),
        )],
        vec![rule("R", V::FontFamily, Limit::one_of(&["times", "arial"]))],
        vec![rule("R", V::FontFamily, Limit::one_of(&[]))],
        vec![rule("R", V::PrintSides, Limit::is("triple"))],
        vec![rule("R", V::PageWidth, Limit::exactly_by(&[], Unit::Inch))],
        vec![width.when(Condition::NotType("Reply Brief"))],
        vec![width.when(Condition::Measured(v(V::PageLimit), Limit::REQUIRED))],
    ];
    let facts = DocumentFacts::new("x.pdf");
    for (index, rules) in broken.iter().enumerate() {
        assert!(evaluate(&pack(rules, &[]), &facts).is_err(), "pack {index}");
    }
    let rules = [width];
    assert_eq!(pack(&rules, &[]).validate(), Ok(()));
    assert!(matches!(
        pack(&rules, &[&[]]).validate(),
        Err(PackError { rule_id: None, .. })
    ));
}

#[test]
fn quantities_reject_negative_lengths_and_fractional_counts() -> TestResult {
    let mut facts = DocumentFacts::new("x.pdf");
    for key in [
        v(V::ImageHeight),
        v(V::TextAreaWidth),
        v(V::MarginTop),
        v(V::PageWidth),
        v(V::FontSize),
        x(X::TrimWidth),
    ] {
        assert_eq!(
            facts.measure(key, -1.0, Unit::Inch),
            Err(FactError::InvalidNumber(-1.0)),
            "{key:?}"
        );
    }
    for unit in [
        Unit::Pixel,
        Unit::Words,
        Unit::Pages,
        Unit::Lines,
        Unit::Copies,
        Unit::Count,
    ] {
        assert_eq!(
            Quantity::new(299.5, unit),
            Err(FactError::InvalidNumber(299.5)),
            "{unit}"
        );
    }
    assert_eq!(
        facts.measure(v(V::WordLimit).on(Element::Abstract), 299.5, Unit::Words),
        Err(FactError::InvalidNumber(299.5))
    );
    facts.measure(v(V::FontSize), 10.5, Unit::Point)?;
    Ok(())
}

#[test]
fn a_typeface_classification_must_be_known() {
    let mut facts = DocumentFacts::new("brief.pdf");
    let key = v(V::TypefaceSpacing);
    assert!(matches!(
        facts.name(key, "unknown"),
        Err(FactError::WrongValue(..))
    ));
    assert!(matches!(
        facts.record(key, weavon_for::FactValue::Token("other".into()), None),
        Err(FactError::WrongValue(..))
    ));
    assert_eq!(facts, DocumentFacts::new("brief.pdf"));
}

#[test]
fn a_numeric_value_cannot_replace_a_language() -> TestResult {
    let language = *support::pack("plos-one")?
        .rules()
        .iter()
        .find(|rule| rule.id == "PLOS-11")
        .ok_or("missing language rule")?;
    let rules = [Rule {
        value: RuleValue::Number(3.0),
        ..language
    }];
    let error = pack(&rules, &[])
        .validate()
        .err()
        .ok_or("accepted a numeric language")?;
    assert_eq!(error.rule_id.as_deref(), Some("PLOS-11"));
    Ok(())
}

#[test]
fn conversions_cannot_produce_infinite_lengths() -> TestResult {
    assert_eq!(Quantity::new(f64::MAX, Unit::Inch)?.to(Unit::Point), None);
    let mm = Quantity::new(f64::MAX, Unit::Point)?
        .to(Unit::Millimeter)
        .ok_or("the smaller value fits")?;
    assert!(mm.value().is_finite());
    Ok(())
}
