//! EMU arithmetic, group transforms and boxes.

use crate::common::*;
use weavon_pptx_scene::WarningKind;
use weavon_pptx_scene::geometry::{Angle, Emu, Flip, GroupScale, Placement, Size, Xfrm};
use weavon_pptx_scene::scene::Content;
use weavon_pptx_scene::source::{Deck, Element};
use weavon_pptx_scene::units::NumberError;

fn turned(xfrm: Xfrm, degrees: i32) -> Xfrm {
    Xfrm {
        rotation: Angle::degrees(degrees),
        ..xfrm
    }
}

fn flipped(xfrm: Xfrm, horizontal: bool, vertical: bool) -> Xfrm {
    Xfrm {
        flip: Flip {
            horizontal,
            vertical,
        },
        ..xfrm
    }
}

#[test]
fn slide_sizes_have_the_points_that_powerpoint_shows() {
    let points = |size: Size| (size.width().points(), size.height().points());
    assert_eq!(points(Size::WIDESCREEN), (960.0, 540.0));
    assert_eq!(points(Size::STANDARD), (720.0, 540.0));
    assert_eq!(emu(Emu::PER_INCH).points(), 72.0);
    assert_eq!(emu(Emu::PER_POINT).points(), 1.0);
}

#[test]
fn a_length_reads_emu_and_units() {
    for (text, expected) in [
        ("914400", 914_400),
        ("-12700", -12_700),
        ("1in", 914_400),
        ("2.54cm", 914_400),
        ("25.4mm", 914_400),
        ("0.5pt", 6350),
        ("-1.5pt", -19_050),
        ("6pc", 914_400),
        ("6pi", 914_400),
        ("0.00001in", 9),
        (" 7 ", 7),
        ("27273042316900", 27_273_042_316_900),
        ("0.33333333333333333333333333333in", 304_800),
    ] {
        assert_eq!(Emu::parse(text), Ok(emu(expected)), "{text}");
    }
}

#[test]
fn a_bad_length_is_an_error_and_never_a_panic() {
    use NumberError::{Empty, Malformed, OutOfRange};
    for (text, expected) in [
        ("", Empty),
        ("   ", Empty),
        ("-", Malformed),
        ("abc", Malformed),
        ("1.", Malformed),
        ("1.2.3", Malformed),
        ("12furlong", Malformed),
        ("１２", Malformed),
        ("1e9", Malformed),
        ("--5", Malformed),
        ("27273042316901", OutOfRange),
        ("9223372036854775807", OutOfRange),
        ("9223372036854775807in", OutOfRange),
        ("-9223372036854775808", OutOfRange),
        ("99999999999999999999999999999999999999999", OutOfRange),
    ] {
        assert_eq!(Emu::parse(text), Err(expected), "{text}");
    }
}

#[test]
fn a_box_is_cut_at_the_edges_of_the_slide() {
    let slide = rect(0, 0, 1000, 500);
    let cases = [
        (rect(100, 100, 50, 50), Some(rect(100, 100, 50, 50))),
        (rect(-100, 400, 300, 300), Some(rect(0, 400, 200, 100))),
        (rect(-10, -10, 2000, 2000), Some(slide)),
        (rect(1000, 0, 50, 50), None),
        (rect(-50, 0, 50, 50), None),
        (rect(2000, 2000, 5, 5), None),
        (rect(200, 500, 100, 0), Some(rect(200, 500, 100, 0))),
        (rect(200, 501, 100, 0), None),
    ];
    for (source, expected) in cases {
        assert_eq!(source.clamp_to(slide), expected, "{source:?}");
    }
}

#[test]
fn a_group_scales_and_moves_its_children() {
    let group = GroupScale::new(rect(1000, 2000, 400, 200), Size::new(emu(800), emu(100)));
    let child = group.place(&at(1100, 2100, 200, 50));
    assert_eq!(child, at(200, 50, 400, 25));
}

#[test]
fn a_child_on_its_side_takes_the_scale_of_the_other_axis() {
    let group = GroupScale::new(rect(0, 0, 100, 100), Size::new(emu(300), emu(100)));
    let child = group.place(&turned(at(40, 30, 20, 40), 90));
    assert_eq!(child, turned(at(140, -10, 20, 120), 90));
    let bounds = Placement::on_slide(&child).bounds();
    assert_eq!(bounds, rect(90, 40, 120, 20));
    let upright = group.place(&turned(at(40, 30, 20, 40), 44));
    assert_eq!(upright.rect, rect(120, 30, 60, 40));
}

#[test]
fn a_child_box_with_no_size_has_no_scale() {
    let group = GroupScale::new(rect(10, 20, 0, 0), Size::new(emu(500), emu(500)));
    assert_eq!(group.place(&at(15, 40, 30, 30)), at(5, 20, 30, 30));
}

