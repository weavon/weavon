use weavon_pages::{
    MAX_DPI, OverlayBox, OverlayKind, OverlayOptions, Page, PageBoxes, PixelRect, Rect,
    RenderError, Rotation, rect_to_pixels, render_overlay_svg,
};

use crate::common::{Rng, page_number, rect};
use crate::xml;

const ROTATIONS: [Rotation; 4] = [
    Rotation::Deg0,
    Rotation::Deg90,
    Rotation::Deg180,
    Rotation::Deg270,
];

const DPIS: [f32; 3] = [72.0, 150.0, 300.0];

fn rotate_clockwise_y_down(x: f64, y: f64, degrees: u16) -> (f64, f64) {
    let (sin, cos) = match degrees {
        0 => (0.0, 1.0),
        90 => (1.0, 0.0),
        180 => (0.0, -1.0),
        _ => (-1.0, 0.0),
    };
    (x * cos + y * sin, x * sin - y * cos)
}

fn turned_box(edges: [f64; 4], degrees: u16) -> [f64; 4] {
    let [x0, y0, x1, y1] = edges;
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
        .map(|(x, y)| rotate_clockwise_y_down(x, y, degrees));
    let xs = corners.map(|corner| corner.0);
    let ys = corners.map(|corner| corner.1);
    let min = |values: [f64; 4]| values.into_iter().fold(f64::INFINITY, f64::min);
    let max = |values: [f64; 4]| values.into_iter().fold(f64::NEG_INFINITY, f64::max);
    [min(xs), min(ys), max(xs), max(ys)]
}

fn expected_display(crop: [f64; 4], pdf: [f64; 4], degrees: u16) -> Option<[f64; 4]> {
    let clipped = [
        pdf[0].max(crop[0]),
        pdf[1].max(crop[1]),
        pdf[2].min(crop[2]),
        pdf[3].min(crop[3]),
    ];
    if clipped[0] > clipped[2] || clipped[1] > clipped[3] {
        return None;
    }
    let page = turned_box(crop, degrees);
    let turned = turned_box(clipped, degrees);
    Some([
        turned[0] - page[0],
        turned[1] - page[1],
        turned[2] - page[0],
        turned[3] - page[1],
    ])
}

fn edges(rect: Rect) -> [f64; 4] {
    [rect.x0(), rect.y0(), rect.x1(), rect.y1()].map(f64::from)
}

fn covering(display: [f64; 4], dpi: f32, raster: (f64, f64)) -> PixelRect {
    let px = |v: f64| v * f64::from(dpi) / 72.0;
    let x0 = px(display[0]).floor().clamp(0.0, raster.0);
    let y0 = px(display[1]).floor().clamp(0.0, raster.1);
    let x1 = px(display[2]).ceil().clamp(0.0, raster.0);
    let y1 = px(display[3]).ceil().clamp(0.0, raster.1);
    PixelRect {
        x: x0 as u32,
        y: y0 as u32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    }
}

fn shifted_cropped_boxes(rotation: Rotation) -> PageBoxes {
    PageBoxes::new(rect(-200.0, -150.0, 412.0, 642.0))
        .with_crop(rect(-180.0, -120.5, 396.25, 610.0))
        .with_rotation(rotation)
}

fn quarter(rng: &mut Rng, low: f32, high: f32) -> f32 {
    let steps = ((high - low) * 4.0) as usize;
    low + rng.below(steps) as f32 / 4.0
}

fn pdf_boxes(seed: u64, count: usize) -> Vec<Rect> {
    let mut rng = Rng::new(seed);
    (0..count)
        .map(|_| {
            let x = quarter(&mut rng, -230.0, 420.0);
            let y = quarter(&mut rng, -160.0, 640.0);
            let w = quarter(&mut rng, 0.0, 180.0);
            let h = quarter(&mut rng, 0.0, 60.0);
            rect(x, y, x + w, y + h)
        })
        .collect()
}

#[test]
fn a_pdf_box_maps_to_display_space_on_each_rotation() {
    let crop = [-180.0, -120.5, 396.25, 610.0];
    let (mut inside, mut clipped, mut outside) = (0, 0, 0);
    for rotation in ROTATIONS {
        let boxes = shifted_cropped_boxes(rotation);
        for pdf in pdf_boxes(u64::from(rotation.degrees()), 200) {
            let expected = expected_display(crop, edges(pdf), rotation.degrees());
            let actual = boxes.pdf_rect_to_display(pdf).map(edges);
            match (actual, expected) {
                (Some(actual), Some(expected)) => {
                    for (a, e) in actual.into_iter().zip(expected) {
                        assert!((a - e).abs() < 1e-3, "{pdf:?} {rotation:?}: {a} != {e}");
                    }
                    let whole = boxes.pdf_to_display_transform().transform_rect(pdf);
                    if whole.map(edges) == Some(actual) {
                        inside += 1;
                    } else {
                        clipped += 1;
                    }
                }
                (None, None) => outside += 1,
                other => panic!("{pdf:?} {rotation:?}: {other:?}"),
            }
        }
    }
    assert!(inside > 500, "{inside} boxes are inside the crop box");
    assert!(clipped > 20, "{clipped} boxes reach past the crop box");
    assert!(outside > 5, "{outside} boxes are outside the crop box");
}

