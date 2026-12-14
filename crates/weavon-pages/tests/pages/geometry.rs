use weavon_pages::{PageBoxes, Point, Rect, Rotation, Transform2D};

use crate::common::{point, rect};

const ROTATIONS: [Rotation; 4] = [
    Rotation::Deg0,
    Rotation::Deg90,
    Rotation::Deg180,
    Rotation::Deg270,
];

fn assert_near(actual: Point, expected: Point, tolerance: f32) {
    let distance = (actual.x() - expected.x())
        .abs()
        .max((actual.y() - expected.y()).abs());
    assert!(
        distance <= tolerance,
        "{actual:?} is {distance} from {expected:?}"
    );
}

#[test]
fn a_point_or_a_rect_with_a_non_finite_coordinate_does_not_exist() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(Point::new(bad, 0.0), None);
        assert_eq!(Point::new(0.0, bad), None);
        assert_eq!(Rect::new(0.0, 0.0, bad, 1.0), None);
        assert_eq!(Rect::new(0.0, bad, 1.0, 1.0), None);
        assert_eq!(Transform2D::new([1.0, 0.0, 0.0, 1.0, bad, 0.0]), None);
    }
}

#[test]
fn a_rect_orders_its_corners() {
    let rect = rect(10.0, 40.0, -5.0, 20.0);
    assert_eq!(
        (rect.x0(), rect.y0(), rect.x1(), rect.y1()),
        (-5.0, 20.0, 10.0, 40.0)
    );
    assert_eq!(
        (rect.width(), rect.height(), rect.area()),
        (15.0, 20.0, 300.0)
    );
    assert_eq!(rect.center(), point(2.5, 30.0));
    assert_eq!(
        Rect::from_points(point(3.0, 1.0), point(1.0, 3.0)),
        crate::common::rect(1.0, 1.0, 3.0, 3.0)
    );
}

#[test]
fn rects_combine_and_compare() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    let b = rect(5.0, 0.0, 15.0, 10.0);
    assert_eq!(a.union(b), rect(0.0, 0.0, 15.0, 10.0));
    assert_eq!(a.intersect(b), Some(rect(5.0, 0.0, 10.0, 10.0)));
    assert_eq!(a.iou(b), 1.0 / 3.0);
    assert_eq!(a.iou(a), 1.0);

    let touching = rect(10.0, 0.0, 20.0, 10.0);
    assert_eq!(a.intersect(touching), Some(rect(10.0, 0.0, 10.0, 10.0)));
    assert_eq!(a.iou(touching), 0.0);
    assert_eq!(a.intersect(rect(11.0, 11.0, 12.0, 12.0)), None);

    let line = rect(1.0, 1.0, 1.0, 5.0);
    assert_eq!(line.iou(line), 0.0);

    assert!(a.contains_point(point(10.0, 0.0)));
    assert!(!a.contains_point(point(10.5, 0.0)));
    assert!(a.contains_rect(rect(2.0, 2.0, 10.0, 10.0)));
    assert!(!a.contains_rect(b));
}

#[test]
fn a_rotate_value_counts_modulo_360() {
    let cases = [
        (0, Some(Rotation::Deg0)),
        (90, Some(Rotation::Deg90)),
        (180, Some(Rotation::Deg180)),
        (270, Some(Rotation::Deg270)),
        (360, Some(Rotation::Deg0)),
        (450, Some(Rotation::Deg90)),
        (-90, Some(Rotation::Deg270)),
        (-180, Some(Rotation::Deg180)),
        (-450, Some(Rotation::Deg270)),
        (45, None),
        (-1, None),
        (i64::MIN, None),
    ];
    for (degrees, rotation) in cases {
        assert_eq!(Rotation::from_degrees(degrees), rotation, "{degrees}");
    }
    for rotation in ROTATIONS {
        assert_eq!(
            Rotation::from_degrees(i64::from(rotation.degrees())),
            Some(rotation)
        );
    }
}

