mod support;
use support::Metrics;
use weavon_drawingml::{ChartBoxRole::*, *};

fn shape(xml: &str) -> Result<EvaluatedDrawing, DrawingError> {
    evaluate_shape_xml(
        xml,
        (1_000_000, 500_000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
}
fn chart(plot: &str, options: &str) -> EvaluatedDrawing {
    let xml =
        format!("<chartSpace><chart><plotArea>{plot}</plotArea>{options}</chart></chartSpace>");
    chart_space(&xml)
}
fn chart_space(xml: &str) -> EvaluatedDrawing {
    evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap()
}
fn diagram(
    data: &str,
    layout: &str,
    cache: Option<&str>,
) -> Result<EvaluatedDrawing, DrawingError> {
    evaluate_smartart(
        "data",
        data,
        layout,
        cache,
        (5_400_000, 3_600_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
}
#[test]
fn fourth_power_returns_to_emu_after_two_roots() {
    for width in [914400, 6858000, 10000000, Emu::MAX.get()] {
        let mut g = guides::Guides::new((width, 1)).unwrap();
        let mut f = default_fuel();
        g.define("square", "*/ w w 1", &mut f).unwrap();
        g.define("fourth", "*/ square square 1", &mut f).unwrap();
        g.define("again", "sqrt fourth", &mut f).unwrap();
        assert_eq!(g.formula("sqrt again", &mut f).unwrap().rounded(), width);
    }
}

#[test]
fn malformed_attributes_are_errors() {
    for xml in [
        "<sp><spPr><xfrm rot='90deg'/></spPr></sp>",
        "<sp><spPr><ln w='wide'/></spPr></sp>",
        "<pic><srcRect b='nan%'/></pic>",
        "<pic><srcRect b='15pt'/></pic>",
        "<custGeom><pathLst><path w='-1'><close/></path></pathLst></custGeom>",
        "<custGeom><pathLst><path h='-1'><close/></path></pathLst></custGeom>",
    ] {
        assert!(
            matches!(shape(xml), Err(DrawingError::InvalidGeometry(_))),
            "{xml}"
        );
    }
}

#[test]
fn inherited_namespaces_choices_and_split_paragraphs() {
    let xml = "<mc:AlternateContent xmlns:wps='http://schemas.microsoft.com/office/word/2010/wordprocessingShape'><mc:Choice Requires='future'><sp/></mc:Choice><mc:Choice Requires='wps'><wps:wsp><wps:txbx><w:txbxContent><w:p><w:r><w:t>One<![CDATA[&]]><!--x-->Two</w:t></w:r><w:r><w:t>!</w:t></w:r></w:p><w:p><w:r><w:t>Three</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr lIns='10000' rIns='30000' tIns='20000' bIns='40000'/></wps:wsp></mc:Choice><mc:Fallback><sp/></mc:Fallback></mc:AlternateContent>";
    let d = shape(xml).unwrap();
    assert_eq!(d.paths.len(), 1);
    assert_eq!(d.labels[0].text, "One&Two!\nThree");
    assert_eq!(d.text_rect_emu, Some([10000, 20000, 960000, 440000]));
    assert_eq!(d.labels[0].rect_emu, d.text_rect_emu.unwrap());
    let duplicate = "<grpSp xmlns:a='urn:u' xmlns:b='urn:u'><sp a:p='1' b:p='2'/></grpSp>";
    assert!(matches!(shape(duplicate), Err(DrawingError::Xml(_))));
    assert!(shape(&duplicate.replace("<sp ", "<sp xmlns:b='urn:v' ")).is_ok());
}

#[test]
fn anisotropic_group_keeps_child_sides_perpendicular() {
    for rotation in [1800000, 3600000] {
        let xml = format!(
            "<grpSp><grpSpPr><xfrm rot='900000'><ext cx='2000000' cy='1000000'/><chExt cx='1000000' cy='1000000'/></xfrm></grpSpPr><sp><spPr><xfrm rot='{rotation}'><off x='300000' y='300000'/><ext cx='400000' cy='400000'/></xfrm></spPr><txBody><p><t>A</t></p></txBody></sp></grpSp>"
        );
        let d = shape(&xml).unwrap();
        let [
            PathOp::MoveTo(x, y),
            PathOp::LineTo(a, b),
            PathOp::LineTo(c, e),
            ..,
        ] = *d.paths[0].ops
        else {
            panic!()
        };
        assert!(((a - x) * (c - a) + (b - y) * (e - b)).abs() < 2_000_000);
        let width = if rotation == 1800000 {
            800000.
        } else {
            400000.
        };
        assert!((((a - x) as f64).hypot((b - y) as f64) - width).abs() < 2.);
        assert_eq!(d.labels[0].rotation_60k, rotation + 900000);
        assert!((x + c - 2_000_000).abs() <= 1 && (y + e - 1_000_000).abs() <= 1);
    }
}

#[test]
fn paint_fallback_and_saved_system_color() {
    for (paint, rgb) in [
        (
            "<gradFill><gsLst><gs pos='0'><sysClr val='window'/></gs></gsLst></gradFill>",
            [255; 3],
        ),
        (
            "<pattFill><bgClr><sysClr val='window'/></bgClr><fgClr><sysClr val='highlight' lastClr='123456'/></fgClr></pattFill>",
            [18, 52, 86],
        ),
        ("<solidFill><sysClr val='windowText'/></solidFill>", [0; 3]),
    ] {
        let d = shape(&format!("<sp><spPr>{paint}</spPr></sp>")).unwrap();
        assert_eq!(d.paths[0].fill, Some(Color::opaque(rgb)));
    }
}

#[test]
fn counters_charge_one_entity_decode() {
    let xml = format!(
        "<sp><txBody><p><t>{}</t></p></txBody></sp>",
        "&amp;".repeat(20_000)
    );
    let mut f = Fuel::new(60000, 1500000, 64);
    let d = evaluate_shape_xml(&xml, (1000, 1000), &ThemePalette::default(), &mut f).unwrap();
    assert_eq!(d.labels[0].text, "&".repeat(20000));
}

#[test]
fn calendar_ticks_keep_the_day_across_short_months() {
    let data = "<lineChart><ser><cat><pt><v>43861</v></pt><pt><v>43921</v></pt></cat><val><pt><v>1</v></pt><pt><v>2</v></pt></val></ser></lineChart>";
    let axis = "<dateAx><axId val='x'/><baseTimeUnit val='months'/><majorUnit val='1'/><majorTickMark val='out'/></dateAx><valAx><axId val='y'/><delete/></valAx>";
    let d = chart(&format!("{data}{axis}"), "");
    let labels: Vec<_> = d.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(labels, ["43861", "43890", "43921"]);
    for (epoch, expected) in [
        ("", ["31", "60", "91"]),
        ("<date1904/>", ["30", "59", "90"]),
        ("<date1904/>", ["396", "424", "455"]),
    ] {
        let series = data
            .replace("43861", expected[0])
            .replace("43921", expected[2]);
        let d = chart_space(&format!(
            "<chartSpace>{epoch}<chart><plotArea>{series}{axis}</plotArea></chart></chartSpace>"
        ));
        assert_eq!(
            d.labels.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            expected
        );
    }
    let minor = axis.replace(
        "<majorUnit val='1'/>",
        "<majorUnit val='1'/><majorTimeUnit val='years'/><minorUnit val='1'/><minorTimeUnit val='months'/><minorTickMark val='out'/>",
    );
    let d = chart(&format!("{data}{minor}"), "");
    assert_eq!(
        d.paths
            .iter()
            .filter(|p| matches!(&*p.ops,[PathOp::MoveTo(_,y),PathOp::LineTo(_,b)] if b-y==12700))
            .count(),
        2
    );
}

#[test]
fn blanks_break_line_and_area_or_plot_zero() {
    for kind in ["lineChart", "areaChart"] {
        let area = format!(
            "<{kind}><ser><marker><symbol val='none'/></marker><val><pt idx='0'><v>1</v></pt><pt idx='2'><v>2</v></pt></val></ser></{kind}><catAx><axId val='x'/><delete/></catAx><valAx><axId val='y'/><delete/></valAx>"
        );
        for (mode, moves, marks) in [("gap", 2, 2), ("zero", 1, 3), ("span", 1, 2)] {
            let d = chart(&area, &format!("<dispBlanksAs val='{mode}'/>"));
            assert_eq!(
                d.paths[0]
                    .ops
                    .iter()
                    .filter(|op| matches!(op, PathOp::MoveTo(..)))
                    .count(),
                moves
            );
            assert_eq!(
                d.chart_boxes.iter().filter(|b| b.role == DataMark).count(),
                marks
            );
            if kind == "areaChart" {
                assert_eq!(
                    d.paths[0]
                        .ops
                        .iter()
                        .filter(|op| matches!(op, PathOp::Close))
                        .count(),
                    moves
                );
            }
        }
    }
}

#[test]
fn chart_fallbacks_and_strict_percentages() {
    for kind in ["bar", "line", "area", "pie", "doughnut"] {
        let data = format!(
            "<{kind}Chart><gapWidth val='45'/><overlap val='25'/><holeSize val='30'/>{}</{kind}Chart>",
            "<ser><val><pt><v>5</v></pt><pt><v>9</v></pt></val></ser>".repeat(2)
        );
        let d = chart(&data, "");
        assert_eq!(
            d,
            chart(
                &data
                    .replace("45'", "45%'")
                    .replace("25'", "25%'")
                    .replace("30'", "30%'"),
                ""
            )
        );
        if kind != "doughnut" {
            assert_eq!(d, chart(&data.replace("Chart>", "3DChart>"), ""));
        }
    }
}
#[test]
fn outer_category_levels_and_all_four_label_edges() {
    let group = "<barChart><ser><cat><multiLvlStrRef><multiLvlStrCache><ptCount val='2'/><lvl><pt idx='0'><v>One</v></pt><pt idx='1'><v>Two</v></pt></lvl><lvl><pt idx='0'><v>Outer</v></pt></lvl></multiLvlStrCache></multiLvlStrRef></cat><val><pt><v>1</v></pt><pt><v>2</v></pt></val></ser></barChart>";
    for side in ["high", "low"] {
        let d = chart(
            &format!(
                "{group}<catAx><axId val='x'/><tickLblPos val='{side}'/></catAx><valAx><axId val='y'/><tickLblPos val='{side}'/></valAx>"
            ),
            "",
        );
        assert!(d.labels.iter().any(|l| l.text == "Outer"));
        let [x, y, w, h] = d
            .chart_boxes
            .iter()
            .find(|b| b.role == PlotArea)
            .unwrap()
            .rect_emu;
        for label in d.chart_boxes.iter().filter(|b| b.role == AxisLabel) {
            let [l, t, a, b] = label.rect_emu;
            assert!(l >= 0 && t >= 0 && l + a <= 10_000_000 && t + b <= 5_000_000);
            let horizontal = label.id.starts_with("x:");
            assert!(match (side, horizontal) {
                ("high", true) => t + b <= y,
                ("low", true) => t >= y + h,
                ("high", false) => l >= x + w,
                _ => l + a <= x,
            });
        }
    }
}

#[test]
fn cache_binds_text_to_nodes_and_checks_empty_labels() {
    let data = "<dataModel><ptLst><pt modelId='a'><t>A</t></pt><pt modelId='b'><t>B</t></pt></ptLst></dataModel>";
    let cache = "<drawing><spTree><sp modelId='b'><txBody><t>B</t></txBody></sp><sp modelId='a'><txBody><t>A</t></txBody></sp></spTree></drawing>";
    let read = |d: &str, c: &str| {
        diagram(d, "<layoutDef><alg type='lin'/></layoutDef>", Some(c))
            .unwrap()
            .used_smartart_cache
    };
    assert!(read(data, cache));
    let extra = "<cxnSp><txBody><p><t>Deleted</t></p></txBody></cxnSp></spTree>";
    assert!(!read(data, &cache.replace("</spTree>", extra)));
    assert!(!read(&data.replace("<t>B</t>", "<t/>"), cache));
    assert!(!read(
        data,
        &cache
            .replace(">A<", ">X<")
            .replace(">B<", ">A<")
            .replace(">X<", ">B<")
    ));
    assert!(!read(
        data,
        &cache
            .replace(" modelId='b'", "")
            .replace(" modelId='a'", "")
    ));
}

#[test]
fn hierarchy_bands_reverse_and_constraints_follow_point_type() {
    let data = "<dataModel><ptLst><pt modelId='a'/><pt modelId='b'/><pt modelId='c'/><pt modelId='d' type='asst'/><pt modelId='e'/></ptLst><cxnLst><cxn srcId='a' destId='b'/><cxn srcId='a' destId='c'/><cxn srcId='b' destId='d'/><cxn srcId='b' destId='e'/></cxnLst></dataModel>";
    for (kind, dir, axis) in [("hierRoot", "fromB", 1), ("hierChild", "fromR", 0)] {
        let layout = format!(
            "<layoutDef><alg type='{kind}'><param type='linDir' val='{dir}'/></alg><forEach ptType='asst'><shape type='ellipse'/><constr type='w' val='2.5'/><constr type='h' val='1'/></forEach><forEach ptType='sibTrans'><shape type='missing'/></forEach></layoutDef>"
        );
        let d = diagram(data, &layout, None).unwrap();
        let mid = |i: usize, k: usize| d.labels[i].rect_emu[k] + d.labels[i].rect_emu[k + 2] / 2;
        assert!(mid(0, axis) > mid(1, axis) && mid(1, axis) > mid(3, axis));
        let k = 1 - axis;
        assert!((2 * mid(1, k) - mid(3, k) - mid(4, k)).abs() <= 2);
        assert!(mid(4, k) < mid(2, k));
        assert_eq!(&d.labels[3].rect_emu[2..], &[90000, 36000]);
        assert!(
            d.paths[7]
                .ops
                .iter()
                .any(|op| matches!(op, PathOp::CubicTo(..)))
        );
        assert!(
            !d.paths[8]
                .ops
                .iter()
                .any(|op| matches!(op, PathOp::CubicTo(..)))
        );
    }
}
#[test]
fn diagram_limits_and_minimum_font() {
    let data =
        "<dataModel><ptLst><pt modelId='a'><t>Text</t></pt><pt modelId='b'/></ptLst></dataModel>";
    let layout = "<layoutDef><alg type='lin'/><constr type='w' val='0'/></layoutDef>";
    assert_eq!(
        diagram(data, layout, None).unwrap().labels[0].size_hundredths_pt,
        1
    );
    let many = data.replace(
        "</dataModel>",
        &format!(
            "<cxnLst>{}</cxnLst></dataModel>",
            "<cxn srcId='a' destId='b'/>".repeat(4097)
        ),
    );
    assert!(matches!(
        diagram(&many, layout, None),
        Err(DrawingError::InvalidGeometry("diagram link limit"))
    ));
}

#[test]
fn a_secondary_date_axis_inherits_the_omitted_category_cache() {
    let dates = "<cat><pt><v>43861</v></pt><pt><v>43890</v></pt><pt><v>43921</v></pt></cat>";
    let group = |id: &str, cat: &str| {
        format!(
            "<lineChart><ser>{cat}<val><pt><v>1</v></pt><pt><v>2</v></pt><pt><v>3</v></pt></val></ser><axId val='{id}'/><axId val='y'/></lineChart>"
        )
    };
    let axes = "<dateAx><axId val='a'/><baseTimeUnit val='months'/></dateAx><dateAx><axId val='b'/><baseTimeUnit val='months'/></dateAx><valAx><axId val='y'/></valAx>";
    let plot = |cat: &str| {
        chart(
            &format!("{}{}{axes}", group("b", cat), group("a", dates)),
            "",
        )
    };
    assert_eq!(plot("").chart_boxes, plot(dates).chart_boxes);
}

#[test]
fn long_arcs_land_on_the_residual_angle_in_both_directions() {
    for sign in [-1, 1] {
        let sweep = sign * (99 * 21_600_000 + 5_400_000);
        let xml = format!(
            "<custGeom><pathLst><path><moveTo><pt x='20000000000000' y='0'/></moveTo><arcTo wR='20000000000000' hR='1' stAng='0' swAng='{sweep}'/></path></pathLst></custGeom>"
        );
        let d = shape(&xml).unwrap();
        assert!(
            matches!(d.paths[0].ops.last(), Some(PathOp::CubicTo(_, _, _, _, 0, y)) if *y == i64::from(sign))
        );
    }
}

#[test]
fn statistical_error_bars_share_the_series_budget() {
    let values = "<pt><v>1</v></pt><pt><v>3</v></pt>".repeat(2048);
    for kind in ["stdDev", "stdErr"] {
        let xml = format!(
            "<lineChart><ser><val>{values}</val><errBars><errValType val='{kind}'/></errBars></ser></lineChart>"
        );
        let scene = chart(&xml, "");
        assert_eq!(
            scene
                .chart_boxes
                .iter()
                .filter(|b| b.role == ErrorBar)
                .count(),
            4096
        );
    }
}

#[test]
fn adjacent_doughnut_sectors_share_the_same_boundary_points() {
    let series = "<ser><val><pt><v>2</v></pt><pt><v>8</v></pt><pt><v>5</v></pt></val></ser>";
    let xml = format!(
        "<chartSpace><chart><legend><legendPos val='b'/></legend><plotArea><doughnutChart><holeSize val='35'/>{series}{series}</doughnutChart></plotArea></chart></chartSpace>"
    );
    let d = evaluate_chart_xml(
        &xml,
        (6_858_000, 4_572_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    assert_eq!(d.paths.len(), 6);
    for ring in d.paths.as_chunks::<3>().0 {
        for i in 0..3 {
            let ops = &ring[i].ops;
            let next = &ring[(i + 1) % 3].ops;
            let r = ops
                .iter()
                .position(|op| matches!(op, PathOp::LineTo(..)))
                .unwrap();
            let PathOp::CubicTo(_, _, _, _, x, y) = ops[r - 1] else {
                unreachable!()
            };
            assert_eq!(next[0], PathOp::MoveTo(x, y));
            let PathOp::CubicTo(_, _, _, _, u, v) = next[next.len() - 2] else {
                unreachable!()
            };
            assert_eq!(ops[r], PathOp::LineTo(u, v));
        }
    }
}
