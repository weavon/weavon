mod support;
use support::Metrics;
use weavon_drawingml::{ChartBoxRole::*, *};
const FRAME: (i64, i64) = (10000000, 5000000);
const PLOT: [i64; 4] = [1000000, 500000, 8000000, 4000000];
const INNER: &str = "<c:layout><c:manualLayout><layoutTarget val='inner'/><x val='0.1'/><y val='0.1'/><w val='0.8'/><h val='0.8'/></c:manualLayout></c:layout>";
const AXES: &str = "<catAx><axId val='x'/><axPos val='b'/><delete val='1'/></catAx><valAx><axId val='y'/><scaling><min val='0'/><max val='10'/></scaling><majorUnit val='2'/><delete val='1'/></valAx>";
fn chart(area: &str, extra: &str) -> EvaluatedDrawing {
    evaluate_chart_xml(
        &format!(
            "<c:chartSpace><c:chart>{extra}<c:plotArea>{area}</c:plotArea></c:chart></c:chartSpace>"
        ),
        FRAME,
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap()
}
fn values(tag: &str, values: &[i32]) -> String {
    let mut s = format!("<{tag}><numRef><numCache><ptCount val='{}'/>", values.len());
    for (i, v) in values.iter().enumerate() {
        s += &format!("<pt idx='{i}'><v>{v}</v></pt>")
    }
    s + &format!("</numCache></numRef></{tag}>")
}
fn series(values_: &[i32]) -> String {
    format!("<ser>{}</ser>", values("val", values_))
}
fn compare(d: &EvaluatedDrawing, expected: &[(ChartBoxRole, [i64; 4])]) {
    assert_eq!(d.chart_boxes.len(), expected.len(), "{:?}", d.chart_boxes);
    let edges = |[x, y, w, h]: [i64; 4]| [x, y, x + w, y + h];
    let mut delta = 0;
    for (b, &(role, r)) in d.chart_boxes.iter().zip(expected) {
        assert_eq!(b.role, role);
        for (actual, reference) in edges(b.rect_emu).into_iter().zip(edges(r)) {
            delta = delta.max(actual.abs_diff(reference));
            assert!(actual.abs_diff(reference) <= 7620, "{b:?}, expected {r:?}");
        }
    }
    println!("analytic boxes={} max_delta={delta}", expected.len());
}
fn marks(d: &EvaluatedDrawing, rects: &[[i64; 4]]) {
    let mut expected = vec![(ChartArea, [0, 0, FRAME.0, FRAME.1]), (PlotArea, PLOT)];
    expected.extend(rects.iter().map(|&r| (DataMark, r)));
    compare(d, &expected)
}
#[test]
fn bars_columns_and_percent_stacks() {
    for bar in [false, true] {
        for mode in ["clustered", "stacked", "percentStacked"] {
            for gap in [0, 100] {
                let stacked = mode != "clustered";
                let dir = if bar { "bar" } else { "col" };
                let axes = if mode == "percentStacked" {
                    AXES.replace("val='10'", "val='1'")
                } else {
                    AXES.into()
                };
                let axes = if bar {
                    axes.replace("val='b'", "val='l'")
                        .replace("<valAx>", "<valAx><axPos val='b'/>")
                } else {
                    axes
                };
                let d = chart(
                    &format!(
                        "{INNER}<barChart><barDir val='{dir}'/><grouping val='{mode}'/><gapWidth val='{gap}'/>{}{}</barChart>{axes}",
                        series(&[2, 4]),
                        series(&[6, 4])
                    ),
                    "",
                );
                let mut rects = vec![];
                let size = if bar { 2000000 } else { 4000000 };
                let width = size / (if stacked { 1 } else { 2 } + gap / 100);
                for (i, v) in [2, 4, 6, 4].into_iter().enumerate() {
                    let n = (i % 2) as i64;
                    let base = if stacked && i > 1 { 2 + n * 2 } else { 0 };
                    let unit = if bar { 8000000 } else { 4000000 }
                        / if mode == "percentStacked" { 8 } else { 10 };
                    let offset = if stacked {
                        0
                    } else if i < 2 {
                        -width / 2
                    } else {
                        width / 2
                    };
                    rects.push(if bar {
                        [
                            1000000 + base * unit,
                            4500000 - size / 2 - n * size + offset - width / 2,
                            v * unit,
                            width,
                        ]
                    } else {
                        [
                            1000000 + size / 2 + n * size + offset - width / 2,
                            4500000 - (base + v) * unit,
                            width,
                            v * unit,
                        ]
                    });
                }
                marks(&d, &rects)
            }
        }
    }
}
#[test]
fn lines_areas_scatter_and_bubbles() {
    for kind in ["lineChart", "areaChart", "scatterChart", "bubbleChart"] {
        let xy = matches!(kind, "scatterChart" | "bubbleChart");
        let data = if xy {
            values("xVal", &[2, 8]) + &values("yVal", &[3, 7]) + &values("bubbleSize", &[1, 4])
        } else {
            values("val", &[3, 7])
        };
        let axes = if xy {
            AXES.replace("catAx", "valAx").replace(
                "<axPos val='b'/>",
                "<axPos val='b'/><scaling><min val='0'/><max val='10'/></scaling>",
            )
        } else {
            AXES.into()
        };
        let d = chart(
            &format!("{INNER}<{kind}><ser>{data}</ser></{kind}>{axes}"),
            "",
        );
        let mut rects = vec![];
        for i in 0..2 {
            let x = if xy {
                2600000 + i * 4800000
            } else {
                1000000 + i * 8000000
            };
            let y = 3300000 - i * 1600000;
            let radius = match kind {
                "bubbleChart" => (i + 1) * 250000,
                "areaChart" => 0,
                _ => 31750,
            };
            rects.push([x - radius, y - radius, 2 * radius, 2 * radius]);
        }
        marks(&d, &rects);
        if kind == "areaChart" {
            assert_eq!(d.paths[0].ops.last(), Some(&PathOp::Close))
        }
    }
}
#[test]
fn pie_doughnut_rotation_holes_and_explosion() {
    for kind in ["pieChart", "doughnutChart"] {
        for explode in [0, 25] {
            let d = chart(
                &format!(
                    "{INNER}<{kind}><firstSliceAng val='90'/><holeSize val='50'/><ser><explosion val='{explode}'/>{}</ser></{kind}>",
                    values("val", &[1, 1])
                ),
                "",
            );
            let r = if explode == 0 { 2000000 } else { 1600000 };
            marks(
                &d,
                &[
                    [5000000 - r, 4500000 - r, 2 * r, r],
                    [5000000 - r, 500000, 2 * r, r],
                ],
            );
            let curves = d.paths[0]
                .ops
                .iter()
                .filter(|c| matches!(c, PathOp::CubicTo(..)))
                .count();
            assert_eq!(curves, if kind == "pieChart" { 2 } else { 4 });
        }
    }
}
#[test]
fn dual_axis_combo_and_logarithmic_error_caps() {
    let d = chart(
        &format!(
            "{INNER}<barChart><gapWidth val='100'/>{}</barChart><lineChart><axId val='x'/><axId val='z'/><ser>{}<errBars><errValType val='fixedVal'/><val val='9'/></errBars></ser></lineChart>{AXES}<valAx><axId val='z'/><axPos val='r'/><delete val='1'/><scaling><logBase val='10'/><min val='1'/><max val='100'/></scaling></valAx>",
            series(&[5]),
            values("val", &[10])
        ),
        "",
    );
    compare(
        &d,
        &[
            (ChartArea, [0, 0, 10000000, 5000000]),
            (PlotArea, PLOT),
            (DataMark, [3000000, 2500000, 4000000, 2000000]),
            (DataMark, [4968250, 2468250, 63500, 63500]),
            (ErrorBar, [4974600, 1942493, 50800, 2557507]),
        ],
    );
}
#[test]
fn outer_plot_rotated_ticks_crossings_titles_and_data_labels() {
    let d = chart(
        &format!(
            "{}<lineChart><dLbls><showVal val='1'/></dLbls><ser><cat><strCache><pt idx='0'><v>ABC</v></pt></strCache></cat>{}</ser></lineChart><catAx><axId val='x'/><axPos val='b'/><txPr><bodyPr rot='5400000'/></txPr><crosses val='max'/></catAx><valAx><axId val='y'/><axPos val='l'/><title><tx><v>Y</v></tx></title><scaling><min val='0'/><max val='10'/></scaling><majorUnit val='10'/><minorUnit val='2'/></valAx>",
            INNER.replace("inner", "outer"),
            values("val", &[5])
        ),
        "<title><tx><v>Title</v></tx></title>",
    );
    compare(
        &d,
        &[
            (ChartArea, [0, 0, 10000000, 5000000]),
            (Title, [4825000, 50800, 350000, 140000]),
            (AxisTitle, [1000000, 2384800, 110000, 55000]),
            (PlotArea, [1260800, 500000, 7739200, 3824600]),
            (AxisLine, [1260800, 500000, 7739200, 0]),
            (AxisLabel, [5080400, 525400, 100000, 150000]),
            (AxisLine, [1260800, 500000, 0, 3824600]),
            (AxisLabel, [1185400, 4274600, 50000, 100000]),
            (AxisLabel, [1135400, 450000, 100000, 100000]),
            (DataMark, [5098650, 2380550, 63500, 63500]),
            (DataLabel, [5105400, 2362300, 50000, 100000]),
        ],
    );
}
#[test]
fn measured_legend_docks_and_overlays() {
    for side in ["t", "b", "l", "r", "tr"] {
        for overlay in [true, false] {
            let d = chart(
                &format!(
                    "<pieChart><ser><tx><v>A</v></tx>{}</ser></pieChart>",
                    values("val", &[1])
                ),
                &format!(
                    "<legend><legendPos val='{side}'/><overlay val='{}'/></legend>",
                    u8::from(overlay)
                ),
            );
            let mut plot = [50800, 50800, 9898400, 4898400];
            let legend = match side {
                "t" => [4912300, 50800, 175400, 100000],
                "b" => [4912300, 4849200, 175400, 100000],
                "l" => [50800, 2437300, 175400, 125400],
                "tr" => [9773800, 50800, 175400, 125400],
                _ => [9773800, 2437300, 175400, 125400],
            };
            if !overlay {
                if side == "t" {
                    plot[1] += 125400
                }
                if side == "l" {
                    plot[0] += 200800
                }
                if matches!(side, "t" | "b") {
                    plot[3] -= 125400
                } else {
                    plot[2] -= 200800
                }
            }
            let circle = [plot[0] + (plot[2] - plot[3]) / 2, plot[1], plot[3], plot[3]];
            compare(
                &d,
                &[
                    (ChartArea, [0, 0, 10000000, 5000000]),
                    (Legend, legend),
                    (PlotArea, plot),
                    (DataMark, circle),
                ],
            );
        }
    }
}
#[test]
fn nice_numbers_and_zero_baseline() {
    let scale = chart::axes::linear_scale(11., 29., false).unwrap();
    assert_eq!((scale.min, scale.max, scale.major), (10., 30., 5.));
    assert_eq!(chart::axes::linear_scale(11., 29., true).unwrap().min, 0.);
}
#[test]
fn real_workbooks_when_supplied() {
    let Some(path) = std::env::var_os("DRAWINGML_CHART_DIR") else {
        return;
    };
    let mut count = 0;
    let mut max_ticks = 0;
    for file in std::fs::read_dir(path).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|s| s != "xml") {
            continue;
        }
        let xml = std::fs::read_to_string(&path).unwrap();
        let d = evaluate_chart_xml(
            &xml,
            FRAME,
            &ThemePalette::default(),
            &mut Metrics,
            &mut default_fuel(),
        )
        .unwrap_or_else(|e| panic!("{path:?} {e:?}"));
        assert!(d.chart_boxes.iter().any(|b| b.role == DataMark), "{path:?}");
        let ticks = d
            .paths
            .iter()
            .filter(|p| p.fill.is_none() && p.ops.len() == 2)
            .count();
        max_ticks = max_ticks.max(ticks);
        assert!(ticks <= 100, "{path:?} emitted {ticks} tick lines");
        count += 1;
    }
    assert!(count > 0);
    println!("{count} real chart parts with marks, max tick lines {max_ticks}");
}
#[test]
fn dates_are_spaced_by_serial_value_and_minor_ticks_follow_the_unit() {
    let d = chart(
        &format!(
            "{INNER}<lineChart><ser>{}{}</ser></lineChart><dateAx><axId val='x'/><scaling><min val='100'/><max val='110'/></scaling><majorUnit val='5'/><minorUnit val='1'/><minorTickMark val='out'/><tickLblPos val='none'/></dateAx><valAx><axId val='y'/><scaling><min val='0'/><max val='10'/></scaling><delete val='1'/></valAx>",
            values("cat", &[100, 102, 110]),
            values("val", &[5, 5, 5])
        ),
        "",
    );
    compare(
        &d,
        &[
            (ChartArea, [0, 0, 10000000, 5000000]),
            (PlotArea, PLOT),
            (AxisLine, [1000000, 4500000, 8000000, 0]),
            (DataMark, [968250, 2468250, 63500, 63500]),
            (DataMark, [2568250, 2468250, 63500, 63500]),
            (DataMark, [8968250, 2468250, 63500, 63500]),
        ],
    );
    assert!(d.paths.iter().any(|path| matches!(
        &*path.ops,
        [
            PathOp::MoveTo(1800000, 4500000),
            PathOp::LineTo(1800000, 4512700)
        ]
    )));
}
