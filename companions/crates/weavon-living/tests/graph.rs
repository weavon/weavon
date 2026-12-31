use std::collections::BTreeMap;
use weavon_living::*;
fn node(loc: &str, kind: Kind, x: i128) -> Node {
    Node {
        site: Site {
            locator: loc.into(),
            kind,
            unit_id: "USD".into(),
            scale: 0,
        },
        value: Value::Number(x),
    }
}
fn edge(to: &str, inputs: &[&str], rule: Rule) -> Edge {
    Edge {
        target: to.into(),
        inputs: inputs.iter().map(|s| s.to_string()).collect(),
        rule,
        authority: match rule {
            Rule::Sum | Rule::Ratio | Rule::Difference | Rule::Unsupported => Authority::Formula,
            _ => Authority::Confirmed {
                reviewer: "r".into(),
            },
        },
    }
}
#[test]
fn verifies_both_sides_and_operand_order() -> Result<()> {
    for name in ["Données", "P&L", "Q1 (2)"] {
        let at = |cell: &str| format!("book.xlsx#{name}/{cell}");
        let mut nodes = Nodes::from([
            ("a".into(), node(&at("A1"), Kind::XlsxCell, 5)),
            ("b".into(), node(&at("A2"), Kind::XlsxCell, 7)),
            (
                "c".into(),
                node(&at("A3"), Kind::Formula("SUM(A1:A2)".into()), 12),
            ),
            (
                "d".into(),
                node(&at("A4"), Kind::Formula("A2-A1".into()), 2),
            ),
        ]);
        let edges = [
            edge("c", &["a", "b"], Rule::Sum),
            edge("d", &["b", "a"], Rule::Difference),
        ];
        let changes = BTreeMap::from([("a".into(), Value::Number(9))]);
        let result = evaluate(&nodes, &edges, &changes, &mut budget())?;
        assert_eq!(result.after["c"].value, Value::Number(16));
        assert_eq!(result.after["d"].value, Value::Number(-2));
        assert_eq!(result.evaluation_order, ["a", "b", "c", "d"]);
        nodes.get_mut("d").ok_or(Error::Invalid)?.site.kind = Kind::Formula("A1-A2".into());
        assert!(matches!(
            evaluate(&nodes, &edges, &changes, &mut budget()),
            Err(Error::Formula(_))
        ));
        nodes.get_mut("a").ok_or(Error::Invalid)?.site.locator = "x.xlsx#Q/A1".into();
        assert_eq!(
            evaluate(&nodes, &edges, &changes, &mut budget()),
            Err(Error::Invalid)
        );
    }
    Ok(())
}
#[test]
fn cycle_diagnostic_excludes_descendants() {
    let n = Nodes::from_iter(["x", "y", "z", "a"].into_iter().enumerate().map(|(i, id)| {
        (
            id.into(),
            node(&format!("t.docx#b{}", i + 1), Kind::DocxTableCell, 1),
        )
    }));
    let edges = [
        edge("y", &["x"], Rule::Copy),
        edge("z", &["y"], Rule::Copy),
        edge("x", &["z"], Rule::Copy),
        edge("a", &["x"], Rule::Copy),
    ];
    assert_eq!(
        evaluate(&n, &edges, &BTreeMap::new(), &mut budget()),
        Err(Error::Cycle(vec![
            "x".into(),
            "y".into(),
            "z".into(),
            "x".into()
        ]))
    );
}
#[test]
fn index_and_ancestor_collisions() {
    for (a, b) in [
        ("p1", "p1/b2"),
        ("h4", "h4.2.3"),
        ("b4", "b4294967296"),
        ("b1", "b1"),
    ] {
        let nodes = Nodes::from([
            (
                "a".into(),
                node(&format!("a.pdf#{a}"), Kind::PdfExtractedValue, 2),
            ),
            (
                "b".into(),
                node(&format!("a.pdf#{b}"), Kind::PdfExtractedValue, 2),
            ),
        ]);
        let error = evaluate(&nodes, &[], &BTreeMap::new(), &mut budget());
        assert_eq!(
            error,
            Err(if b.ends_with("296") {
                Error::Invalid
            } else {
                Error::Alias
            })
        );
    }
}
#[test]
fn hidden_copy_is_not_independent() {
    for (origin, kind) in [
        ("s.xlsx#S/A1", Kind::XlsxCell),
        ("f.xhtml#b1", Kind::IxbrlFact),
    ] {
        let mut n = Nodes::from([("x".into(), node(origin, kind, 10))]);
        let mut edges = Vec::new();
        for i in 1..=5 {
            n.insert(
                format!("c{i}"),
                node(&format!("r.docx#b{i}"), Kind::DocxTableCell, 10),
            );
            edges.push(edge(&format!("c{i}"), &["x"], Rule::Copy));
        }
        let mut test = node("r.docx#b6", Kind::StatisticalAssertion, 0);
        test.value = Value::Unavailable;
        n.insert("p".into(), test);
        edges.push(edge(
            "p",
            &["x", "c1", "c2", "c3", "c4", "c5"],
            Rule::SignTest,
        ));
        assert_eq!(
            evaluate(&n, &edges, &BTreeMap::new(), &mut budget()),
            Err(Error::SharedRoot("x".into()))
        );
    }
}
#[test]
fn chart_index_is_part_of_the_address() -> Result<()> {
    let point = |series, point| node("x.pptx#b1", Kind::PptxChartPoint { series, point }, 3);
    let mut nodes = Nodes::from([
        ("a".into(), node("s.xlsx#P&L/B2", Kind::XlsxCell, 3)),
        ("x".into(), point(0, 0)),
        ("y".into(), point(1, 0)),
        ("z".into(), point(0, 1)),
    ]);
    let edges = ["x", "y", "z"].map(|id| edge(id, &["a"], Rule::Plot));
    let changes = BTreeMap::from([("a".into(), Value::Number(5))]);
    let res = evaluate(&nodes, &edges, &changes, &mut budget())?;
    assert!(res.after.values().all(|n| n.value == Value::Number(5)));
    nodes.insert("z".into(), point(1, 0));
    assert_eq!(
        evaluate(&nodes, &edges, &changes, &mut budget()),
        Err(Error::Alias)
    );
    Ok(())
}