#[test]
fn rendered_boxes_and_pixel_rects_match_the_turned_geometry() {
    let crop = [-180.0, -120.5, 396.25, 610.0];
    let mut checked = 0;
    for rotation in ROTATIONS {
        let boxes = shifted_cropped_boxes(rotation);
        let page = Page::new(page_number(1), boxes);
        let (width, height) = boxes.display_size();
        let shown: Vec<(Rect, [f64; 4])> = pdf_boxes(7 + u64::from(rotation.degrees()), 128)
            .into_iter()
            .filter_map(|pdf| {
                let truth = expected_display(crop, edges(pdf), rotation.degrees())?;
                Some((boxes.pdf_rect_to_display(pdf)?, truth))
            })
            .collect();
        let overlays: Vec<OverlayBox> = shown
            .iter()
            .enumerate()
            .map(|(index, (display, _))| {
                OverlayBox::new(format!("b{index}"), OverlayKind::Paragraph, *display)
            })
            .collect();
        for dpi in DPIS {
            let scale = f64::from(dpi) / 72.0;
            let raster = (
                (f64::from(width) * scale).ceil(),
                (f64::from(height) * scale).ceil(),
            );
            let mut options = OverlayOptions::default();
            options.scale = dpi / 72.0;
            let svg = render_overlay_svg(&page, &overlays, &options).unwrap();
            let elements = xml::parse(&svg);
            let root = &elements[0];
            assert!((root.num("width") - f64::from(width) * scale).abs() < 0.01);
            assert!((root.num("height") - f64::from(height) * scale).abs() < 0.01);
            let rects: Vec<_> = elements
                .iter()
                .filter(|element| element.attr("data-locator").is_some())
                .collect();
            assert_eq!(rects.len(), shown.len());
            for (index, ((display, truth), element)) in shown.iter().zip(&rects).enumerate() {
                assert_eq!(
                    element.attr("data-locator"),
                    Some(format!("b{index}").as_str())
                );
                let drawn = [
                    element.num("x"),
                    element.num("y"),
                    element.num("x") + element.num("width"),
                    element.num("y") + element.num("height"),
                ];
                for (d, t) in drawn.into_iter().zip(truth) {
                    let error = (d * scale - t * scale).abs();
                    assert!(error < 0.01, "{rotation:?} at {dpi}: {error} px");
                }
                let pixels = rect_to_pixels(*display, (width, height), dpi).unwrap();
                assert_eq!(
                    pixels,
                    covering(*truth, dpi, raster),
                    "{rotation:?} at {dpi}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 1200, "only {checked} boxes were checked");
}

#[test]
fn a_box_on_the_pixel_grid_maps_to_exact_pixels() {
    for rotation in ROTATIONS {
        let boxes = PageBoxes::new(rect(-120.0, -48.0, 600.0, 840.0))
            .with_crop(rect(-96.0, -24.0, 576.0, 816.0))
            .with_rotation(rotation);
        let size = boxes.display_size();
        let mut rng = Rng::new(42 + u64::from(rotation.degrees()));
        for _ in 0..32 {
            let x = -96.0 + 12.0 * rng.below(50) as f32;
            let y = -24.0 + 12.0 * rng.below(60) as f32;
            let pdf = rect(x, y, x + 12.0 * (1 + rng.below(8)) as f32, y + 12.0);
            let display = boxes.pdf_rect_to_display(pdf).unwrap();
            for dpi in DPIS {
                let pixels = rect_to_pixels(display, size, dpi).unwrap();
                let exact = edges(display).map(|v| v * f64::from(dpi) / 72.0);
                let found = [
                    pixels.x,
                    pixels.y,
                    pixels.x + pixels.width,
                    pixels.y + pixels.height,
                ];
                for (f, e) in found.into_iter().zip(exact) {
                    assert!((f64::from(f) - e).abs() < 0.01, "{f} != {e}");
                }
            }
        }
    }
}

#[test]
fn a_box_past_the_page_is_clipped_to_the_raster() {
    let size = (612.0, 792.0);
    let overhang = rect(-10.0, 700.0, 700.0, 900.0);
    assert_eq!(
        rect_to_pixels(overhang, size, 150.0),
        Ok(PixelRect {
            x: 0,
            y: 1458,
            width: 1275,
            height: 192
        })
    );
    let outside = rect(650.0, 10.0, 700.0, 20.0);
    let pixels = rect_to_pixels(outside, size, 72.0).unwrap();
    assert_eq!((pixels.x, pixels.width), (612, 0));
    assert_eq!(
        rect_to_pixels(outside, (0.0, 0.0), 72.0),
        Ok(PixelRect::default())
    );
}

#[test]
fn a_bad_resolution_or_page_size_is_an_error() {
    let rect = rect(0.0, 0.0, 10.0, 10.0);
    for dpi in [0.0, -72.0, f32::NAN, f32::INFINITY, MAX_DPI + 1.0] {
        assert_eq!(
            rect_to_pixels(rect, (612.0, 792.0), dpi),
            Err(RenderError::InvalidOptions),
            "{dpi}"
        );
    }
    assert!(rect_to_pixels(rect, (612.0, 792.0), MAX_DPI).is_ok());
    for size in [
        (f32::NAN, 792.0),
        (612.0, f32::INFINITY),
        (-1.0, 792.0),
        (f32::MAX, 792.0),
    ] {
        assert_eq!(
            rect_to_pixels(rect, size, 300.0),
            Err(RenderError::InvalidPage { rule: None }),
            "{size:?}"
        );
    }
}
