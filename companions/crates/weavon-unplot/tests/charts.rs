use std::{env, fs, path::PathBuf};
use weavon_unplot::{
    Command::{Close, CurveTo, LineTo, MoveTo},
    RefusalReason::*,
    *,
};

const K: Color = Color::Gray(0.);
const RED: Color = Color::Rgb(1., 0., 0.);
const BLUE: Color = Color::Rgb(0., 0., 1.);
const FRAME: Rect = Rect::new(50., 50., 350., 350.);
fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}
fn stroke(a: Point, b: Point, color: Color) -> Path {
    Path::stroked(vec![MoveTo(a), LineTo(b)], color)
}
fn add(fig: &mut Figure, x: f64, y: f64, u: f64, v: f64) {
    fig.paths.push(stroke(p(x, y), p(u, v), K));
}
fn text(fig: &mut Figure, s: &str, x: f64, y: f64) {
    fig.text.push(TextSpan::centered(s, x, y))
}
fn frame(xs: &[&str], ys: &[&str]) -> Figure {
    let mut fig = Figure::default();
    fig.paths.push(Path::stroked(vec![Command::Rect(FRAME)], K));
    for (x, labels) in [(true, xs), (false, ys)] {
        for (i, s) in labels.iter().enumerate() {
            let a = if labels.len() == 2 {
                125. + 150. * i as f64
            } else {
                50. + 300. * i as f64 / (labels.len() - 1) as f64
            };
            if x {
                add(&mut fig, a, 50., a, 45.);
                text(&mut fig, s, a, 37.)
            } else {
                add(&mut fig, 50., a, 55., a);
                text(&mut fig, s, 34., a)
            }
        }
    }
    fig
}
fn numeric() -> Figure {
    frame(&["0", "15", "30"], &["0", "15", "30"])
}
fn bars() -> Figure {
    let mut f = frame(&["A", "B"], &["0", "15", "30"]);
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(105., 50., 145., 150.),
        RED,
    ));
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(255., 50., 295., 250.),
        RED,
    ));
    f
}
fn stack() -> Figure {
    let mut f = bars();
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(105., 150., 145., 270.),
        BLUE,
    ));
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(255., 250., 295., 310.),
        BLUE,
    ));
    text(&mut f, "22", 125., 280.);
    f
}
fn line(f: &mut Figure) {
    f.paths.push(Path::stroked(
        vec![
            MoveTo(p(75., 75.)),
            LineTo(p(150., 200.)),
            LineTo(p(325., 275.)),
        ],
        RED,
    ));
}
fn chart(f: &Figure) -> Box<ChartExtraction> {
    let result = unplot(f);
    assert!(matches!(result, UnplotOutcome::Extracted(_)), "{result:?}");
    match result {
        UnplotOutcome::Extracted(c) => c,
        _ => unreachable!(),
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-7, "{a} differs from {b}")
}
fn value(v: &Coordinate) -> f64 {
    v.number().unwrap().value
}
fn source() -> Source<'static> {
    Source {
        id: "sample \"chart\".pdf",
        digest: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        page: 3,
        width: 480.,
        height: 400.,
    }
}
fn save(c: &ChartExtraction, name: &str) {
    let json = c.to_number_graph_json(source()).unwrap();
    assert_eq!(json, to_number_graph_json(c, source()).unwrap());
    assert!(json.contains(r#""source_kind":"chart_label""#));
    if let Some(dir) = env::var_os("UNPLOT_GRAPHS") {
        fs::write(PathBuf::from(dir).join(format!("{name}.json")), json).unwrap();
    }
}
#[test]
fn vertical_and_accessible() {
    let c = chart(&bars());
    assert_eq!(c.kind, ChartKind::Bar);
    assert!(!c.horizontal);
    assert_eq!(c.series.len(), 1);
    let a = &c.series[0].points;
    assert_eq!(a[0].x, Coordinate::Category("A".into()));
    near(value(&a[0].y), 10.);
    near(value(&a[1].y), 20.);
    let desc = c.describe();
    assert_eq!(desc.rows[0].y, "10");
    assert!(desc.trends[0].contains("increases"));
    assert!(desc.x_axis.contains("categorical"));
    save(&c, "vertical")
}
#[test]
fn horizontal_negative_and_whisker() {
    let mut f = frame(&["-15", "0", "15"], &["East", "West"]);
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(80., 110., 200., 140.),
        BLUE,
    ));
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(200., 260., 300., 290.),
        BLUE,
    ));
    add(&mut f, 65., 125., 100., 125.);
    add(&mut f, 65., 120., 65., 130.);
    add(&mut f, 100., 120., 100., 130.);
    let c = chart(&f);
    assert!(c.horizontal);
    let a = &c.series[0].points[0];
    near(value(&a.x), -12.);
    let e = a.x_error.unwrap();
    near(e.minus, 1.5);
    near(e.plus, 2.);
    assert_eq!(c.describe().rows[0].x, "-12, minus 1.5, plus 2");
    save(&c, "horizontal")
}
#[test]
fn grouped_with_boxed_legend() {
    let mut f = bars();
    for x in [125., 275.] {
        f.paths.push(Path::filled(
            weavon_unplot::Rect::new(x + 25., 50., x + 65., 190.),
            BLUE,
        ));
    }
    f.paths.push(Path::stroked(
        vec![Command::Rect(weavon_unplot::Rect::new(
            70., 260., 230., 330.,
        ))],
        K,
    ));
    for (y, color, label) in [(310., RED, "Control"), (280., BLUE, "Test")] {
        f.paths.push(Path::filled(
            weavon_unplot::Rect::new(80., y - 4., 95., y + 4.),
            color,
        ));
        text(&mut f, label, 118., y)
    }
    let c = chart(&f);
    assert_eq!(c.kind, ChartKind::GroupedBar);
    assert_eq!(c.series[1].name.as_deref(), Some("Test"));
    assert_eq!(c.series[1].points[1].x, Coordinate::Category("B".into()));
    save(&c, "grouped")
}
#[test]
fn stacked_totals_and_planted_error() {
    let mut f = stack();
    let c = chart(&f);
    assert_eq!(c.kind, ChartKind::StackedBar);
    assert_eq!(c.stacks.len(), 2);
    near(c.stacks[0].total.value, 22.);
    near(c.stacks[1].total.value, 26.);
    near(value(&c.series[1].points[0].y), 12.);
    let json = c.to_number_graph_json(source()).unwrap();
    assert_eq!(json.matches(r#""status":"proven""#).count(), 2);
    save(&c, "stacked");
    f.text.last_mut().unwrap().text = "22.1".into();
    assert_eq!(unplot(&f), UnplotOutcome::Refused(InconsistentTotal))
}
#[test]
fn negative_stacks() {
    let mut f = frame(&["A", "B"], &["-15", "0", "15"]);
    for (a, b, c) in [(110., 140., 200.), (260., 290., 200.)] {
        f.paths
            .push(Path::filled(weavon_unplot::Rect::new(a, 150., b, c), RED));
        f.paths.push(Path::filled(
            weavon_unplot::Rect::new(a, 80., b, 150.),
            BLUE,
        ));
    }
    let c = chart(&f);
    near(c.stacks[0].total.value, -12.);
    near(value(&c.series[1].points[1].y), -7.);
    save(&c, "negative")
}
#[test]
fn bar_error_with_caps() {
    let mut f = bars();
    add(&mut f, 125., 120., 125., 180.);
    add(&mut f, 120., 120., 130., 120.);
    add(&mut f, 120., 180., 130., 180.);
    let c = chart(&f);
    let e = c.series[0].points[0].y_error.unwrap();
    near(e.minus, 3.);
    near(e.plus, 3.);
    assert!(c.describe().rows[0].y.contains("plus or minus 3"));
    save(&c, "bar-error")
}
#[test]
fn dashed_and_solid_legend_outside() {
    let mut f = numeric();
    line(&mut f);
    let mut dashed = stroke(p(60., 240.), p(330., 70.), RED);
    dashed.dash = vec![3., 2.];
    f.paths.push(dashed);
    for (y, name, dash) in [(150., "A", vec![]), (180., "B", vec![3., 2.])] {
        let mut key = stroke(p(360., y), p(380., y), RED);
        key.dash = dash;
        f.paths.push(key);
        text(&mut f, name, 390., y);
    }
    let c = chart(&f);
    assert_eq!(c.kind, ChartKind::Line);
    assert_eq!(c.series.len(), 2);
    assert_eq!(c.series[1].name.as_deref(), Some("B"));
    assert_eq!(c.series[0].points.len(), 3);
    save(&c, "line")
}
#[test]
fn logarithmic_intervals() {
    let mut f = frame(&["0", "15", "30"], &["1", "10", "100"]);
    line(&mut f);
    let c = chart(&f);
    assert_eq!(c.y_axis.scale, Scale::Log10);
    let n = c.series[0].points[1].y.number().unwrap();
    near(n.value, 10.);
    near(n.low, 10f64.powf(1. - 0.05 / 150.));
    near(n.high, 10f64.powf(1. + 0.05 / 150.));
    assert!(n.high - n.value > n.value - n.low);
    near(
        c.series[0].points[1].x.number().unwrap().uncertainty(),
        0.005,
    );
    save(&c, "log-line")
}
#[test]
fn cubic_extremum_and_inflection() {
    let mut f = numeric();
    f.paths.push(Path::stroked(
        vec![
            MoveTo(p(50., 200.)),
            CurveTo(p(150., 300.), p(250., 100.), p(350., 200.)),
        ],
        RED,
    ));
    let c = chart(&f);
    let a = &c.series[0].points;
    assert_eq!(a.len(), 5);
    near(value(&a[2].x), 15.);
    near(value(&a[1].y), 15. + 5. / 3f64.sqrt());
    save(&c, "curve")
}
#[test]
fn clip_and_line_error() {
    let mut f = numeric();
    f.paths.push(Path::stroked(
        vec![
            MoveTo(p(0., 150.)),
            LineTo(p(150., 225.)),
            LineTo(p(450., 75.)),
        ],
        RED,
    ));
    add(&mut f, 150., 205., 150., 265.);
    let c = chart(&f);
    let a = &c.series[0].points;
    assert!(a[0].clipped && a[2].clipped);
    near(value(&a[0].y), 12.5);
    near(value(&a[2].y), 7.5);
    near(a[1].y_error.unwrap().plus, 4.);
    save(&c, "clip")
}
fn symbol(x: f64, y: f64, m: Marker) -> Path {
    let mut path = Path::stroked(
        match m {
            Marker::Square => vec![Command::Rect(weavon_unplot::Rect::new(
                x - 3.,
                y - 3.,
                x + 3.,
                y + 3.,
            ))],
            Marker::Plus => vec![
                MoveTo(p(x - 3., y)),
                LineTo(p(x + 3., y)),
                MoveTo(p(x, y - 3.)),
                LineTo(p(x, y + 3.)),
            ],
            Marker::Cross => vec![
                MoveTo(p(x - 3., y - 3.)),
                LineTo(p(x + 3., y + 3.)),
                MoveTo(p(x - 3., y + 3.)),
                LineTo(p(x + 3., y - 3.)),
            ],
            Marker::Diamond => vec![
                MoveTo(p(x - 4., y)),
                LineTo(p(x, y - 4.)),
                LineTo(p(x + 4., y)),
                LineTo(p(x, y + 4.)),
                Close,
            ],
            Marker::Triangle => vec![
                MoveTo(p(x - 3., y - 2.)),
                LineTo(p(x + 3., y - 2.)),
                LineTo(p(x, y + 4.)),
                Close,
            ],
            Marker::Circle => vec![
                MoveTo(p(x + 4., y)),
                CurveTo(p(x + 4., y + 2.2), p(x + 2.2, y + 4.), p(x, y + 4.)),
                CurveTo(p(x - 2.2, y + 4.), p(x - 4., y + 2.2), p(x - 4., y)),
                CurveTo(p(x - 4., y - 2.2), p(x - 2.2, y - 4.), p(x, y - 4.)),
                CurveTo(p(x + 2.2, y - 4.), p(x + 4., y - 2.2), p(x + 4., y)),
                Close,
            ],
        },
        RED,
    );
    if m == Marker::Triangle {
        path.stroke = Some(BLUE)
    }
    path
}
#[test]
fn marker_shapes_and_centroids() {
    let mut f = numeric();
    for (i, m) in [
        Marker::Circle,
        Marker::Square,
        Marker::Triangle,
        Marker::Diamond,
        Marker::Plus,
        Marker::Cross,
    ]
    .into_iter()
    .enumerate()
    {
        for y in [120., 200.] {
            f.paths.push(symbol(80. + i as f64 * 40., y, m))
        }
    }
    f.paths.push(symbol(370., 180., Marker::Diamond));
    text(&mut f, "Sample", 395., 180.);
    let c = chart(&f);
    assert_eq!(c.kind, ChartKind::Scatter);
    assert_eq!(c.series.len(), 6);
    for s in &c.series {
        assert_eq!(s.points.len(), 2);
        near(value(&s.points[0].y), 7.);
    }
    assert_eq!(
        c.series
            .iter()
            .find(|s| s.marker == Some(Marker::Diamond))
            .unwrap()
            .name
            .as_deref(),
        Some("Sample")
    );
    save(&c, "scatter")
}
#[test]
fn scatter_errors_both_directions() {
    let mut f = numeric();
    for x in [100., 210.] {
        f.paths.push(symbol(x, 150., Marker::Circle))
    }
    add(&mut f, 80., 150., 110., 150.);
    add(&mut f, 100., 140., 100., 160.);
    let c = chart(&f);
    let point = &c.series[0].points[0];
    near(point.x_error.unwrap().minus, 2.);
    near(point.y_error.unwrap().minus, 1.);
    save(&c, "scatter-error")
}
#[test]
fn broken_shifted_and_missing_ticks() {
    for (y, reason) in [("33", BrokenAxis), ("14.8", UncalibratedAxis)] {
        let mut f = frame(&["0", "15", "30"], &["0", y, "30"]);
        line(&mut f);
        assert_eq!(unplot(&f), UnplotOutcome::Refused(reason))
    }
    let mut f = bars();
    f.text.clear();
    assert_eq!(unplot(&f), UnplotOutcome::Refused(MissingTicks))
}
#[test]
fn no_legend_guess() {
    let mut f = numeric();
    line(&mut f);
    f.paths.push(stroke(p(360., 180.), p(380., 180.), RED));
    text(&mut f, "A", 390., 180.);
    text(&mut f, "B", 391., 181.);
    assert_eq!(unplot(&f), UnplotOutcome::Refused(AmbiguousLegend))
}
#[test]
fn second_axis_refused() {
    let mut f = numeric();
    line(&mut f);
    text(&mut f, "0", 365., 50.);
    text(&mut f, "5", 365., 200.);
    assert_eq!(unplot(&f), UnplotOutcome::Refused(AmbiguousAxes))
}
#[test]
fn diagrams_borders_and_rasters() {
    let mut f = Figure::default();
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(10., 10., 45., 40.),
        BLUE,
    ));
    f.paths.push(Path::filled(
        weavon_unplot::Rect::new(80., 10., 115., 40.),
        BLUE,
    ));
    add(&mut f, 45., 25., 80., 25.);
    f.paths.push(Path::stroked(
        vec![
            MoveTo(p(75., 20.)),
            LineTo(p(80., 25.)),
            LineTo(p(75., 30.)),
        ],
        K,
    ));
    assert_eq!(unplot(&f), UnplotOutcome::Refused(NoFrame));
    assert_eq!(unplot(&numeric()), UnplotOutcome::Refused(NotChart));
    assert_eq!(
        unplot(&Figure {
            raster: true,
            ..Figure::default()
        }),
        UnplotOutcome::Refused(RasterOnly)
    );
    f.paths = vec![symbol(100., 100., Marker::Circle)];
    assert_eq!(unplot(&f), UnplotOutcome::Refused(NoFrame))
}
#[test]
fn malformed_or_excessive_input() {
    for x in [f64::INFINITY, f64::NAN, 0.] {
        let mut f = bars();
        add(&mut f, 0., 0., x, 0.);
        assert_eq!(unplot(&f), UnplotOutcome::Refused(InvalidGeometry))
    }
    let mut f = bars();
    f.paths.push(Path::stroked(
        vec![MoveTo(p(10., 15.)); geometry::MAX_ELEMENTS],
        K,
    ));
    assert_eq!(unplot(&f), UnplotOutcome::Refused(BudgetExceeded))
}
#[test]
fn invalid_provenance_and_changed_total() {
    let mut c = chart(&stack());
    assert_eq!(
        c.to_number_graph_json(Source {
            id: "x#f",
            ..source()
        }),
        Err(WireError::InvalidSource)
    );
    c.stacks[0].total.value += 1.;
    assert_eq!(
        c.to_number_graph_json(source()),
        Err(WireError::InvalidChart)
    )
}

