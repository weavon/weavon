use weavon_core::Limits;

use super::{check_formulas, embedded_workbook, entry_text, read_chart};
use crate::charts::{
    ChartGrouping, ChartKind, ChartSeries, ChartSpec, LegendPosition, build_pptx_with_chart,
    build_xlsx_with_chart,
};

enum Input {
    Block(&'static str),
    Spec(fn() -> ChartSpec),
}

enum Target {
    Pptx,
    Xlsx(&'static str),
}

/// The chart that a user reads back: each value comes from the input text
/// of the case, not from the code under test.
struct Want {
    plot: &'static str,
    dir: Option<&'static str>,
    group: Option<&'static str>,
    title: Option<&'static str>,
    legend: Option<&'static str>,
    names: &'static [&'static str],
    cats: &'static [&'static str],
    values: &'static [&'static [f64]],
    xs: &'static [&'static [f64]],
    /// The formula of the name of the first series.
    name_ref: Option<&'static str>,
}

struct Case {
    name: &'static str,
    input: Input,
    target: Target,
    want: Want,
}

const COL: Want = Want {
    plot: "barChart",
    dir: Some("col"),
    group: Some("clustered"),
    title: None,
    legend: Some("r"),
    names: &[],
    cats: &[],
    values: &[],
    xs: &[],
    name_ref: None,
};
const LINE: Want = Want {
    plot: "lineChart",
    dir: None,
    group: Some("standard"),
    ..COL
};
const AREA: Want = Want {
    plot: "areaChart",
    ..LINE
};
const PIE: Want = Want {
    plot: "pieChart",
    dir: None,
    group: None,
    ..COL
};
const SCATTER: Want = Want {
    plot: "scatterChart",
    ..PIE
};
const SALES: &[&str] = &["Q1", "Q2", "Q3"];

fn sales(kind: ChartKind) -> ChartSpec {
    let mut spec = ChartSpec::new(kind);
    spec.title = Some("Sales".to_owned());
    spec.categories = SALES.iter().map(|c| (*c).to_owned()).collect();
    spec.series = vec![
        ChartSeries::new("North", vec![10.0, 20.0, 30.0]),
        ChartSeries::new("South", vec![5.0, 15.0, 25.0]),
    ];
    spec
}

fn points(name: &str, xs: &[f64], ys: &[f64]) -> ChartSeries {
    let mut series = ChartSeries::new(name, ys.to_vec());
    series.x_values = Some(xs.to_vec());
    series
}