#[test]
fn a_quarter_turn_is_exact() {
    let own = |degrees| Placement::on_slide(&turned(at(100, 100, 300, 100), degrees)).bounds();
    assert_eq!(own(0), rect(100, 100, 300, 100));
    assert_eq!(own(90), rect(200, 0, 100, 300));
    assert_eq!(own(180), rect(100, 100, 300, 100));
    assert_eq!(own(270), rect(200, 0, 100, 300));
    assert_eq!(own(-90), own(270));
    assert_eq!(own(360 + 90), own(90));
    let odd = Placement::on_slide(&turned(at(0, 0, 3, 2), 90)).bounds();
    assert_eq!(odd, rect(0, -1, 3, 4));
}

#[test]
fn other_angles_have_the_smallest_box_around_the_drawing() {
    let own = |degrees, w, h| Placement::on_slide(&turned(at(0, 0, w, h), degrees)).bounds();
    assert_eq!(own(30, 2000, 1000), rect(-117, -434, 2234, 1868));
    assert_eq!(own(330, 2000, 1000), own(30, 2000, 1000));
    assert_eq!(
        own(45, 1_000_000, 1_000_000),
        rect(-207_107, -207_107, 1_414_214, 1_414_214)
    );
}

#[test]
fn a_child_moves_with_the_rotation_and_the_flips_of_its_group() {
    let child = at(0, 0, 100, 50);
    let place = |group: Xfrm| Placement::on_slide(&group).child(&child);
    let group = at(1000, 1000, 400, 200);

    assert_eq!(place(group).bounds(), rect(1000, 1000, 100, 50));
    let horizontal = place(flipped(group, true, false));
    assert_eq!(horizontal.bounds(), rect(1300, 1000, 100, 50));
    let vertical = place(flipped(group, false, true));
    assert_eq!(vertical.bounds(), rect(1000, 1150, 100, 50));
    let quarter = place(turned(group, 90));
    assert_eq!(quarter.bounds(), rect(1250, 900, 50, 100));
    assert_eq!(quarter.rotation(), Angle::degrees(90));
    let half = place(turned(group, 180));
    assert_eq!(half.bounds(), rect(1300, 1150, 100, 50));
}

#[test]
fn a_mirrored_group_turns_the_rotation_of_a_child_around() {
    let child = turned(at(0, 0, 100, 50), 30);
    let group = at(0, 0, 400, 200);
    let rotation = |group: Xfrm| Placement::on_slide(&group).child(&child).rotation();
    assert_eq!(rotation(group), Angle::degrees(30));
    assert_eq!(rotation(flipped(group, true, false)), Angle::degrees(330));
    assert_eq!(rotation(flipped(group, false, true)), Angle::degrees(330));
    assert_eq!(rotation(flipped(group, true, true)), Angle::degrees(30));
    let both = turned(flipped(group, true, false), 90);
    assert_eq!(rotation(both), Angle::degrees(60));
}

#[test]
fn nested_groups_with_a_flip_and_a_rotation_place_their_child() {
    let inner = group(
        flipped(at(100, 0, 100, 100), false, true),
        rect(0, 0, 50, 50),
        vec![text_box(at(0, 0, 10, 20), "Leaf")],
    );
    let outer = turned(flipped(at(1000, 1000, 400, 200), true, false), 90);
    let slide = slide(&deck(vec![group(outer, rect(0, 0, 200, 100), vec![inner])]));

    let outer = &slide.shapes[0];
    assert_eq!(outer.offset, rect(1000, 1000, 0, 0).origin);
    let inner = &children(outer)[0];
    assert_eq!((inner.offset.x, inner.size.width()), (emu(200), emu(200)));
    let leaf = &children(inner)[0];
    assert_eq!(leaf.size, Size::new(emu(40), emu(80)));
    assert_eq!(leaf.offset, rect(0, 0, 0, 0).origin);
    assert_eq!(leaf.visible, Some(rect(1100, 1060, 80, 40)));
}

#[test]
fn a_child_outside_the_box_of_its_group_has_no_negative_offset() {
    let source = group(
        at(1000, 1000, 100, 100),
        rect(0, 0, 100, 100),
        vec![
            text_box(at(-30, 10, 10, 10), "Left"),
            text_box(at(50, -5, 10, 10), "Top"),
        ],
    );
    let slide = slide(&deck(vec![source]));
    let Content::Group {
        child_origin,
        children,
    } = &slide.shapes[0].content
    else {
        panic!("not a group");
    };
    assert_eq!(*child_origin, rect(-30, -5, 0, 0).origin);
    assert_eq!(children[0].offset, rect(0, 15, 0, 0).origin);
    assert_eq!(children[1].offset, rect(80, 0, 0, 0).origin);
}

#[test]
fn a_drawing_outside_the_slide_is_not_visible() {
    let slide = slide(&deck(vec![
        text_box(at(-500, 0, 400, 100), "Outside"),
        text_box(at(12_000_000, 0, 400_000, 100), "Across"),
    ]));
    assert_eq!(slide.shapes[0].visible, None);
    assert_eq!(
        slide.shapes[1].visible,
        Some(rect(12_000_000, 0, 192_000, 100))
    );
}

