use std::collections::BTreeSet;
use weavon_drawingml::*;

#[test]
fn complete_table_at_adjustment_limits_and_collapsed_frames() {
    let names: BTreeSet<_> = presets::names().collect();
    assert_eq!(names.len(), 187);
    assert_eq!(presets::names().len(), 187);
    let mut digests = BTreeSet::new();
    for name in names {
        for size in [
            (914400, 457200),
            (6858000, 4572000),
            (10000000, 10000000),
            (0, 457200),
            (914400, 0),
            (0, 0),
        ] {
            let adjustments = presets::adjustments(name, size, &mut default_fuel()).unwrap();
            for mode in 0..3 {
                let mut xml = format!("<a:prstGeom prst='{name}'><a:avLst>");
                for a in adjustments.iter() {
                    let val = [a.min, a.default, a.max][mode];
                    xml += &format!("<a:gd name='{}' fmla='val {val}'/>", a.name);
                }
                xml += "</a:avLst></a:prstGeom>";
                let mut f = default_fuel();
                let d = evaluate_shape_xml(&xml, size, &ThemePalette::default(), &mut f)
                    .unwrap_or_else(|e| panic!("{name} {size:?} {mode}: {e:?}"));
                assert!(!d.paths.is_empty());
                assert!(!d.wrap_polygon_21600.is_empty(), "{name} {size:?} {mode}");
                assert!(d.paths.iter().all(|p| !p.ops.is_empty()));
                assert!(d.paths.iter().map(|p| p.ops.len()).sum::<usize>() <= MAX_PATH_COMMANDS);
                assert!(
                    d.wrap_polygon_21600
                        .iter()
                        .all(|&(x, y)| (0..=21600).contains(&x) && (0..=21600).contains(&y))
                );
                assert_eq!(f.depth(), 0);
                if mode == 1 && size == (914400, 457200) {
                    let default = evaluate_shape_xml(
                        &format!("<prstGeom prst='{name}'/>"),
                        size,
                        &ThemePalette::default(),
                        &mut default_fuel(),
                    )
                    .unwrap();
                    assert_eq!(d, default);
                    digests.insert(d.geometry_digest);
                }
            }
        }
    }
    assert!(digests.len() >= 170, "{} distinct drawings", digests.len());
}
#[test]
fn directional_arrows_and_ellipse_text() {
    let draw = |name| {
        evaluate_shape_xml(
            &format!("<prstGeom prst='{name}'/>"),
            (20000, 10000),
            &ThemePalette::default(),
            &mut default_fuel(),
        )
        .unwrap()
    };
    let up = draw("upArrow");
    assert!(up.paths[0].ops.contains(&PathOp::LineTo(10000, 0)));
    assert!(!up.paths[0].ops.contains(&PathOp::LineTo(10000, 10000)));
    assert!(
        draw("upDownArrow").paths[0]
            .ops
            .contains(&PathOp::LineTo(10000, 10000))
    );
    assert_eq!(
        draw("ellipse").text_rect_emu,
        Some([2929, 1464, 14142, 7072])
    );
    assert_eq!(draw("pie").text_rect_emu, draw("ellipse").text_rect_emu);
}
