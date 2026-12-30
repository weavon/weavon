mod support;
use support::Metrics;
use weavon_drawingml::*;
fn solve(data: &str, layout: &str, cache: Option<&str>) -> EvaluatedDrawing {
    evaluate_smartart(
        "data.xml",
        data,
        layout,
        cache,
        (5400000, 3600000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap()
}
fn graph(count: usize) -> String {
    let mut nodes = String::from("<dgm:dataModel><dgm:ptLst><pt type='doc' modelId='root'/>");
    let mut edges = String::from("<cxnLst>");
    for i in 0..count {
        nodes += &format!(
            "<pt modelId='{i}'><dgm:t><a:p><a:r><a:t>Node with long text {i}</a:t></a:r></a:p></dgm:t></pt>"
        );
        if i > 0 {
            edges += &format!(
                "<cxn srcId='{}' destId='{i}' srcOrd='{i}' type='parOf'/>",
                (i - 1) / 2
            )
        }
    }
    nodes + "</dgm:ptLst>" + &edges + "</cxnLst></dgm:dataModel>"
}
fn layout(kind: &str) -> String {
    format!(
        "<dgm:layoutDef><dgm:layoutNode><choose><if func='cnt' op='gt' val='2'><alg type='{kind}'/></if><else><alg type='lin'/></else></choose><forEach axis='ch'><layoutNode><shape type='roundRect'/><constrLst><constr type='sibSp' val='20000'/></constrLst><ruleLst><rule type='primFontSz' val='32' max='20'/></ruleLst></layoutNode></forEach></dgm:layoutNode></dgm:layoutDef>"
    )
}
#[test]
fn connected_and_disjoint_with_measured_text() {
    for kind in [
        "lin",
        "snake",
        "hierChild",
        "hierRoot",
        "cycle",
        "pyra",
        "conn",
        "composite",
    ] {
        for n in [1, 3, 7, 17, 32] {
            let d = solve(&graph(n), &layout(kind), None);
            assert!(!d.used_smartart_cache);
            assert_eq!(d.labels.len(), n);
            assert_eq!(d.paths.len(), 2 * n - 1);
            assert!(
                d.paths[n - 1]
                    .ops
                    .iter()
                    .any(|op| matches!(op, PathOp::CubicTo(..)))
            );
            for (i, a) in d.labels.iter().enumerate() {
                let [x, y, w, h] = a.rect_emu;
                assert!(x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= 5400000 && y + h <= 3600000);
                assert!((1..=2000).contains(&a.size_hundredths_pt));
                assert!(a.text.len() as i64 * 50 * a.size_hundredths_pt as i64 <= w);
                assert!(100 * a.size_hundredths_pt as i64 <= h);
                for b in &d.labels[..i] {
                    let [l, t, r, s] = b.rect_emu;
                    assert!(
                        x + w <= l || l + r <= x || y + h <= t || t + s <= y,
                        "{kind} {n} {a:?} {b:?}"
                    );
                }
            }
            if n == 7 {
                let r = |i: usize| d.labels[i].rect_emu;
                match kind {
                    "cycle" => assert!(r(0)[1] < r(1)[1]),
                    "pyra" => assert!(r(0)[2] < r(6)[2]),
                    "hierRoot" => assert!(r(0)[1] < r(1)[1] && r(1)[1] == r(2)[1]),
                    "hierChild" => assert!(r(0)[0] < r(1)[0] && r(1)[0] == r(2)[0]),
                    "snake" => assert!(r(3)[0] > r(4)[0]),
                    "composite" => assert!(r(3)[0] < r(4)[0]),
                    _ => assert!(r(0)[0] < r(1)[0] && r(0)[1] == r(1)[1]),
                }
            }
        }
    }
}
#[test]
fn cached_parts_preserve_shapes_and_reject_stale_text() {
    let saved = "<dsp:drawing><dsp:spTree><dsp:grpSpPr><a:xfrm><a:off x='20000' y='30000'/><a:ext cx='4000000' cy='2000000'/><a:chExt cx='2000000' cy='1000000'/></a:xfrm></dsp:grpSpPr><dsp:sp><dsp:spPr><a:xfrm><a:off x='100000' y='200000'/><a:ext cx='800000' cy='300000'/></a:xfrm><a:prstGeom prst='ellipse'/><a:solidFill><a:srgbClr val='112233'/></a:solidFill></dsp:spPr><dsp:txBody><a:p><a:r><a:rPr sz='1550'/><a:t>Node with long text 0</a:t></a:r></a:p></dsp:txBody></dsp:sp></dsp:spTree></dsp:drawing>";
    for prefix in ["dgm", "dsp"] {
        let d = solve(&graph(1), "", Some(&saved.replace("dsp", prefix)));
        assert!(d.used_smartart_cache);
        assert_eq!(d.labels[0].size_hundredths_pt, 1550);
        assert_eq!(d.paths[0].fill, Some(Color::opaque([17, 34, 51])));
        assert_eq!(d.paths[0].ops[0], PathOp::MoveTo(220000, 730000));
        for (actual, expected) in d
            .bounds_emu
            .into_iter()
            .zip([220000, 430000, 1600000, 600000])
        {
            assert!(actual.abs_diff(expected) <= 1270)
        }
    }
    let d = solve(
        &graph(1).replace("long", "edited"),
        &layout("lin"),
        Some(saved),
    );
    assert!(!d.used_smartart_cache);
    assert!(d.labels[0].text.contains("edited"));
    let d = solve(
        &graph(1),
        &layout("lin"),
        Some(&saved.replacen("<dsp:drawing>", "<dsp:drawing stale='1'>", 1)),
    );
    assert!(!d.used_smartart_cache);
}
#[test]
fn layout_direction_and_selected_constraints() {
    let layout = "<layoutDef><layoutNode><alg type='lin'><param type='linDir' val='fromB'/></alg><forEach st='2' cnt='1'><constrLst><constr type='w' refType='w' fact='0.25'/></constrLst></forEach></layoutNode></layoutDef>";
    let d = solve(&graph(3), layout, None);
    assert!(d.labels[0].rect_emu[1] > d.labels[1].rect_emu[1]);
    assert_eq!(d.labels[1].rect_emu[2], 1350000);
    assert!(d.labels[2].rect_emu[2] > 1350000);
}

#[test]
fn duplicate_labels_do_not_mask_an_edit() {
    let cache = "<drawing><spTree><sp><txBody><t>Same</t></txBody></sp><sp><txBody><t>Changed</t></txBody></sp></spTree></drawing>";
    let data = "<dataModel><ptLst><pt modelId='a'><t>Same</t></pt><pt modelId='b'><t>Same</t></pt></ptLst></dataModel>";
    let scene = solve(data, &layout("lin"), Some(cache));
    assert!(!scene.used_smartart_cache);
    assert_eq!(scene.labels[1].text, "Same");
}
#[test]
fn connectors_route_around_intervening_nodes() {
    let d = solve(&graph(3), &layout("conn"), None);
    assert!(d.paths[1].ops.len() >= 4);
}
