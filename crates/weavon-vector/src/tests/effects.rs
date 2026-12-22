use std::cell::Cell;

use super::pdf::effects_pdf;
use crate::{
    PdfResources, PdfTextEmitter, PdfXObjectData, Rgba8, SvgLimits, TextItem, VectorError,
    emit_pdf_with_effects, parse_svg, parse_svg_with_effects, render,
};

fn svg(body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40">{body}</svg>"#)
}

fn raster(body: &str) -> Rgba8 {
    let (scene, notices) =
        parse_svg_with_effects(svg(body).as_bytes(), &SvgLimits::default()).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    render(&scene, 1.0, &SvgLimits::default(), None).unwrap()
}

fn alpha(image: &Rgba8, x: u32, y: u32) -> u8 {
    image.pixel(x, y).unwrap()[3]
}

const CLEAR: Option<[u8; 4]> = Some([0; 4]);
const RED: Option<[u8; 4]> = Some([255, 0, 0, 255]);

#[test]
fn a_mask_scales_the_alpha_by_its_luminance() {
    let image = raster(
        r##"<mask id="m"><rect width="20" height="40" fill="#ffffff"/><rect x="20" width="20" height="40" fill="#808080"/><rect x="40" width="20" height="40" fill="#ffffff" fill-opacity="0.25"/></mask>
<g mask="url(#m)"><rect width="80" height="40" fill="#ff0000"/></g>"##,
    );
    assert_eq!(image.pixel(10, 20), RED);
    assert_eq!(image.pixel(30, 20), Some([255, 0, 0, 128]));
    assert_eq!(image.pixel(50, 20), Some([255, 0, 0, 64]));
    assert_eq!(image.pixel(70, 20), CLEAR);
}

#[test]
fn an_alpha_mask_ignores_the_color_of_its_content() {
    let image = raster(
        r##"<mask id="m" style="mask-type: alpha"><rect width="40" height="40" fill="#000000"/></mask>
<rect width="80" height="40" fill="#ff0000" mask="url(#m)"/>"##,
    );
    assert_eq!(image.pixel(20, 20), RED);
    assert_eq!(image.pixel(60, 20), CLEAR);
}

#[test]
fn the_units_and_the_region_of_a_mask_follow_the_masked_element() {
    let image = raster(
        r##"<mask id="m" maskContentUnits="objectBoundingBox" x="0" width="0.75"><rect x="0.5" width="0.5" height="1" fill="#ffffff"/></mask>
<rect x="20" y="10" width="40" height="20" fill="#ff0000" mask="url(#m)"/>"##,
    );
    assert_eq!(image.pixel(30, 20), CLEAR);
    assert_eq!(image.pixel(45, 20), RED);
    assert_eq!(image.pixel(55, 20), CLEAR);
}

#[test]
fn a_mask_can_have_a_mask_and_a_cycle_ends() {
    let image = raster(
        r##"<mask id="outer" mask="url(#inner)"><rect width="80" height="40" fill="#ffffff"/></mask>
<mask id="inner"><rect width="40" height="40" fill="#ffffff"/></mask>
<rect width="80" height="40" fill="#ff0000" mask="url(#outer)"/>"##,
    );
    assert_eq!(image.pixel(20, 20), RED);
    assert_eq!(image.pixel(60, 20), CLEAR);

    let cycle = r##"<mask id="m"><rect width="80" height="40" fill="#ffffff" mask="url(#m)"/></mask>
<rect width="80" height="40" fill="#ff0000" mask="url(#m)"/>"##;
    assert_eq!(raster(cycle).pixel(20, 20), RED);
}

#[test]
fn a_masked_group_is_a_pdf_form_with_a_luminosity_soft_mask() {
    let (ops, resources) = effects_pdf(
        r##"<mask id="m"><circle cx="40" cy="20" r="15" fill="#ffffff"/></mask>
<g mask="url(#m)" opacity="0.5"><rect width="80" height="40" fill="#ff0000"/></g>"##,
    );
    let [mask] = resources.soft_masks.as_slice() else {
        panic!("one soft mask: {:?}", resources.soft_masks);
    };
    assert_eq!((mask.name.as_str(), mask.subtype), ("SM1", "Luminosity"));
    let form = |index: usize| match &resources.xobjects[index].data {
        PdfXObjectData::Form(content) => content.as_str(),
        PdfXObjectData::Image(_) => panic!("a form"),
    };
    assert!(form(mask.group).contains("1 1 1 rg\n"));
    assert!(form(0).contains("1 0 0 rg\n"));
    assert!(ops.ends_with("/GS1 gs\n/SM1 gs\n/X1 Do\nQ\nQ\n"), "{ops}");
    assert_eq!(resources.gstates[0].fill_alpha, 0.5);
}

