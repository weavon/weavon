use super::*;

fn refuse(f: &Figure, reason: RefusalReason, name: &str) {
    let result = panels(f).map(|v| v[0].kind);
    assert_eq!(result, Err(reason));
    if let Some(dir) = env::var_os("UNPLOT_GRAPHS") {
        fs::write(
            PathBuf::from(dir).join(format!("refusal-{name}.json")),
            result.unwrap_err().to_resolution_json(),
        )
        .unwrap();
    }
}

#[test]
fn independent_right_and_top_ticks() {
    for x in [false, true] {
        let mut f = numeric();
        line(&mut f);
        for (loc, label) in [(80., "10%"), (160., "30%"), (240., "50%"), (320., "70%")] {
            if x {
                add(&mut f, loc, 350., loc, 355.);
                text(&mut f, label, loc, 365.);
            } else {
                add(&mut f, 350., loc, 355., loc);
                text(&mut f, label, 370., loc);
            }
        }
        f.paths.push(stroke(p(90., 90.), p(300., 240.), BLUE));
        refuse(&f, AmbiguousAxes, if x { "twiny" } else { "twinx" });
    }
}

#[test]
fn linear_scientific_ticks() {
    let mut f = frame(&["0", "15", "30"], &["1×10^3", "2×10^3", "3×10^3"]);
    line(&mut f);
    let c = chart(&f);
    assert_eq!(c.y_axis.scale, Scale::Linear);
    near(value(&c.series[0].points[1].y), 2000.);
    save(&c, "scientific");
}

#[test]
fn ambiguous_positive_scientific_pair() {
    for (a, b) in [("1e0", "1e2"), ("10^0", "10^2"), ("1×10^3", "2×10^3")] {
        let mut f = frame(&["0", "15", "30"], &[a, b]);
        line(&mut f);
        refuse(&f, UncalibratedAxis, "two-ticks");
    }
}

#[test]
fn stack_shares_one_rounded_edge() {
    let mut f = frame(&["A", "B"], &["0", "15", "30"]);
    for (x, mid, top) in [(105., 50.555, 170.505), (255., 150., 250.)] {
        f.paths
            .push(Path::filled(Rect::new(x, 50., x + 40., mid), RED));
        f.paths
            .push(Path::filled(Rect::new(x, mid, x + 40., top), BLUE));
    }
    let c = chart(&f);
    assert_eq!(c.kind, ChartKind::StackedBar);
    save(&c, "edge");
    let [.., lower, upper] = f.paths.as_mut_slice() else {
        unreachable!()
    };
    std::mem::swap(&mut lower.fill, &mut upper.fill);
    let c = chart(&f);
    near(value(&c.series[0].points[1].y), 10.);
    save(&c, "reversed-stack");
}

fn flat(full: bool) {
    let mut f = numeric();
    f.paths.push(Path::stroked(
        vec![
            MoveTo(p(50., 100.)),
            LineTo(p(200., 200.)),
            LineTo(p(350., 300.)),
        ],
        BLUE,
    ));
    if full {
        f.paths.push(Path::stroked(
            vec![
                MoveTo(p(50., 200.)),
                LineTo(p(200., 200.)),
                LineTo(p(350., 200.)),
            ],
            RED,
        ));
        for (name, y, color) in [("Model", 180., BLUE), ("Baseline", 220., RED)] {
            f.paths.push(stroke(p(360., y), p(380., y), color));
            text(&mut f, name, 405., y);
        }
    } else {
        f.paths.push(stroke(p(100., 200.), p(300., 200.), RED));
    }
    let c = chart(&f);
    assert_eq!(c.series.len(), 2);
    assert!(c.series[0].points[1].x_error.is_none());
    assert_eq!(c.series[1].name.as_deref(), full.then_some("Baseline"));
    assert_eq!(c.series[1].points.len(), if full { 3 } else { 2 });
    save(&c, if full { "flat" } else { "partial" });
}
#[test]
fn flat_baseline() {
    flat(true)
}
#[test]
fn crossing_horizontal_series() {
    flat(false)
}

