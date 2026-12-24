use super::pdf::{assert_names_resolve, effects_pdf};
use crate::{
    MAX_PDF_OPS_BYTES, PdfResources, PdfXObjectData, SvgLimits, VectorError, emit_pdf,
    emit_pdf_with_effects, emit_pdf_with_resources, parse_svg_with_effects,
};

const STOPS: &str = r##"<stop offset="0" stop-color="#ff0000"/><stop offset="0.25" stop-color="#ffffff"/><stop offset="1" stop-color="#0000ff"/>"##;

const FUNCTION: &str = "<< /FunctionType 3 /Domain [0 1] /Functions [\
<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [1 1 1] /N 1 >>\
<< /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [0 0 1] /N 1 >>\
] /Bounds [0.25] /Encode [0 1 0 1 ] >>";

fn dicts(resources: &PdfResources) -> Vec<&str> {
    resources
        .shadings
        .iter()
        .map(|shading| shading.dict.as_str())
        .collect()
}

#[test]
fn a_linear_gradient_becomes_an_axial_shading_with_a_stitched_function() {
    let (ops, resources) = effects_pdf(&format!(
        r#"<linearGradient id="g">{STOPS}</linearGradient>
<rect x="10" y="5" width="40" height="20" fill="url(#g)"/>"#
    ));
    assert_eq!(
        dicts(&resources),
        [format!(
            "<< /ShadingType 2 /Coords [0 0 1 0] /ColorSpace /DeviceRGB /Domain [0 1] /Extend [true true] /Function {FUNCTION} >>"
        )]
    );
    assert_eq!(resources.shadings[0].name, "Sh1");
    assert!(
        ops.contains("W n\n40 0 0 20 10 5 cm\n/Sh1 sh\nQ\n"),
        "{ops}"
    );
    assert!(resources.gstates.is_empty() && resources.xobjects.is_empty());
}

#[test]
fn a_radial_gradient_becomes_a_radial_shading_from_its_focal_point() {
    let (ops, resources) = effects_pdf(&format!(
        r#"<radialGradient id="g" gradientUnits="userSpaceOnUse" cx="30" cy="20" r="16" fx="25" fy="20">{STOPS}</radialGradient>
<circle cx="30" cy="20" r="16" fill="url(#g)"/>"#
    ));
    assert_eq!(
        dicts(&resources),
        [format!(
            "<< /ShadingType 3 /Coords [25 20 0 30 20 16] /ColorSpace /DeviceRGB /Domain [0 1] /Extend [true true] /Function {FUNCTION} >>"
        )]
    );
    assert!(ops.contains("/Sh1 sh\n"), "{ops}");
}

#[test]
fn two_stops_need_one_exponential_function_and_equal_shapes_share_a_shading() {
    let (ops, resources) = effects_pdf(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#ffffff"/></linearGradient>
<rect width="40" height="20" fill="url(#g)"/><rect x="40" width="30" height="40" fill="url(#g)"/>"##,
    );
    let [dict] = dicts(&resources)[..] else {
        panic!("one shading: {:?}", resources.shadings);
    };
    assert!(
        dict.ends_with(
            "/Function << /FunctionType 2 /Domain [0 1] /C0 [0 0 0] /C1 [1 1 1] /N 1 >> >>"
        ),
        "{dict}"
    );
    assert_eq!(ops.matches("/Sh1 sh\n").count(), 2, "{ops}");
}

#[test]
fn a_gradient_that_repeats_or_reflects_covers_the_shape_with_periods() {
    let gradient = |spread: &str| {
        let (_, resources) = effects_pdf(&format!(
            r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="20" x2="40" spreadMethod="{spread}"><stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#ffffff"/></linearGradient>
<rect width="80" height="40" fill="url(#g)"/>"##
        ));
        resources.shadings[0].dict.clone()
    };
    let repeated = gradient("repeat");
    assert!(repeated.contains("/Coords [0 0 80 0]"), "{repeated}");
    assert!(repeated.contains("/Domain [-1 3]"), "{repeated}");
    assert!(repeated.contains("/Bounds [0 1 2]"), "{repeated}");
    assert!(
        repeated.contains("/Encode [0 1 0 1 0 1 0 1 ]"),
        "{repeated}"
    );
    let reflected = gradient("reflect");
    assert!(
        reflected.contains("/Encode [1 0 0 1 1 0 0 1 ]"),
        "{reflected}"
    );
}

