use weavon_archive::zip::{ArchiveLimits, ArchiveOverlay};
use weavon_core::Limits;
use weavon_core::locator::{Cell, ColNo, PageNo, RowNo};

use super::{
    check_formulas, embedded_workbook, entry_text, read_chart, sales_spec, sheet_cells,
    two_sheet_workbook, two_slide_deck,
};
use crate::SheetValue;
use crate::charts::{
    ChartErrorKind, ChartGrouping, ChartKind, ChartSeries, ChartSpec, build_pptx_with_chart,
    build_xlsx_with_chart, embed_pptx_chart, embed_xlsx_chart,
};
use crate::edit::{EditError, EditOptions};

fn parse_code(input: &str) -> &'static str {
    ChartSpec::parse_block(input, &Limits::default())
        .unwrap_err()
        .code()
}

fn spec_code(spec: &ChartSpec) -> &'static str {
    let code = spec.validate(&Limits::default()).unwrap_err().code();
    let built = build_xlsx_with_chart(spec, "Sheet1", &Limits::default()).unwrap_err();
    assert_eq!(built.code(), code);
    assert_eq!(
        build_pptx_with_chart(spec, &Limits::default())
            .unwrap_err()
            .code(),
        code
    );
    code
}

fn column(values: Vec<f64>) -> ChartSpec {
    let mut spec = ChartSpec::new(ChartKind::Column);
    spec.categories = (1..=values.len()).map(|n| n.to_string()).collect();
    spec.series = vec![ChartSeries::new("s", values)];
    spec
}

#[test]
fn numbers_that_are_not_finite_are_invalid_values() {
    for input in [
        "type: line\nlabels: [a, b]\nseries:\n  - name: s\n    values: [1, .nan]",
        "type: line\nlabels: [a, b]\nseries:\n  - name: s\n    values: [.inf, 1]",
        "type: line\nlabels: [a, b]\nseries:\n  - name: s\n    values: [1, -.Inf]",
        "type: line\nlabels: [a, b]\nseries:\n  - name: s\n    values: [1, NaN]",
        r#"{"type": "line", "labels": ["a"], "series": [{"name": "s", "values": [1e999]}]}"#,
        "type: scatter\ndata: [[.nan, 1]]",
    ] {
        assert_eq!(parse_code(input), "E_INVALID_VALUE", "{input}");
    }
    assert_eq!(spec_code(&column(vec![1.0, f64::NAN])), "E_INVALID_VALUE");
    assert_eq!(spec_code(&column(vec![f64::INFINITY])), "E_INVALID_VALUE");
    let mut scatter = ChartSpec::new(ChartKind::Scatter);
    let mut series = ChartSeries::new("s", vec![1.0]);
    series.x_values = Some(vec![f64::NEG_INFINITY]);
    scatter.series = vec![series];
    assert_eq!(spec_code(&scatter), "E_INVALID_VALUE");
}

#[test]
fn a_character_that_xml_forbids_is_an_invalid_value() {
    for input in [
        r#"{"type": "bar", "title": "a\u0001b", "labels": ["x"], "series": [{"name": "s", "values": [1]}]}"#,
        r#"{"type": "bar", "labels": ["x\u0001"], "series": [{"name": "s", "values": [1]}]}"#,
        r#"{"type": "bar", "labels": ["x"], "series": [{"name": "\u0001", "values": [1]}]}"#,
        "type: bar\nx_label: \"\\u0001\"\nlabels: [x]\nseries:\n  - name: s\n    values: [1]",
    ] {
        assert_eq!(parse_code(input), "E_INVALID_VALUE", "{input}");
    }
}

#[test]
fn data_that_does_not_match_the_kind_is_an_invalid_value() {
    let cases = [
        "type: bar\nlabels: [a, b, c]\nseries:\n  - name: s\n    values: [1, 2]",
        "type: bar\nlabels: [a]\nseries:\n  - name: s\n    values: []",
        "type: bar\nseries: []",
        "type: pie\ndata: {a: 1, b: -2}",
        "type: pie\nstacked: true\ndata: {a: 1}",
        "type: scatter\ndata: [1, 2]",
        "type: scatter\nx: [1, 2]\ny: [1]",
        "type: bar\nlabels: [a]\nseries:\n  - name: s\n    values: [ten]",
        "type: bar\nlabels: [a]\nseries:\n  - name: s\n    values: [\"1\"]",
        "type: donut\ndata: {a: 1}",
        "type: bar\nsource: data.csv",
        "type: bar\ncolor: \"#12345\"\ndata: {a: 1}",
        "type: bar\ncolor: chartreuse\ndata: {a: 1}",
        "type: bar\nlegend: middle\ndata: {a: 1}",
        "type: bar\nstack: sideways\ndata: {a: 1}",
    ];
    for input in cases {
        assert_eq!(parse_code(input), "E_INVALID_VALUE", "{input}");
    }
    assert_eq!(
        spec_code(&ChartSpec::new(ChartKind::Line)),
        "E_INVALID_VALUE"
    );
    let mut empty = column(vec![1.0]);
    empty.series.push(ChartSeries::new("t", Vec::new()));
    assert_eq!(spec_code(&empty), "E_INVALID_VALUE");
    let mut stacked = ChartSpec::new(ChartKind::Scatter);
    let mut series = ChartSeries::new("s", vec![1.0]);
    series.x_values = Some(vec![1.0]);
    stacked.series = vec![series];
    stacked.grouping = ChartGrouping::Stacked;
    assert_eq!(spec_code(&stacked), "E_INVALID_VALUE");
    let mut xs_on_bar = column(vec![1.0]);
    xs_on_bar.series[0].x_values = Some(vec![1.0]);
    assert_eq!(spec_code(&xs_on_bar), "E_INVALID_VALUE");
}

