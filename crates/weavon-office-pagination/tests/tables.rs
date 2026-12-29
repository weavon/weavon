//! Tables on pages.

mod common;

use common::{LINE, NEW, filler, layout, pages, place, rows, spaced, text};
use weavon_office_pagination::{Block, Table};

fn below(count: usize, table: Table) -> Vec<Block> {
    let mut blocks = filler(count);
    blocks.push(Block::Table(table));
    blocks
}

#[test]
fn a_table_breaks_between_its_rows() {
    let made = pages(NEW, below(7, rows(&[LINE; 5])));
    assert_eq!(layout(&made)[0][7..], [(7, 0, 3)]);
    assert_eq!(layout(&made)[1], [(7, 3, 5)]);
}

#[test]
fn a_row_moves_as_a_whole() {
    let made = pages(NEW, below(7, rows(&[35.0, LINE])));
    assert_eq!(layout(&made)[1], [(7, 0, 2)]);
}

#[test]
fn a_page_repeats_the_header_rows() {
    let table = Table {
        header_rows: 2,
        ..rows(&[LINE; 20])
    };
    let made = pages(NEW, below(0, table));
    assert_eq!(layout(&made), [[(0, 0, 10)], [(0, 10, 18)], [(0, 18, 20)]]);
    assert_eq!(made[0].fragments[0].top, 0.0);
    assert_eq!(made[1].fragments[0].top, 20.0);
}

#[test]
fn a_header_row_that_moves_is_not_repeated() {
    let table = Table {
        header_rows: 2,
        ..rows(&[LINE; 3])
    };
    let made = pages(NEW, below(9, table));
    assert_eq!(layout(&made)[1], [(9, 1, 3)]);
    assert_eq!(made[1].fragments[0].top, 0.0);
}

#[test]
fn a_page_does_not_repeat_headers_that_leave_no_room() {
    let table = Table {
        header_rows: 1,
        ..rows(&[30.0, 80.0, 80.0, 60.0])
    };
    let made = pages(NEW, below(0, table));
    assert_eq!(
        layout(&made),
        [[(0, 0, 1)], [(0, 1, 2)], [(0, 2, 3)], [(0, 3, 4)]]
    );
    let tops: Vec<f64> = made.iter().map(|page| page.fragments[0].top).collect();
    assert_eq!(tops, [0.0, 0.0, 0.0, 30.0]);
}

#[test]
fn a_row_higher_than_a_page_starts_a_page() {
    let mut blocks = below(1, rows(&[250.0, LINE]));
    blocks.push(Block::Paragraph(text(1)));
    let made = pages(NEW, blocks);
    assert_eq!(
        layout(&made),
        [vec![(0, 0, 1)], vec![(1, 0, 1)], vec![(1, 1, 2), (2, 0, 1)]]
    );
}

#[test]
fn a_table_at_the_top_of_a_page_has_no_space_above() {
    let mut blocks = filler(9);
    blocks.push(Block::Paragraph(spaced(0.0, 30.0, 1)));
    blocks.push(Block::Table(rows(&[LINE])));
    assert_eq!(place(&pages(NEW, blocks), 10), (1, 0.0));
}
