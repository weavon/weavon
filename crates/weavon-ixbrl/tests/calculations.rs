//! Checks declared calculations with small filings.

mod common;

use common::{
    arc, counts, discrepancies, fact, link, link_with, linkbase, millions, page, total, with_graph,
};
use weavon_ixbrl::{Calculations, Cause, Document, NumberGraph, Status, TruthFinding};

/// The main cause of the only relation, which must be refused.
fn refusal(body: &str, links: &[String]) -> Cause {
    with_graph(&page(body), links, |graph| {
        assert_eq!(counts(graph), [0, 0, 1]);
        assert!(matches!(
            graph.findings()[..],
            [TruthFinding::Abstained { .. }]
        ));
        match &graph.relations()[0].status {
            Status::Refused(obstacles) => obstacles[0].cause,
            status => unreachable!("expected a refusal, got {status:?}"),
        }
    })
}

fn sum_of_two() -> [String; 1] {
    [link("Sum", &[("Total", "A", "1"), ("Total", "B", "1")])]
}

#[test]
fn rounding_of_five_parts_is_not_an_error() {
    // The exact parts are 10.4 million each and add up to 52.0 million.
    let parts = ["A", "B", "C", "D", "E"];
    let arcs = parts.map(|part| ("Total", part, "1"));
    let links = [link("Sum", &arcs)];
    let parts: String = parts.map(|part| millions(part, "10")).concat();
    for (stated, expected) in [
        ("50", [1, 0, 0]),
        ("52", [1, 0, 0]),
        ("47", [1, 0, 0]),
        ("53", [1, 0, 0]),
        ("54", [0, 1, 0]),
        ("46", [0, 1, 0]),
    ] {
        let body = millions("Total", stated) + &parts;
        with_graph(&page(&body), &links, |graph| {
            assert_eq!(counts(graph), expected, "{stated}");
            assert_eq!(graph.relations()[0].rounding_bound.to_string(), "3,000,000");
        });
    }
}

#[test]
fn an_exact_equation_has_no_tolerance() {
    let exact = r#"contextRef="y25" unitRef="usd" decimals="INF""#;
    let parts = fact("A", exact, "0.1") + &fact("B", exact, "0.2");
    for (stated, expected) in [("0.3", [1, 0, 0]), ("0.300000000001", [0, 1, 0])] {
        let body = fact("Total", exact, stated) + &parts;
        with_graph(&page(&body), &sum_of_two(), |graph| {
            assert_eq!(counts(graph), expected);
            assert!(graph.relations()[0].rounding_bound.is_zero());
        });
    }
}

#[test]
fn applies_the_declared_weights() {
    let links = [link(
        "Net",
        &[
            ("Net", "Sales", "1.0"),
            ("Net", "Cost", "-1"),
            ("Net", "Fee", "0.5"),
        ],
    )];
    let body = millions("Net", "65") + &millions("Sales", "100") + &millions("Cost", "40");
    with_graph(&page(&(body + &millions("Fee", "10"))), &links, |graph| {
        assert_eq!(counts(graph), [1, 0, 0]);
        // Half a million for the total and for each part times its weight.
        assert_eq!(graph.relations()[0].rounding_bound.to_string(), "1,750,000");
    });
}

#[test]
fn a_part_in_a_different_segment_unit_or_period_is_not_used() {
    let total = millions("Total", "30");
    let first = millions("A", "10");
    for (attributes, cause) in [
        (
            r#"contextRef="cloud" unitRef="usd" scale="6" decimals="-6""#,
            Cause::Dimensions,
        ),
        (
            r#"contextRef="y25" unitRef="eps" scale="6" decimals="-6""#,
            Cause::Unit,
        ),
        (
            r#"contextRef="y25" unitRef="eur" scale="6" decimals="-6""#,
            Cause::Unit,
        ),
        (
            r#"contextRef="y24" unitRef="usd" scale="6" decimals="-6""#,
            Cause::Period,
        ),
        (
            r#"contextRef="cloud" unitRef="eur" scale="6" decimals="-6""#,
            Cause::Missing,
        ),
    ] {
        // The number 20 would complete the sum, and 25 would contradict it.
        for text in ["20", "25"] {
            let body = format!("{total}{first}{}", fact("B", attributes, text));
            assert_eq!(refusal(&body, &sum_of_two()), cause, "{attributes}");
        }
    }
}