#[test]
fn a_gaussian_blur_spreads_the_shape_evenly() {
    let image = raster(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="80" height="40"><feGaussianBlur stdDeviation="3 0"/></filter>
<rect x="30" y="10" width="20" height="20" fill="#ff0000" filter="url(#f)"/>"##,
    );
    assert_eq!(
        image.pixel(40, 20).map(|p| p[..3] == [255, 0, 0]),
        Some(true)
    );
    assert!(alpha(&image, 40, 20) > 250);
    assert!(alpha(&image, 29, 20).abs_diff(119) < 8);
    for x in 0..40 {
        assert!(alpha(&image, x, 20).abs_diff(alpha(&image, 79 - x, 20)) <= 1);
    }
    let sum: u32 = (0..80).map(|x| u32::from(alpha(&image, x, 20))).sum();
    assert!(sum.abs_diff(20 * 255) < 40, "{sum}");
    assert_eq!(alpha(&image, 40, 9), 0);
}

#[test]
fn a_blur_turns_with_its_element() {
    let image = raster(
        r##"<filter id="f" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="2 0"/></filter>
<rect x="-5" y="-5" width="10" height="10" fill="#ff0000" filter="url(#f)" transform="translate(40 20) rotate(90)"/>"##,
    );
    assert!(alpha(&image, 40, 13) > 0);
    assert_eq!(alpha(&image, 33, 20), 0);
}

#[test]
fn a_drop_shadow_is_an_offset_blur_of_the_alpha_below_the_shape() {
    let image = raster(
        r##"<filter id="f" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="12" dy="8" stdDeviation="1" flood-color="#0000ff" flood-opacity="0.5"/></filter>
<rect x="20" y="8" width="20" height="16" fill="#ff0000" filter="url(#f)"/>"##,
    );
    assert_eq!(image.pixel(30, 16), RED);
    assert_eq!(image.pixel(46, 28), Some([0, 0, 255, 128]));
    assert_eq!(image.pixel(22, 30), CLEAR);
}

#[test]
fn the_primitives_of_a_long_shadow_filter_give_the_same_result() {
    let shape = r##"<rect x="20" y="8" width="20" height="16" fill="#ff0000" filter="url(#f)"/>"##;
    let region = r#"x="-50%" y="-50%" width="200%" height="200%""#;
    let short = raster(&format!(
        r##"<filter id="f" {region}><feDropShadow dx="6" dy="4" stdDeviation="2" flood-color="#0000ff"/></filter>{shape}"##
    ));
    let long = raster(&format!(
        r##"<filter id="f" {region}><feGaussianBlur in="SourceAlpha" stdDeviation="2"/><feOffset dx="6" dy="4" result="place"/><feFlood flood-color="#0000ff"/><feComposite in2="place" operator="in" result="shadow"/><feMerge><feMergeNode in="shadow"/><feMergeNode in="SourceGraphic"/></feMerge></filter>{shape}"##
    ));
    assert_eq!(short, long);
}