#[test]
fn annotated_scatter() {
    let mut f = numeric();
    for (x, y) in [(100., 150.), (200., 250.), (300., 200.)] {
        f.paths.push(symbol(x, y, Marker::Circle));
    }
    text(&mut f, "Outlier", 227.5, 250.);
    let c = chart(&f);
    assert_eq!(c.series[0].points.len(), 3);
    assert_eq!(c.series[0].name, None);
    save(&c, "annotated");
}

#[test]
fn heatmap_is_not_a_stack() {
    let mut f = frame(&["Cat1", "Cat2", "Cat3"], &["0", "1", "2", "3"]);
    for i in 0..3 {
        let x = 50. + 100. * f64::from(i);
        for j in 0..3 {
            let y = 50. + 100. * f64::from(j);
            f.paths.push(Path::filled(
                Rect::new(x, y, x + 100., y + 100.),
                Color::Rgb(f64::from(i) / 2., f64::from(j) / 2., 0.5),
            ));
        }
    }
    refuse(&f, NotChart, "heatmap");
}

#[test]
fn overlapping_bars_share_an_edge() {
    for left in [125., 105.] {
        let mut f = bars();
        f.paths
            .push(Path::filled(Rect::new(left, 50., left + 20., 230.), BLUE));
        refuse(&f, AmbiguousMarks, "overlap");
    }
}

