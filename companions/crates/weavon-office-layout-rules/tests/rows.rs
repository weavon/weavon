//! Row heights, merged cells and page breaks.

use weavon_office_layout_rules::CompatMode;
use weavon_office_layout_rules::table_layout::rows::{
    CellHeight, MergedCell, RowFlow, RowHeight, RowPiece, VerticalAlignment, grow_for_merged_cells,
    header_row_count, paginate, top_line,
};
use weavon_office_layout_rules::units::Twips;

fn cell(content: i64, top: i64, bottom: i64) -> CellHeight {
    CellHeight {
        content: Twips(content),
        margin_top: Twips(top),
        margin_bottom: Twips(bottom),
    }
}

/// The row, the page, the top and the height of each piece.
fn places(pieces: &[RowPiece]) -> Vec<(usize, usize, i64, i64)> {
    pieces
        .iter()
        .map(|piece| (piece.row, piece.page, piece.top.0, piece.height.0))
        .collect()
}

fn whole_row(height: i64) -> RowFlow<'static> {
    RowFlow {
        height: Twips(height),
        least: Twips(height),
        cant_split: true,
        ..RowFlow::default()
    }
}

#[test]
fn an_automatic_row_holds_its_line_and_its_tallest_cell() {
    let cells = [cell(240, 50, 60), cell(300, 0, 0)];
    assert_eq!(RowHeight::Auto.resolve(Twips(10), &cells), Twips(360));
}

#[test]
fn a_least_height_does_not_hold_the_line_and_the_margins() {
    let rule = RowHeight::AtLeast(Twips(500));
    assert_eq!(rule.resolve(Twips(10), &[cell(240, 50, 60)]), Twips(620));
    assert_eq!(rule.resolve(Twips(10), &[cell(700, 50, 60)]), Twips(820));
}

#[test]
fn an_exact_height_holds_all_but_the_bottom_margin() {
    let rule = RowHeight::Exact(Twips(509));
    assert_eq!(rule.resolve(Twips(10), &[cell(900, 50, 0)]), Twips(509));
    assert_eq!(rule.resolve(Twips(10), &[cell(900, 50, 60)]), Twips(569));
}

#[test]
fn the_line_above_counts_before_word_2013() {
    assert_eq!(top_line(CompatMode::WORD_2013, 4, 12), Twips(10));
    assert_eq!(top_line(CompatMode::WORD_2013, 0, 12), Twips(0));
    assert_eq!(top_line(CompatMode::WORD_2010, 4, 12), Twips(30));
    assert_eq!(top_line(CompatMode::WORD_2010, 12, 4), Twips(30));
}

#[test]
fn content_that_is_too_tall_starts_at_the_top() {
    for (alignment, offset) in [
        (VerticalAlignment::Top, 0),
        (VerticalAlignment::Center, 50),
        (VerticalAlignment::Bottom, 100),
    ] {
        assert_eq!(alignment.offset(Twips(100)), Twips(offset));
        assert_eq!(alignment.offset(Twips(-100)), Twips::ZERO);
    }
}

#[test]
fn the_last_row_of_a_merged_cell_grows() {
    let grown = |last| {
        let mut heights = [Twips(200), Twips(300), Twips(400)];
        let cell = MergedCell {
            first: 0,
            rows: 2,
            needed: Twips(800),
        };
        grow_for_merged_cells(
            &mut heights,
            &[RowHeight::Auto, last, RowHeight::Auto],
            &[cell],
        );
        heights.map(|height| height.0)
    };
    assert_eq!(grown(RowHeight::Auto), [200, 600, 400]);
    assert_eq!(grown(RowHeight::AtLeast(Twips(300))), [200, 600, 400]);
    assert_eq!(grown(RowHeight::Exact(Twips(300))), [200, 300, 400]);
}

#[test]
fn a_merged_cell_with_enough_room_changes_nothing() {
    let mut heights = [Twips(200), Twips(300)];
    let cell = MergedCell {
        first: 0,
        rows: 2,
        needed: Twips(500),
    };
    grow_for_merged_cells(&mut heights, &[RowHeight::Auto; 2], &[cell]);
    assert_eq!(heights, [Twips(200), Twips(300)]);
}

#[test]
fn a_row_that_may_not_split_moves_to_the_next_page() {
    let pieces = paginate(&[whole_row(300); 3], Twips(700), Twips(1000));
    assert_eq!(
        places(&pieces),
        [(0, 0, 0, 300), (1, 0, 300, 300), (2, 1, 0, 300)]
    );
}

#[test]
fn header_rows_repeat_on_each_later_page() {
    let header = RowFlow {
        header: true,
        ..whole_row(100)
    };
    let rows = [header, whole_row(500), whole_row(500), whole_row(500)];
    let pieces = paginate(&rows, Twips(700), Twips(1000));
    assert_eq!(
        places(&pieces),
        [
            (0, 0, 0, 100),
            (1, 0, 100, 500),
            (0, 1, 0, 100),
            (2, 1, 100, 500),
            (0, 2, 0, 100),
            (3, 2, 100, 500),
        ]
    );
    let repeated: Vec<bool> = pieces.iter().map(|piece| piece.repeated).collect();
    assert_eq!(repeated, [false, false, true, false, true, false]);
}