#[test]
fn rfc_refusals() {
    for reason in [
        RasterOnly,
        NoFrame,
        NotChart,
        MissingTicks,
        BrokenAxis,
        UncalibratedAxis,
        AmbiguousAxes,
        AmbiguousLegend,
        AmbiguousMarks,
        InconsistentTotal,
        InvalidGeometry,
        BudgetExceeded,
        InvalidPdf,
        UnsupportedPdf,
    ] {
        let json = reason.to_resolution_json();
        let (code, diagnostic) = reason.resolution_codes();
        assert!(json.contains(code) && json.contains(diagnostic));
        if let Some(dir) = env::var_os("UNPLOT_GRAPHS") {
            fs::write(
                PathBuf::from(dir).join(format!("refusal-{reason:?}.json")),
                json,
            )
            .unwrap()
        }
    }
}

#[test]
fn explicit_total_bar() {
    let mut f = frame(&["Milk", "Juice", "Total"], &["0", "15", "30"]);
    f.paths.truncate(1);
    f.text.clear();
    for (x, name, top) in [
        (100., "Milk", 110.),
        (200., "Juice", 160.),
        (300., "Total", 220.),
    ] {
        add(&mut f, x, 50., x, 45.);
        text(&mut f, name, x, 37.);
        f.paths
            .push(Path::filled(Rect::new(x - 20., 50., x + 20., top), BLUE));
    }
    for (y, s) in [(50., "0"), (200., "15"), (350., "30")] {
        add(&mut f, 50., y, 45., y);
        text(&mut f, s, 34., y)
    }
    let c = chart(&f);
    assert!(
        c.to_number_graph_json(source())
            .unwrap()
            .contains(r#""inputs":["q0","q1"],"output":"q2""#)
    );
    save(&c, "total");
    f.text[2].text = "Tea".into();
    let c = chart(&f);
    assert!(
        c.to_number_graph_json(source())
            .unwrap()
            .contains(r#""relations":[]"#)
    );
    save(&c, "coincidence")
}
#[test]
fn compound_bars_and_whiskers() {
    let mut f = bars();
    let second = f.paths.pop().unwrap();
    f.paths.last_mut().unwrap().commands.extend(second.commands);
    f.paths.push(Path::stroked(
        vec![
            MoveTo(p(125., 130.)),
            LineTo(p(125., 190.)),
            MoveTo(p(120., 130.)),
            LineTo(p(130., 130.)),
            MoveTo(p(120., 190.)),
            LineTo(p(130., 190.)),
        ],
        K,
    ));
    let c = chart(&f);
    assert_eq!(c.series[0].points.len(), 2);
    near(c.series[0].points[0].y_error.unwrap().plus, 4.)
}
#[test]
fn arrow_in_cartesian_box() {
    let mut f = numeric();
    f.paths.push(stroke(p(125., 160.), p(215., 190.), K));
    f.paths.push(Path::stroked(
        vec![
            MoveTo(p(208., 181.)),
            LineTo(p(215., 190.)),
            LineTo(p(206., 193.)),
        ],
        K,
    ));
    assert_eq!(unplot(&f), UnplotOutcome::Refused(NotChart))
}
#[test]
fn map_outline_and_gapped_stack() {
    let mut map = numeric();
    map.paths.push(Path::stroked(
        vec![
            MoveTo(p(80., 90.)),
            LineTo(p(90., 220.)),
            LineTo(p(160., 265.)),
            LineTo(p(270., 150.)),
            Close,
        ],
        K,
    ));
    assert_eq!(unplot(&map), UnplotOutcome::Refused(NotChart));
    let mut f = bars();
    f.paths
        .push(Path::filled(Rect::new(105., 150.2, 145., 240.), BLUE));
    assert_eq!(unplot(&f), UnplotOutcome::Refused(AmbiguousMarks))
}
#[test]
fn attached_markers_are_not_additional_points() {
    let mut f = numeric();
    line(&mut f);
    for (x, y) in [(75., 75.), (150., 200.), (325., 275.)] {
        f.paths.push(symbol(x, y, Marker::Circle))
    }
    let c = chart(&f);
    assert_eq!(c.series.len(), 1);
    assert_eq!(c.series[0].points.len(), 3);
    assert_eq!(c.series[0].marker, Some(Marker::Circle));
}

#[test]
fn horizontal_fractional_stack() {
    let mut f = frame(&["$0", "$15", "$30"], &["East", "West"]);
    for y in [125., 275.] {
        f.paths
            .push(Path::filled(Rect::new(50., y - 15., 153.72, y + 15.), RED));
        f.paths.push(Path::filled(
            Rect::new(153.72, y - 15., 212.36, y + 15.),
            BLUE,
        ));
    }
    let c = chart(&f);
    assert!(c.horizontal);
    near(c.stacks[1].total.value, 16.236);
    near(value(&c.series[1].points[0].x), 5.864);
    near(
        c.series[1].points[0].x.number().unwrap().uncertainty(),
        0.01,
    );
    save(&c, "horizontal-stack")
}
#[test]
fn pdf_quantization_on_adjacent_segments() {
    let mut f = bars();
    f.paths
        .push(Path::filled(Rect::new(105., 150.03, 145., 270.), BLUE));
    let c = chart(&f);
    near(c.stacks[0].total.value, 22.);
    save(&c, "adjacent")
}
#[test]
fn two_clear_panels_refuse_single_chart_api() {
    let mut f = numeric();
    line(&mut f);
    let mut g = numeric();
    line(&mut g);
    for path in &mut g.paths {
        for command in &mut path.commands {
            match command {
                MoveTo(p) | LineTo(p) => p.x += 500.,
                Command::Rect(r) => {
                    r.left += 500.;
                    r.right += 500.
                }
                _ => unreachable!(),
            }
        }
    }
    for span in &mut g.text {
        span.bounds.left += 500.;
        span.bounds.right += 500.
    }
    f.paths.extend(g.paths);
    f.text.extend(g.text);
    assert_eq!(panels(&f).unwrap().len(), 2);
    assert_eq!(unplot(&f), UnplotOutcome::Refused(AmbiguousAxes))
}

#[path = "charts/review.rs"]
mod review;