#[test]
fn text_that_is_not_a_chart_block_is_a_parse_error() {
    for input in [
        "",
        "   \n  ",
        "labels: [a]\nseries:\n  - [1]",
        "just words",
        "- 1\n- 2",
        "{\"type\": \"bar\",",
        "{\"type\": \"bar\"} trailing",
        "type: bar\ntype: line\ndata: {a: 1}",
        "type: bar\ndata:\n\t- 1",
        "type: bar\ndata: [1, 2",
        "type: bar\ntitle: \"open\ndata: {a: 1}",
        "type: bar\ndata: {a: 1}\n  stray: 2",
        "type: bar\ntitle: \"bad \\q escape\"\ndata: {a: 1}",
    ] {
        assert_eq!(parse_code(input), "E_PARSE", "{input:?}");
    }
}

#[test]
fn input_larger_than_a_limit_is_a_limit_error() {
    let mut many = ChartSpec::new(ChartKind::Column);
    many.categories = vec!["a".to_owned()];
    many.series = (0..256)
        .map(|n| ChartSeries::new(format!("s{n}"), vec![1.0]))
        .collect();
    assert_eq!(spec_code(&many), "E_LIMIT");
    many.series.truncate(255);
    assert!(many.validate(&Limits::default()).is_ok());

    let long = "x".repeat(257);
    let label = format!("type: bar\nlabels: [{long}]\nseries:\n  - name: s\n    values: [1]");
    assert_eq!(parse_code(&label), "E_LIMIT");
    let fits = format!(
        "type: bar\nlabels: [{}]\nseries:\n  - name: s\n    values: [1]",
        "x".repeat(256)
    );
    assert!(ChartSpec::parse_block(&fits, &Limits::default()).is_ok());

    let block = "type: bar\nlabels: [a, b, c]\nseries:\n  - name: s\n    values: [1, 2, 3]";
    let cells = Limits {
        max_table_cells: 7,
        ..Limits::default()
    };
    let error = ChartSpec::parse_block(block, &cells).unwrap_err();
    assert_eq!(error.kind(), ChartErrorKind::Limit);
    let spec = ChartSpec::parse_block(block, &Limits::default()).unwrap();
    assert_eq!(
        build_xlsx_with_chart(&spec, "S", &cells)
            .unwrap_err()
            .code(),
        "E_LIMIT"
    );
    let input = Limits {
        max_input_size: 10,
        ..Limits::default()
    };
    assert_eq!(
        ChartSpec::parse_block(block, &input).unwrap_err().code(),
        "E_LIMIT"
    );

    let mut deep = String::from("type: bar\ndata: {a: 1}\nextra:\n");
    for level in 1..=100 {
        deep.push_str(&format!("{}k{level}:\n", " ".repeat(level)));
    }
    assert_eq!(parse_code(&deep), "E_LIMIT");
    let flow = format!(
        "type: bar\ndata: {{a: 1}}\nextra: {}{}",
        "[".repeat(100),
        "]".repeat(100)
    );
    assert_eq!(parse_code(&flow), "E_LIMIT");
    let json = format!(
        r#"{{"type": "bar", "data": {{"a": 1}}, "extra": {}{}}}"#,
        "[".repeat(100),
        "]".repeat(100)
    );
    assert_eq!(parse_code(&json), "E_LIMIT");
}