#[test]
fn composite_operators_and_color_matrices_follow_their_formulas() {
    let filtered = |primitives: &str| {
        let image = raster(&format!(
            r##"<filter id="f" color-interpolation-filters="sRGB" x="0" y="0" width="1" height="1"><feFlood flood-color="#0000ff" x="40" y="0" width="40" height="40" result="blue"/>{primitives}</filter>
<g filter="url(#f)"><rect width="60" height="40" fill="#ff0000"/><rect x="60" width="20" height="40" fill="none"/></g>"##
        ));
        [20, 50, 70].map(|x| image.pixel(x, 20).unwrap())
    };
    let (red, blue, none) = ([255, 0, 0, 255], [0, 0, 255, 255], [0; 4]);
    let composite = |operator: &str| {
        filtered(&format!(
            r#"<feComposite in="blue" in2="SourceGraphic" {operator}/>"#
        ))
    };
    assert_eq!(composite(""), [red, blue, blue]);
    assert_eq!(composite(r#"operator="in""#), [none, blue, none]);
    assert_eq!(composite(r#"operator="out""#), [none, none, blue]);
    assert_eq!(composite(r#"operator="atop""#), [red, blue, none]);
    assert_eq!(composite(r#"operator="xor""#), [red, none, blue]);
    assert_eq!(
        composite(r#"operator="arithmetic" k2="0.2" k3="0.4""#),
        [[255, 0, 0, 102], [170, 0, 85, 153], [0, 0, 255, 51]]
    );
    let matrix = |attributes: &str| {
        filtered(&format!(
            r#"<feColorMatrix in="SourceGraphic" {attributes}/>"#
        ))[0]
    };
    assert_eq!(
        matrix(r#"values="0 0 0 0 0  1 0 0 0 0  0 0 0 0 0  0 0 0 0.5 0""#),
        [0, 255, 0, 128]
    );
    assert_eq!(matrix(r#"type="saturate" values="0""#), [54, 54, 54, 255]);
    assert_eq!(matrix(r#"type="luminanceToAlpha""#), [0, 0, 0, 54]);
    assert_eq!(matrix(r#"type="hueRotate" values="0""#), red);
}

#[test]
fn a_filter_with_an_unknown_primitive_draws_the_element_and_gives_a_notice() {
    let body = r##"<filter id="f"><feTurbulence baseFrequency="0.05"/></filter>
<rect width="80" height="40" fill="#ff0000" filter="url(#f)"/>"##;
    let limits = SvgLimits::default();
    let (scene, notices) = parse_svg_with_effects(svg(body).as_bytes(), &limits).unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].feature, "filter");
    assert!(notices[0].detail.contains("feturbulence"), "{notices:?}");
    let image = render(&scene, 1.0, &limits, None).unwrap();
    assert_eq!(image.pixel(40, 20), RED);
}

#[test]
fn a_filter_becomes_an_image_and_the_source_on_top_keeps_its_text() {
    struct Text(Vec<String>);
    impl PdfTextEmitter for Text {
        fn emit_text(&mut self, item: &TextItem, out: &mut String) -> bool {
            self.0.push(item.text.clone());
            out.push_str("BT ET\n");
            true
        }
    }
    let body = r##"<filter id="f"><feDropShadow dx="2" dy="2" stdDeviation="1"/></filter>
<text x="5" y="25" font-size="14" filter="url(#f)">Shadow</text>"##;
    let limits = SvgLimits::default();
    let (scene, _) = parse_svg_with_effects(svg(body).as_bytes(), &limits).unwrap();
    let (mut ops, mut text) = (String::new(), Text(Vec::new()));
    let resources =
        emit_pdf_with_effects(&scene, &mut ops, Some(&mut text), 1 << 20, &|| true).unwrap();
    assert_eq!(text.0, ["Shadow"]);
    let [alpha, color, form] = resources.xobjects.as_slice() else {
        panic!("a soft mask, an image and a form: {:?}", resources.xobjects);
    };
    assert!(alpha.entries.contains("/ColorSpace /DeviceGray"));
    assert_eq!(color.soft_mask, Some(0));
    let (PdfXObjectData::Image(alpha), PdfXObjectData::Image(color)) = (&alpha.data, &color.data)
    else {
        panic!("two images");
    };
    assert_eq!(color.len(), 3 * alpha.len());
    assert!(alpha.iter().any(|value| *value > 0));
    let PdfXObjectData::Form(content) = &form.data else {
        panic!("a form");
    };
    let shadow = content.find("/X2 Do").unwrap();
    assert!(shadow < content.find("BT ET").unwrap(), "{content}");
}

const LARGE_REGION: &str = r#"filterUnits="userSpaceOnUse" x="-10000000" y="-10000000" width="20000000" height="20000000""#;

/// The entries of each color image.
fn color_images(resources: &PdfResources) -> Vec<&str> {
    let entries = resources.xobjects.iter().map(|x| x.entries.as_str());
    let is_color = |entries: &&str| entries.ends_with("/ColorSpace /DeviceRGB");
    entries.filter(is_color).collect()
}

#[test]
fn a_filter_result_has_only_the_pixels_of_the_canvas() {
    let (_, resources) = effects_pdf(&format!(
        r##"<filter id="f" {LARGE_REGION}><feFlood flood-color="#0000ff"/></filter>
<rect width="80" height="40" filter="url(#f)"/>"##
    ));
    let images = color_images(&resources);
    assert_eq!(images.len(), 1);
    assert!(
        images[0].contains("/Width 250 /Height 125 "),
        "{}",
        images[0]
    );
}

#[test]
fn nested_offsets_out_of_the_canvas_draw_nothing() {
    let body = format!(
        r##"<filter id="f" {LARGE_REGION}><feOffset dx="10000000" dy="10000000"/></filter>
<g filter="url(#f)"><g filter="url(#f)"><g filter="url(#f)"><g filter="url(#f)"><rect width="80" height="40"/></g></g></g></g>"##
    );
    let (_, resources) = effects_pdf(&body);
    assert_eq!(color_images(&resources), [""; 0]);
    assert!(raster(&body).data.iter().all(|value| *value == 0));
}

#[test]
fn an_offset_moves_a_far_shape_into_the_canvas() {
    let image = raster(&format!(
        r##"<filter id="f" {LARGE_REGION}><feOffset dx="1000000"/></filter>
<rect x="-999980" y="10" width="40" height="20" fill="#ff0000" filter="url(#f)"/>"##
    ));
    let row = [19, 20, 59, 60].map(|x| image.pixel(x, 20));
    assert_eq!(row, [CLEAR, RED, RED, CLEAR]);
    let column = [9, 10, 29, 30].map(|y| image.pixel(40, y));
    assert_eq!(column, [CLEAR, RED, RED, CLEAR]);
}

#[test]
fn a_wide_blur_fades_the_shape() {
    let image = raster(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="80" height="40"><feGaussianBlur stdDeviation="400 0"/></filter>
<rect x="30" width="20" height="40" fill="#ff0000" filter="url(#f)"/>"##,
    );
    assert!(alpha(&image, 40, 20) <= 6, "{}", alpha(&image, 40, 20));
}

#[test]
fn a_filter_value_that_is_no_number_is_the_default() {
    let filtered = |primitive: &str| {
        raster(&format!(
            r##"<filter id="f" x="0" y="0" width="1" height="1">{primitive}</filter>
<rect width="80" height="40" fill="#ff0000" filter="url(#f)"/>"##
        ))
    };
    let arithmetic = |k: &str| {
        filtered(&format!(
            r#"<feComposite in2="SourceGraphic" operator="arithmetic" k1="{k}" k2="1"/>"#
        ))
    };
    assert_eq!(arithmetic("NaN"), arithmetic("0"));
    assert_eq!(arithmetic("inf"), arithmetic("0"));
    assert_eq!(arithmetic("1e60").width, 80);
    assert_eq!(filtered(r#"<feOffset dx="NaN"/>"#), filtered("<feOffset/>"));
}

#[test]
fn the_caller_can_stop_a_drawing_at_each_step() {
    let body = r##"<filter id="f"><feGaussianBlur stdDeviation="1"/><feOffset dx="2"/></filter>
<g filter="url(#f)"><rect width="9" height="9"/><rect x="20" width="9" height="9" filter="url(#f)"/></g>"##;
    let limits = SvgLimits::default();
    let (scene, _) = parse_svg_with_effects(svg(body).as_bytes(), &limits).unwrap();
    let draw = |steps: usize| {
        let calls = Cell::new(0);
        let keep_going = || {
            calls.set(calls.get() + 1);
            calls.get() <= steps
        };
        let mut ops = String::new();
        let result = emit_pdf_with_effects(&scene, &mut ops, None, 1 << 20, &keep_going);
        assert_eq!(result.is_err(), ops.is_empty());
        (result.map(|_| ()), calls.get())
    };
    let (result, steps) = draw(usize::MAX);
    assert_eq!(result, Ok(()));
    assert!(
        steps >= 7,
        "the group, two shapes, two steps of two filters: {steps}"
    );
    for steps in 0..steps {
        let stopped = Err(VectorError::LimitExceeded("deadline"));
        assert_eq!(draw(steps).0, stopped, "{steps}");
    }
}

/// Makes filter chains whose steps read the source and earlier results.
fn filter_chain(seed: u32) -> String {
    let mut state = seed.wrapping_mul(2_654_435_761) | 1;
    let mut pick = |count: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize % count
    };
    let mut chain = String::new();
    for step in 0..2 + pick(4) {
        let mut input = || match pick(step + 2) {
            0 => "SourceGraphic".to_owned(),
            1 => "SourceAlpha".to_owned(),
            result => format!("r{}", result - 2),
        };
        let (a, b) = (input(), input());
        let deviation = ["0.6 1.4", "1.8", "3 0", "2 5", "14"][pick(5)];
        let (dx, dy) = (pick(90) as f64 - 45.0, pick(60) as f64 / 1.7 - 17.0);
        let operator = ["over", "in", "out", "atop", "xor", "lighter"][pick(6)];
        let matrix = [
            r#"type="saturate" values="0.3""#,
            r#"type="luminanceToAlpha""#,
            r#"values="0 0 0 0 0.5  0 1 0 0 0  0 0 1 0 0  0 0 0 0.5 0.25""#,
        ][pick(3)];
        chain += &match pick(8) {
            0 | 1 => {
                format!(r#"<feGaussianBlur in="{a}" stdDeviation="{deviation}" result="r{step}"/>"#)
            }
            2 => format!(r#"<feOffset in="{a}" dx="{dx}" dy="{dy}" result="r{step}"/>"#),
            3 => format!(
                r##"<feFlood flood-color="#2060a0" x="10" y="5" width="50" height="90" result="r{step}"/>"##
            ),
            4 => format!(r#"<feColorMatrix in="{a}" {matrix} result="r{step}"/>"#),
            5 => format!(
                r#"<feComposite in="{a}" in2="{b}" operator="{operator}" result="r{step}"/>"#
            ),
            6 => format!(
                r#"<feComposite in="{a}" in2="{b}" operator="arithmetic" k1="0.5" k2="0.3" k3="0.6" k4="{}" result="r{step}"/>"#,
                [0.0, 0.1][pick(2)]
            ),
            _ => format!(
                r#"<feMerge result="r{step}"><feMergeNode in="{a}"/><feMergeNode in="{b}"/></feMerge>"#
            ),
        };
    }
    chain
}

#[test]
fn a_smaller_canvas_shows_the_same_pixels() {
    let draw = |body: &str, [x, y, w, h]: [u32; 4]| {
        let picture = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} {y} {w} {h}">{body}</svg>"#
        );
        let (scene, notices) =
            parse_svg_with_effects(picture.as_bytes(), &SvgLimits::default()).unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        render(&scene, 1.0, &SvgLimits::default(), None).unwrap()
    };
    let mut inked = 0;
    for seed in 0..80 {
        let chain = filter_chain(seed);
        let body = format!(
            r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="160" height="120">{chain}</filter>
<g filter="url(#f)"><rect x="30" y="20" width="40" height="50" fill="#d04010"/><circle cx="100" cy="70" r="22" fill="#10a040" fill-opacity="0.7"/></g>"##
        );
        let whole = draw(&body, [0, 0, 160, 120]);
        let part = draw(&body, [60, 40, 30, 20]);
        inked += u32::from(part.data.iter().any(|value| *value > 0));
        for (x, y) in (0..30).flat_map(|x| (0..20).map(move |y| (x, y))) {
            let premultiplied = |image: &Rgba8, x: u32, y: u32| {
                let [r, g, b, a] = image.pixel(x, y).unwrap().map(u32::from);
                [r * a / 255, g * a / 255, b * a / 255, a]
            };
            let (a, b) = (
                premultiplied(&whole, x + 60, y + 40),
                premultiplied(&part, x, y),
            );
            let difference = a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max();
            assert!(
                difference <= Some(2),
                "{seed} at {x} {y}: {a:?} {b:?}\n{chain}"
            );
        }
    }
    assert!(inked > 60, "{inked}");
}

#[test]
fn bounding_box_clips_apply_to_containers_and_text() {
    let clip = r#"<clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="0.5" height="1"/></clipPath>"#;
    let group = format!(
        r##"{clip}<g clip-path="url(#c)"><rect x="10" width="20" height="40" fill="#ff0000"/><rect x="40" width="30" height="40" fill="#ff0000"/></g>"##
    );
    let image = raster(&group);
    assert_eq!(image.pixel(20, 20), RED);
    assert_eq!(image.pixel(60, 20), CLEAR);
    let (scene, notices) = parse_svg(svg(&group).as_bytes(), &SvgLimits::default()).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(render(&scene, 1.0, &SvgLimits::default(), None), Ok(image));

    let text = |attribute: &str| {
        let image = raster(&format!(
            r##"{clip}<text x="4" y="30" font-size="30" {attribute}>MMM</text>"##
        ));
        let inked = |x: &u32| (0..40).any(|y| alpha(&image, *x, y) > 0);
        (0..80).filter(inked).max().unwrap()
    };
    let (whole, clipped) = (text(""), text(r#"clip-path="url(#c)""#));
    assert!(whole > 60 && clipped < 40, "{clipped} of {whole}");
}

#[test]
fn a_parse_without_effects_draws_the_element_and_gives_notices() {
    let body = r##"<filter id="f"><feOffset dx="40"/></filter><mask id="m"/>
<rect width="20" height="40" fill="#ff0000" filter="url(#f)" mask="url(#m)"/>"##;
    let (scene, notices) = parse_svg(svg(body).as_bytes(), &SvgLimits::default()).unwrap();
    let names: Vec<&str> = notices.iter().map(|n| n.feature.as_str()).collect();
    assert!(
        names.contains(&"filter") && names.contains(&"mask"),
        "{names:?}"
    );
    let image = render(&scene, 1.0, &SvgLimits::default(), None).unwrap();
    assert_eq!(image.pixel(10, 20), RED);
}
