//! Each rule of each built-in pack catches its own violation, and nothing else.

mod planted;
mod support;

use std::collections::BTreeSet;

use planted::Plant;
use planted::court::{
    CHART, FRAP_COVERS, LENGTHS, frap, frap_appellant, frap_monospaced, frap_plants,
};
use planted::court::{scotus, scotus_petition, scotus_plants, scotus_united_states};
use planted::journal::{plos, plos_plants};
use planted::patent::{uspto, uspto_plants};
use planted::print::{ingram, ingram_plants, kdp, kdp_plants};
use support::Value::{Flag, Name, Number};
use support::{Doc, TestResult, pack, v, x};
use weavon_for::CheckType as V;
use weavon_for::ExtensionCheck as X;
use weavon_for::{
    BUILTIN_PACKS, Element, FileKind, Outcome, RuleValue, Severity, Status, Unit, evaluate,
};

fn plants() -> Vec<Plant> {
    [
        ingram_plants(),
        kdp_plants(),
        uspto_plants(),
        scotus_plants(),
        frap_plants(),
        plos_plants(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn clean_submissions() -> Vec<(&'static str, Doc)> {
    let mut clean = vec![
        ("ingramspark", ingram()),
        ("kdp", kdp()),
        ("uspto-docx", uspto()),
        ("scotus-rule-33", scotus_petition()),
        ("scotus-rule-33", scotus_united_states()),
        ("scotus-rule-33", scotus(&["other"], 20000.0, "tan")),
        ("frap-rule-32", frap_appellant()),
        ("frap-rule-32", frap_monospaced()),
        ("plos-one", plos()),
    ];
    for (name, words, _, cover, _) in CHART {
        clean.push(("scotus-rule-33", scotus(&[name], *words, cover)));
    }
    for length in LENGTHS {
        clean.push(("frap-rule-32", length.brief(length.pages)));
    }
    for (_, types, cover) in FRAP_COVERS {
        clean.push(("frap-rule-32", frap(types, 15.0, cover)));
    }
    clean
}

#[test]
fn a_clean_submission_passes_each_rule_that_applies() -> TestResult {
    for (id, clean) in clean_submissions() {
        let facts = clean.facts()?;
        let report = evaluate(pack(id)?, &facts)?;
        assert_eq!(
            report.status,
            Status::Pass,
            "{id}: {:?}",
            report.diagnostics
        );
        assert!(report.diagnostics.is_empty(), "{id}");
    }
    Ok(())
}

#[test]
fn each_plant_breaks_its_own_rule_and_no_other_rule() -> TestResult {
    let plants = plants();
    assert!(plants.len() >= 45, "{} plants", plants.len());
    for plant in &plants {
        let facts = plant.submission.facts()?;
        let report = evaluate(pack(plant.destination)?, &facts)?;
        assert_eq!(report.failed_rule_ids(), [plant.rule]);
        assert_eq!(
            report.unmeasured_rule_ids(),
            [""; 0],
            "the plant for {}",
            plant.rule
        );

        let [diagnostic] = report.diagnostics.as_slice() else {
            return Err(format!("{} gives {:?}", plant.rule, report.diagnostics).into());
        };
        assert_eq!(diagnostic.rule_id.as_deref(), Some(plant.rule));
        assert!(diagnostic.fix.is_some(), "{}", plant.rule);
        let status = match diagnostic.severity {
            Severity::Error => Status::Fail,
            Severity::Warning => Status::PassWithWarnings,
            Severity::Info => Status::Pass,
        };
        assert_eq!(report.status, status, "{}", plant.rule);
    }
    Ok(())
}

#[test]
fn each_rule_has_a_plant() {
    let planted: BTreeSet<&str> = plants().iter().map(|plant| plant.rule).collect();
    let mut length_sets = BTreeSet::new();
    let without_plant: Vec<&str> = BUILTIN_PACKS
        .iter()
        .flat_map(|pack| pack.rules())
        .filter(|rule| rule.any_of.is_none_or(|set| length_sets.insert(set)))
        .map(|rule| rule.id)
        .filter(|id| !planted.contains(id))
        .collect();
    assert_eq!(without_plant, [""; 0]);
}

#[test]
fn a_brief_meets_its_length_limit_by_words_by_pages_or_by_lines() -> TestResult {
    let frap_pack = pack("frap-rule-32")?;
    for length in LENGTHS {
        let (words, pages, lines) = (length.words, length.pages, length.lines);
        let over = 1.0;
        let cases = [
            ("proportional", words, pages + over, lines + over, true),
            ("proportional", words + over, pages, lines + over, true),
            ("proportional", words + over, pages + over, lines, false),
            ("monospaced", words + over, pages + over, lines, true),
            (
                "monospaced",
                words + over,
                pages + over,
                lines + over,
                false,
            ),
        ];
        for (spacing, words, pages, lines, accepted) in cases {
            let brief = length
                .brief(pages)
                .with(v(V::CertificateOfCompliance), Flag(true))
                .with(v(V::TypefaceSpacing), Name(spacing))
                .with(v(V::MonospacedPitch), Number(10.0, Unit::Cpi))
                .with(v(V::WordLimit), Number(words, Unit::Words))
                .with(v(V::LineLimit), Number(lines, Unit::Lines));
            let facts = brief.facts()?;
            let report = evaluate(frap_pack, &facts)?;
            let expected = if accepted {
                vec![]
            } else {
                vec![length.lead_rule]
            };
            assert_eq!(
                report.failed_rule_ids(),
                expected,
                "{spacing}: {words} words, {pages} pages, {lines} lines"
            );
        }
    }
    Ok(())
}

#[test]
fn the_kdp_gutter_grows_with_the_page_count() -> TestResult {
    let kdp_pack = pack("kdp")?;
    let tiers = [
        (24.0, 150.0, 0.375),
        (151.0, 300.0, 0.5),
        (301.0, 500.0, 0.625),
        (501.0, 700.0, 0.75),
        (701.0, 828.0, 0.875),
    ];
    for (first, last, gutter) in tiers {
        for pages in [first, last] {
            let book = kdp().with(v(V::PageLimit), Number(pages, Unit::Pages));
            for (margin, expected) in [(gutter, vec![]), (gutter - 0.01, vec!["KDP-02"])] {
                let book = book
                    .clone()
                    .with(x(X::MarginInside), Number(margin, Unit::Inch));
                let facts = book.facts()?;
                let report = evaluate(kdp_pack, &facts)?;
                assert_eq!(
                    report.failed_rule_ids(),
                    expected,
                    "{pages} pages, {margin} in"
                );
            }
        }
    }
    for pages in [23.0, 829.0] {
        let book = kdp()
            .with(v(V::PageLimit), Number(pages, Unit::Pages))
            .with(x(X::MarginInside), Number(1.0, Unit::Inch));
        let facts = book.facts()?;
        let report = evaluate(kdp_pack, &facts)?;
        assert_eq!(report.failed_rule_ids(), ["KDP-02"], "{pages} pages");
    }
    Ok(())
}

#[test]
fn kdp_accepts_each_listed_trim_size_and_no_other_pair() -> TestResult {
    let sizes = [
        (5.0, 8.0),
        (5.06, 7.81),
        (5.25, 8.0),
        (5.5, 8.5),
        (6.0, 9.0),
        (6.14, 9.21),
        (6.69, 9.61),
        (7.0, 10.0),
        (7.44, 9.69),
        (7.5, 9.25),
        (8.0, 10.0),
        (8.25, 6.0),
        (8.25, 8.25),
        (8.5, 8.5),
        (8.5, 11.0),
        (8.27, 11.69),
    ];
    for (width, _) in sizes {
        for (_, height) in sizes {
            let listed = sizes.contains(&(width, height));
            let book = kdp()
                .with(x(X::TrimWidth), Number(width, Unit::Inch))
                .with(x(X::TrimHeight), Number(height, Unit::Inch));
            let facts = book.facts()?;
            let report = evaluate(pack("kdp")?, &facts)?;
            let expected = if listed { vec![] } else { vec!["KDP-01"] };
            assert_eq!(report.failed_rule_ids(), expected, "{width} x {height} in");
        }
    }
    let book = kdp().with(x(X::TrimWidth), Number(9.0, Unit::Inch));
    let facts = book.facts()?;
    let report = evaluate(pack("kdp")?, &facts)?;
    assert_eq!(
        report.failed_rule_ids(),
        ["KDP-01"],
        "a width with no entry"
    );
    Ok(())
}

#[test]
fn bleed_rules_wait_for_bleed_elements() -> TestResult {
    let outside = |margin| kdp().with(x(X::MarginOutside), Number(margin, Unit::Inch));
    let no_bleed = [
        ("ingramspark", ingram().missing(x(X::BleedBindEdge)), vec![]),
        ("kdp", outside(0.25), vec![]),
        ("kdp", outside(0.24), vec!["KDP-04"]),
    ];
    for (id, submission, expected) in no_bleed {
        let submission = submission
            .with(x(X::BleedElements), Flag(false))
            .missing(x(X::BleedTrimEdges));
        let facts = submission.facts()?;
        let report = evaluate(pack(id)?, &facts)?;
        assert_eq!(report.failed_rule_ids(), expected, "{id}");
        assert_eq!(report.unmeasured_rule_ids(), [""; 0], "{id}");
    }
    Ok(())
}

#[test]
fn a_plos_figure_stays_between_both_ends_of_each_range() -> TestResult {
    let figure_type = v(V::FontSize)
        .on(Element::FigureText)
        .in_file(FileKind::Figure);
    let ranges = [
        (v(V::ImageWidth), Unit::Inch, (2.63, 7.5), 0.01, "PLOS-22"),
        (
            v(V::ResolutionDpi),
            Unit::Dpi,
            (300.0, 600.0),
            1.0,
            "PLOS-24",
        ),
        (figure_type, Unit::Point, (8.0, 12.0), 0.1, "PLOS-27"),
    ];
    for (key, unit, (low, high), step, rule) in ranges {
        for (value, expected) in [
            (low - step, vec![rule]),
            (low, vec![]),
            (high, vec![]),
            (high + step, vec![rule]),
        ] {
            let facts = plos().with(key, Number(value, unit)).facts()?;
            let report = evaluate(pack("plos-one")?, &facts)?;
            assert_eq!(report.failed_rule_ids(), expected, "{value} {unit}");
        }
    }
    Ok(())
}

#[test]
fn a_brief_of_the_united_states_has_a_gray_cover_and_keeps_its_word_limit() -> TestResult {
    let brief = scotus_united_states().with(v(V::WordLimit), Number(9001.0, Unit::Words));
    let facts = brief.facts()?;
    let report = evaluate(pack("scotus-rule-33")?, &facts)?;
    assert_eq!(report.failed_rule_ids(), ["SCOTUS-31"]);
    let chart_color = report.rules.iter().find(|r| r.rule.id == "SCOTUS-32");
    assert!(chart_color.is_some_and(|r| matches!(r.outcome, Outcome::NotApplicable(_))));
    Ok(())
}

#[test]
fn the_uspto_accepts_a4_and_letter_in_portrait_only() -> TestResult {
    let sheets = [
        (595.0, 842.0, true),
        (612.0, 792.0, true),
        (842.0, 595.0, false),
        (612.0, 1008.0, false),
        (595.0, 792.0, false),
    ];
    for (width, height, accepted) in sheets {
        let page = uspto()
            .with(v(V::PageWidth), Number(width, Unit::Point))
            .with(v(V::PageHeight), Number(height, Unit::Point));
        let facts = page.facts()?;
        let report = evaluate(pack("uspto-docx")?, &facts)?;
        let expected = if accepted { vec![] } else { vec!["USPTO-01"] };
        assert_eq!(report.failed_rule_ids(), expected, "{width} x {height} pt");
    }
    Ok(())
}

#[test]
fn each_name_that_a_source_lists_is_known() -> TestResult {
    let figure = |check| v(check).in_file(FileKind::Figure);
    let on = |check, element| v(check).on(element);
    let lists = [
        (
            "ingramspark",
            ingram(),
            v(V::FileFormat),
            true,
            "PDF/X-1a:2001, PDF/X-3:2002",
        ),
        (
            "ingramspark",
            ingram(),
            v(V::ColorSpace).in_file(FileKind::Document),
            true,
            "CMYK, grayscale, monochrome",
        ),
        (
            "uspto-docx",
            uspto(),
            v(V::LineSpacing),
            true,
            "double, one_and_half",
        ),
        (
            "uspto-docx",
            uspto(),
            x(X::FieldCodes),
            false,
            "ADDRESSBLOCK, ASK, AUTONUM, AUTONUMLGL, AUTONUMOUT, COMPARE, DATABASE, \
             DOCVARIABLE, FILLIN, FORMCHECKBOX, FORMDROPDOWN, GOTOBUTTON, GREETINGLINE, IF, \
             INCLUDEPICTURE, INCLUDETEXT, MACROBUTTON, MERGEFIELD, MERGEREC, MERGESEQ, NEXT, \
             NEXTIF, NOTEREF, PAGEREF, PRINT, QUOTE, RD, REF, SET, SKIPIF, STYLEREF, \
             USERADDRESS, USERINITIALS, USERNAME",
        ),
        (
            "scotus-rule-33",
            scotus_petition(),
            v(V::FontFamily),
            true,
            "Century, Century Expanded, New Century Schoolbook, Century Schoolbook",
        ),
        (
            "scotus-rule-33",
            scotus_petition(),
            v(V::BindingType),
            false,
            "spiral, plastic, metal, string",
        ),
        (
            "frap-rule-32",
            frap_appellant(),
            on(V::LineSpacing, Element::BlockQuote),
            true,
            "single, double",
        ),
        (
            "frap-rule-32",
            frap_appellant(),
            on(V::LineSpacing, Element::Heading),
            true,
            "single, double",
        ),
        (
            "frap-rule-32",
            frap_appellant(),
            on(V::LineSpacing, Element::Footnote),
            true,
            "single, double",
        ),
        (
            "frap-rule-32",
            frap_appellant(),
            on(V::FontSerifStyle, Element::Heading),
            true,
            "serif, sans-serif",
        ),
        (
            "frap-rule-32",
            frap_appellant(),
            on(V::FontSerifStyle, Element::Caption),
            true,
            "serif, sans-serif",
        ),
        (
            "frap-rule-32",
            frap_appellant(),
            on(V::TextStyle, Element::Emphasis),
            true,
            "italic, bold",
        ),
        (
            "frap-rule-32",
            frap_appellant(),
            on(V::TextStyle, Element::CaseName),
            true,
            "italic, underline",
        ),
        (
            "plos-one",
            plos(),
            v(V::FileFormat),
            true,
            "DOC, DOCX, RTF, PDF",
        ),
        ("plos-one", plos(), figure(V::FileFormat), true, "TIFF, EPS"),
        (
            "plos-one",
            plos(),
            figure(V::FontFamily).on(Element::FigureText),
            true,
            "Arial, Times, Symbol",
        ),
        (
            "plos-one",
            plos(),
            figure(V::ColorSpace),
            true,
            "RGB, grayscale",
        ),
    ];
    for (id, clean, key, accepted, names) in lists {
        for name in names.split(", ") {
            let mut facts = clean.clone().missing(key).facts()?;
            facts.name(key, name)?;
            let report = evaluate(pack(id)?, &facts)?;
            assert_eq!(
                report.failed_rule_ids().is_empty(),
                accepted,
                "{id}: {} {name}",
                key.check
            );
        }
    }
    Ok(())
}

#[test]
fn the_uspto_fonts_equal_the_published_list() -> TestResult {
    let published = include_str!("data/uspto-docx-supported-fonts-2026-03.csv");
    let names: BTreeSet<String> = published
        .lines()
        .skip(1)
        .map(|name| name.trim().replace(['-', ' '], "_"))
        .collect();
    let rule = pack("uspto-docx")?
        .rules()
        .iter()
        .find(|rule| rule.check_type == V::FontFamily.into())
        .ok_or("no font rule")?;
    let RuleValue::Set(tokens) = rule.value else {
        return Err("the font rule must have a set".into());
    };
    assert_eq!(
        names,
        tokens.iter().map(|name| (*name).to_owned()).collect()
    );
    Ok(())
}

#[test]
fn kdp_checks_page_count_and_gutter_for_each_wide_trim() -> TestResult {
    for (width, height, max, rule) in [
        (8.25, 6.0, 800.0, "KDP-16"),
        (8.25, 8.25, 800.0, "KDP-16"),
        (8.5, 8.5, 600.0, "KDP-17"),
        (8.5, 11.0, 600.0, "KDP-17"),
        (8.27, 11.69, 780.0, "KDP-18"),
    ] {
        let book = kdp()
            .with(x(X::TrimWidth), Number(width, Unit::Inch))
            .with(x(X::TrimHeight), Number(height, Unit::Inch))
            .with(x(X::MarginInside), Number(0.875, Unit::Inch));
        for pages in [max, max + 1.0, max + 2.0, 828.0] {
            let facts = book
                .clone()
                .with(v(V::PageLimit), Number(pages, Unit::Pages))
                .facts()?;
            let report = evaluate(pack("kdp")?, &facts)?;
            if pages == max {
                assert_eq!(report.status, Status::Pass);
            } else {
                assert_eq!(
                    report.failed_rule_ids(),
                    [rule],
                    "{width} x {height} at {pages} pages"
                );
            }
        }
        let facts = book
            .with(v(V::PageLimit), Number(max, Unit::Pages))
            .with(x(X::MarginInside), Number(0.5, Unit::Inch))
            .facts()?;
        assert_eq!(
            evaluate(pack("kdp")?, &facts)?.failed_rule_ids(),
            ["KDP-02"]
        );
    }
    Ok(())
}

#[test]
fn the_line_limit_requires_only_monospaced_body_text() -> TestResult {
    for length in LENGTHS {
        let brief = length
            .brief(length.pages + 1.0)
            .with(v(V::CertificateOfCompliance), Flag(true))
            .with(v(V::MonospacedPitch), Number(10.0, Unit::Cpi))
            .with(v(V::WordLimit), Number(length.words + 1.0, Unit::Words))
            .with(v(V::LineLimit), Number(length.lines, Unit::Lines));
        let mut separate = brief.facts()?;
        separate.name(v(V::TypefaceSpacing), "monospaced")?;
        let mixed = brief
            .clone()
            .with(v(V::TypefaceSpacing), Name("mixed"))
            .facts()?;
        for facts in [separate, mixed] {
            let report = evaluate(pack("frap-rule-32")?, &facts)?;
            assert_eq!(report.status, Status::Fail);
            assert_eq!(report.failed_rule_ids(), [length.lead_rule]);
        }
        let small = brief
            .with(v(V::TypefaceSpacing), Name("mixed"))
            .with(v(V::FontSize), Number(6.0, Unit::Point))
            .with(v(V::MonospacedPitch), Number(12.0, Unit::Cpi))
            .facts()?;
        let report = evaluate(pack("frap-rule-32")?, &small)?;
        assert!(report.failed_rule_ids().contains(&"FRAP-16"));
        assert!(report.failed_rule_ids().contains(&"FRAP-17"));
    }
    Ok(())
}

#[test]
fn a_heading_cannot_supply_the_body_font_size() -> TestResult {
    let facts = kdp()
        .missing(v(V::FontSize))
        .with(
            v(V::FontSize).on(Element::Heading),
            Number(12.0, Unit::Point),
        )
        .facts()?;
    let report = evaluate(pack("kdp")?, &facts)?;
    assert_eq!(report.status, Status::Incomplete);
    assert_eq!(report.unmeasured_rule_ids(), ["KDP-07"]);
    Ok(())
}
