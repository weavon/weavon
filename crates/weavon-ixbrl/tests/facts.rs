//! Reads single facts and checks the number, the accuracy and the refusals.

mod common;

use common::{YEAR_2025, context, fact, page, page_with, read, segment};
use weavon_ixbrl::{
    Accuracy, Cause, Decimal, Fact, Number, Period, Place, Rejection, SignConvention, Status,
    Unreadable,
};

const PLAIN: &str = r#"contextRef="y25" unitRef="usd" decimals="INF""#;

fn only_fact(body: &str) -> Fact {
    let filing = read(&page(body));
    assert_eq!(filing.facts().len(), 1);
    filing.facts()[0].clone()
}

fn number(body: &str) -> Result<Number, Unreadable> {
    only_fact(body).reading
}

/// The value of a text in a format, or the refusal.
fn value(format: &str, text: &str) -> Result<String, Unreadable> {
    let body = fact("A", &format!(r#"{PLAIN} format="{format}""#), text);
    number(&body).map(|number| number.value.to_string())
}

#[test]
fn reads_each_number_format() {
    for (format, text, expected) in [
        ("ixt:numdotdecimal", "1,234,567.89", "1,234,567.89"),
        ("ixt:numdotdecimal", "1 234 567", "1,234,567"),
        ("ixt:numdotdecimal", "1&#160;234", "1,234"),
        ("ixt:numdotdecimal", "0.05", "0.05"),
        ("ixt:numcommadecimal", "1.234.567,89", "1,234,567.89"),
        ("ixt:numcommadecimal", "1&#xa0;234,5", "1,234.5"),
        ("ixt:numdotdecimalin", "12,34,567.5", "1,234,567.5"),
        ("ixt:numunitdecimal", "3.000 euro 5 cent", "3,000.05"),
        ("ixt:numunitdecimal", "３，０００円５０銭", "3,000.50"),
        ("ixt:zerodash", "-", "0"),
        ("ixt:zerodash", "&#8212;", "0"),
        ("ixt4:num-dot-decimal", "1,234.5", "1,234.5"),
        ("ixt4:num-dot-decimal", ".5", "0.5"),
        ("ixt4:num-comma-decimal", "1 234,56", "1,234.56"),
        ("ixt4:num-unit-decimal", "12 rupees 7 paise", "12.07"),
        ("ixt4:fixed-zero", "&#8212;", "0"),
        ("ixt4:fixed-zero", "nil", "0"),
        ("ixt4:fixedzero", "-", "0"),
    ] {
        assert_eq!(
            value(format, text).as_deref(),
            Ok(expected),
            "{format} {text}"
        );
    }
}

#[test]
fn refuses_a_text_that_does_not_match_its_format() {
    for (format, text) in [
        ("ixt:numdotdecimal", "1,23"),
        ("ixt:numdotdecimal", "1,2345"),
        ("ixt:numdotdecimal", "1.234,5"),
        ("ixt:numdotdecimal", "1,234."),
        ("ixt:numdotdecimal", "(1,234)"),
        ("ixt:numdotdecimal", "-5"),
        ("ixt:numdotdecimal", "$5"),
        ("ixt:numdotdecimal", ""),
        ("ixt:numcommadecimal", "1,234,567"),
        ("ixt:numdotdecimalin", "123,45,678"),
        ("ixt:numunitdecimal", "3000"),
        ("ixt:zerodash", "0"),
        ("ixt:zerodash", "--"),
        ("ixt4:num-dot-decimal", ","),
        ("ixt4:num-dot-decimal", "1.2.3"),
    ] {
        assert_eq!(
            value(format, text),
            Err(Unreadable::Text),
            "{format} {text}"
        );
    }
}

#[test]
fn refuses_a_format_that_is_not_a_number_format_of_the_registry() {
    for format in [
        "ixt:datedaymonthyear",
        "ex:numdotdecimal",
        "missing:numdotdecimal",
    ] {
        assert_eq!(
            value(format, "1"),
            Err(Unreadable::Format(format.to_owned()))
        );
    }
}

#[test]
fn reads_a_number_with_no_format_as_a_decimal() {
    let plain = |text: &str| {
        let body = format!(r#"<ix:nonFraction name="ex:A" {PLAIN}> {text} </ix:nonFraction>"#);
        number(&body).map(|number| number.value.to_string())
    };
    assert_eq!(plain("1234.50").as_deref(), Ok("1,234.50"));
    for text in ["-5", "1,234", "1e6", "INF", "", "."] {
        assert_eq!(plain(text), Err(Unreadable::Text), "{text}");
    }
}

#[test]
fn applies_the_scale_and_the_sign_exactly() {
    let read = |attributes: &str, text: &str| {
        let body = fact(
            "A",
            &format!(r#"contextRef="y25" unitRef="usd" {attributes}"#),
            text,
        );
        number(&body).map(|number| (number.value.units(), number.value.exponent()))
    };
    assert_eq!(read(r#"decimals="-6" scale="6""#, "1,234"), Ok((1234, 6)));
    assert_eq!(
        read(r#"decimals="-5" scale="6" sign="-""#, "1.5"),
        Ok((-15, 5))
    );
    assert_eq!(read(r#"decimals="3" scale="-2""#, "12.5"), Ok((125, -3)));
    assert_eq!(read(r#"decimals="0" scale=" 3 ""#, "7"), Ok((7, 3)));
    let digits = "9".repeat(38);
    assert_eq!(
        read(r#"decimals="INF""#, &digits),
        Ok((digits.parse().expect("valid filing fixture"), 0))
    );
}

#[test]
fn refuses_a_number_that_has_no_exact_form() {
    let read =
        |attributes: &str, text: &str| number(&fact("A", &format!("{PLAIN} {attributes}"), text));
    assert_eq!(read("", &"9".repeat(40)), Err(Unreadable::Text));
    assert_eq!(read("", &"0".repeat(300)), Err(Unreadable::Length));
    assert_eq!(read(r#"scale="60""#, "1234567890"), Err(Unreadable::Range));
    assert_eq!(
        read(r#"scale="61""#, "1"),
        Err(Unreadable::Attribute("scale"))
    );
    assert_eq!(
        read(r#"scale="six""#, "1"),
        Err(Unreadable::Attribute("scale"))
    );
    assert_eq!(read(r#"sign="+""#, "1"), Err(Unreadable::Attribute("sign")));
}

#[test]
fn reads_the_accuracy_from_decimals_or_precision() {
    let accuracy = |attributes: &str, text: &str| {
        let body = fact(
            "A",
            &format!(r#"contextRef="y25" unitRef="usd" {attributes}"#),
            text,
        );
        number(&body).expect("valid filing fixture").accuracy
    };
    assert_eq!(
        accuracy(r#"decimals="-6" scale="6""#, "12"),
        Accuracy::Decimals(-6)
    );
    assert_eq!(accuracy(r#"decimals="2""#, "1.25"), Accuracy::Decimals(2));
    assert_eq!(accuracy(r#"decimals="INF""#, "1.25"), Accuracy::Exact);
    assert_eq!(accuracy(r#"precision="INF""#, "1.25"), Accuracy::Exact);
    // 123,456 with four correct digits is correct to hundreds.
    assert_eq!(
        accuracy(r#"precision="4""#, "123456"),
        Accuracy::Decimals(-2)
    );
    for unknown in [
        "",
        r#"decimals="x""#,
        r#"decimals="0" precision="1""#,
        r#"precision="0""#,
    ] {
        assert_eq!(accuracy(unknown, "5"), Accuracy::Unknown, "{unknown}");
    }
    assert_eq!(accuracy(r#"precision="3""#, "0"), Accuracy::Unknown);
}

#[test]
fn records_how_the_document_shows_a_negative_number() {
    let sign = |before: &str| {
        let negative = r#"contextRef="y25" unitRef="usd" decimals="0" sign="-""#;
        let body = format!("<p>Loss {before}</p>{}", fact("A", negative, "5"));
        number(&body).expect("valid filing fixture").sign
    };
    assert_eq!(sign("("), SignConvention::AccountingParens);
    assert_eq!(sign("($ "), SignConvention::AccountingParens);
    assert_eq!(sign("\u{2212}"), SignConvention::Explicit);
    assert_eq!(sign("of"), SignConvention::UnsignedContra);
}

#[test]
fn reads_the_number_of_nested_facts_for_each_of_them() {
    let shared = r#"unitRef="usd" scale="6" format="ixt:numdotdecimal""#;
    let body = format!(
        r#"<ix:nonFraction name="ex:Outer" contextRef="y25" decimals="-6" {shared}><ix:nonFraction
 name="ex:Inner" contextRef="y24" decimals="-5" {shared}>1,234</ix:nonFraction></ix:nonFraction>"#
    );
    let filing = read(&page(&body));
    let read: Vec<(&str, String)> = filing
        .facts()
        .iter()
        .map(|fact| {
            (
                fact.concept.local(),
                fact.reading
                    .clone()
                    .expect("valid filing fixture")
                    .value
                    .to_string(),
            )
        })
        .collect();
    let expected = [("Outer", "1,234,000,000"), ("Inner", "1,234,000,000")];
    assert_eq!(read, expected.map(|(name, value)| (name, value.to_owned())));
}

#[test]
fn refuses_nested_facts_that_disagree() {
    let nested = |outer: &str, inner: &str, after: &str| {
        let body = format!(
            r#"<ix:nonFraction name="ex:A" contextRef="y25" decimals="0" {outer}><ix:nonFraction
 name="ex:B" contextRef="y25" decimals="0" {inner}>12</ix:nonFraction>{after}</ix:nonFraction>"#
        );
        let filing = read(&page(&body));
        filing
            .facts()
            .iter()
            .map(|fact| fact.reading.clone().err())
            .collect::<Vec<_>>()
    };
    let usd = r#"unitRef="usd""#;
    let wrong = Some(Unreadable::Nesting);
    assert_eq!(
        nested(usd, r#"unitRef="usd" scale="3""#, ""),
        [wrong.clone(), wrong.clone()]
    );
    assert_eq!(
        nested(usd, r#"unitRef="eur""#, ""),
        [wrong.clone(), wrong.clone()]
    );
    assert_eq!(nested(usd, usd, "3"), [wrong, None]);
    assert_eq!(nested(usd, usd, " "), [None, None]);
}

#[test]
fn does_not_join_a_footnote_mark_to_a_number() {
    let body = fact("A", PLAIN, "12<sup>3</sup>");
    assert_eq!(number(&body), Err(Unreadable::Markup));
}

#[test]
fn joins_the_continuations_of_a_number() {
    let start = fact("A", &format!(r#"{PLAIN} continuedAt="c1""#), "1,2");
    let joined = format!(
        r#"{start}<ix:continuation id="c1" continuedAt="c2">34,<ix:exclude>page 5</ix:exclude></ix:continuation>
<div><ix:continuation id="c2">567</ix:continuation></div>"#
    );
    assert_eq!(
        number(&joined).expect("valid filing fixture").value,
        Decimal::new(1_234_567, 0).expect("valid filing fixture")
    );

    let dangling = format!(r#"{start}<ix:continuation id="c9">34</ix:continuation>"#);
    assert_eq!(number(&dangling), Err(Unreadable::Continuation));
    let circular =
        format!(r#"{start}<ix:continuation id="c1" continuedAt="c1">3</ix:continuation>"#);
    assert_eq!(number(&circular), Err(Unreadable::Continuation));
}

#[test]
fn reads_a_fact_inside_a_continuation_and_finds_its_place() {
    let body = format!(
        r#"<ix:continuation id="c1"><table><tr><td>{}</td></tr></table></ix:continuation>"#,
        fact("A", PLAIN, "5")
    );
    let fact = only_fact(&body);
    assert_eq!(fact.place, Place::TableCell);
    assert_eq!(
        fact.reading
            .expect("valid filing fixture")
            .value
            .to_string(),
        "5"
    );
}

#[test]
fn a_nil_fact_has_no_number() {
    let body = r#"<ix:nonFraction name="ex:A" contextRef="y25" unitRef="usd" xsi:nil="true"/>"#;
    assert_eq!(number(body), Err(Unreadable::Nil));
}

#[test]
fn rejects_a_fact_with_no_concept_context_or_unit() {
    for (attributes, reason) in [
        (
            r#"name="nowhere:A" contextRef="y25" unitRef="usd""#,
            Rejection::Concept,
        ),
        (r#"contextRef="y25" unitRef="usd""#, Rejection::Concept),
        (
            r#"name="ex:A" contextRef="y99" unitRef="usd""#,
            Rejection::Context,
        ),
        (
            r#"name="ex:A" contextRef="y25" unitRef="gbp""#,
            Rejection::Unit,
        ),
        (
            r#"name="ex:A" contextRef="y25" unitRef="usd" tupleRef="t""#,
            Rejection::Tuple,
        ),
    ] {
        let filing = read(&page(&format!(
            r#"<ix:nonFraction {attributes} decimals="0">1</ix:nonFraction>"#
        )));
        assert!(filing.facts().is_empty());
        assert_eq!(filing.rejected()[0].reason, reason, "{attributes}");
    }
}

#[test]
fn rejects_a_fact_whose_context_is_not_valid() {
    let period = |content: &str| {
        let contexts = context("c", content, "");
        let body = fact("A", r#"contextRef="c" unitRef="usd" decimals="0""#, "1");
        let filing = read(&page_with(&contexts, &body));
        filing.facts().first().map(|fact| {
            filing
                .context(fact)
                .expect("valid filing fixture")
                .period
                .to_string()
        })
    };
    let instant = |date: &str| period(&format!("<xbrli:instant>{date}</xbrli:instant>"));
    assert_eq!(instant("2024-02-29").as_deref(), Some("2024-02-29"));
    assert_eq!(
        instant("2025-01-01T00:00:00").as_deref(),
        Some("2024-12-31")
    );
    for date in [
        "2025-02-29",
        "2025-13-01",
        "2025-1-1",
        "2025-12-31T12:00:00",
        "+025-12-31",
        "",
    ] {
        assert_eq!(instant(date), None, "{date}");
    }
    let reversed =
        "<xbrli:startDate>2025-12-31</xbrli:startDate><xbrli:endDate>2025-01-01</xbrli:endDate>";
    assert_eq!(period(reversed), None);
    assert_eq!(period("<xbrli:forever/>").as_deref(), Some("forever"));
}

#[test]
fn two_different_contexts_with_one_id_are_not_usable() {
    let same = context("c", YEAR_2025, "").repeat(2);
    let different =
        context("c", YEAR_2025, "") + &context("c", YEAR_2025, &segment("ex:CloudMember"));
    let body = fact("A", r#"contextRef="c" unitRef="usd" decimals="0""#, "1");
    assert_eq!(read(&page_with(&same, &body)).facts().len(), 1);
    assert_eq!(
        read(&page_with(&different, &body)).rejected()[0].reason,
        Rejection::Context
    );
}

#[test]
fn reads_dimensions_periods_and_units() {
    let typed = r#"<xbrldi:typedMember dimension="ex:SiteAxis"><ex:site>North</ex:site></xbrldi:typedMember>"#;
    let contexts = context("c", YEAR_2025, &(segment("ex:CloudMember") + typed));
    let body = fact("A", r#"contextRef="c" unitRef="eps" decimals="2""#, "1.25");
    let filing = read(&page_with(&contexts, &body));
    let fact = &filing.facts()[0];
    let context = filing.context(fact).expect("valid filing fixture");
    let labels: Vec<String> = context.dimensions.labels().collect();
    assert_eq!(
        labels,
        [
            "ex:SegmentAxis=ex:CloudMember",
            "ex:SiteAxis=<{http://example.com/2025}site>North</{http://example.com/2025}site>",
        ]
    );
    assert!(matches!(context.period, Period::Duration { .. }));
    assert_eq!(
        filing.unit(fact).expect("valid filing fixture").to_string(),
        "iso4217:USD/xbrli:shares"
    );
}

#[test]
fn an_unreadable_part_stops_the_check() {
    let body = common::millions("Total", "10")
        + &common::millions("A", "ten")
        + &common::millions("B", "4");
    let links = [common::link(
        "R",
        &[("Total", "A", "1"), ("Total", "B", "1")],
    )];
    common::with_graph(&page(&body), &links, |graph| {
        let Status::Refused(obstacles) = &graph.relations()[0].status else {
            panic!("the check used a fact with no number");
        };
        assert_eq!(obstacles[0].cause, Cause::Unreadable);
    });
}

#[test]
fn extreme_scales_are_attribute_errors_even_for_negative_zero() {
    for scale in ["-2147483648", "2147483647", "-2147483649"] {
        let attrs = format!(r#"{PLAIN} sign="-" scale="{scale}""#);
        assert_eq!(
            number(&fact("A", &attrs, "0")),
            Err(Unreadable::Attribute("scale"))
        );
    }
}

#[test]
fn unreadable_children_do_not_supply_a_number_to_the_parent() {
    let outer =
        |text: &str| format!(r#"<ix:nonFraction name="ex:A" {PLAIN}>{text}</ix:nonFraction>"#);
    for child in [
        outer("1<sup>2</sup>"),
        outer(&outer("3<sup>4</sup>")),
        "1<xbrli:unit/>2".into(),
    ] {
        let filing = read(&page(&outer(&child)));
        assert!(filing.facts()[0].reading.is_err(), "{child}");
    }
}

#[test]
fn a_continuation_must_identify_one_target_and_have_an_end() {
    let start = fact("A", &format!(r#"{PLAIN} continuedAt="c""#), "1");
    for rest in [
        r#"<ix:continuation id="c">2</ix:continuation>"#.repeat(2),
        format!(
            r#"<ix:continuation id="c" continuedAt="d">{}</ix:continuation><ix:continuation id="d" continuedAt="c"/>"#,
            "1".repeat(140)
        ),
    ] {
        assert_eq!(
            number(&format!("{start}{rest}")),
            Err(Unreadable::Continuation)
        );
    }
}

#[test]
fn a_format_must_belong_to_a_known_registry_version() {
    let body = fact("A", &format!(r#"{PLAIN} format="ixt:fixed-zero""#), "100");
    for date in ["2015-02-26", "unknown"] {
        let filing = read(&page(&body).replace("2015-02-26", date));
        assert_eq!(
            filing.facts()[0].reading,
            Err(Unreadable::Format("ixt:fixed-zero".into()))
        );
    }
}

#[test]
fn rejects_invalid_digit_groups_and_unit_suffixes() {
    for text in [
        "12,34 euro 50",
        "1 euro 2.3",
        "1 euro 05,",
        "1 euro, 05",
        "1.2 dollars 3",
    ] {
        assert_eq!(
            value("ixt:numunitdecimal", text),
            Err(Unreadable::Text),
            "{text}"
        );
    }
}

#[test]
fn conflicting_unit_definitions_are_rejected_in_either_order() {
    let body = fact("A", PLAIN, "1");
    let first = page(&body).replace(r#"id="eur""#, r#"id="usd""#);
    let reversed = first
        .replace(":USD", ":TEMP")
        .replace(":EUR", ":USD")
        .replace(":TEMP", ":EUR");
    for text in [first, reversed] {
        assert_eq!(read(&text).rejected()[0].reason, Rejection::Unit);
    }
}

#[test]
fn malformed_fact_attributes_cannot_bind_a_number() {
    let body = fact("A", PLAIN, "1");
    for (id, reason) in [("y25", Rejection::Context), ("usd", Rejection::Unit)] {
        for invalid in ["", "a b"] {
            let filing = read(&page(&body).replace(id, invalid));
            assert_eq!(filing.rejected().first().map(|f| f.reason), Some(reason));
        }
    }
    assert_eq!(
        number(&fact("A", &format!(r#"{PLAIN} xsi:nil="yes""#), "1")),
        Err(Unreadable::Attribute("xsi:nil"))
    );
}

#[test]
fn numeric_formats_follow_their_registry_version() {
    for (version, format, text, expected) in [
        ("2010-04-20", "numdash", "-", Some("0")),
        ("2010-04-20", "numdash", "—", None),
        ("2010-04-20", "numcommadot", "1234", None),
        ("2011-07-31", "numdotdecimal", "1234", Some("1,234")),
        (
            "2015-02-26",
            "numunitdecimalin",
            "12,34,567 rupees 5 paise",
            Some("1,234,567.05"),
        ),
        (
            "2022-02-16",
            "num-dot-decimal-apos",
            "1’234.50",
            Some("1,234.50"),
        ),
        (
            "2022-02-16",
            "num-comma-decimal-apos",
            "1'234,50",
            Some("1,234.50"),
        ),
    ] {
        let body = fact("A", &format!(r#"{PLAIN} format="ixt:{format}""#), text);
        let filing = read(&page(&body).replace("2015-02-26", version));
        let value = filing.facts()[0]
            .reading
            .as_ref()
            .ok()
            .map(|n| n.value.to_string());
        assert_eq!(value.as_deref(), expected, "{format} {text}");
    }
}
