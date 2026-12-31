//! The place of anchored drawings and the text beside them.

use weavon_office_layout_rules::CompatMode;
use weavon_office_layout_rules::drawing_wrap::wrap::{
    Exclusion, Interval, LEAST_WIDTH, Wrap, WrapSide, free_parts, next_free_line,
};
use weavon_office_layout_rules::drawing_wrap::{
    Align, Anchor, Anchored, Distances, HorizontalBase, Page, Position, Rect, Size, VerticalBase,
};
use weavon_office_layout_rules::units::{Emu, Twips};

const INCH: i64 = 914_400;
const NEW: CompatMode = CompatMode::WORD_2013;
const OLD: CompatMode = CompatMode::WORD_2010;

/// A length in hundredths of an inch.
fn emu(hundredths: i64) -> Emu {
    Emu(hundredths * INCH / 100)
}

fn size(width: i64, height: i64) -> Size {
    Size {
        width: emu(width),
        height: emu(height),
    }
}

fn rect(left: i64, top: i64, right: i64, bottom: i64) -> Rect {
    Rect {
        left: emu(left),
        top: emu(top),
        right: emu(right),
        bottom: emu(bottom),
    }
}

/// A letter page with a left margin of 1 inch, a right one of 1.5, a top one of 2 and a bottom
/// one of 1.
fn page(even: bool) -> Page {
    Page {
        size: size(850, 1100),
        text: rect(100, 200, 700, 1000),
        even,
    }
}

const ANCHOR: Anchor = Anchor {
    column_left: Emu(4 * INCH),
    column_width: Emu(3 * INCH),
    character: Emu(5 * INCH),
    paragraph_top: Emu(6 * INCH),
    line_top: Emu(7 * INCH),
    line_height: Emu(INCH),
};

fn drawing(horizontal: (HorizontalBase, Position), vertical: (VerticalBase, Position)) -> Anchored {
    Anchored {
        size: size(100, 100),
        horizontal,
        vertical,
        wrap: Wrap::None { behind: false },
        distances: Distances::default(),
    }
}

/// The left edge and the top in hundredths of an inch.
fn placed(drawing: &Anchored, mode: CompatMode, even: bool) -> (i64, i64) {
    let place = drawing.place(mode, &page(even), &ANCHOR);
    assert_eq!(
        (place.width(), place.height()),
        (drawing.size.width, drawing.size.height)
    );
    (place.left.0 * 100 / INCH, place.top.0 * 100 / INCH)
}

const TOP: (VerticalBase, Position) = (VerticalBase::Page, Position::Offset(Emu(0)));
const LEFT: (HorizontalBase, Position) = (HorizontalBase::Page, Position::Offset(Emu(0)));

#[test]
fn a_horizontal_offset_counts_from_its_base() {
    for (base, odd, even) in [
        (HorizontalBase::Page, 0, 0),
        (HorizontalBase::Margin, 100, 100),
        (HorizontalBase::Column, 400, 400),
        (HorizontalBase::Character, 500, 500),
        (HorizontalBase::LeftMargin, 0, 0),
        (HorizontalBase::RightMargin, 700, 700),
        (HorizontalBase::InsideMargin, 0, 700),
        (HorizontalBase::OutsideMargin, 700, 0),
    ] {
        let drawing = drawing((base, Position::Offset(emu(25))), TOP);
        assert_eq!(placed(&drawing, NEW, false).0, odd + 25, "{base:?}");
        assert_eq!(placed(&drawing, NEW, true).0, even + 25, "{base:?}");
    }
}

#[test]
fn a_vertical_offset_counts_from_its_base() {
    for (base, odd, even) in [
        (VerticalBase::Page, 0, 0),
        (VerticalBase::Margin, 200, 200),
        (VerticalBase::Paragraph, 600, 600),
        (VerticalBase::Line, 700, 700),
        (VerticalBase::TopMargin, 0, 0),
        (VerticalBase::BottomMargin, 1000, 1000),
        (VerticalBase::InsideMargin, 0, 1000),
        (VerticalBase::OutsideMargin, 1000, 0),
    ] {
        let drawing = drawing(LEFT, (base, Position::Offset(emu(25))));
        assert_eq!(placed(&drawing, NEW, false).1, odd + 25, "{base:?}");
        assert_eq!(placed(&drawing, NEW, true).1, even + 25, "{base:?}");
    }
}

#[test]
fn an_alignment_uses_the_area_of_its_base() {
    for (align, odd, even) in [
        (Align::Start, (100, 200), (100, 200)),
        (Align::Center, (350, 550), (350, 550)),
        (Align::End, (600, 900), (600, 900)),
        (Align::Inside, (100, 200), (600, 900)),
        (Align::Outside, (600, 900), (100, 200)),
    ] {
        let position = Position::Align(align);
        let drawing = drawing(
            (HorizontalBase::Margin, position),
            (VerticalBase::Margin, position),
        );
        assert_eq!(placed(&drawing, NEW, false), odd, "{align:?}");
        assert_eq!(placed(&drawing, NEW, true), even, "{align:?}");
    }
}