const CASES: &[Case] = &[
    Case {
        name: "column-labels-series",
        input: Input::Block(
            "type: bar\ntitle: Quarterly revenue\nlabels: [Q1, Q2, Q3]\nseries:\n  - name: Revenue\n    values: [12, 19, 15]",
        ),
        target: Target::Pptx,
        want: Want {
            title: Some("Quarterly revenue"),
            names: &["Revenue"],
            cats: SALES,
            values: &[&[12.0, 19.0, 15.0]],
            ..COL
        },
    },
    Case {
        name: "column-row-objects",
        input: Input::Block(
            "type: bar\ntitle: Quarterly revenue and cost\nx_label: Quarter\ny_label: USD (millions)\ndata:\n  - quarter: Q1\n    revenue: 12\n    cost: 8\n  - quarter: Q2\n    revenue: 19\n    cost: 11\n  - quarter: Q3\n    revenue: 15\n    cost: 9",
        ),
        target: Target::Xlsx("Sales"),
        want: Want {
            title: Some("Quarterly revenue and cost"),
            names: &["revenue", "cost"],
            cats: SALES,
            values: &[&[12.0, 19.0, 15.0], &[8.0, 11.0, 9.0]],
            name_ref: Some("Sales!$B$1"),
            ..COL
        },
    },
    Case {
        name: "line-two-series",
        input: Input::Block(
            "type: line\ntitle: Monthly active users\nlabels: [Jan, Feb, Mar, Apr]\nseries:\n  - name: Web\n    color: \"#2563eb\"\n    values: [120, 145, 168, 192]\n  - name: Mobile\n    color: \"#16a34a\"\n    values: [80, 110, 140, 175]",
        ),
        target: Target::Pptx,
        want: Want {
            title: Some("Monthly active users"),
            names: &["Web", "Mobile"],
            cats: &["Jan", "Feb", "Mar", "Apr"],
            values: &[&[120.0, 145.0, 168.0, 192.0], &[80.0, 110.0, 140.0, 175.0]],
            ..LINE
        },
    },
    Case {
        name: "column-data-mapping",
        input: Input::Block("type: column\ndata: { Q1: 12, Q2: 19 }"),
        target: Target::Xlsx("Data"),
        want: Want {
            names: &["Value"],
            cats: &["Q1", "Q2"],
            values: &[&[12.0, 19.0]],
            ..COL
        },
    },
    Case {
        name: "hbar-stacked",
        input: Input::Block(
            "type: hbar\nstacked: true\nlabels: [A, B]\nseries:\n  - name: X\n    values: [1, 2]\n  - name: Y\n    values: [3, 4]",
        ),
        target: Target::Pptx,
        want: Want {
            dir: Some("bar"),
            group: Some("stacked"),
            names: &["X", "Y"],
            cats: &["A", "B"],
            values: &[&[1.0, 2.0], &[3.0, 4.0]],
            ..COL
        },
    },
    Case {
        name: "hbar-percent",
        input: Input::Block(
            "type: barh\ngrouping: percent\nlabels: [A, B]\nseries:\n  - name: X\n    values: [1, 2]\n  - name: Y\n    values: [3, 4]",
        ),
        target: Target::Xlsx("Mix"),
        want: Want {
            dir: Some("bar"),
            group: Some("percentStacked"),
            names: &["X", "Y"],
            cats: &["A", "B"],
            values: &[&[1.0, 2.0], &[3.0, 4.0]],
            ..COL
        },
    },
    Case {
        name: "area-stacked",
        input: Input::Block(
            "type: area\nstack: stacked\nlabels: [Mon, Tue]\nseries:\n  - name: In\n    values: [5, 6]\n  - name: Out\n    values: [7, 8]",
        ),
        target: Target::Pptx,
        want: Want {
            group: Some("stacked"),
            names: &["In", "Out"],
            cats: &["Mon", "Tue"],
            values: &[&[5.0, 6.0], &[7.0, 8.0]],
            ..AREA
        },
    },
    Case {
        name: "area-legend-bottom",
        input: Input::Block(
            "type: area\nlegend: bottom\ntitle: Load\nlabels: [a, b, c]\nseries:\n  - name: cpu\n    values: [0.5, 0.75, 0.25]",
        ),
        target: Target::Xlsx("Area sheet"),
        want: Want {
            title: Some("Load"),
            legend: Some("b"),
            names: &["cpu"],
            cats: &["a", "b", "c"],
            values: &[&[0.5, 0.75, 0.25]],
            name_ref: Some("'Area sheet'!$B$1"),
            ..AREA
        },
    },
    Case {
        name: "pie-mapping",
        input: Input::Block("type: pie\ntitle: Fruit\ndata: {Apples: 3, Pears: 5, Plums: 2}"),
        target: Target::Pptx,
        want: Want {
            title: Some("Fruit"),
            names: &["Value"],
            cats: &["Apples", "Pears", "Plums"],
            values: &[&[3.0, 5.0, 2.0]],
            ..PIE
        },
    },
    Case {
        name: "pie-legend-left",
        input: Input::Block(
            "type: pie\nlegend: left\nlabels: [Yes, No]\nseries:\n  - name: Votes\n    values: [61, 39]",
        ),
        target: Target::Xlsx("Poll"),
        want: Want {
            legend: Some("l"),
            names: &["Votes"],
            cats: &["Yes", "No"],
            values: &[&[61.0, 39.0]],
            ..PIE
        },
    },
    Case {
        name: "scatter-pairs",
        input: Input::Block("type: scatter\ndata: [[1, 2], [2, 4.5], [3, 1.25]]"),
        target: Target::Pptx,
        want: Want {
            names: &["Series 1"],
            values: &[&[2.0, 4.5, 1.25]],
            xs: &[&[1.0, 2.0, 3.0]],
            ..SCATTER
        },
    },
    Case {
        name: "scatter-xy-objects",
        input: Input::Block("type: xy\ndata:\n  - {x: 0.5, y: -1}\n  - {x: 1.5, y: 2}"),
        target: Target::Xlsx("Points"),
        want: Want {
            names: &["Series 1"],
            values: &[&[-1.0, 2.0]],
            xs: &[&[0.5, 1.5]],
            name_ref: Some("Points!$B$1"),
            ..SCATTER
        },
    },
    Case {
        name: "scatter-series-lengths",
        input: Input::Block(
            "type: scatter\nseries:\n  - name: A\n    x: [1, 2, 3]\n    y: [3, 2, 1]\n  - name: B\n    x: [1, 2]\n    y: [5, 6]",
        ),
        target: Target::Pptx,
        want: Want {
            names: &["A", "B"],
            values: &[&[3.0, 2.0, 1.0], &[5.0, 6.0]],
            xs: &[&[1.0, 2.0, 3.0], &[1.0, 2.0]],
            ..SCATTER
        },
    },
    Case {
        name: "scatter-row-objects",
        input: Input::Block(
            "type: scatter\nx_label: Time\ndata:\n  - t: 1\n    a: 10\n    b: 20\n  - t: 2\n    a: 11\n    b: 21",
        ),
        target: Target::Xlsx("Run"),
        want: Want {
            names: &["a", "b"],
            values: &[&[10.0, 11.0], &[20.0, 21.0]],
            xs: &[&[1.0, 2.0], &[1.0, 2.0]],
            name_ref: Some("Run!$B$1"),
            ..SCATTER
        },
    },
    Case {
        name: "line-x-y-lists",
        input: Input::Block("type: line\nname: Visits\nx: [Mon, Tue, Wed]\ny: [3, 5, 4]"),
        target: Target::Pptx,
        want: Want {
            names: &["Visits"],
            cats: &["Mon", "Tue", "Wed"],
            values: &[&[3.0, 5.0, 4.0]],
            ..LINE
        },
    },
    Case {
        name: "line-negative-decimal",
        input: Input::Block(
            "type: line\nlabels: [a, b, c, d]\nseries:\n  - name: delta\n    values: [-1.5, 0, 2.25, -0.001]",
        ),
        target: Target::Xlsx("Deltas"),
        want: Want {
            names: &["delta"],
            cats: &["a", "b", "c", "d"],
            values: &[&[-1.5, 0.0, 2.25, -0.001]],
            ..LINE
        },
    },
    Case {
        name: "legend-top",
        input: Input::Block(
            "type: column\nlegend: top\nlabels: [a]\nseries:\n  - name: s\n    values: [1]",
        ),
        target: Target::Pptx,
        want: Want {
            legend: Some("t"),
            names: &["s"],
            cats: &["a"],
            values: &[&[1.0]],
            ..COL
        },
    },
    Case {
        name: "legend-none",
        input: Input::Block(
            "type: column\nlegend: false\nlabels: [a, b]\nseries:\n  - name: s\n    values: [1, 2]",
        ),
        target: Target::Xlsx("Plain"),
        want: Want {
            legend: None,
            names: &["s"],
            cats: &["a", "b"],
            values: &[&[1.0, 2.0]],
            ..COL
        },
    },
    Case {
        name: "legend-right-explicit",
        input: Input::Block(
            "type: line\nlegend: right\nlabels: [a, b]\nseries:\n  - name: s\n    values: [1, 2]",
        ),
        target: Target::Pptx,
        want: Want {
            names: &["s"],
            cats: &["a", "b"],
            values: &[&[1.0, 2.0]],
            ..LINE
        },
    },
    Case {
        name: "default-labels",
        input: Input::Block("type: line\nseries:\n  - [1, 2, 3]"),
        target: Target::Xlsx("Defaults"),
        want: Want {
            names: &["Series 1"],
            cats: &["1", "2", "3"],
            values: &[&[1.0, 2.0, 3.0]],
            ..LINE
        },
    },
    Case {
        name: "series-mapping",
        input: Input::Block(
            "type: column\nlabels: [a, b]\nseries:\n  North: [1, 2]\n  South: [3, 4]",
        ),
        target: Target::Pptx,
        want: Want {
            names: &["North", "South"],
            cats: &["a", "b"],
            values: &[&[1.0, 2.0], &[3.0, 4.0]],
            ..COL
        },
    },
    Case {
        name: "labelled-points",
        input: Input::Block("type: column\nseries:\n  - name: S\n    values: [[Mon, 1], [Tue, 2]]"),
        target: Target::Xlsx("Week"),
        want: Want {
            names: &["S"],
            cats: &["Mon", "Tue"],
            values: &[&[1.0, 2.0]],
            ..COL
        },
    },
    Case {
        name: "xml-special-characters",
        input: Input::Block(
            r#"{"type": "bar", "title": "Profit & Loss <\"Q1\"> 'draft'", "labels": ["a&b", "<c>"], "series": [{"name": "\"quoted\" 'single'", "values": [1, 2]}]}"#,
        ),
        target: Target::Xlsx("R&D <1>"),
        want: Want {
            title: Some(r#"Profit & Loss <"Q1"> 'draft'"#),
            names: &[r#""quoted" 'single'"#],
            cats: &["a&b", "<c>"],
            values: &[&[1.0, 2.0]],
            name_ref: Some("'R&D <1>'!$B$1"),
            ..COL
        },
    },
    Case {
        name: "unicode-cjk",
        input: Input::Block(
            "type: column\ntitle: 売上高 📈\nlabels: [東京, 大阪]\nseries:\n  - name: 売上\n    values: [100, 80]",
        ),
        target: Target::Pptx,
        want: Want {
            title: Some("売上高 📈"),
            names: &["売上"],
            cats: &["東京", "大阪"],
            values: &[&[100.0, 80.0]],
            ..COL
        },
    },
    Case {
        name: "sheet-with-space",
        input: Input::Spec(|| sales(ChartKind::Column)),
        target: Target::Xlsx("My Sheet"),
        want: Want {
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            name_ref: Some("'My Sheet'!$B$1"),
            ..COL
        },
    },
    Case {
        name: "sheet-with-apostrophe",
        input: Input::Spec(|| sales(ChartKind::Line)),
        target: Target::Xlsx("O'Brien"),
        want: Want {
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            name_ref: Some("'O''Brien'!$B$1"),
            ..LINE
        },
    },
    Case {
        name: "sheet-cjk",
        input: Input::Block(
            "type: area\nlabels: [一, 二]\nseries:\n  - name: 値\n    values: [1, 2]",
        ),
        target: Target::Xlsx("売上"),
        want: Want {
            names: &["値"],
            cats: &["一", "二"],
            values: &[&[1.0, 2.0]],
            name_ref: Some("'売上'!$B$1"),
            ..AREA
        },
    },
    Case {
        name: "sheet-like-a-cell",
        input: Input::Spec(|| sales(ChartKind::Bar)),
        target: Target::Xlsx("AB12"),
        want: Want {
            dir: Some("bar"),
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            name_ref: Some("'AB12'!$B$1"),
            ..COL
        },
    },
    Case {
        name: "sheet-like-r1c1",
        input: Input::Spec(|| sales(ChartKind::Pie)),
        target: Target::Xlsx("R1C1"),
        want: Want {
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            name_ref: Some("'R1C1'!$B$1"),
            ..PIE
        },
    },
    Case {
        name: "sheet-plain-name",
        input: Input::Spec(|| sales(ChartKind::Area)),
        target: Target::Xlsx("Data_2024.v1"),
        want: Want {
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            name_ref: Some("Data_2024.v1!$B$1"),
            ..AREA
        },
    },
    Case {
        name: "vega-bar",
        input: Input::Block(
            r#"{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "mark": "bar", "data": {"values": [{"a": "A", "b": 28}, {"a": "B", "b": 55}, {"a": "C", "b": 43}]}, "encoding": {"x": {"field": "a", "type": "nominal"}, "y": {"field": "b", "type": "quantitative"}}}"#,
        ),
        target: Target::Pptx,
        want: Want {
            legend: None,
            names: &["b"],
            cats: &["A", "B", "C"],
            values: &[&[28.0, 55.0, 43.0]],
            ..COL
        },
    },
    Case {
        name: "vega-horizontal-bar",
        input: Input::Block(
            r#"{"mark": "bar", "data": {"values": [{"city": "Oslo", "rain": 7.5}, {"city": "Rome", "rain": 2.25}]}, "encoding": {"x": {"field": "rain", "type": "quantitative", "title": "Rain (mm)"}, "y": {"field": "city", "type": "nominal"}}}"#,
        ),
        target: Target::Xlsx("Rain"),
        want: Want {
            dir: Some("bar"),
            legend: None,
            names: &["Rain (mm)"],
            cats: &["Oslo", "Rome"],
            values: &[&[7.5, 2.25]],
            ..COL
        },
    },
    Case {
        name: "vega-color-stacks",
        input: Input::Block(
            r#"{"mark": "bar", "data": {"values": [{"q": "Q1", "k": "east", "v": 1}, {"q": "Q1", "k": "west", "v": 2}, {"q": "Q2", "k": "east", "v": 3}, {"q": "Q2", "k": "west", "v": 4}]}, "encoding": {"x": {"field": "q", "type": "ordinal"}, "y": {"field": "v", "type": "quantitative"}, "color": {"field": "k", "type": "nominal"}}}"#,
        ),
        target: Target::Pptx,
        want: Want {
            group: Some("stacked"),
            names: &["east", "west"],
            cats: &["Q1", "Q2"],
            values: &[&[1.0, 3.0], &[2.0, 4.0]],
            ..COL
        },
    },
    Case {
        name: "vega-area-normalize",
        input: Input::Block(
            r#"{"mark": "area", "data": {"values": [{"d": "Mon", "s": "a", "n": 1}, {"d": "Mon", "s": "b", "n": 3}, {"d": "Tue", "s": "a", "n": 2}, {"d": "Tue", "s": "b", "n": 2}]}, "encoding": {"x": {"field": "d", "type": "ordinal"}, "y": {"field": "n", "type": "quantitative", "stack": "normalize"}, "color": {"field": "s", "type": "nominal"}}}"#,
        ),
        target: Target::Xlsx("Share"),
        want: Want {
            group: Some("percentStacked"),
            names: &["a", "b"],
            cats: &["Mon", "Tue"],
            values: &[&[1.0, 2.0], &[3.0, 2.0]],
            ..AREA
        },
    },
    Case {
        name: "vega-line-temporal",
        input: Input::Block(
            r#"{"mark": "line", "data": {"values": [{"date": "2024-01-01", "sym": "A", "price": 10}, {"date": "2024-02-01", "sym": "A", "price": 12.5}, {"date": "2024-01-01", "sym": "B", "price": 7}, {"date": "2024-02-01", "sym": "B", "price": 6}]}, "encoding": {"x": {"field": "date", "type": "temporal"}, "y": {"field": "price", "type": "quantitative"}, "color": {"field": "sym", "type": "nominal"}}}"#,
        ),
        target: Target::Pptx,
        want: Want {
            names: &["A", "B"],
            cats: &["2024-01-01", "2024-02-01"],
            values: &[&[10.0, 12.5], &[7.0, 6.0]],
            ..LINE
        },
    },
    Case {
        name: "vega-arc",
        input: Input::Block(
            r#"{"mark": {"type": "arc"}, "data": {"values": [{"cat": "x", "share": 4}, {"cat": "y", "share": 6}]}, "encoding": {"theta": {"field": "share", "type": "quantitative"}, "color": {"field": "cat", "type": "nominal"}}}"#,
        ),
        target: Target::Xlsx("Pie"),
        want: Want {
            names: &["share"],
            cats: &["x", "y"],
            values: &[&[4.0, 6.0]],
            ..PIE
        },
    },
    Case {
        name: "vega-point",
        input: Input::Block(
            r#"{"mark": "point", "data": {"values": [{"w": 1.5, "h": 3}, {"w": 2.5, "h": 5}]}, "encoding": {"x": {"field": "w", "type": "quantitative"}, "y": {"field": "h", "type": "quantitative"}}}"#,
        ),
        target: Target::Pptx,
        want: Want {
            legend: None,
            names: &["h"],
            values: &[&[3.0, 5.0]],
            xs: &[&[1.5, 2.5]],
            ..SCATTER
        },
    },
    Case {
        name: "vega-circle-color",
        input: Input::Block(
            r#"{"mark": "circle", "data": {"values": [{"x": 1, "y": 2, "g": "m"}, {"x": 2, "y": 3, "g": "f"}, {"x": 3, "y": 4, "g": "m"}]}, "encoding": {"x": {"field": "x", "type": "quantitative"}, "y": {"field": "y", "type": "quantitative"}, "color": {"field": "g", "type": "nominal"}}}"#,
        ),
        target: Target::Xlsx("Groups"),
        want: Want {
            names: &["m", "f"],
            values: &[&[2.0, 4.0], &[3.0]],
            xs: &[&[1.0, 3.0], &[2.0]],
            ..SCATTER
        },
    },
    Case {
        name: "vega-title-object",
        input: Input::Block(
            r#"{"title": {"text": "Trend"}, "mark": {"type": "line"}, "data": {"values": [{"m": "Jan", "v": 1}, {"m": "Feb", "v": 2}]}, "encoding": {"x": {"field": "m", "type": "ordinal", "axis": {"title": "Month"}}, "y": {"field": "v", "type": "quantitative"}}}"#,
        ),
        target: Target::Pptx,
        want: Want {
            title: Some("Trend"),
            legend: None,
            names: &["v"],
            cats: &["Jan", "Feb"],
            values: &[&[1.0, 2.0]],
            ..LINE
        },
    },
    Case {
        name: "vega-legend-bottom",
        input: Input::Block(
            r#"{"mark": "bar", "data": {"values": [{"a": "p", "c": "u", "v": 1}, {"a": "p", "c": "w", "v": 2}]}, "encoding": {"x": {"field": "a", "type": "nominal"}, "y": {"field": "v", "type": "quantitative", "stack": null}, "color": {"field": "c", "type": "nominal", "legend": {"orient": "bottom"}}}}"#,
        ),
        target: Target::Xlsx("Legend"),
        want: Want {
            legend: Some("b"),
            names: &["u", "w"],
            cats: &["p"],
            values: &[&[1.0], &[2.0]],
            ..COL
        },
    },
    Case {
        name: "vega-legend-null",
        input: Input::Block(
            r#"{"mark": "line", "data": {"values": [{"a": "p", "c": "u", "v": 1}, {"a": "p", "c": "w", "v": 2}]}, "encoding": {"x": {"field": "a", "type": "nominal"}, "y": {"field": "v", "type": "quantitative"}, "color": {"field": "c", "type": "nominal", "legend": null}}}"#,
        ),
        target: Target::Pptx,
        want: Want {
            legend: None,
            names: &["u", "w"],
            cats: &["p"],
            values: &[&[1.0], &[2.0]],
            ..LINE
        },
    },
    Case {
        name: "spec-column",
        input: Input::Spec(|| sales(ChartKind::Column)),
        target: Target::Pptx,
        want: Want {
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            ..COL
        },
    },
    Case {
        name: "spec-scatter",
        input: Input::Spec(|| {
            let mut spec = ChartSpec::new(ChartKind::Scatter);
            spec.x_title = Some("Height".to_owned());
            spec.y_title = Some("Weight".to_owned());
            spec.series = vec![points("Group", &[150.0, 160.5], &[50.0, 61.25])];
            spec
        }),
        target: Target::Xlsx("Points"),
        want: Want {
            names: &["Group"],
            values: &[&[50.0, 61.25]],
            xs: &[&[150.0, 160.5]],
            ..SCATTER
        },
    },
    Case {
        name: "spec-pie-legend-none",
        input: Input::Spec(|| {
            let mut spec = sales(ChartKind::Pie);
            spec.legend = LegendPosition::None;
            spec.series.truncate(1);
            spec
        }),
        target: Target::Pptx,
        want: Want {
            title: Some("Sales"),
            legend: None,
            names: &["North"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0]],
            ..PIE
        },
    },
    Case {
        name: "spec-line-percent",
        input: Input::Spec(|| {
            let mut spec = sales(ChartKind::Line);
            spec.grouping = ChartGrouping::PercentStacked;
            spec
        }),
        target: Target::Xlsx("Lines"),
        want: Want {
            group: Some("percentStacked"),
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            ..LINE
        },
    },
    Case {
        name: "spec-area-clustered-is-standard",
        input: Input::Spec(|| {
            let mut spec = sales(ChartKind::Area);
            spec.grouping = ChartGrouping::Clustered;
            spec
        }),
        target: Target::Pptx,
        want: Want {
            title: Some("Sales"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            ..AREA
        },
    },
    Case {
        name: "spec-bar-standard-is-clustered",
        input: Input::Spec(|| {
            let mut spec = sales(ChartKind::Bar);
            spec.grouping = ChartGrouping::Standard;
            spec.legend = LegendPosition::Left;
            spec
        }),
        target: Target::Xlsx("Bars"),
        want: Want {
            dir: Some("bar"),
            title: Some("Sales"),
            legend: Some("l"),
            names: &["North", "South"],
            cats: SALES,
            values: &[&[10.0, 20.0, 30.0], &[5.0, 15.0, 25.0]],
            ..COL
        },
    },
    Case {
        name: "json-weavon-block",
        input: Input::Block(
            r#"{"type": "line", "labels": ["2023", "2024"], "series": [{"name": "s", "values": [1, 2]}]}"#,
        ),
        target: Target::Pptx,
        want: Want {
            names: &["s"],
            cats: &["2023", "2024"],
            values: &[&[1.0, 2.0]],
            ..LINE
        },
    },
    Case {
        name: "yaml-comments-and-flow-lines",
        input: Input::Block(
            "# A chart\ntype: column   # kind\nlabels: [\n  \"Q1\",\n  'Q2'\n]\nseries:\n- name: 'It''s'\n  values: [1e3, 2.5E-2]",
        ),
        target: Target::Xlsx("Flow"),
        want: Want {
            names: &["It's"],
            cats: &["Q1", "Q2"],
            values: &[&[1000.0, 0.025]],
            ..COL
        },
    },
    Case {
        name: "large-and-small-numbers",
        input: Input::Block(
            "type: column\nlabels: [a, b, c, d]\nseries:\n  - name: n\n    values: [1e20, 1e-9, -3.5e16, 123456789.125]",
        ),
        target: Target::Pptx,
        want: Want {
            names: &["n"],
            cats: &["a", "b", "c", "d"],
            values: &[&[1e20, 1e-9, -3.5e16, 123_456_789.125]],
            ..COL
        },
    },
];

fn build(case: &Case) -> Vec<u8> {
    let spec = match case.input {
        Input::Block(text) => ChartSpec::parse_block(text, &Limits::default()).unwrap(),
        Input::Spec(make) => make(),
    };
    match case.target {
        Target::Pptx => build_pptx_with_chart(&spec, &Limits::default()).unwrap(),
        Target::Xlsx(sheet) => build_xlsx_with_chart(&spec, sheet, &Limits::default()).unwrap(),
    }
}

fn dump(number: usize, case: &Case, bytes: &[u8]) {
    let Some(folder) = std::env::var_os("WEAVON_CHART_DUMP") else {
        return;
    };
    let extension = match case.target {
        Target::Pptx => "pptx",
        Target::Xlsx(_) => "xlsx",
    };
    let path = std::path::Path::new(&folder).join(format!("{number:02}-{}.{extension}", case.name));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn check(case: &Case, bytes: &[u8]) {
    let (chart_part, workbook, sheet) = match case.target {
        Target::Pptx => {
            let chart = "ppt/charts/chart1.xml";
            (chart, embedded_workbook(bytes, chart), "Sheet1")
        }
        Target::Xlsx(sheet) => ("xl/charts/chart1.xml", bytes.to_vec(), sheet),
    };
    let chart = read_chart(&entry_text(bytes, chart_part));
    let want = &case.want;
    assert_eq!(chart.plot, want.plot);
    assert_eq!(chart.bar_dir.as_deref(), want.dir);
    assert_eq!(chart.grouping.as_deref(), want.group);
    assert_eq!(chart.title.as_deref(), want.title);
    assert_eq!(chart.legend.as_deref(), want.legend);
    let names: Vec<&str> = chart.series.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, want.names);
    for (at, series) in chart.series.iter().enumerate() {
        assert_eq!(
            series.values, want.values[at],
            "the values of {}",
            series.name
        );
        if want.xs.is_empty() {
            assert_eq!(series.categories, want.cats);
            assert!(series.xs.is_empty() && series.x_ref.is_none());
        } else {
            assert_eq!(series.xs, want.xs[at], "the x values of {}", series.name);
            assert!(series.categories.is_empty() && series.category_ref.is_none());
        }
    }
    if let Some(formula) = want.name_ref {
        assert_eq!(chart.series[0].name_ref, formula);
    }
    check_formulas(&chart, &workbook, sheet);
}

#[test]
fn each_case_builds_a_chart_that_reads_back() {
    assert_eq!(CASES.len(), 50);
    let mut names: Vec<&str> = CASES.iter().map(|case| case.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), CASES.len(), "each case has its own name");
    for (number, case) in CASES.iter().enumerate() {
        let bytes = build(case);
        dump(number + 1, case, &bytes);
        let result = std::panic::catch_unwind(|| check(case, &bytes));
        assert!(result.is_ok(), "the case {} failed", case.name);
    }
}