#[test]
fn transforms_compose_in_pdf_order_and_invert() {
    let scale = Transform2D::new([2.0, 0.0, 0.0, 3.0, 0.0, 0.0]).unwrap();
    let shift = Transform2D::new([1.0, 0.0, 0.0, 1.0, 10.0, 20.0]).unwrap();
    let origin = point(1.0, 1.0);

    let scale_then_shift = scale.multiply(shift).unwrap();
    assert_eq!(
        scale_then_shift.transform_point(origin),
        Some(point(12.0, 23.0))
    );
    let shift_then_scale = shift.multiply(scale).unwrap();
    assert_eq!(
        shift_then_scale.transform_point(origin),
        Some(point(22.0, 63.0))
    );
    assert_eq!(scale_then_shift.determinant(), 6.0);
    assert_eq!(Transform2D::IDENTITY.multiply(shift), Some(shift));

    let skew = Transform2D::new([0.8, 0.6, -0.6, 0.8, 72.0, -30.0]).unwrap();
    let inverse = skew.invert().unwrap();
    for p in [point(0.0, 0.0), point(612.0, 792.0), point(-40.5, 13.25)] {
        let back = inverse
            .transform_point(skew.transform_point(p).unwrap())
            .unwrap();
        assert_near(back, p, 1e-4);
    }
    assert_eq!(
        Transform2D::new([1.0, 2.0, 2.0, 4.0, 0.0, 0.0])
            .unwrap()
            .invert(),
        None
    );
}

#[test]
fn a_transform_that_leaves_the_finite_range_gives_none() {
    let huge = Transform2D::new([f32::MAX, 0.0, 0.0, f32::MAX, 0.0, 0.0]).unwrap();
    assert_eq!(huge.transform_point(point(2.0, 0.0)), None);
    assert_eq!(huge.multiply(huge), None);
    let tiny = f32::MIN_POSITIVE / 8.0;
    let tiny = Transform2D::new([tiny, 0.0, 0.0, tiny, 0.0, 0.0]).unwrap();
    assert_eq!(tiny.invert(), None);
}

#[test]
fn a_transformed_rect_is_the_box_of_its_corners() {
    let quarter = Transform2D::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]).unwrap();
    assert_eq!(
        quarter.transform_rect(rect(1.0, 2.0, 4.0, 3.0)),
        Some(rect(-3.0, 1.0, -2.0, 4.0))
    );
    let turn = Transform2D::new([0.6, 0.8, -0.8, 0.6, 0.0, 0.0]).unwrap();
    let image = turn.transform_rect(rect(0.0, 0.0, 10.0, 10.0)).unwrap();
    assert_eq!(
        (image.x0(), image.y0(), image.x1(), image.y1()),
        (-8.0, 0.0, 6.0, 14.0)
    );
}

#[test]
fn the_visible_box_is_the_crop_box_inside_the_media_box() {
    let media = rect(0.0, 0.0, 612.0, 792.0);
    let boxes = PageBoxes::new(media);
    assert_eq!(boxes.crop(), media);
    assert_eq!(boxes.trim(), media);

    let boxes = boxes
        .with_crop(rect(-20.0, 30.0, 600.0, 900.0))
        .with_trim(rect(10.0, 40.0, 590.0, 780.0))
        .with_bleed(rect(-50.0, -50.0, 700.0, 900.0));
    assert_eq!(boxes.crop(), rect(0.0, 30.0, 600.0, 792.0));
    assert_eq!(boxes.trim(), rect(10.0, 40.0, 590.0, 780.0));
    assert_eq!(boxes.bleed(), media);
    assert_eq!(boxes.art(), boxes.crop());

    let outside = PageBoxes::new(media).with_crop(rect(700.0, 0.0, 800.0, 100.0));
    assert_eq!(outside.crop(), media);
    let edge = PageBoxes::new(media).with_crop(rect(612.0, 0.0, 700.0, 100.0));
    assert_eq!(edge.crop(), media);
}