#[test]
fn vega_lite_features_outside_the_subset_are_invalid_values() {
    let values = r#""data": {"values": [{"a": "x", "b": 1}]}"#;
    let encoding = r#""encoding": {"x": {"field": "a", "type": "nominal"}, "y": {"field": "b", "type": "quantitative"}}"#;
    for input in [
        format!(r#"{{"mark": "rect", {values}, {encoding}}}"#),
        format!(
            r#"{{"mark": "bar", {values}, "encoding": {{"x": {{"field": "a", "type": "nominal"}}, "y": {{"field": "b", "aggregate": "sum"}}}}}}"#
        ),
        format!(r#"{{"mark": "bar", "data": {{"url": "data.csv"}}, {encoding}}}"#),
        format!(
            r#"{{"mark": "bar", {values}, "encoding": {{"x": {{"type": "nominal"}}, "y": {{"field": "b", "type": "quantitative"}}}}}}"#
        ),
        format!(
            r#"{{"mark": "bar", {values}, "encoding": {{"x": {{"field": "missing", "type": "nominal"}}, "y": {{"field": "b", "type": "quantitative"}}}}}}"#
        ),
        format!(r#"{{"mark": "bar", {values}, {encoding}, "transform": []}}"#),
        format!(r#"{{"mark": "arc", {values}, "encoding": {{"theta": {{"field": "b"}}}}}}"#),
        r#"{"mark": "bar", "data": {"values": [{"a": "x", "b": 1}, {"a": "x", "b": 2}]}, "encoding": {"x": {"field": "a", "type": "nominal"}, "y": {"field": "b", "type": "quantitative"}}}"#.to_owned(),
    ] {
        assert_eq!(parse_code(&input), "E_INVALID_VALUE", "{input}");
    }
}

#[test]
fn markup_in_texts_stays_literal_text() {
    let texts = ["]]>", "</c:v>", r#"" onload="x""#, "a\r\nb"];
    let mut spec = ChartSpec::new(ChartKind::Column);
    spec.title = Some(texts[0].to_owned());
    spec.x_title = Some(texts[2].to_owned());
    spec.categories = texts.iter().map(|text| (*text).to_owned()).collect();
    spec.series = vec![
        ChartSeries::new(texts[1], vec![1.0, 2.0, 3.0, 4.0]),
        ChartSeries::new(texts[2], vec![5.0, 6.0, 7.0, 8.0]),
    ];
    let xlsx = build_xlsx_with_chart(&spec, "Sheet1", &Limits::default()).unwrap();
    let chart = read_chart(&entry_text(&xlsx, "xl/charts/chart1.xml"));
    assert_eq!(chart.title.as_deref(), Some(texts[0]));
    assert_eq!(chart.series[0].name, texts[1]);
    assert_eq!(chart.series[1].name, texts[2]);
    assert_eq!(chart.series[0].categories, texts);
    check_formulas(&chart, &xlsx, "Sheet1");
    assert_eq!(
        sheet_cells(&xlsx, "Sheet1")[0][0],
        SheetValue::String(texts[2].to_owned())
    );
    let pptx = build_pptx_with_chart(&spec, &Limits::default()).unwrap();
    let chart = read_chart(&entry_text(&pptx, "ppt/charts/chart1.xml"));
    assert_eq!(chart.series[0].categories, texts);
    check_formulas(
        &chart,
        &embedded_workbook(&pptx, "ppt/charts/chart1.xml"),
        "Sheet1",
    );
}

fn strict_deck() -> Vec<u8> {
    let deck = two_slide_deck();
    let text = entry_text(&deck, "ppt/presentation.xml").replace(
        "http://schemas.openxmlformats.org/presentationml/2006/main",
        "http://purl.oclc.org/ooxml/presentationml/main",
    );
    let mut overlay = ArchiveOverlay::open(&deck, ArchiveLimits::default()).unwrap();
    overlay
        .replace("ppt/presentation.xml", text.into_bytes())
        .unwrap();
    overlay.write().unwrap().bytes
}

fn cell(col: u16, row: u32) -> Cell {
    Cell {
        col: ColNo::new(col).unwrap(),
        row: RowNo::new(row).unwrap(),
    }
}

#[test]
fn packages_and_places_that_cannot_take_a_chart_give_typed_errors() {
    let spec = sales_spec();
    let options = EditOptions::new("file");
    let pptx = |bytes: &[u8], page: u32| -> EditError {
        embed_pptx_chart(bytes, PageNo::new(page).unwrap(), None, &spec, &options).unwrap_err()
    };
    let xlsx = |bytes: &[u8], sheet: &str, at: Cell| -> EditError {
        embed_xlsx_chart(bytes, sheet, at, &spec, &options).unwrap_err()
    };
    assert_eq!(pptx(&strict_deck(), 1).code(), "E_UNSUPPORTED_EDIT");
    assert_eq!(pptx(&two_slide_deck(), 9).code(), "E_NOT_FOUND");
    let book = two_sheet_workbook(false);
    assert_eq!(
        xlsx(&two_sheet_workbook(true), "Data", cell(1, 1)).code(),
        "E_UNSUPPORTED_EDIT"
    );
    assert_eq!(xlsx(&book, "Missing", cell(1, 1)).code(), "E_NOT_FOUND");
    assert_eq!(
        xlsx(&book, "Data", cell(ColNo::MAX, 1)).code(),
        "E_INVALID_VALUE"
    );
    assert_eq!(
        xlsx(&book, "Data", cell(1, RowNo::MAX - 2)).code(),
        "E_INVALID_VALUE"
    );
    let edge = embed_xlsx_chart(&book, "Data", cell(ColNo::MAX - 2, 1), &spec, &options);
    assert!(edge.is_ok(), "{edge:?}");
    assert_eq!(xlsx(b"not a zip", "Data", cell(1, 1)).code(), "E_PARSE");
    for name in ["", "a/b", "'quoted'", &"x".repeat(32)] {
        assert_eq!(
            build_xlsx_with_chart(&spec, name, &Limits::default())
                .unwrap_err()
                .code(),
            "E_INVALID_VALUE",
            "{name:?}"
        );
    }
}

#[test]
fn a_chart_error_keeps_its_code_everywhere() {
    let error = ChartSpec::parse_block("type: bar\ndata: {a: x}", &Limits::default()).unwrap_err();
    assert_eq!(error.code(), "E_INVALID_VALUE");
    assert_eq!(error.to_string(), error.message());
    assert!(!error.message().contains("E_INVALID_VALUE"));
    assert_eq!(
        error.to_diagnostic_entry().diagnostic().code,
        "E_INVALID_VALUE"
    );
    assert_eq!(EditError::from(error).code(), "E_INVALID_VALUE");
}

#[test]
fn series_whose_inline_categories_differ_are_invalid_values() {
    for input in [
        "type: bar\nseries:\n  - name: A\n    values: [[Q1, 10], [Q2, 20]]\n  - name: B\n    values: [[Q2, 30], [Q1, 40]]",
        "type: bar\nseries:\n  A: [[Q1, 10], [Q2, 20]]\n  B: [[Q3, 30], [Q4, 40]]",
        "type: bar\nseries:\n  - name: A\n    x: [Q1, Q2]\n    y: [10, 20]\n  - name: B\n    x: [Q3, Q4]\n    y: [30, 40]",
        "type: bar\nlabels: [Q1, Q2]\nseries:\n  - name: A\n    values: [[Q2, 10], [Q1, 20]]",
        "type: bar\nlabels: [Q1, Q2]\nx: [Q3, Q4]\ny: [1, 2]",
        "type: bar\nlabels: [a, b]\ndata: {c: 1, d: 2}",
        "type: bar\nlabels: [a, b]\ndata:\n  - {k: c, v: 1}\n  - {k: d, v: 2}",
    ] {
        assert_eq!(parse_code(input), "E_INVALID_VALUE", "{input}");
    }
    let same = "type: bar\nlabels: [Q1, Q2]\nseries:\n  - name: A\n    values: [[Q1, 10], [Q2, 20]]\n  - name: B\n    values: [[Q1, 30], [Q2, 40]]";
    let spec = ChartSpec::parse_block(same, &Limits::default()).unwrap();
    assert_eq!(spec.categories, ["Q1", "Q2"]);
    assert_eq!(spec.series[1].values, [30.0, 40.0]);
}

#[test]
fn a_pie_chart_with_more_than_one_series_is_an_invalid_value() {
    let input = "type: pie\nlabels: [a, b]\nseries:\n  - name: s\n    values: [1, 2]\n  - name: t\n    values: [3, 4]";
    assert_eq!(parse_code(input), "E_INVALID_VALUE");
    let mut pie = column(vec![1.0, 2.0]);
    pie.kind = ChartKind::Pie;
    pie.series.push(ChartSeries::new("t", vec![3.0, 4.0]));
    assert_eq!(spec_code(&pie), "E_INVALID_VALUE");
    pie.series.truncate(1);
    assert!(pie.validate(&Limits::default()).is_ok());
}

#[test]
fn a_unicode_escape_takes_four_hex_digits_and_no_sign() {
    let escape = |code: &str| format!("type: bar\nlabels: [\"\\u{code}\"]\nseries: [[1]]");
    assert_eq!(parse_code(&escape("+041")), "E_PARSE");
    assert_eq!(parse_code(&escape("-041")), "E_PARSE");
    let spec = ChartSpec::parse_block(&escape("0041"), &Limits::default()).unwrap();
    assert_eq!(spec.categories, ["A"]);
}

#[test]
fn labels_on_a_scatter_chart_are_an_invalid_value() {
    let input = "type: scatter\nlabels: [a, b]\ndata: [[1, 2], [3, 4]]";
    let error = ChartSpec::parse_block(input, &Limits::default()).unwrap_err();
    assert_eq!(error.kind(), ChartErrorKind::InvalidValue);
    assert!(
        ChartSpec::parse_block("type: scatter\ndata: [[1, 2], [3, 4]]", &Limits::default()).is_ok()
    );
}