#[test]
fn local_import_is_exact_and_recalculated() -> Result<()> {
    let nodes = Nodes::from([
        ("foreign".into(), node("s.xlsx#Input/A1", Kind::XlsxCell, 3)),
        (
            "local".into(),
            node("b.xlsx#Data/B1", Kind::WorkbookImport, 3),
        ),
        ("base".into(), node("b.xlsx#Data/A1", Kind::XlsxCell, 2)),
        (
            "total".into(),
            node("b.xlsx#Data/C1", Kind::Formula("A1+B1".into()), 5),
        ),
    ]);
    let mut edges = [
        edge("local", &["foreign"], Rule::Copy),
        edge("total", &["base", "local"], Rule::Sum),
    ];
    let changes = BTreeMap::from([("foreign".into(), Value::Number(17))]);
    assert_eq!(
        evaluate(&nodes, &edges, &changes, &mut budget())?.after["total"].value,
        Value::Number(19)
    );
    edges[0].rule = Rule::Rounded {
        precision: 0,
        display_scale_pow10: 0,
        tie_rule: Tie::HalfEven,
    };
    assert_eq!(
        evaluate(&nodes, &edges, &changes, &mut budget()),
        Err(Error::Invalid)
    );
    Ok(())
}
#[test]
fn transitive_blockage_cannot_use_a_cached_total() -> Result<()> {
    let nodes = Nodes::from([
        (
            "d".into(),
            node("s.xlsx#A/A1", Kind::Formula("TODAY()".into()), 9),
        ),
        ("c".into(), node("x.docx#b1", Kind::DocxTableCell, 9)),
        ("t".into(), node("x.tex#b2", Kind::TexMacroOrValue, 9)),
        ("p".into(), node("x.pdf#p1", Kind::PdfExtractedValue, 9)),
    ]);
    let edges = [
        edge("d", &[], Rule::Unsupported),
        edge("c", &["d"], Rule::Copy),
        edge("t", &["c"], Rule::Copy),
        edge("p", &["t"], Rule::Copy),
    ];
    let result = evaluate(&nodes, &edges, &BTreeMap::new(), &mut budget())?;
    assert_eq!(result.alerts.len(), 4);
    assert!(result.after.values().all(|n| n.value == Value::Unavailable));
    assert_eq!(result.evaluation_order, ["d", "c", "t", "p"]);
    Ok(())
}
#[test]
fn unicode_aliases_bounds_and_units() {
    for bad in [
        "s.xlsx#Données/XFE1",
        "s.xlsx#Données/T1048577",
        "s.xlsx#P&L/A1:B2",
        "s.xlsx#P&L/A0",
        "s.xlsx#T?/A1",
    ] {
        let nodes = Nodes::from([("x".into(), node(bad, Kind::XlsxCell, 1))]);
        assert_eq!(
            evaluate(&nodes, &[], &BTreeMap::new(), &mut budget()),
            Err(Error::Invalid)
        );
    }
    let mut nodes = Nodes::from([
        ("a".into(), node("s.xlsx#Données/A1", Kind::XlsxCell, 1)),
        ("b".into(), node("s.xlsx#DONNÉES/A1", Kind::XlsxCell, 1)),
    ]);
    assert_eq!(
        evaluate(&nodes, &[], &BTreeMap::new(), &mut budget()),
        Err(Error::Alias)
    );
    let mut other = node("t.docx#b1", Kind::DocxTableCell, 1);
    other.site.unit_id = "EUR".into();
    nodes.insert("b".into(), other);
    assert_eq!(
        evaluate(
            &nodes,
            &[edge("b", &["a"], Rule::Copy)],
            &BTreeMap::new(),
            &mut budget()
        ),
        Err(Error::Invalid)
    );
}