#[test]
fn stops_with_one_alpha_use_a_graphics_state_and_other_alphas_use_a_soft_mask() {
    let gradient = |last: &str| {
        effects_pdf(&format!(
            r##"<linearGradient id="g"><stop offset="0" stop-color="#ff0000" stop-opacity="0.4"/><stop offset="1" stop-color="#0000ff" stop-opacity="{last}"/></linearGradient>
<rect width="80" height="40" fill="url(#g)" fill-opacity="0.5"/>"##
        ))
    };
    let (_, uniform) = gradient("0.4");
    assert_eq!(uniform.gstates[0].fill_alpha, 0.2);
    assert!(uniform.soft_masks.is_empty());

    let (ops, varying) = gradient("0");
    assert!(ops.contains("/GS1 gs\n/SM1 gs\n"), "{ops}");
    assert_eq!(varying.gstates[0].fill_alpha, 0.5);
    let [mask] = varying.soft_masks.as_slice() else {
        panic!("one soft mask: {:?}", varying.soft_masks);
    };
    assert_eq!(mask.subtype, "Luminosity");
    let form = &varying.xobjects[mask.group];
    assert!(
        form.entries.contains("/S /Transparency") && form.entries.contains("/BBox [0 0 80 40]"),
        "{}",
        form.entries
    );
    let PdfXObjectData::Form(content) = &form.data else {
        panic!("the soft mask is a form");
    };
    assert!(content.ends_with("/Sh2 sh\n"), "{content}");
    let alpha = &varying.shadings[1].dict;
    assert!(alpha.contains("/ColorSpace /DeviceGray"), "{alpha}");
    assert!(alpha.contains("/C0 [0.4] /C1 [0] /N 1"), "{alpha}");
}

#[test]
fn a_gradient_stroke_uses_a_shading_pattern_in_the_space_of_the_stream() {
    let (ops, resources) = effects_pdf(&format!(
        r#"<linearGradient id="g" gradientUnits="userSpaceOnUse" x2="80">{STOPS}</linearGradient>
<g transform="translate(0 10)"><path d="M0 0H80" fill="none" stroke="url(#g)" stroke-width="4"/></g>"#
    ));
    assert!(ops.contains("/Pattern CS /SP1 SCN\n"), "{ops}");
    let [pattern] = resources.shading_patterns.as_slice() else {
        panic!("one pattern: {:?}", resources.shading_patterns);
    };
    // The page is 40 units high, and its y axis points up.
    assert!(
        pattern.dict.starts_with(
            "<< /Type /Pattern /PatternType 2 /Matrix [1 0 0 -1 0 30] /Shading << /ShadingType 2 /Coords [0 0 80 0] "
        ),
        "{}",
        pattern.dict
    );
    assert!(resources.shadings.is_empty());
}

#[test]
fn emitters_without_effects_draw_gradients_without_new_resources() {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><radialGradient id="g">{STOPS}</radialGradient><rect width="80" height="40" fill="url(#g)" stroke="url(#g)"/></svg>"#
    );
    let (scene, _) = parse_svg_with_effects(svg.as_bytes(), &SvgLimits::default()).unwrap();
    let (mut plain, mut ops) = (String::new(), String::new());
    emit_pdf(&scene, &mut plain, None).unwrap();
    let resources = emit_pdf_with_resources(&scene, &mut ops, None, MAX_PDF_OPS_BYTES).unwrap();
    assert_eq!(resources, PdfResources::default());
    assert_eq!(plain, ops);
    assert!(ops.contains(" rg\n") && !ops.contains(" sh\n"), "{ops}");
    assert_names_resolve(&ops, &resources);
}

#[test]
fn the_dictionaries_of_shadings_count_to_the_byte_limit() {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><linearGradient id="g">{STOPS}</linearGradient><rect width="80" height="40" fill="url(#g)"/></svg>"#
    );
    let (scene, _) = parse_svg_with_effects(svg.as_bytes(), &SvgLimits::default()).unwrap();
    let mut ops = String::from("before");
    let error = emit_pdf_with_effects(&scene, &mut ops, None, 300, &|| true).unwrap_err();
    assert!(matches!(error, VectorError::LimitExceeded(_)), "{error}");
    assert_eq!(ops, "before");
}
