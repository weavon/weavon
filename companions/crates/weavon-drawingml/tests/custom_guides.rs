use weavon_drawingml::*;
fn draw(s: &str) -> Result<EvaluatedDrawing, DrawingError> {
    evaluate_shape_xml(
        s,
        (20000, 10000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
}
#[test]
fn all_formulas_and_builtins() {
    let g = guides::Guides::new((320, 160)).unwrap();
    for k in [
        "wd7", "hd17", "ssd11", "wd32", "wd12", "hd10", "ssd3", "hd12",
    ] {
        assert_eq!(
            g.value(k, &mut default_fuel()),
            Err(DrawingError::UndefinedGuide(k.into()))
        );
    }
    assert_eq!(
        g.formula("tan 10000000000000 32400000", &mut default_fuel())
            .unwrap()
            .raw(),
        0
    );
    for (s, v) in [
        ("val hc", 160),
        ("*/ w 2 5", 128),
        ("+- b t l", 160),
        ("+/ ss ls 2", 240),
        ("?: -1 42 9", 9),
        ("abs -7", 7),
        ("max 1 2", 2),
        ("min 1 2", 1),
        ("pin 1 4 3", 3),
        ("mod 3 4 12", 13),
        ("sqrt 81", 9),
        ("at2 0 1", 5400000),
        ("cat2 5 3 4", 3),
        ("sat2 5 3 4", 4),
        ("sin 40 cd4", 40),
        ("cos 40 cd2", -40),
        ("tan 20 cd8", 20),
        ("val wd10", 32),
        ("val hd8", 20),
        ("val ssd32", 5),
        ("val 3cd4", 16200000),
        ("val 7cd8", 18900000),
        ("*/ w 1 0", 0),
    ] {
        assert_eq!(
            g.formula(s, &mut default_fuel()).unwrap().rounded(),
            v,
            "{s}"
        );
    }
    assert_eq!(
        g.formula("*/ 1 1 2", &mut default_fuel()).unwrap().raw(),
        32768
    );
}
#[test]
fn custom_arc_and_beziers() {
    let d=draw("<a:custGeom><gdLst><gd name='x' fmla='*/ w 1 2'/></gdLst><rect l='0' t='0' r='x' b='h'/><pathLst><path><moveTo><pt x='w' y='vc'/></moveTo><arcTo wR='hc' hR='vc' stAng='0' swAng='3cd4'/><quadBezTo><pt x='1' y='2'/><pt x='3' y='4'/></quadBezTo><cubicBezTo><pt x='1' y='2'/><pt x='3' y='4'/><pt x='5' y='6'/></cubicBezTo><close/></path></pathLst></a:custGeom>").unwrap();
    assert_eq!(d.text_rect_emu, Some([0, 0, 10000, 10000]));
    assert!(matches!(
        &*d.paths[0].ops,
        [
            PathOp::MoveTo(20000, 5000),
            PathOp::CubicTo(_, _, _, _, 10000, 10000),
            PathOp::CubicTo(_, _, _, _, 0, 5000),
            PathOp::CubicTo(_, _, _, _, 10000, 0),
            PathOp::QuadTo(1, 2, 3, 4),
            PathOp::CubicTo(1, 2, 3, 4, 5, 6),
            PathOp::Close
        ]
    ));
}
#[test]
fn group_depth_and_affine_placement() {
    let xml = |n| {
        format!(
            "{}<prstGeom prst='rect'/>{}",
            "<p:grpSp>".repeat(n),
            "</p:grpSp>".repeat(n)
        )
    };
    assert!(draw(&xml(32)).is_ok());
    assert_eq!(draw(&xml(33)), Err(DrawingError::NestingLimit));
    let d=draw("<grpSp><grpSpPr><xfrm flipH='1'><off x='10' y='20'/><ext cx='400' cy='200'/><chOff x='5' y='10'/><chExt cx='200' cy='100'/></xfrm></grpSpPr><sp><spPr><xfrm rot='5400000'><off x='5' y='10'/><ext cx='40' cy='20'/></xfrm><prstGeom prst='rect'/></spPr></sp></grpSp>").unwrap();
    assert_eq!(d.bounds_emu, [350, 0, 40, 80]);
    assert_eq!(d.paths[0].ops[0], PathOp::MoveTo(350, 0));
}
#[test]
fn crop_and_wrap() {
    let pic =
        draw("<pic><blipFill><srcRect l='5000' t='10000' r='30000' b='20000'/></blipFill></pic>")
            .unwrap();
    assert_eq!(pic.paths[0].crop_uv, Some([5000, 10000, 70000, 80000]));
    assert_eq!(
        &*pic.wrap_polygon_21600,
        &[(0, 0), (21600, 0), (21600, 21600), (0, 21600), (0, 0)]
    );
    let curve = draw("<prstGeom prst='ellipse'/>").unwrap();
    assert!(curve.wrap_polygon_21600.len() > 24);
    assert_eq!(
        curve.wrap_polygon_21600.first(),
        curve.wrap_polygon_21600.last()
    );
}
#[test]
fn theme_and_effects() {
    let theme=ThemePalette::from_xml("<theme><clrScheme><accent2><srgbClr val='0044FF'/></accent2></clrScheme><clrMap tx1='accent2'/></theme>",&mut default_fuel()).unwrap();
    let resolve = |s| theme.resolve_xml(s, &mut default_fuel()).unwrap();
    assert_eq!(
        resolve("<schemeClr val='tx1'><alpha val='45000'/></schemeClr>"),
        Color {
            rgb: [0, 68, 255],
            alpha: 45000
        }
    );
    assert_eq!(
        resolve("<prstClr val='black'><tint val='50000'/></prstClr>").rgb,
        [188; 3]
    );
    assert_eq!(
        resolve("<srgbClr val='FFFFFF'><shade val='50000'/></srgbClr>").rgb,
        [188; 3]
    );
    assert_eq!(
        resolve("<scrgbClr r='50000' g='50000' b='50000'/>").rgb,
        [188; 3]
    );
    assert_eq!(resolve("<hslClr hue='7200000' sat='100000' lum='50000'><hueMod val='200000'/><lumMod val='50000'/><lumOff val='25000'/><satMod val='50000'/></hslClr>").rgb,[64,64,191]);
    let d=draw("<spPr><prstGeom prst='rect'/><effectLst><outerShdw blurRad='30' dist='90' dir='0'><prstClr val='red'/></outerShdw><innerShdw blurRad='900'/><glow rad='50'/><softEdge rad='40'/></effectLst></spPr>").unwrap();
    assert_eq!(d.bounds_emu, [-50, -50, 20170, 10100]);
    assert_eq!(d.effects.len(), 4);
    assert_eq!(d.effects[0].color, Some(Color::opaque([255, 0, 0])));
}
#[test]
fn effect_expansion_reaches_the_wrap_grid_edges() {
    let d = draw("<spPr><prstGeom prst='rect'/><effectLst><glow rad='500'/></effectLst></spPr>")
        .unwrap();
    assert_eq!(d.bounds_emu, [-500, -500, 21000, 11000]);
    for p in [(0, 0), (21600, 0), (21600, 21600), (0, 21600)] {
        assert!(d.wrap_polygon_21600.contains(&p))
    }
}
#[test]
fn inner_contour_preserves_the_outer_notch() {
    let d=draw("<custGeom><pathLst><path><moveTo><pt x='0' y='0'/></moveTo><lnTo><pt x='w' y='0'/></lnTo><lnTo><pt x='hc' y='vc'/></lnTo><lnTo><pt x='w' y='h'/></lnTo><lnTo><pt x='0' y='h'/></lnTo><close/><moveTo><pt x='10' y='10'/></moveTo><lnTo><pt x='10' y='20'/></lnTo><lnTo><pt x='20' y='10'/></lnTo><close/></path></pathLst></custGeom>").unwrap();
    assert_eq!(
        &*d.wrap_polygon_21600,
        &[
            (0, 0),
            (21600, 0),
            (10800, 10800),
            (21600, 21600),
            (0, 21600),
            (0, 0)
        ]
    );
}

#[test]
fn odd_diameters_and_out_of_frame_geometry() {
    let d = evaluate_shape_xml(
        "<prstGeom prst='ellipse'/>",
        (13, 7),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    assert!(matches!(
        d.paths[0].ops[2],
        PathOp::CubicTo(_, _, _, _, 13, 4)
    ));
    let callout=draw("<custGeom><pathLst><path><moveTo><pt x='-500' y='0'/></moveTo><lnTo><pt x='w' y='0'/></lnTo><lnTo><pt x='w' y='h'/></lnTo><close/></path></pathLst></custGeom>").unwrap();
    assert_eq!(callout.bounds_emu, [-500, 0, 20500, 10000]);
}