#[test]
fn only_leading_header_rows_repeat() {
    let header = RowFlow {
        header: true,
        ..whole_row(100)
    };
    let plain = whole_row(100);
    assert_eq!(header_row_count(&[header, header, plain, header]), 2);
    assert_eq!(header_row_count(&[plain, header]), 0);
    assert_eq!(header_row_count(&[header, header]), 0);
}

#[test]
fn header_rows_that_fill_the_page_do_not_repeat() {
    let header = RowFlow {
        header: true,
        ..whole_row(1000)
    };
    let pieces = paginate(&[header, whole_row(300)], Twips(1000), Twips(1000));
    assert_eq!(places(&pieces), [(0, 0, 0, 1000), (1, 1, 0, 300)]);
}

/// A row of 600 twips with one cell of three breaks, 20 twips before and after its text.
fn splitting(breaks: &[&[Twips]], room: i64, least: i64) -> Vec<RowPiece> {
    let row = RowFlow {
        height: Twips(600),
        least: Twips(least),
        lead: Twips(20),
        trail: Twips(20),
        breaks,
        ..RowFlow::default()
    };
    paginate(&[row], Twips(room), Twips(1000))
}

#[test]
fn a_row_splits_at_the_last_break_that_fits_with_its_bottom_margin() {
    let breaks = [Twips(260), Twips(500), Twips(580)];
    let split = |room| splitting(&[&breaks], room, 40);
    assert_eq!(places(&split(550)), [(0, 0, 0, 520), (0, 1, 0, 120)]);
    assert_eq!(places(&split(520)), [(0, 0, 0, 520), (0, 1, 0, 120)]);
    assert_eq!(places(&split(519)), [(0, 0, 0, 280), (0, 1, 0, 360)]);
    let cuts: Vec<Vec<Twips>> = split(550).into_iter().map(|piece| piece.cuts).collect();
    assert_eq!(cuts, [[Twips(500)], [Twips(580)]]);
}

#[test]
fn a_row_moves_whole_when_its_first_line_or_its_least_height_does_not_fit() {
    let breaks = [Twips(260), Twips(500), Twips(580)];
    assert_eq!(places(&splitting(&[&breaks], 279, 40)), [(0, 1, 0, 600)]);
    assert_eq!(places(&splitting(&[&breaks], 290, 300)), [(0, 1, 0, 600)]);
}

#[test]
fn each_cell_breaks_at_its_own_place() {
    let (short, tall) = (
        [Twips(200), Twips(400), Twips(600)],
        [Twips(350), Twips(700)],
    );
    let row = RowFlow {
        height: Twips(700),
        breaks: &[&short, &tall],
        ..RowFlow::default()
    };
    let pieces = paginate(&[row], Twips(500), Twips(1000));
    assert_eq!(places(&pieces), [(0, 0, 0, 400), (0, 1, 0, 350)]);
    let cuts: Vec<Vec<Twips>> = pieces.into_iter().map(|piece| piece.cuts).collect();
    assert_eq!(cuts, [[Twips(400), Twips(350)], [Twips(600), Twips(700)]]);
}

#[test]
fn a_row_moves_when_the_first_lines_of_one_cell_do_not_fit() {
    let (short, tall) = ([Twips(200), Twips(400)], [Twips(600)]);
    let row = RowFlow {
        height: Twips(600),
        breaks: &[&short, &tall],
        ..RowFlow::default()
    };
    assert_eq!(
        places(&paginate(&[row], Twips(500), Twips(1000))),
        [(0, 1, 0, 600)]
    );
}

#[test]
fn a_row_taller_than_a_page_splits_even_when_it_may_not() {
    let breaks: Vec<Twips> = (1..=15).map(|line| Twips(line * 100)).collect();
    let row = RowFlow {
        breaks: &[&breaks],
        ..whole_row(1500)
    };
    let pieces = paginate(&[row], Twips(500), Twips(1000));
    assert_eq!(places(&pieces), [(0, 1, 0, 1000), (0, 2, 0, 500)]);
}

#[test]
fn a_header_moves_with_the_first_body_row_when_both_fit_on_a_new_page() {
    let header = RowFlow {
        header: true,
        ..whole_row(100)
    };
    let rows = [header, header, whole_row(500), whole_row(500)];
    for room in [120, 300] {
        let pieces = paginate(&rows, Twips(room), Twips(1000));
        assert_eq!(
            places(&pieces),
            [
                (0, 1, 0, 100),
                (1, 1, 100, 100),
                (2, 1, 200, 500),
                (0, 2, 0, 100),
                (1, 2, 100, 100),
                (3, 2, 200, 500)
            ]
        );
    }
}

#[test]
fn negative_row_sizes_cannot_move_the_next_row_up() {
    let cells = [cell(-10, -20, -30)];
    assert_eq!(
        RowHeight::Exact(Twips(-40)).resolve(Twips(0), &cells),
        Twips(0)
    );
    assert_eq!(RowHeight::Auto.resolve(Twips(-5), &cells), Twips(0));
    let pieces = paginate(&[whole_row(-10), whole_row(10)], Twips(100), Twips(100));
    assert_eq!(places(&pieces), [(0, 0, 0, 0), (1, 0, 0, 10)]);
}

#[test]
fn minimum_height_reserves_the_top_margin_above_the_tallest_content() {
    let cells = [cell(200, 60, 0), cell(500, 0, 0)];
    let rule = RowHeight::AtLeast(Twips(400));
    assert_eq!(rule.resolve(Twips(30), &cells), Twips(590));
}