#[test]
fn a_share_counts_from_the_start_of_the_base() {
    let half = Position::Percent(50_000);
    let drawing = drawing((HorizontalBase::Margin, half), (VerticalBase::Page, half));
    assert_eq!(placed(&drawing, NEW, false), (400, 550));
}

#[test]
fn a_drawing_with_text_around_it_stays_on_the_page() {
    let far = |offset| Anchored {
        wrap: Wrap::Square,
        ..drawing((HorizontalBase::Page, Position::Offset(emu(offset))), TOP)
    };
    assert_eq!(placed(&far(800), NEW, false).0, 750);
    assert_eq!(placed(&far(-50), NEW, false).0, 0);
    let in_front = Anchored {
        wrap: Wrap::None { behind: false },
        ..far(800)
    };
    assert_eq!(placed(&in_front, NEW, false).0, 800);
}

#[test]
fn a_drawing_that_follows_its_paragraph_stays_in_the_body_from_word_2013_on() {
    let low = |base, offset| Anchored {
        wrap: Wrap::Square,
        ..drawing(LEFT, (base, Position::Offset(emu(offset))))
    };
    let paragraph = VerticalBase::Paragraph;
    assert_eq!(placed(&low(paragraph, 350), NEW, false).1, 900);
    assert_eq!(placed(&low(paragraph, 350), OLD, false).1, 950);
    assert_eq!(placed(&low(paragraph, 600), OLD, false).1, 1000);
    assert_eq!(placed(&low(paragraph, -500), NEW, false).1, 200);
    assert_eq!(placed(&low(paragraph, -500), OLD, false).1, 100);
    assert_eq!(placed(&low(VerticalBase::Page, 1050), NEW, false).1, 1050);
}

/// A drawing from 3 to 5 inches across and from 2 to 4 inches down, with 0.1 inch above and
/// below it and 0.2 inch at its sides.
fn exclusion(wrap: Wrap, side: WrapSide) -> Exclusion<'static> {
    Exclusion {
        area: rect(300, 200, 500, 400),
        wrap,
        side,
        distances: Distances {
            top: emu(10),
            bottom: emu(10),
            left: emu(20),
            right: emu(20),
        },
        polygon: &[],
    }
}