#[test]
fn a_quarter_turn_swaps_the_display_size() {
    let boxes =
        PageBoxes::new(rect(0.0, 0.0, 842.0, 595.0)).with_crop(rect(21.0, 15.0, 821.0, 580.0));
    for (rotation, size) in [
        (Rotation::Deg0, (800.0, 565.0)),
        (Rotation::Deg90, (565.0, 800.0)),
        (Rotation::Deg180, (800.0, 565.0)),
        (Rotation::Deg270, (565.0, 800.0)),
    ] {
        assert_eq!(boxes.with_rotation(rotation).display_size(), size);
    }
}

#[test]
fn each_rotation_puts_the_crop_corners_on_the_display_corners() {
    let boxes =
        PageBoxes::new(rect(-100.0, -50.0, 900.0, 700.0)).with_crop(rect(36.0, 18.0, 648.0, 810.0));
    let (left, bottom, right, top) = (36.0, 18.0, 648.0, 700.0);
    let (w, h) = (612.0, 682.0);
    let corners = [
        (
            Rotation::Deg0,
            [
                ((left, top), (0.0, 0.0)),
                ((right, bottom), (w, h)),
                ((left, bottom), (0.0, h)),
            ],
        ),
        (
            Rotation::Deg90,
            [
                ((left, bottom), (0.0, 0.0)),
                ((left, top), (h, 0.0)),
                ((right, bottom), (0.0, w)),
            ],
        ),
        (
            Rotation::Deg180,
            [
                ((right, bottom), (0.0, 0.0)),
                ((left, top), (w, h)),
                ((left, bottom), (w, 0.0)),
            ],
        ),
        (
            Rotation::Deg270,
            [
                ((right, top), (0.0, 0.0)),
                ((right, bottom), (h, 0.0)),
                ((left, top), (0.0, w)),
            ],
        ),
    ];
    for (rotation, pairs) in corners {
        let to_display = boxes.with_rotation(rotation).pdf_to_display_transform();
        for ((x, y), (dx, dy)) in pairs {
            assert_eq!(
                to_display.transform_point(point(x, y)),
                Some(point(dx, dy)),
                "{rotation:?} ({x}, {y})"
            );
        }
    }
}

#[test]
fn pdf_and_display_space_round_trip_within_a_ten_thousandth_of_a_point() {
    let media_boxes = [
        rect(0.0, 0.0, 612.0, 792.0),
        rect(-306.0, -396.0, 306.0, 396.0),
        rect(-1000.0, 250.0, -100.0, 1500.0),
        rect(1234.5, -987.25, 2000.0, -10.75),
    ];
    for media in media_boxes {
        let crops = [
            None,
            Some(rect(
                media.x0() + 36.5,
                media.y0() + 18.25,
                media.x1() - 9.0,
                media.y1() - 72.0,
            )),
            Some(rect(
                media.x0() - 50.0,
                media.y0() + 100.0,
                media.x1() - 200.0,
                media.y1() + 40.0,
            )),
        ];
        for crop in crops {
            for rotation in ROTATIONS {
                let mut boxes = PageBoxes::new(media).with_rotation(rotation);
                if let Some(crop) = crop {
                    boxes = boxes.with_crop(crop);
                }
                let to_display = boxes.pdf_to_display_transform();
                let to_pdf = boxes.display_to_pdf_transform();
                assert_eq!(to_display.invert(), Some(to_pdf));
                assert_eq!(to_display.determinant().abs(), 1.0);

                let visible = boxes.crop();
                let (width, height) = boxes.display_size();
                let page = rect(0.0, 0.0, width, height);
                assert_eq!(to_display.transform_rect(visible), Some(page));
                for step_x in 0..=16 {
                    for step_y in 0..=16 {
                        let p = point(
                            visible.x0() + visible.width() * step_x as f32 / 16.0,
                            visible.y0() + visible.height() * step_y as f32 / 16.0,
                        );
                        let shown = to_display.transform_point(p).unwrap();
                        assert!(
                            page.contains_point(shown),
                            "{rotation:?} {p:?} -> {shown:?}"
                        );
                        assert_near(to_pdf.transform_point(shown).unwrap(), p, 1e-4);
                    }
                }
            }
        }
    }
}
