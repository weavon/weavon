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

#[test]
fn yaml_values_count_against_the_value_limit_of_json() {
    let limits = Limits {
        max_table_cells: 1_000,
        ..Limits::default()
    };
    let code = |input: &str| ChartSpec::parse_block(input, &limits).map_err(|error| error.code());
    let zeros = |count: usize| vec!["0"; count].join(",");
    let keys: Vec<String> = (0..20_000).map(|n| format!("k{n}: 0")).collect();
    let chart = "type: bar\nlabels: [a]\nseries: [[1]]";
    for input in [
        format!(
            "# a comment\n{{\"type\":\"bar\",\"labels\":[\"a\"],\"series\":[[1]],\"extra\":[{}]}}",
            zeros(20_000)
        ),
        format!("{chart}\nextra: [{}]", zeros(20_000)),
        format!("{chart}\nextra: {{{}}}", keys.join(", ")),
        format!("{chart}\nextra:\n{}", vec!["  - 0"; 20_000].join("\n")),
        format!("{chart}\nextra:\n  {}", keys.join("\n  ")),
    ] {
        assert_eq!(code(&input).unwrap_err(), "E_LIMIT", "{}", &input[..40]);
    }
    assert!(code(&format!("{chart}\nextra: [{}]", zeros(5_000))).is_ok());
    let large = format!(
        "# a comment\n{{\"type\":\"bar\",\"extra\":[{}]}}",
        zeros(1_000_000)
    );
    assert_eq!(parse(&large).unwrap_err(), "E_LIMIT");
}

#[test]
fn row_objects_with_many_series_and_columns_keep_each_value() {
    let series = 255;
    let rows = 700;
    let unused = 800;
    let y: Vec<String> = (0..series).map(|n| format!(r#""s{n}""#)).collect();
    let data: Vec<String> = (0..rows)
        .map(|row| {
            let cells: Vec<String> = (0..unused)
                .map(|n| format!(r#""u{n}":0"#))
                .chain(
                    (0..series)
                        .rev()
                        .map(|n| format!(r#""s{n}":{}"#, row * 1000 + n)),
                )
                .collect();
            format!(r#"{{"k":"r{row}",{}}}"#, cells.join(","))
        })
        .collect();
    let input = format!(
        r#"{{"type":"column","x":"k","y":[{}],"data":[{}]}}"#,
        y.join(","),
        data.join(",")
    );
    let started = std::time::Instant::now();
    let spec = parse(&input).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(spec.series.len(), series);
    assert_eq!(spec.categories.len(), rows);
    assert_eq!(spec.categories[rows - 1], format!("r{}", rows - 1));
    assert_eq!(spec.series[254].name, "s254");
    assert_eq!(spec.series[254].values[699], 699_254.0);
    assert_eq!(spec.series[3].values[2], 2_003.0);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            elapsed.as_secs() < 5,
            "255 series of 700 rows took {elapsed:?}"
        );
    }
}

#[test]
fn a_y_column_named_twice_is_an_invalid_value() {
    let input = r#"{"type":"column","x":"k","y":["v","v"],"data":[{"k":"a","v":1}]}"#;
    assert_eq!(parse(input).unwrap_err(), "E_INVALID_VALUE");
}
