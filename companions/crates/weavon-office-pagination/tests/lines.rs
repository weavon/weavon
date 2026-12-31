//! Widow control and `w:keepLines`.

mod common;

use common::{NEW, filler, layout, pages, text, with};
use weavon_office_pagination::{Block, KeepRules};

/// The lines that stay, for a paragraph of 1 to 8 lines (the row) of which
/// 0 to 8 lines have room (the column).
const WIDOW_CONTROL: [[usize; 9]; 8] = [
    [0, 1, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 2, 2, 2, 2, 2, 2, 2],
    [0, 0, 0, 3, 3, 3, 3, 3, 3],
    [0, 0, 2, 2, 4, 4, 4, 4, 4],
    [0, 0, 2, 3, 3, 5, 5, 5, 5],
    [0, 0, 2, 3, 4, 4, 6, 6, 6],
    [0, 0, 2, 3, 4, 5, 5, 7, 7],
    [0, 0, 2, 3, 4, 5, 6, 6, 8],
];

#[test]
fn widow_control_leaves_two_lines_on_each_page() {
    let keep = KeepRules::default();
    for (row, count) in WIDOW_CONTROL.iter().zip(1..) {
        for (fitting, here) in row.iter().enumerate() {
            assert_eq!(
                keep.lines_here(fitting, count),
                *here,
                "{fitting} of {count}"
            );
        }
    }
}

#[test]
fn the_pages_follow_widow_control() {
    for (row, count) in WIDOW_CONTROL.iter().zip(1..) {
        for (room, here) in row.iter().enumerate() {
            let mut blocks = filler(10 - room);
            blocks.push(Block::Paragraph(text(count)));
            let made = pages(NEW, blocks);
            let lines_on = |page: usize| {
                let page = made.get(page).into_iter();
                page.flat_map(|page| &page.fragments)
                    .filter(|part| part.block == 10 - room)
                    .map(|part| part.lines.len())
                    .sum::<usize>()
            };
            let split = (lines_on(0), lines_on(1));
            assert_eq!(split, (*here, count - here), "{room} of {count}");
        }
    }
}

#[test]
fn a_paragraph_without_widow_control_leaves_one_line() {
    let keep = KeepRules {
        widow_control: false,
        ..KeepRules::default()
    };
    assert_eq!(keep.lines_here(1, 5), 1);
    assert_eq!(keep.lines_here(4, 5), 4);
    assert_eq!(keep.lines_here(0, 5), 0);
    let mut blocks = filler(9);
    blocks.push(Block::Paragraph(with(text(2), |keep| {
        keep.widow_control = false;
    })));
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made[1], [(9, 1, 2)]);
}

#[test]
fn kept_lines_move_as_a_whole() {
    let mut blocks = filler(4);
    blocks.push(Block::Paragraph(with(text(8), |keep| keep.lines = true)));
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made[0].len(), 4);
    assert_eq!(made[1], [(4, 0, 8)]);
}

#[test]
fn kept_lines_higher_than_a_page_start_a_page_and_then_split() {
    let mut blocks = filler(4);
    blocks.push(Block::Paragraph(with(text(21), |keep| keep.lines = true)));
    let made = layout(&pages(NEW, blocks));
    // The last page has two lines because widow control still applies.
    assert_eq!(
        made[1..],
        [vec![(4, 0, 10)], vec![(4, 10, 19)], vec![(4, 19, 21)]]
    );
}

#[test]
fn a_line_higher_than_a_page_is_alone_on_its_page() {
    let mut tall = text(1);
    tall.lines[0].height = 500.0;
    tall.lines[0].text = 500.0;
    let blocks = vec![
        Block::Paragraph(text(1)),
        Block::Paragraph(tall),
        Block::Paragraph(text(1)),
    ];
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made, [[(0, 0, 1)], [(1, 0, 1)], [(2, 0, 1)]]);
}

#[test]
fn only_the_text_of_the_last_line_must_fit() {
    let mut blocks = filler(9);
    let mut last = text(1);
    last.lines[0].height = 15.0;
    blocks.push(Block::Paragraph(last.clone()));
    assert_eq!(pages(NEW, blocks.clone()).len(), 1);

    last.lines[0].text = 10.02;
    blocks[9] = Block::Paragraph(last);
    assert_eq!(pages(NEW, blocks).len(), 2);
}
