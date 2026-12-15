use weavon_core::Limits;

use crate::charts::ChartSpec;

const ROWS: usize = 20_000;

fn parse(input: &str) -> Result<ChartSpec, &'static str> {
    ChartSpec::parse_block(input, &Limits::default()).map_err(|error| error.code())
}

#[test]
fn vega_lite_data_with_many_categories_keeps_each_category() {
    let rows: Vec<String> = (0..ROWS)
        .map(|n| format!(r#"{{"k":"c{n}","v":{n}}}"#))
        .collect();
    let input = format!(
        r#"{{"mark":"bar","data":{{"values":[{}]}},"encoding":{{"x":{{"field":"k","type":"nominal"}},"y":{{"field":"v","type":"quantitative"}}}}}}"#,
        rows.join(",")
    );
    let spec = parse(&input).unwrap();
    assert_eq!(spec.categories.len(), ROWS);
    assert_eq!(spec.categories[12_345], "c12345");
    assert_eq!(spec.series.len(), 1);
    assert_eq!(spec.series[0].values[12_345], 12_345.0);
}

#[test]
fn a_data_mapping_with_many_labels_keeps_each_label() {
    let lines: String = (0..ROWS).map(|n| format!("\n  l{n}: {n}")).collect();
    let spec = parse(&format!("type: column\ndata:{lines}")).unwrap();
    assert_eq!(spec.categories.len(), ROWS);
    assert_eq!(spec.categories[ROWS - 1], format!("l{}", ROWS - 1));
    assert_eq!(spec.series[0].values[ROWS - 1], (ROWS - 1) as f64);
    let twice = format!("type: column\ndata:{lines}\n  l0: 1");
    assert_eq!(parse(&twice).unwrap_err(), "E_PARSE");
    let pairs: Vec<String> = (0..ROWS).map(|n| format!(r#""l{n}":{n}"#)).collect();
    let json = format!(
        r#"{{"type":"column","data":{{{},"l0":1}}}}"#,
        pairs.join(",")
    );
    assert_eq!(parse(&json).unwrap_err(), "E_PARSE");
}

#[test]
fn a_row_with_many_columns_is_a_limit_error() {
    let columns: Vec<String> = (0..ROWS).map(|n| format!(r#""k{n}":{n}"#)).collect();
    let input = format!(
        r#"{{"type":"column","data":[{{"x":"a",{}}}]}}"#,
        columns.join(",")
    );
    assert_eq!(parse(&input).unwrap_err(), "E_LIMIT");
}