/// The free parts of a line in a column from 1 to 7.5 inches, in hundredths of an inch.
fn free(top: i64, bottom: i64, exclusions: &[Exclusion<'_>]) -> Vec<(i64, i64)> {
    let column = Interval {
        left: emu(100),
        right: emu(750),
    };
    let mut parts = Vec::new();
    free_parts(
        emu(top),
        emu(bottom),
        column,
        exclusions,
        LEAST_WIDTH,
        &mut parts,
    );
    parts
        .iter()
        .map(|part| (part.left.0 * 100 / INCH, part.right.0 * 100 / INCH))
        .collect()
}

#[test]
fn a_line_that_does_not_meet_the_drawing_keeps_the_column() {
    let square = [exclusion(Wrap::Square, WrapSide::Both)];
    assert_eq!(free(170, 190, &square), [(100, 750)]);
    assert_eq!(free(410, 430, &square), [(100, 750)]);
    assert_eq!(free(170, 191, &square), [(100, 280), (520, 750)]);
    assert_eq!(free(409, 430, &square), [(100, 280), (520, 750)]);
}

#[test]
fn a_drawing_without_wrap_takes_no_room() {
    for behind in [false, true] {
        let none = [exclusion(Wrap::None { behind }, WrapSide::Both)];
        assert_eq!(free(250, 270, &none), [(100, 750)]);
    }
}

#[test]
fn the_side_chooses_where_the_text_goes() {
    for (side, parts) in [
        (WrapSide::Both, vec![(100, 280), (520, 750)]),
        (WrapSide::Left, vec![(100, 280)]),
        (WrapSide::Right, vec![(520, 750)]),
        (WrapSide::Largest, vec![(520, 750)]),
    ] {
        assert_eq!(
            free(250, 270, &[exclusion(Wrap::Square, side)]),
            parts,
            "{side:?}"
        );
    }
    let right = Exclusion {
        area: rect(400, 200, 600, 400),
        ..exclusion(Wrap::Square, WrapSide::Largest)
    };
    assert_eq!(free(250, 270, &[right]), [(100, 380)]);
}

#[test]
fn a_part_narrower_than_one_inch_takes_no_text() {
    let near = |left| Exclusion {
        area: rect(left, 200, 500, 400),
        ..exclusion(Wrap::Square, WrapSide::Both)
    };
    assert_eq!(free(250, 270, &[near(219)]), [(520, 750)]);
    assert_eq!(free(250, 270, &[near(220)]), [(100, 200), (520, 750)]);
}

#[test]
fn text_above_and_below_leaves_no_part() {
    let lines = [exclusion(Wrap::TopAndBottom, WrapSide::Both)];
    assert_eq!(free(250, 270, &lines), []);
    assert_eq!(free(170, 190, &lines), [(100, 750)]);
}

#[test]
fn a_tight_wrap_follows_the_outline_without_the_distances_above_and_below() {
    // A triangle with its corner at the top in the middle.
    let triangle = [(10_800, 0), (21_600, 21_600), (0, 21_600), (10_800, 0)];
    let tight = [Exclusion {
        polygon: &triangle,
        ..exclusion(Wrap::Tight, WrapSide::Both)
    }];
    assert_eq!(free(195, 200, &tight), [(100, 750)]);
    assert_eq!(free(280, 300, &tight), [(100, 330), (470, 750)]);
    assert_eq!(free(380, 420, &tight), [(100, 280), (520, 750)]);
    let box_only = [exclusion(Wrap::Tight, WrapSide::Both)];
    assert_eq!(free(195, 200, &box_only), [(100, 750)]);
    assert_eq!(free(280, 300, &box_only), [(100, 280), (520, 750)]);
}

#[test]
fn a_line_goes_below_the_drawings_that_leave_no_room() {
    let first = Exclusion {
        area: rect(120, 200, 740, 300),
        ..exclusion(Wrap::Square, WrapSide::Both)
    };
    let second = Exclusion {
        area: rect(100, 300, 700, 400),
        ..exclusion(Wrap::TopAndBottom, WrapSide::Both)
    };
    let column = Interval {
        left: emu(100),
        right: emu(750),
    };
    let mut parts = Vec::new();
    let mut line = |top, exclusions: &[Exclusion<'_>]| {
        next_free_line(
            emu(top),
            emu(20),
            column,
            exclusions,
            LEAST_WIDTH,
            &mut parts,
        )
        .0 * 100
            / INCH
    };
    assert_eq!(line(100, &[first, second]), 100);
    assert_eq!(line(200, &[first]), 310);
    assert_eq!(line(200, &[first, second]), 410);
    assert_eq!(parts, [column]);
}

#[test]
fn lengths_convert_without_loss() {
    assert_eq!(Twips(1440).to_emu(), Emu(INCH));
    assert_eq!(Emu(INCH).to_twips(), Twips(1440));
    assert_eq!(Emu(317).to_twips(), Twips(0));
    assert_eq!(Emu(318).to_twips(), Twips(1));
    assert_eq!(Emu(-318).to_twips(), Twips(-1));
    assert_eq!(Twips(-30).scale(1, 4), Twips(-8));
}

#[test]
fn through_wrap_leaves_the_open_part_of_a_u_shape_free() {
    let polygon = [
        (0, 0),
        (3600, 0),
        (3600, 18000),
        (18000, 18000),
        (18000, 0),
        (21600, 0),
        (21600, 21600),
        (0, 21600),
    ];
    let shape = Exclusion {
        area: rect(200, 100, 500, 400),
        polygon: &polygon,
        distances: Distances::default(),
        ..exclusion(Wrap::Through, WrapSide::Both)
    };
    assert_eq!(
        free(200, 220, &[shape]),
        [(100, 200), (250, 450), (500, 750)]
    );
    assert_eq!(free(340, 360, &[shape]), [(100, 200), (500, 750)]);
    assert_eq!(
        free(
            200,
            220,
            &[Exclusion {
                wrap: Wrap::Tight,
                ..shape
            }]
        ),
        [(100, 200), (500, 750)]
    );
}

#[test]
fn empty_shapes_and_lines_do_not_split_a_column() {
    let mut shape = exclusion(Wrap::Square, WrapSide::Both);
    shape.distances = Distances::default();
    assert_eq!(free(300, 300, &[shape]), [(100, 750)]);
    shape.area.right = shape.area.left;
    assert_eq!(free(250, 270, &[shape]), [(100, 750)]);
    let mut parts = Vec::new();
    let empty = Interval {
        left: emu(400),
        right: emu(400),
    };
    next_free_line(emu(250), emu(20), empty, &[shape], LEAST_WIDTH, &mut parts);
    assert!(parts.is_empty());
}

#[test]
fn negative_drawing_extents_collapse_at_the_anchor() {
    let size = Size {
        width: Emu(-1),
        height: Emu(i64::MIN),
    };
    let area = Rect::new(Emu(20), Emu(30), size);
    assert_eq!((area.right, area.bottom), (Emu(20), Emu(30)));
}

#[test]
fn a_line_can_clear_a_polygon_that_extends_below_the_box() {
    let polygon = [(0, 0), (21600, 0), (21600, 43200), (0, 43200)];
    let shape = Exclusion {
        area: rect(100, 200, 750, 400),
        polygon: &polygon,
        ..exclusion(Wrap::Tight, WrapSide::Both)
    };
    let column = Interval {
        left: emu(100),
        right: emu(750),
    };
    let mut parts = Vec::new();
    let line = next_free_line(emu(300), emu(20), column, &[shape], LEAST_WIDTH, &mut parts);
    assert_eq!(line, emu(600));
    assert_eq!(parts, [column]);
}
