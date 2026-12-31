//! Page areas, columns, headers, section starts and page borders.

use weavon_office_layout_rules::numbers::NumberFormat;
use weavon_office_layout_rules::sections_headers::{
    BorderOffset, Column, ColumnSpec, Columns, GutterSide, HeaderKind, HeaderSet, PageArea,
    PageBorder, PageBorders, PageSetup, SectionPage, SectionStart, header_kind, page_label,
    resolve_header, section_page, section_page_with_facing_pages,
};
use weavon_office_layout_rules::units::Twips;

fn edges(area: PageArea) -> [i64; 4] {
    [area.left, area.top, area.right, area.bottom].map(|edge| edge.0)
}

/// A letter page with a left margin of 1000 and a right one of 2000 twips.
fn setup() -> PageSetup {
    PageSetup {
        left: Twips(1000),
        right: Twips(2000),
        ..PageSetup::default()
    }
}

#[test]
fn the_default_page_is_letter_with_margins_of_one_inch() {
    let area = PageSetup::default().margins(false);
    assert_eq!(edges(area), [1440, 1440, 10_800, 14_400]);
    assert_eq!((area.width(), area.height()), (Twips(9360), Twips(12_960)));
}

#[test]
fn mirrored_margins_change_sides_on_even_pages() {
    let mirrored = PageSetup {
        mirrored: true,
        ..setup()
    };
    assert_eq!(edges(mirrored.margins(false)), [1000, 1440, 10_240, 14_400]);
    assert_eq!(edges(mirrored.margins(true)), [2000, 1440, 11_240, 14_400]);
    assert_eq!(edges(setup().margins(true)), [1000, 1440, 10_240, 14_400]);
}

#[test]
fn the_gutter_adds_to_the_margin_at_the_binding() {
    let area = |gutter_side, mirrored, even| {
        let setup = PageSetup {
            gutter: Twips(300),
            gutter_side,
            mirrored,
            ..setup()
        };
        edges(setup.margins(even))
    };
    assert_eq!(
        area(GutterSide::Left, false, true),
        [1300, 1440, 10_240, 14_400]
    );
    assert_eq!(
        area(GutterSide::Right, false, false),
        [1000, 1440, 9940, 14_400]
    );
    assert_eq!(
        area(GutterSide::Top, false, false),
        [1000, 1740, 10_240, 14_400]
    );
    assert_eq!(
        area(GutterSide::Left, true, false),
        [1300, 1440, 10_240, 14_400]
    );
    assert_eq!(
        area(GutterSide::Left, true, true),
        [2000, 1440, 10_940, 14_400]
    );
}

#[test]
fn a_tall_header_or_footer_pushes_the_text() {
    let body = |header, footer| {
        let area = setup().body(false, Twips(header), Twips(footer));
        (area.top.0, area.bottom.0)
    };
    assert_eq!(body(0, 0), (1440, 14_400));
    assert_eq!(body(720, 720), (1440, 14_400));
    assert_eq!(body(1000, 900), (1720, 14_220));
}

#[test]
fn a_negative_margin_holds_its_place() {
    let fixed = PageSetup {
        top: Twips(-1440),
        bottom: Twips(-1000),
        ..setup()
    };
    let area = fixed.body(false, Twips(3000), Twips(3000));
    assert_eq!((area.top, area.bottom), (Twips(1440), Twips(14_840)));
}

#[test]
fn a_footer_ends_at_its_distance_from_the_bottom() {
    assert_eq!(setup().footer_top(Twips(500)), Twips(15_840 - 720 - 500));
}

fn places(columns: Columns<'_>, width: i64, right_to_left: bool) -> Vec<(i64, i64)> {
    (0..columns.count())
        .filter_map(|index| columns.column(index, Twips(width), right_to_left))
        .map(|Column { left, width }| (left.0, width.0))
        .collect()
}

#[test]
fn equal_columns_share_the_width_without_the_spaces() {
    let columns = |count| Columns::Equal {
        count,
        space: Twips(720),
    };
    assert_eq!(places(columns(1), 9360, false), [(0, 9360)]);
    assert_eq!(places(columns(0), 9360, false), [(0, 9360)]);
    assert_eq!(places(columns(2), 9360, false), [(0, 4320), (5040, 4320)]);
    assert_eq!(places(columns(2), 9360, true), [(5040, 4320), (0, 4320)]);
    assert_eq!(
        places(columns(3), 9361, false),
        [(0, 2640), (3360, 2641), (6721, 2640)]
    );
    assert_eq!(columns(2).column(2, Twips(9360), false), None);
}

#[test]
fn columns_can_have_their_own_widths() {
    let own = [(3000, 500), (5860, 0)].map(|(width, space)| ColumnSpec {
        width: Twips(width),
        space: Twips(space),
    });
    assert_eq!(
        places(Columns::Own(&own), 9360, false),
        [(0, 3000), (3500, 5860)]
    );
    assert_eq!(
        places(Columns::Own(&own), 9360, true),
        [(6360, 3000), (0, 5860)]
    );
}

#[test]
fn the_kind_of_a_header_depends_on_the_page() {
    use HeaderKind::{Default, Even, First};
    for (title, even_and_odd, first_page, number, kind) in [
        (true, true, true, 2, First),
        (false, true, true, 2, Even),
        (true, true, false, 2, Even),
        (true, true, false, 3, Default),
        (true, false, false, 2, Default),
        (false, false, true, 1, Default),
    ] {
        assert_eq!(header_kind(title, even_and_odd, first_page, number), kind);
    }
}

