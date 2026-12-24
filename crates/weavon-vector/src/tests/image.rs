use super::pdf::effects_pdf;
use crate::{
    Item, PdfXObjectData, Rgba8, Scene, SvgLimits, Transform, emit_pdf_with_effects,
    parse_svg_with_effects, render,
};

const BASELINE_JPEG: &str = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAIBAQEBAQIBAQECAgICAgQDAgICAgUEBAMEBgUGBgYFBgYGBwkIBgcJBwYGCAsICQoKCgoKBggLDAsKDAkKCgr/2wBDAQICAgICAgUDAwUKBwYHCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgr/wAARCAAQABADAREAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAACP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAWAQEBAQAAAAAAAAAAAAAAAAAKCAn/xAAUEQEAAAAAAAAAAAAAAAAAAAAA/9oADAMBAAIRAxEAPwAXpTb+CGVQNeXgq5KAhlUDXv/Z";
const PROGRESSIVE_JPEG: &str = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAIBAQEBAQIBAQECAgICAgQDAgICAgUEBAMEBgUGBgYFBgYGBwkIBgcJBwYGCAsICQoKCgoKBggLDAsKDAkKCgr/2wBDAQICAgICAgUDAwUKBwYHCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgr/wgARCAAQABADASIAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAAB//EABQBAQAAAAAAAAAAAAAAAAAAAAf/2gAMAwEAAhADEAAAARchXiFUav/EABQQAQAAAAAAAAAAAAAAAAAAACD/2gAIAQEAAQUCH//EABgRAAIDAAAAAAAAAAAAAAAAAAAIRYPD/9oACAEDAQE/AWGjLsj/xAAYEQACAwAAAAAAAAAAAAAAAAAACEWDw//aAAgBAgEBPwFZZWjY/8QAFBABAAAAAAAAAAAAAAAAAAAAIP/aAAgBAQAGPwIf/8QAFBABAAAAAAAAAAAAAAAAAAAAIP/aAAgBAQABPyEf/9oADAMBAAIAAwAAABAD/8QAFBEBAAAAAAAAAAAAAAAAAAAAAP/aAAgBAwEBPxAf/8QAFBEBAAAAAAAAAAAAAAAAAAAAAP/aAAgBAgEBPxAn/8QAFBABAAAAAAAAAAAAAAAAAAAAIP/aAAgBAQABPxAf/9k=";
const INTERLACED_PALETTE_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAoAAAAJCAMAAAFLf323AAAABlBMVEUAAAD/AAAb/40iAAAAAXRSTlMAQObYZgAAABxJREFUCNdjYGRgACMghDHBCMSDkwx4SYgqIpgACg0ALqaGkzIAAAAASUVORK5CYII=";
const SIXTEEN_BIT_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAACEAYAAAAvOKEgAAAAIklEQVQI12MUEjIxCQv7/58BCt6+PX165crGRhifiYEAAADJngj+Ezz11wAAAABJRU5ErkJggg==";

fn image(uri: &str, attributes: &str) -> String {
    format!(r#"<image width="80" height="40" {attributes} href="{uri}"/>"#)
}

fn raster(body: &str) -> (Rgba8, Vec<String>) {
    let svg =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40">{body}</svg>"#);
    let limits = SvgLimits::default();
    let (scene, notices) = parse_svg_with_effects(svg.as_bytes(), &limits).unwrap();
    let notices = notices.into_iter().map(|notice| notice.feature).collect();
    (render(&scene, 1.0, &limits, None).unwrap(), notices)
}

fn assert_near(image: &Rgba8, x: u32, y: u32, expected: [u8; 4]) {
    let pixel = image.pixel(x, y).unwrap();
    let is_near = pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 4);
    assert!(is_near, "({x}, {y}) is {pixel:?} and not {expected:?}");
}