#[test]
fn a_scale_that_leaves_the_range_stops_at_the_limit_with_a_warning() {
    let largest = Emu::MAX.get();
    let source = group(
        at(-largest, largest, largest, largest),
        rect(largest, -largest, 1, 1),
        vec![Element {
            xfrm: Some(turned(at(-largest, largest, largest, largest), 45)),
            ..text_box(at(0, 0, 1, 1), "Far")
        }],
    );
    let nested = group(
        turned(at(largest, largest, largest, largest), 211),
        rect(-largest, -largest, 1, 1),
        vec![source],
    );
    let kinds = warnings(&deck(vec![nested]));
    assert!(!kinds.is_empty());
    assert!(
        kinds
            .iter()
            .all(|kind| *kind == WarningKind::CoordinateRange)
    );
}

#[test]
fn each_combination_of_extreme_values_gives_a_result() {
    let values = [Emu::MIN.get(), -1, 0, 1, 12_192_000, Emu::MAX.get()];
    let angles = [0, 44, 45, 90, 179, 315, 359];
    let slide = rect(0, 0, 12_192_000, 6_858_000);
    let mut count = 0;
    for (x, y) in values.iter().flat_map(|x| values.map(|y| (*x, y))) {
        for (w, child_w) in values.iter().flat_map(|w| values.map(|c| (*w, c))) {
            for degrees in angles {
                let group = flipped(turned(at(x, y, w, w), degrees), true, false);
                let scale = GroupScale::new(rect(y, x, child_w, child_w), group.rect.size);
                let child = scale.place(&turned(at(y, x, w, child_w), degrees));
                let place = Placement::on_slide(&group).child(&child);
                if let Some(part) = place.bounds().clamp_to(slide) {
                    assert!(part.origin.x >= Emu::ZERO && part.right() <= slide.right());
                    assert!(part.origin.y >= Emu::ZERO && part.bottom() <= slide.bottom());
                }
                count += 1;
            }
        }
    }
    assert_eq!(count, 6 * 6 * 6 * 6 * 7);
}

#[test]
fn a_deck_with_no_usable_size_has_the_size_of_a_4_by_3_slide() {
    let zero = Size::new(emu(0), emu(6_858_000));
    let negative = Size::new(emu(-5), emu(6_858_000));
    for size in [None, Some(zero), Some(negative)] {
        let lowered = lowered(&Deck {
            size,
            ..Deck::default()
        });
        assert_eq!(lowered.scene.size, Size::STANDARD);
        assert_eq!(lowered.warnings[0].kind, WarningKind::SlideSize);
    }
}

#[test]
fn a_group_below_the_depth_limit_has_no_children() {
    let mut element = text_box(at(0, 0, 10, 10), "Deep");
    for _ in 0..100 {
        element = group(at(0, 0, 100, 100), rect(0, 0, 100, 100), vec![element]);
    }
    let lowered = lowered(&deck(vec![element]));
    let mut groups = 0;
    let mut next = lowered.scene.slides[0].shapes.first();
    while let Some(drawing) = next {
        groups += 1;
        next = children(drawing).first();
    }
    assert_eq!(groups, 33);
    let kinds: Vec<_> = lowered
        .warnings
        .iter()
        .map(|warning| warning.kind)
        .collect();
    assert_eq!(kinds, [WarningKind::GroupDepth]);
}

#[test]
fn decimal_lengths_round_at_half_an_emu() {
    assert_eq!(Emu::parse("0.0000005468066492in"), Ok(emu(1)));
    assert_eq!(Emu::parse("-0.0000005468066492in"), Ok(emu(-1)));
    assert_eq!(Emu::parse("0.0000005468066491in"), Ok(emu(0)));
    assert_eq!(Emu::parse("0.0000005468066491689in"), Ok(emu(1)));
    for bad in ["NaN", "inf", "-Infinity", "NaNpt", "1e20"] {
        assert_eq!(Emu::parse(bad), Err(NumberError::Malformed));
    }
}

#[test]
fn an_excessive_depth_setting_still_bounds_the_scene() {
    let mut item = text_box(at(0, 0, 1, 1), "Leaf");
    for _ in 0..70 {
        item = group(at(0, 0, 1, 1), rect(0, 0, 1, 1), vec![item]);
    }
    let limits = weavon_pptx_scene::Limits {
        max_group_depth: usize::MAX,
        ..Default::default()
    };
    let result = weavon_pptx_scene::lower(&deck(vec![item]), &limits).unwrap();
    assert_eq!(
        result.warnings.iter().map(|w| w.kind).collect::<Vec<_>>(),
        [WarningKind::GroupDepth]
    );
    assert!(!result.scene.to_canonical_json().contains("Leaf"));
}