#[test]
fn a_section_takes_a_missing_header_from_the_section_before() {
    let sections = [
        HeaderSet {
            first: Some("cover"),
            even: None,
            default: Some("one"),
        },
        HeaderSet::default(),
        HeaderSet {
            default: Some("three"),
            ..HeaderSet::default()
        },
    ];
    assert_eq!(
        resolve_header(&sections, 1, HeaderKind::Default),
        Some("one")
    );
    assert_eq!(
        resolve_header(&sections, 2, HeaderKind::Default),
        Some("three")
    );
    assert_eq!(
        resolve_header(&sections, 2, HeaderKind::First),
        Some("cover")
    );
    assert_eq!(resolve_header(&sections, 2, HeaderKind::Even), None);
}

fn on_new_page(number: i64, blank_before: bool) -> SectionPage {
    SectionPage {
        number,
        blank_before,
        same_page: false,
    }
}

#[test]
fn a_section_starts_on_the_side_that_it_asks_for() {
    use SectionStart::{EvenPage, NextPage, OddPage};
    for (start, last, page) in [
        (NextPage, 1, on_new_page(2, false)),
        (EvenPage, 1, on_new_page(2, false)),
        (EvenPage, 2, on_new_page(4, true)),
        (OddPage, 2, on_new_page(3, false)),
        (OddPage, 1, on_new_page(3, true)),
    ] {
        assert_eq!(
            section_page(start, last, None, true),
            page,
            "{start:?} after {last}"
        );
    }
}

#[test]
fn a_section_can_set_its_first_number() {
    let page = |start, last| section_page(start, last, Some(1), true);
    assert_eq!(page(SectionStart::NextPage, 4), on_new_page(1, false));
    assert_eq!(page(SectionStart::OddPage, 2), on_new_page(1, false));
    assert_eq!(page(SectionStart::OddPage, 3), on_new_page(1, true));
}

#[test]
fn a_continuous_section_shares_the_page_when_the_size_is_the_same() {
    let page = |start, same_size| section_page(start, 4, None, same_size);
    let shared = SectionPage {
        number: 4,
        blank_before: false,
        same_page: true,
    };
    assert_eq!(page(SectionStart::Continuous, true), shared);
    assert_eq!(page(SectionStart::NextColumn, true), shared);
    assert_eq!(page(SectionStart::Continuous, false), on_new_page(5, false));
}

#[test]
fn a_page_label_uses_the_format_of_the_section() {
    assert_eq!(page_label(4, NumberFormat::LowerRoman), "iv");
}

#[test]
fn page_borders_count_from_the_text_or_the_page() {
    let line = |width, space| Some(PageBorder { width, space });
    let borders = |offset| PageBorders {
        offset,
        left: line(4, 4),
        top: line(8, 1),
        right: line(4, 24),
        bottom: None,
    };
    let text = PageArea {
        left: Twips(1440),
        top: Twips(1440),
        right: Twips(10_800),
        bottom: Twips(14_400),
    };
    let edges = |offset| edges(borders(offset).outer_edges(Twips(12_240), Twips(15_840), text));
    assert_eq!(edges(BorderOffset::Text), [1350, 1400, 11_290, 14_400]);
    assert_eq!(edges(BorderOffset::Page), [80, 20, 11_760, 15_840]);
}

#[test]
fn column_gaps_cannot_consume_more_than_the_text_area() {
    let columns = Columns::Equal {
        count: 3,
        space: Twips(i64::MAX),
    };
    assert_eq!(places(columns, 100, false), [(0, 0), (50, 0), (100, 0)]);
    let columns = Columns::Equal {
        count: 1,
        space: Twips(i64::MAX),
    };
    assert_eq!(places(columns, 100, false), [(0, 100)]);
    let own = [ColumnSpec {
        width: Twips(-20),
        space: Twips(-10),
    }; 2];
    assert_eq!(places(Columns::Own(&own), 100, false), [(0, 0), (0, 0)]);
}

#[test]
fn section_parity_does_not_depend_on_the_distance_between_numbers() {
    let page = section_page(SectionStart::OddPage, i64::MAX - 1, Some(i64::MIN), true);
    assert!(page.blank_before);
}

#[test]
fn extreme_borders_and_overlapping_margins_have_nonnegative_sizes() {
    let borders = PageBorders {
        offset: BorderOffset::Page,
        left: Some(PageBorder {
            width: 0,
            space: i64::MAX,
        }),
        ..PageBorders::default()
    };
    let area = borders.outer_edges(Twips(100), Twips(100), PageArea::default());
    assert_eq!(area.width(), Twips::ZERO);
    assert_eq!(
        setup().body(false, Twips(15000), Twips(15000)).height(),
        Twips::ZERO
    );
    assert_eq!(Twips::border(i64::MAX), Twips(i64::MAX));
    assert_eq!(Twips::half_border(i64::MAX), Twips(i64::MAX));
}

#[test]
fn restarted_numbers_keep_their_side_on_facing_pages() {
    let restart = |last, facing| {
        section_page_with_facing_pages(SectionStart::NextPage, last, Some(1), true, facing)
    };
    assert_eq!(restart(5, true), on_new_page(1, true));
    assert_eq!(restart(4, true), on_new_page(1, false));
    assert_eq!(restart(5, false), on_new_page(1, false));
}