#[test]
fn embedded_png_and_jpeg_files_are_drawn() {
    for uri in [BASELINE_JPEG, PROGRESSIVE_JPEG] {
        let (image, notices) = raster(&image(uri, r#"preserveAspectRatio="none""#));
        assert!(notices.is_empty(), "{notices:?}");
        assert_near(&image, 5, 20, [254, 0, 0, 255]);
        assert_near(&image, 75, 20, [0, 0, 254, 255]);
    }
    let (palette, _) = raster(&image(
        INTERLACED_PALETTE_PNG,
        r#"preserveAspectRatio="none""#,
    ));
    for y in 0..40 {
        assert_near(&palette, 20, y, [255, 0, 0, 255]);
        assert_near(&palette, 60, y, [0; 4]);
    }
    let (deep, _) = raster(&image(SIXTEEN_BIT_PNG, r#"preserveAspectRatio="none""#));
    assert_near(&deep, 20, 20, [0x12, 0x34, 0x56, 255]);
    assert_near(&deep, 60, 20, [255, 255, 255, 128]);
}

#[test]
fn an_image_keeps_its_aspect_ratio_as_the_attribute_tells() {
    let drawn = |ratio: &str| {
        let attribute = format!(r#"preserveAspectRatio="{ratio}""#);
        let (image, _) = raster(&image(BASELINE_JPEG, &attribute));
        [5, 35, 45, 75].map(|x| {
            let [r, _, b, a] = image.pixel(x, 20).unwrap();
            match a {
                0 => ' ',
                _ if r > b => 'r',
                _ => 'b',
            }
        })
    };
    assert_eq!(drawn(""), [' ', 'r', 'b', ' ']);
    assert_eq!(drawn("xMinYMid meet"), ['r', 'b', ' ', ' ']);
    assert_eq!(drawn("xMaxYMid"), [' ', ' ', 'r', 'b']);
    assert_eq!(drawn("xMidYMid slice"), ['r', 'r', 'b', 'b']);
}

#[test]
fn a_smaller_image_shows_the_mean_of_its_pixels() {
    let (image, _) = raster(&format!(
        r#"<image x="10" y="10" width="1" height="1" href="{BASELINE_JPEG}"/>"#
    ));
    assert_near(&image, 10, 10, [127, 0, 127, 255]);
}

#[test]
fn an_embedded_image_becomes_a_pdf_image_with_its_alpha_as_a_soft_mask() {
    let (ops, resources) = effects_pdf(&image(
        INTERLACED_PALETTE_PNG,
        r#"preserveAspectRatio="none""#,
    ));
    let [alpha, color] = resources.xobjects.as_slice() else {
        panic!("two images: {:?}", resources.xobjects);
    };
    assert_eq!(color.soft_mask, Some(0));
    assert_eq!(
        color.entries,
        " /Type /XObject /Subtype /Image /BitsPerComponent 8 /Width 10 /Height 9 /ColorSpace /DeviceRGB"
    );
    let PdfXObjectData::Image(alpha) = &alpha.data else {
        panic!("an image");
    };
    assert_eq!(alpha[..10], [255, 255, 255, 255, 255, 0, 0, 0, 0, 0]);
    assert!(ops.contains("80 0 0 -40 0 40 cm\n/X2 Do\n"), "{ops}");

    let (_, opaque) = effects_pdf(&image(BASELINE_JPEG, ""));
    assert_eq!(opaque.xobjects.len(), 1);
}

#[test]
fn images_that_are_not_embedded_or_are_damaged_give_a_notice() {
    let cut = &BASELINE_JPEG[..200];
    let huge = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUv////////8IBgAAAAAAAAA=";
    for uri in [
        "photo.png",
        "https://example.com/a.png",
        "data:image/gif;base64,R0lGODlh",
        cut,
        huge,
    ] {
        let (_, notices) = raster(&image(uri, ""));
        assert_eq!(notices, ["image"], "{uri}");
    }
}

/// A 32-bit `usize` cannot hold the number of pixels that this size gives.
#[test]
fn an_image_with_fewer_pixels_than_its_size_is_not_drawn() {
    let scene = Scene {
        width: 80.0,
        height: 40.0,
        view_box: None,
        baseline: None,
        items: vec![Item::Image {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 40.0,
            rgba_width: 65_537,
            rgba_height: 65_536,
            rgba: vec![255; 65_536 * 4],
            transform: Transform::identity(),
            opacity: 1.0,
        }],
    };
    let mut ops = String::new();
    let resources = emit_pdf_with_effects(&scene, &mut ops, None, 1 << 20, &|| true).unwrap();
    assert_eq!(resources.xobjects.len(), 0, "{ops}");
}