#[test]
fn whisker_belongs_to_the_stack_total() {
    let mut f = stack();
    add(&mut f, 125., 250., 125., 290.);
    let c = chart(&f);
    assert_eq!(c.series[1].points[0].y_error, None);
    let json = c.to_number_graph_json(source()).unwrap();
    assert!(json.contains(r#""row_path":["Stack"],"col_path":["Total lower"]"#));
    assert!(json.contains(r#""row_path":["Stack"],"col_path":["Total upper"]"#));
    assert!(
        c.describe()
            .rows
            .iter()
            .any(|r| r.y == "22, plus or minus 2")
    );
    save(&c, "stack-error");
}

#[test]
fn unitless_total_does_not_establish_additivity() {
    let mut f = frame(&["Milk", "Juice", "Total"], &["0", "15", "30"]);
    for (x, y) in [(70., 110.), (200., 160.), (330., 220.)] {
        f.paths
            .push(Path::filled(Rect::new(x - 10., 50., x + 10., y), BLUE));
    }
    let c = chart(&f);
    let json = c.to_number_graph_json(source()).unwrap();
    assert_eq!(json.matches(r#""column_additivity":"unknown""#).count(), 3);
    assert!(json.contains(r#""status":"refused""#));
    assert!(json.contains(r#""refusal_reason":"non_additive_column""#));
    save(&c, "unitless");
}

#[test]
fn square_box_plot_with_median() {
    let mut f = numeric();
    for x in [125., 275.] {
        f.paths.push(Path::stroked(
            vec![Command::Rect(Rect::new(x - 7., 193., x + 7., 207.))],
            K,
        ));
        add(&mut f, x, 170., x, 230.);
        add(&mut f, x - 7., 200., x + 7., 200.);
        for y in [170., 230.] {
            add(&mut f, x - 4., y, x + 4., y);
        }
    }
    refuse(&f, NotChart, "boxplot");
}

#[test]
fn rounded_negative_zero() {
    let mut f = frame(&["A", "B"], &["-10000", "0", "10000"]);
    f.paths
        .push(Path::filled(Rect::new(105., 199.995, 145., 200.), RED));
    let c = chart(&f);
    assert_eq!(c.describe().rows[0].y, "0");
    save(&c, "zero");
}

#[test]
fn date_components_must_be_unsigned() {
    let mut f = frame(
        &["+001-+1-+1", "+001-+1-+2", "+001-+1-+3"],
        &["0", "15", "30"],
    );
    line(&mut f);
    refuse(&f, UncalibratedAxis, "signed-date");
}

#[test]
fn consecutive_moves_replace_the_start() {
    let mut f = numeric();
    line(&mut f);
    let expected = chart(&f);
    f.paths
        .last_mut()
        .unwrap()
        .commands
        .insert(0, MoveTo(p(65., 65.)));
    let c = chart(&f);
    assert_eq!(expected, c);
    save(&c, "moves");
}

#[test]
fn zero_scientific_tick() {
    let mut f = frame(&["0", "15", "30"], &["0×10^3", "1×10^3", "2×10^3"]);
    line(&mut f);
    let c = chart(&f);
    assert_eq!(c.y_axis.scale, Scale::Linear);
    save(&c, "scientific-zero");
}

#[test]
fn short_colored_line_crosses_a_vertex() {
    let mut f = numeric();
    line(&mut f);
    f.paths.push(stroke(p(144., 200.), p(156., 200.), BLUE));
    let c = chart(&f);
    assert_eq!(c.series.len(), 2);
    assert!(c.series[0].points[1].x_error.is_none());
    save(&c, "short-flat");
}

#[test]
fn inset_tiles_are_not_bars() {
    let mut f = frame(&["A", "B"], &["0", "15", "30"]);
    for (left, color) in [(100., RED), (200., BLUE)] {
        f.paths
            .push(Path::filled(Rect::new(left, 50., left + 100., 150.), color));
        f.paths
            .push(Path::filled(Rect::new(left, 150., left + 100., 250.), K));
    }
    refuse(&f, NotChart, "inset");
}

#[test]
fn horizontal_stack_errors_and_internal_whiskers() {
    let mut f = frame(&["0", "15", "30"], &["A", "B"]);
    for y in [125., 275.] {
        f.paths
            .push(Path::filled(Rect::new(50., y - 20., 150., y + 20.), RED));
        f.paths
            .push(Path::filled(Rect::new(150., y - 20., 270., y + 20.), BLUE));
    }
    add(&mut f, 250., 125., 290., 125.);
    let c = chart(&f);
    let error = c.stacks[0].error.unwrap();
    near(error.low.value, 20.);
    near(error.high.value, 24.);
    assert_eq!(c.series[1].points[0].x_error, None);
    save(&c, "horizontal-stack-error");
    add(&mut f, 130., 275., 170., 275.);
    refuse(&f, AmbiguousMarks, "internal-whisker");
}

#[test]
fn whiskers_at_box_edges() {
    let mut f = numeric();
    for x in [120., 260.] {
        f.paths.push(Path::stroked(
            vec![Command::Rect(Rect::new(x - 7., 193., x + 7., 207.))],
            K,
        ));
        add(&mut f, x, 170., x, 193.);
        add(&mut f, x, 207., x, 230.);
        for y in [170., 230.] {
            add(&mut f, x - 4., y, x + 4., y);
        }
    }
    refuse(&f, NotChart, "box-edges");
}

#[test]
fn named_line_on_frame_edge() {
    let mut f = numeric();
    line(&mut f);
    f.paths.push(stroke(p(50., 50.), p(350., 50.), BLUE));
    f.paths.push(stroke(p(365., 160.), p(385., 160.), BLUE));
    text(&mut f, "Floor", 405., 160.);
    let c = chart(&f);
    assert_eq!(c.series.len(), 2);
    assert_eq!(c.series[1].name.as_deref(), Some("Floor"));
    near(value(&c.series[1].points[1].y), 0.);
    save(&c, "floor");
}

#[test]
fn empty_subpaths_draw_nothing() {
    let mut f = numeric();
    line(&mut f);
    let expected = chart(&f);
    f.paths.push(Path::stroked(
        vec![MoveTo(p(60., 70.)), MoveTo(p(60., 70.))],
        BLUE,
    ));
    assert_eq!(chart(&f), expected);
}

#[test]
fn large_hollow_boxes_with_caps_are_ambiguous() {
    let mut f = numeric();
    for x in [125., 275.] {
        f.paths.push(Path::stroked(
            vec![Command::Rect(Rect::new(x - 7., 193., x + 7., 207.))],
            K,
        ));
        add(&mut f, x, 170., x, 230.);
        for y in [170., 230.] {
            add(&mut f, x - 4., y, x + 4., y);
        }
    }
    refuse(&f, AmbiguousMarks, "hollow");
}
