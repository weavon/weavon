use weavon_archive::xml::XmlElement;
use weavon_core::Limits;

use super::{check_formulas, child, entry_text, read_chart, sales_spec, xml};
use crate::charts::{ChartKind, ChartSeries, ChartSpec, build_xlsx_with_chart};

fn build(spec: &ChartSpec, sheet: &str) -> Vec<u8> {
    build_xlsx_with_chart(spec, sheet, &Limits::default()).unwrap()
}

#[test]
fn a_sheet_named_like_a_boolean_is_quoted_in_formulas() {
    for name in ["TRUE", "FALSE", "true", "False"] {
        let bytes = build(&sales_spec(), name);
        let chart = read_chart(&entry_text(&bytes, "xl/charts/chart1.xml"));
        assert_eq!(chart.series[0].name_ref, format!("'{name}'!$B$1"));
        assert_eq!(
            chart.series[0].category_ref,
            Some(format!("'{name}'!$A$2:$A$4"))
        );
        check_formulas(&chart, &bytes, name);
    }
    let bytes = build(&sales_spec(), "TRUEST");
    let chart = read_chart(&entry_text(&bytes, "xl/charts/chart1.xml"));
    assert_eq!(chart.series[0].name_ref, "TRUEST!$B$1");
}

#[test]
fn the_chart_cache_and_the_cells_write_each_number_alike() {
    let mut spec = ChartSpec::new(ChartKind::Column);
    let values = vec![5e-6, 1.5e-5, 5e15, 2e16, -7.25];
    spec.categories = (1..=values.len()).map(|n| n.to_string()).collect();
    spec.series = vec![ChartSeries::new("n", values)];
    let bytes = build(&spec, "Numbers");
    let chart = xml(&entry_text(&bytes, "xl/charts/chart1.xml"));
    let cache = child(
        &chart,
        &[
            "chart", "plotArea", "barChart", "ser", "val", "numRef", "numCache",
        ],
    )
    .unwrap();
    let cached: Vec<String> = cache
        .children_local("pt")
        .map(|point| child(point, &["v"]).unwrap().text().to_string())
        .collect();
    let sheet = xml(&entry_text(&bytes, "xl/worksheets/sheet1.xml"));
    let data = child(&sheet, &["sheetData"]).unwrap();
    let cells: Vec<String> = data
        .children_local("row")
        .skip(1)
        .flat_map(|row| {
            row.children_local("c")
                .filter(|cell| {
                    cell.attr_unqualified("r")
                        .is_some_and(|r| r.starts_with('B'))
                })
                .map(|cell| child(cell, &["v"]).unwrap().text().to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(cached, cells);
    assert_eq!(
        cached,
        ["5e-6", "0.000015", "5000000000000000", "2e16", "-7.25"]
    );
}

#[test]
fn a_line_series_color_also_colors_its_markers() {
    let mut spec = sales_spec();
    spec.kind = ChartKind::Line;
    spec.series[0].color_rgb = Some([0x25, 0x63, 0xEB]);
    let bytes = build(&spec, "Lines");
    let chart = xml(&entry_text(&bytes, "xl/charts/chart1.xml"));
    let plot = child(&chart, &["chart", "plotArea", "lineChart"]).unwrap();
    let series: Vec<&XmlElement> = plot.children_local("ser").collect();
    let order = |ser: &XmlElement| -> Vec<String> {
        ser.elements().map(|el| el.name.local.to_string()).collect()
    };
    assert_eq!(
        order(series[0]),
        [
            "idx", "order", "tx", "spPr", "marker", "cat", "val", "smooth"
        ]
    );
    assert_eq!(
        order(series[1]),
        ["idx", "order", "tx", "cat", "val", "smooth"]
    );
    let color = |path: &[&str]| {
        child(series[0], path)
            .and_then(|el| el.attr_unqualified("val"))
            .map(str::to_owned)
    };
    for path in [
        &["spPr", "ln", "solidFill", "srgbClr"][..],
        &["marker", "spPr", "solidFill", "srgbClr"],
        &["marker", "spPr", "ln", "solidFill", "srgbClr"],
    ] {
        assert_eq!(color(path).as_deref(), Some("2563EB"), "{path:?}");
    }
    let marker = child(series[0], &["marker"]).unwrap();
    assert_eq!(order(marker), ["spPr"]);
}
