use crate::{
    MAX_PDF_OPS_BYTES, PdfResources, Rgba8, SvgLimits, VectorError, emit_pdf_with_resources,
    parse_svg, render,
};

fn svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="80" height="40">{body}</svg>"#
    )
}

fn pdf(body: &str) -> (String, PdfResources) {
    let (scene, unsupported) = parse_svg(svg(body).as_bytes(), &SvgLimits::default()).unwrap();
    assert!(unsupported.is_empty(), "{unsupported:?}");
    let mut ops = String::new();
    let resources = emit_pdf_with_resources(&scene, &mut ops, None, MAX_PDF_OPS_BYTES).unwrap();
    (ops, resources)
}

fn raster(body: &str) -> Rgba8 {
    let (scene, _) = parse_svg(svg(body).as_bytes(), &SvgLimits::default()).unwrap();
    render(&scene, 1.0, &SvgLimits::default(), None).unwrap()
}

const BLACK: Option<[u8; 4]> = Some([0, 0, 0, 255]);
const WHITE: Option<[u8; 4]> = Some([255, 255, 255, 255]);
const CLEAR: Option<[u8; 4]> = Some([0, 0, 0, 0]);

#[test]
fn a_rotated_user_space_hatch_becomes_a_pdf_tiling_pattern() {
    let (ops, resources) = pdf(r##"<defs>
  <pattern id="hatch" width="8" height="8" patternTransform="rotate(45)" patternUnits="userSpaceOnUse">
    <rect width="8" height="8" fill="#ffffff"/>
    <rect width="4" height="8" fill="#000000"/>
  </pattern>
</defs>
<rect width="80" height="40" fill="url(#hatch)"/>"##);

    assert!(ops.contains("/Pattern cs /P1 scn\n"), "{ops}");
    let [pattern] = resources.patterns.as_slice() else {
        panic!("one pattern: {:?}", resources.patterns);
    };
    assert_eq!(pattern.name, "P1");
    assert_eq!(
        pattern.entries,
        " /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 8 8] /XStep 8 /YStep 8 /Matrix [0.7071 -0.7071 -0.7071 -0.7071 0 40]"
    );
    assert!(
        pattern.content.contains("1 1 1 rg\n"),
        "{}",
        pattern.content
    );
    assert!(
        pattern.content.contains("0 0 0 rg\n"),
        "{}",
        pattern.content
    );
}

#[test]
fn shapes_that_share_a_pattern_share_one_pdf_pattern() {
    let (ops, resources) = pdf(
        r##"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse">
  <rect width="5" height="10" fill="#000000"/>
</pattern>
<rect width="40" height="20" fill="url(#p)"/>
<rect y="20" width="40" height="20" fill="url(#p)"/>"##,
    );
    assert_eq!(resources.patterns.len(), 1, "{:?}", resources.patterns);
    assert_eq!(ops.matches("/Pattern cs /P1 scn\n").count(), 2, "{ops}");
}

#[test]
fn a_user_space_pattern_repeats_from_its_tile_origin() {
    let body = r##"<pattern id="p" x="3" width="10" height="10" patternUnits="userSpaceOnUse">
  <rect width="10" height="10" fill="#ffffff"/>
  <rect width="5" height="10" fill="#000000"/>
</pattern>
<rect width="80" height="40" fill="url(#p)"/>"##;
    let (_, resources) = pdf(body);
    assert!(
        resources.patterns[0]
            .entries
            .contains("/BBox [3 0 13 10] /XStep 10 /YStep 10"),
        "{:?}",
        resources.patterns
    );
    assert!(
        resources.patterns[0]
            .content
            .starts_with("1 0 0 1 3 0 cm\n"),
        "{}",
        resources.patterns[0].content
    );

    let image = raster(body);
    assert_eq!(image.pixel(1, 5), WHITE);
    assert_eq!(image.pixel(4, 5), BLACK);
    assert_eq!(image.pixel(9, 5), WHITE);
    assert_eq!(image.pixel(14, 25), BLACK);
    assert_eq!(image.pixel(19, 25), WHITE);
}

#[test]
fn an_object_bounding_box_pattern_fits_the_painted_shape() {
    let body = r##"<pattern id="p" width="0.5" height="0.5" patternContentUnits="objectBoundingBox">
  <rect width="0.25" height="0.5" fill="#000000"/>
</pattern>
<rect x="20" y="10" width="40" height="20" fill="url(#p)"/>"##;
    let (_, resources) = pdf(body);
    let [pattern] = resources.patterns.as_slice() else {
        panic!("one pattern: {:?}", resources.patterns);
    };
    assert!(
        pattern
            .entries
            .contains("/BBox [20 10 40 20] /XStep 20 /YStep 10 /Matrix [1 0 0 -1 0 40]"),
        "{}",
        pattern.entries
    );
    assert!(
        pattern.content.starts_with("40 0 0 20 20 10 cm\n"),
        "{}",
        pattern.content
    );

    let image = raster(body);
    assert_eq!(image.pixel(25, 12), BLACK);
    assert_eq!(image.pixel(35, 12), CLEAR);
    assert_eq!(image.pixel(45, 27), BLACK);
    assert_eq!(image.pixel(55, 27), CLEAR);
    assert_eq!(image.pixel(15, 12), CLEAR);
}

#[test]
fn a_stroke_uses_the_pattern_as_its_stroking_color() {
    let body = r##"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse">
  <rect width="5" height="10" fill="#000000"/>
</pattern>
<line x1="0" y1="20" x2="80" y2="20" stroke="url(#p)" stroke-width="10"/>"##;
    let (ops, resources) = pdf(body);
    assert_eq!(resources.patterns.len(), 1);
    assert!(ops.contains("/Pattern CS /P1 SCN\n"), "{ops}");
    assert!(ops.contains("S\n"), "{ops}");

    let image = raster(body);
    assert_eq!(image.pixel(2, 20), BLACK);
    assert_eq!(image.pixel(7, 20), CLEAR);
    assert_eq!(image.pixel(2, 5), CLEAR);
}

#[test]
fn a_pattern_inherits_attributes_and_content_through_href_and_xlink_href() {
    let (_, resources) = pdf(
        r##"<pattern id="base" width="10" height="10" patternUnits="userSpaceOnUse">
  <rect width="5" height="10" fill="#ff0000"/>
</pattern>
<pattern id="derived" href="#base" patternTransform="translate(2 0)"/>
<pattern id="old" xlink:href="#derived" x="1"/>
<rect width="40" height="20" fill="url(#derived)"/>
<rect y="20" width="40" height="20" fill="url(#old)"/>"##,
    );
    let [derived, old] = resources.patterns.as_slice() else {
        panic!("two patterns: {:?}", resources.patterns);
    };
    assert!(
        derived
            .entries
            .contains("/BBox [0 0 10 10] /XStep 10 /YStep 10 /Matrix [1 0 0 -1 2 40]"),
        "{}",
        derived.entries
    );
    assert!(
        old.entries
            .contains("/BBox [1 0 11 10] /XStep 10 /YStep 10 /Matrix [1 0 0 -1 2 40]"),
        "{}",
        old.entries
    );
    for pattern in [derived, old] {
        assert!(
            pattern.content.contains("1 0 0 rg\n"),
            "{}",
            pattern.content
        );
    }
}

#[test]
fn cyclic_pattern_references_end_without_drawing_the_cycle() {
    let body = r##"<pattern id="a" href="#b" width="10" height="10" patternUnits="userSpaceOnUse"/>
<pattern id="b" xlink:href="#a"/>
<pattern id="self" width="10" height="10" patternUnits="userSpaceOnUse">
  <rect width="10" height="10" fill="url(#self) #00ff00"/>
</pattern>
<pattern id="ping" width="10" height="10" patternUnits="userSpaceOnUse">
  <rect width="5" height="10" fill="url(#pong)"/>
</pattern>
<pattern id="pong" width="10" height="10" patternUnits="userSpaceOnUse">
  <rect width="5" height="10" fill="url(#ping)"/>
</pattern>
<rect width="10" height="10" fill="url(#a)"/>
<rect x="10" width="10" height="10" fill="url(#self)"/>
<rect x="20" width="10" height="10" fill="url(#ping)"/>"##;
    let (_, resources) = pdf(body);
    assert!(
        resources
            .patterns
            .iter()
            .any(|p| p.content.contains("0 1 0 rg\n")),
        "{:?}",
        resources.patterns
    );

    let image = raster(body);
    assert_eq!(image.pixel(5, 5), CLEAR);
    assert_eq!(image.pixel(15, 5), Some([0, 255, 0, 255]));
    assert_eq!(image.pixel(22, 5), CLEAR);
}

#[test]
fn deeply_nested_patterns_stop_at_a_fixed_depth() {
    let mut body = String::new();
    for level in 0..40 {
        body.push_str(&format!(
            r##"<pattern id="p{level}" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="url(#p{})"/></pattern>"##,
            level + 1
        ));
    }
    body.push_str(r##"<rect width="80" height="40" fill="url(#p0)"/>"##);
    let (scene, unsupported) = parse_svg(svg(&body).as_bytes(), &SvgLimits::default()).unwrap();
    let features: Vec<&str> = unsupported.iter().map(|u| u.feature.as_str()).collect();
    assert_eq!(features, ["pattern"]);
    let mut ops = String::new();
    let resources = emit_pdf_with_resources(&scene, &mut ops, None, MAX_PDF_OPS_BYTES).unwrap();
    assert!(
        !resources.patterns.is_empty() && resources.patterns.len() < 40,
        "{}",
        resources.patterns.len()
    );
    raster(&body);
}

#[test]
fn an_empty_pattern_tile_paints_nothing_and_writes_no_zero_step() {
    let body = r##"<pattern id="zero" width="0" height="10" patternUnits="userSpaceOnUse">
  <rect width="5" height="10"/>
</pattern>
<pattern id="negative" width="10" height="-4" patternUnits="userSpaceOnUse">
  <rect width="5" height="10"/>
</pattern>
<pattern id="tiny" width="0.00001" height="10" patternUnits="userSpaceOnUse">
  <rect width="5" height="10"/>
</pattern>
<pattern id="box" width="1" height="1"><rect width="5" height="10"/></pattern>
<rect width="10" height="10" fill="url(#zero) #ff0000"/>
<rect x="10" width="10" height="10" fill="url(#negative) #ff0000"/>
<rect x="20" width="10" height="10" fill="url(#tiny)"/>
<line x1="0" y1="30" x2="80" y2="30" stroke="url(#box)" stroke-width="4"/>"##;
    let (ops, resources) = pdf(body);
    assert!(resources.patterns.is_empty(), "{:?}", resources.patterns);
    assert!(!ops.contains("scn") && !ops.contains("SCN"), "{ops}");
    assert!(!ops.contains("1 0 0 rg"), "{ops}");

    let image = raster(body);
    assert_eq!(image.pixel(5, 5), CLEAR);
    assert_eq!(image.pixel(15, 5), CLEAR);
    assert_eq!(image.pixel(40, 30), CLEAR);
}

#[test]
fn a_supported_pattern_records_no_unsupported_feature() {
    let source = svg(
        r##"<pattern id="dots" width="12" height="12" patternUnits="userSpaceOnUse">
  <circle cx="3" cy="3" r="2.1" fill="#25E2FF" fill-opacity="0.45"/>
</pattern>
<rect width="80" height="40" fill="url(#dots)"/>"##,
    );
    let (_, unsupported) = parse_svg(source.as_bytes(), &SvgLimits::default()).unwrap();
    assert_eq!(unsupported, []);
}

/// Returns `count` copies of a 10 by 10 rectangle with the paint `fill`, each
/// at its own place, so each one needs its own PDF pattern.
fn placed_rects(count: usize, fill: &str) -> String {
    (1..=count)
        .map(|n| {
            format!(r#"<rect width="10" height="10" transform="translate({n} 0)" fill="{fill}"/>"#)
        })
        .collect()
}

#[test]
fn the_content_of_nested_patterns_counts_to_the_byte_limit() {
    let body = format!(
        r#"<pattern id="leaf" width="10" height="10" patternUnits="userSpaceOnUse">{}</pattern>
<pattern id="mid" width="1" height="1">{}</pattern>
<rect width="10" height="10" fill="url(#mid)"/>
<rect x="20" width="10" height="10" fill="url(#mid)"/>
<rect x="40" width="10" height="10" fill="url(#mid)"/>"#,
        placed_rects(40, "#000000"),
        placed_rects(4, "url(#leaf)"),
    );
    let (scene, _) = parse_svg(svg(&body).as_bytes(), &SvgLimits::default()).unwrap();
    let mut ops = String::new();
    let resources = emit_pdf_with_resources(&scene, &mut ops, None, MAX_PDF_OPS_BYTES).unwrap();
    assert_eq!(resources.patterns.len(), 3 + 3 * 4);
    let written = ops.len()
        + resources
            .patterns
            .iter()
            .map(|pattern| pattern.content.len())
            .sum::<usize>();

    let mut exact = String::new();
    emit_pdf_with_resources(&scene, &mut exact, None, written).unwrap();
    assert_eq!(exact, ops);
    assert_eq!(
        emit_pdf_with_resources(&scene, &mut String::new(), None, written - 1).map(|_| ()),
        Err(VectorError::LimitExceeded("max_pdf_ops_bytes"))
    );
}

#[test]
fn patterns_that_repeat_too_many_shapes_in_total_are_not_drawn() {
    let nested = |levels: usize| {
        let mut body = String::new();
        for level in 0..levels {
            let fill = match level {
                0 => "#000000".to_owned(),
                _ => format!("url(#p{})", level - 1),
            };
            body.push_str(&format!(
                r#"<pattern id="p{level}" width="10" height="10" patternUnits="userSpaceOnUse">{}</pattern>"#,
                placed_rects(10, &fill)
            ));
        }
        body.push_str(&format!(
            r#"<rect width="80" height="40" fill="url(#p{})"/>"#,
            levels - 1
        ));
        let (_, unsupported) = parse_svg(svg(&body).as_bytes(), &SvgLimits::default()).unwrap();
        unsupported
    };
    assert_eq!(nested(3), []);
    let unsupported = nested(8);
    assert!(
        !unsupported.is_empty() && unsupported.iter().all(|found| found.feature == "pattern"),
        "{unsupported:?}"
    );

    let many = format!(
        r#"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5"/></pattern>{}"#,
        placed_rects(5_000, "url(#p)")
    );
    let (_, unsupported) = parse_svg(svg(&many).as_bytes(), &SvgLimits::default()).unwrap();
    assert_eq!(unsupported, [], "many shapes with a small pattern");
}