#[test]
fn checks_each_segment_and_the_whole_company_separately() {
    let mut body = String::new();
    for (context, values) in [
        ("y25", ["90", "30", "60"]),
        ("cloud", ["50", "10", "40"]),
        ("devices", ["45", "20", "20"]),
    ] {
        for (concept, value) in ["Total", "A", "B"].into_iter().zip(values) {
            let attributes =
                format!(r#"contextRef="{context}" unitRef="usd" scale="6" decimals="-6""#);
            body += &fact(concept, &attributes, value);
        }
    }
    with_graph(&page(&body), &sum_of_two(), |graph| {
        assert_eq!(counts(graph), [2, 1, 0]);
        let Status::Discrepancy { expected, residual } = graph.relations()[2].status else {
            panic!("the devices segment has an error of 5 million");
        };
        assert_eq!(
            (expected.to_string(), residual.to_string()),
            ("40,000,000".into(), "5,000,000".into())
        );
        let TruthFinding::Discrepancy { message, .. } = &graph.findings()[0] else {
            panic!("the finding is not a discrepancy");
        };
        assert!(
            message.contains("ex:SegmentAxis=ex:DevicesMember"),
            "{message}"
        );
    });
}

#[test]
fn a_missing_part_stops_the_check() {
    let body = millions("Total", "30") + &millions("A", "10");
    assert_eq!(refusal(&body, &sum_of_two()), Cause::Missing);
    let nil = r#"<ix:nonFraction name="ex:B" contextRef="y25" unitRef="usd" xsi:nil="true"/>"#;
    assert_eq!(refusal(&(body + nil), &sum_of_two()), Cause::Missing);
}

#[test]
fn a_total_with_no_part_is_listed_and_has_no_relation() {
    with_graph(&page(&millions("Total", "30")), &sum_of_two(), |graph| {
        assert!(graph.relations().is_empty());
        let [unbound] = graph.unbound() else {
            panic!("the total has no part");
        };
        assert_eq!(
            graph.filing().facts()[unbound.output].concept.local(),
            "Total"
        );
        assert_eq!(unbound.obstacles.len(), 2);
    });
}

#[test]
fn parts_with_no_total_need_no_check() {
    let body = millions("A", "10") + &millions("B", "20");
    with_graph(&page(&body), &sum_of_two(), |graph| {
        assert!(graph.relations().is_empty() && graph.unbound().is_empty());
    });
}

#[test]
fn a_number_with_no_accuracy_or_with_excess_digits_stops_the_check() {
    let known = millions("Total", "30") + &millions("A", "10");
    let vague = fact("B", r#"contextRef="y25" unitRef="usd" scale="6""#, "20");
    assert_eq!(
        refusal(&(known.clone() + &vague), &sum_of_two()),
        Cause::Accuracy
    );
    assert_eq!(
        refusal(&(known + &millions("B", "20.4")), &sum_of_two()),
        Cause::ExcessDigits
    );
}

#[test]
fn a_result_with_more_than_38_digits_is_refused() {
    let exact = r#"contextRef="y25" unitRef="usd" decimals="INF""#;
    let large = "9".repeat(38);
    let body = fact("Total", exact, "1") + &fact("A", exact, &large) + &fact("B", exact, &large);
    assert_eq!(refusal(&body, &sum_of_two()), Cause::Overflow);
}

#[test]
fn uses_the_most_exact_fact_when_two_facts_state_one_value() {
    let thousands = |text| {
        fact(
            "Total",
            r#"contextRef="y25" unitRef="usd" scale="3" decimals="-3""#,
            text,
        )
    };
    let parts = millions("A", "10") + &millions("B", "20");
    let agree = millions("Total", "30") + &thousands("30,400") + &parts;
    with_graph(&page(&agree), &sum_of_two(), |graph| {
        assert_eq!(counts(graph), [1, 0, 0]);
        // 30.4 million to the nearest thousand, below the limit of 30.5 million.
        assert_eq!(graph.relations()[0].rounding_bound.to_string(), "1,000,500");
        assert_eq!(graph.relations()[0].output, 1);
    });
    let disagree = millions("Total", "30") + &thousands("30,600") + &parts;
    assert_eq!(refusal(&disagree, &sum_of_two()), Cause::Duplicates);
}

#[test]
fn a_cycle_in_one_role_is_refused() {
    let facts = ["A", "B", "C"].map(|name| millions(name, "10")).concat();
    let links = [link(
        "Cycle",
        &[("A", "B", "1"), ("B", "C", "1"), ("C", "A", "1")],
    )];
    with_graph(&page(&facts), &links, |graph| {
        assert_eq!(counts(graph), [0, 0, 3]);
        for relation in graph.relations() {
            let Status::Refused(obstacles) = &relation.status else {
                panic!("a circular calculation has a result");
            };
            assert_eq!(obstacles[0].cause, Cause::Circular);
        }
    });

    let own_part = [link("Self", &[("A", "A", "1"), ("A", "B", "1")])];
    assert_eq!(refusal(&facts, &own_part), Cause::Circular);
}

#[test]
fn a_cycle_does_not_stop_a_calculation_outside_it() {
    let facts = [("Total", "20"), ("A", "10"), ("B", "10")]
        .map(|(name, text)| millions(name, text))
        .concat();
    let links = [link(
        "R",
        &[
            ("Total", "A", "1"),
            ("Total", "B", "1"),
            ("A", "B", "1"),
            ("B", "A", "1"),
        ],
    )];
    with_graph(&page(&facts), &links, |graph| {
        assert_eq!(counts(graph), [1, 0, 2]);
        assert_eq!(total(graph, &graph.relations()[0]), "Total");
    });
}

#[test]
fn no_number_is_derived_from_itself_through_two_roles() {
    let body = millions("Total", "30") + &millions("A", "10") + &millions("B", "20");
    let links = [
        link("Up", &[("Total", "A", "1"), ("Total", "B", "1")]),
        link("Down", &[("A", "Total", "1"), ("A", "B", "-1")]),
    ];
    with_graph(&page(&body), &links, |graph| {
        assert_eq!(counts(graph), [1, 0, 1]);
        let Status::Refused(obstacles) = &graph.relations()[1].status else {
            panic!("the second role closes a cycle");
        };
        assert_eq!(obstacles[0].cause, Cause::CircularRoles);
    });
}

#[test]
fn a_long_chain_of_totals_needs_no_deep_stack() {
    let names: Vec<String> = (0..20_000).map(|index| format!("N{index}")).collect();
    let arcs: Vec<(&str, &str, &str)> = names
        .windows(2)
        .map(|pair| (pair[0].as_str(), pair[1].as_str(), "1"))
        .collect();
    let facts = names[..50]
        .iter()
        .map(|name| millions(name, "7"))
        .collect::<String>();
    with_graph(&page(&facts), &[link("Chain", &arcs)], |graph| {
        assert_eq!(counts(graph), [49, 0, 0]);
        assert_eq!(graph.unbound().len(), 1);
    });
}

#[test]
fn a_part_that_the_linkbase_names_two_times_is_refused() {
    let body = millions("Total", "20") + &millions("A", "10");
    let links = [link("R", &[("Total", "A", "1"), ("Total", "A", "1")])];
    assert_eq!(refusal(&body, &links), Cause::RepeatedPart);
}

#[test]
fn a_prohibited_arc_removes_a_part() {
    let body = millions("Total", "10") + &millions("A", "10") + &millions("B", "20");
    let kept = r#"weight="1" order="1""#;
    let removed = r#"weight="1" order="2""#;
    let base = arc("Total", "A", kept) + &arc("Total", "B", removed);
    with_graph(&page(&body), &[link_with("R", &base)], |graph| {
        assert_eq!(counts(graph), [0, 1, 0]);
    });
    let prohibition = arc(
        "Total",
        "B",
        &format!(r#"{removed} use="prohibited" priority="1""#),
    );
    let links = [link_with("R", &base), link_with("R", &prohibition)];
    with_graph(&page(&body), &links, |graph| {
        assert_eq!(counts(graph), [1, 0, 0]);
        assert_eq!(graph.relations()[0].inputs.len(), 1);
    });
}

#[test]
fn a_schema_gives_the_exact_name_of_a_concept() {
    let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://example.com/2025">
<xs:element name="Total" id="e1"/><xs:element name="A" id="e2"/><xs:element name="B" id="ex_Total"/></xs:schema>"#;
    let calculations = sum_of_two()[0]
        .replace("#ex_Total", "#e1")
        .replace("#ex_A", "#e2")
        .replace("#ex_B", "#ex_Total");
    let calculations = linkbase(&[calculations]);
    let filing = common::read(&page(
        &(millions("Total", "35") + &millions("A", "10") + &millions("B", "20")),
    ));
    let documents = [
        Document::new("ex-2025.xsd", schema.as_bytes()).expect("valid filing fixture"),
        Document::new("ex_cal.xml", calculations.as_bytes()).expect("valid filing fixture"),
    ];
    let calculations = Calculations::read(&documents).expect("valid filing fixture");
    let graph = NumberGraph::check(&filing, &calculations).expect("valid filing fixture");
    assert_eq!(discrepancies(&graph), 1);
    assert_eq!(total(&graph, &graph.relations()[0]), "Total");
}

/// A generator of numbers that gives the same numbers in each run.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
}

/// Rounds half away from zero.
fn rounded(value: i64, unit: i64) -> i64 {
    let sign = value.signum();
    sign * ((value.abs() + unit / 2) / unit) * unit
}

#[test]
fn agrees_with_an_independent_calculation_on_random_statements() {
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    let mut body = String::new();
    let mut links = Vec::new();
    let mut expected = Vec::new();
    for case in 0..1_500 {
        let mut state = |concept: &str, exact: i64, error: i64| {
            let places = numbers.below(3) as u32 * 3;
            let unit = 10_i64.pow(places);
            let shown = rounded(exact, unit) + error * unit;
            let sign = if shown < 0 { r#" sign="-""# } else { "" };
            let attributes = format!(
                r#"contextRef="y25" unitRef="usd" scale="{places}" decimals="-{places}"{sign}"#
            );
            body += &fact(concept, &attributes, &(shown / unit).abs().to_string());
            (shown, unit)
        };
        let mut seeds = Numbers(0x1234_5678 + case * 7919);
        let mut exact_total = 0;
        let mut shown_sum = 0;
        let mut twice_bound = 0;
        let mut arcs = Vec::new();
        for part in 0..1 + seeds.below(8) {
            let exact = seeds.below(9_000_000_000) as i64 - 3_000_000_000;
            let weight = if seeds.below(3) == 0 { -1 } else { 1 };
            let name = format!("P{case}x{part}");
            let (shown, unit) = state(&name, exact, 0);
            exact_total += weight * exact;
            shown_sum += weight * shown;
            twice_bound += unit;
            arcs.push((name, weight.to_string()));
        }
        let error = match case % 3 {
            0 => 0,
            _ => seeds.below(13) as i64 - 6,
        };
        let name = format!("T{case}");
        let (shown, unit) = state(&name, exact_total, error);
        twice_bound += unit;
        let is_wrong = 2 * (shown - shown_sum).abs() > twice_bound;
        assert!(
            error != 0 || !is_wrong,
            "independent rounding never exceeds the bound"
        );
        expected.push(is_wrong);
        let arcs: Vec<(&str, &str, &str)> = arcs
            .iter()
            .map(|(part, weight)| (name.as_str(), part.as_str(), weight.as_str()))
            .collect();
        links.push(link(&format!("R{case}"), &arcs));
    }
    assert!(expected.iter().filter(|is_wrong| **is_wrong).count() > 300);
    with_graph(&page(&body), &links, |graph| {
        let actual: Vec<bool> = graph
            .relations()
            .iter()
            .map(|relation| match relation.status {
                Status::Proven { .. } => false,
                Status::Discrepancy { .. } => true,
                Status::Refused(_) => panic!("each number is complete"),
            })
            .collect();
        assert_eq!(actual, expected);
    });
}

#[test]
fn a_path_between_two_cycles_is_not_itself_circular() {
    use weavon_ixbrl::Defect;
    let links = linkbase(&[link(
        "R",
        &[
            ("A", "B", "1"),
            ("B", "A", "-1"),
            ("B", "C", "1"),
            ("C", "D", "0.5"),
            ("D", "E", "1"),
            ("E", "D", "1"),
        ],
    )]);
    let calculations = common::read_calculations(&links);
    let defects: Vec<_> = calculations.iter().map(|c| c.defect).collect();
    let cycle = Some(Defect::Circular);
    assert_eq!(defects, [cycle, cycle, None, cycle, cycle]);
}

#[test]
fn zero_and_one_do_not_overflow_exact_scaled_values() {
    for (scale, text) in [("60", "1"), ("0", &"9".repeat(38)[..])] {
        let attrs =
            format!(r#"contextRef="y25" unitRef="usd" decimals="INF" scale="{scale}" sign="-""#);
        let body = fact("A", &attrs, text) + &fact("Total", &attrs, text);
        with_graph(
            &page(&body),
            &[link("R", &[("Total", "A", "1.0")])],
            |graph| {
                assert_eq!(counts(graph), [1, 0, 0], "{scale} {text}");
            },
        );
    }
}
