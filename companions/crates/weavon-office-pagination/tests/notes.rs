//! Footnotes at the foot of a page.

#![allow(clippy::unwrap_used, reason = "a helper of a test can panic")]

mod common;

use common::{NEW, document, filler, kept, layout, rows, section, text};
use weavon_office_pagination::{
    Block, Document, LineKind, NoteSplit, Notes, Page, Paragraph, SectionStart, paginate,
};

const SEPARATOR: f64 = 5.0;

/// One line with footnotes that do not split.
fn noted(height: f64) -> Paragraph {
    let mut paragraph = text(1);
    paragraph.lines[0].notes = Notes {
        height,
        split: None,
    };
    paragraph
}

/// Footnotes with lines of 4 points, of which two stay and two go on.
fn splitting(height: f64) -> Notes {
    let split = NoteSplit {
        stays: 8.0,
        goes: 8.0,
        line: 4.0,
    };
    Notes {
        height,
        split: Some(split),
    }
}

/// `count` lines of which the line `at` has footnotes that split.
fn splitting_at(at: usize, count: usize, height: f64) -> Paragraph {
    let mut paragraph = text(count);
    paragraph.lines[at].notes = splitting(height);
    paragraph
}

fn with_notes(blocks: Vec<Block>) -> Document {
    Document {
        note_separator: SEPARATOR,
        ..document(NEW, blocks)
    }
}

fn made(blocks: Vec<Block>) -> Vec<Page> {
    paginate(&with_notes(blocks)).unwrap()
}

fn areas(pages: &[Page]) -> Vec<f64> {
    pages.iter().map(|page| page.note_area).collect()
}

#[test]
fn a_footnote_takes_its_room_from_the_body() {
    let mut blocks = vec![Block::Paragraph(noted(25.0))];
    blocks.extend(filler(9));
    let pages = made(blocks);
    // 100 points less the notes of 25 and the separator of 5 hold 7 lines.
    assert_eq!(pages[0].fragments.len(), 7);
    assert_eq!(areas(&pages), [30.0, 0.0]);
}

#[test]
fn the_separator_counts_one_time_on_a_page() {
    let blocks = vec![Block::Paragraph(noted(10.0)); 3];
    assert_eq!(areas(&made(blocks)), [35.0]);
}

#[test]
fn a_reference_moves_with_a_note_that_does_not_fit() {
    let mut blocks = filler(8);
    blocks.push(Block::Paragraph(noted(10.0)));
    let pages = made(blocks);
    assert_eq!(layout(&pages)[1], [(8, 0, 1)]);
    assert_eq!(areas(&pages), [0.0, 15.0]);
}

#[test]
fn a_note_that_splits_fills_the_page_with_whole_lines() {
    let mut blocks = filler(6);
    blocks.push(Block::Paragraph(splitting_at(0, 1, 40.0)));
    blocks.push(Block::Paragraph(text(1)));
    let pages = made(blocks);
    // 100 - 70 - 5 = 25 points hold 6 lines of 4. The other 16 go on.
    assert_eq!(layout(&pages)[0][6], (6, 0, 1));
    assert_eq!(areas(&pages), [29.0, 21.0]);
    assert_eq!(layout(&pages)[1], [(7, 0, 1)]);
}

#[test]
fn a_split_leaves_the_least_height_on_each_page() {
    let areas_below = |lines: usize, height: f64| {
        let mut blocks = filler(lines);
        blocks.push(Block::Paragraph(splitting_at(0, 1, height)));
        areas(&made(blocks))
    };
    // 15 points hold three lines, and 5 points hold only one.
    assert_eq!(areas_below(7, 40.0), [17.0, 33.0]);
    assert_eq!(areas_below(8, 40.0), [0.0, 45.0]);
    // 25 points hold 6 of 7 lines, but two lines must go on.
    assert_eq!(areas_below(6, 28.0), [25.0, 13.0]);
    // Three lines do not split.
    assert_eq!(areas_below(8, 12.0), [0.0, 17.0]);
}

#[test]
fn a_note_without_a_line_height_splits_at_each_height() {
    let mut paragraph = splitting_at(0, 1, 40.0);
    if let Some(split) = &mut paragraph.lines[0].notes.split {
        split.line = 0.0;
    }
    let mut blocks = filler(6);
    blocks.push(Block::Paragraph(paragraph));
    let areas = areas(&made(blocks));
    assert!((areas[0] - 30.0).abs() < 0.02, "{areas:?}");
    assert!((areas.iter().sum::<f64>() - 50.0).abs() < 1e-9, "{areas:?}");
}

#[test]
fn widow_control_keeps_lines_below_a_note_that_splits() {
    let first = |at, count| {
        let mut blocks = filler(4);
        blocks.push(Block::Paragraph(splitting_at(at, count, 80.0)));
        let pages = made(blocks);
        (layout(&pages)[0][4], areas(&pages)[0])
    };
    // The second line stays with the first one. The notes get 35 points.
    assert_eq!(first(0, 5), ((4, 0, 2), 37.0));
    // The line 1 has a line above it and three below it.
    assert_eq!(first(1, 5), ((4, 0, 2), 37.0));
    // The last line stays with the one above it.
    assert_eq!(first(2, 4), ((4, 0, 4), 17.0));
    // Three lines stay together.
    assert_eq!(first(0, 3), ((4, 0, 3), 29.0));
}

#[test]
fn the_notes_of_a_bound_line_go_on() {
    let mut paragraph = splitting_at(0, 2, 90.0);
    paragraph.lines[1].notes = splitting(20.0);
    let pages = made(vec![Block::Paragraph(paragraph), Block::Paragraph(text(1))]);
    // 75 points hold 18 lines. The next page has the rest of 18 and the 20.
    assert_eq!(areas(&pages), [77.0, 43.0]);
}

#[test]
fn a_page_that_starts_with_a_note_does_not_split_another_one() {
    let blocks = vec![
        Block::Paragraph(splitting_at(0, 1, 100.0)),
        Block::Paragraph(splitting_at(0, 1, 80.0)),
    ];
    let pages = made(blocks);
    assert_eq!(areas(&pages), [89.0, 21.0, 85.0]);
    assert_eq!(layout(&pages), [vec![(0, 0, 1)], vec![], vec![(1, 0, 1)]]);
}

#[test]
fn a_note_higher_than_a_page_goes_on_over_pages_without_text() {
    let pages = made(vec![
        Block::Paragraph(noted(250.0)),
        Block::Paragraph(text(1)),
    ]);
    // The first page has room for 85 points of notes, each next one for 95.
    assert_eq!(areas(&pages), [90.0, 100.0, 75.0]);
    assert_eq!(layout(&pages), [vec![(0, 0, 1)], vec![], vec![(1, 0, 1)]]);
}

#[test]
fn notes_after_the_last_line_get_their_pages() {
    let pages = made(vec![Block::Paragraph(noted(250.0))]);
    assert_eq!(areas(&pages), [90.0, 100.0, 75.0]);
}

#[test]
fn above_a_footnote_the_space_after_and_the_full_line_must_fit() {
    let last = |after: f64, height: f64| {
        let mut last = common::spaced(0.0, after, 1);
        last.lines[0].height = height;
        let mut blocks = vec![Block::Paragraph(noted(15.0))];
        blocks.extend(filler(6));
        blocks.push(Block::Paragraph(last));
        made(blocks).len()
    };
    assert_eq!(last(0.0, 10.0), 1);
    assert_eq!(last(1.0, 10.0), 2);
    assert_eq!(last(0.0, 11.0), 2);
}

#[test]
fn a_chain_counts_the_footnotes_of_its_blocks() {
    let mut blocks = filler(6);
    blocks.push(Block::Paragraph(kept(1)));
    blocks.push(Block::Paragraph(noted(20.0)));
    assert_eq!(layout(&made(blocks))[1], [(6, 0, 1), (7, 0, 1)]);
    let mut blocks = filler(5);
    blocks.push(Block::Paragraph(kept(1)));
    blocks.push(Block::Paragraph(noted(20.0)));
    assert_eq!(made(blocks).len(), 1);
}

#[test]
fn a_table_row_brings_its_footnotes() {
    let mut table = rows(&[10.0; 3]);
    table.rows[2].notes = Notes {
        height: 30.0,
        split: None,
    };
    let mut blocks = filler(5);
    blocks.push(Block::Table(table));
    let pages = made(blocks);
    assert_eq!(layout(&pages)[1], [(5, 2, 3)]);
    assert_eq!(areas(&pages), [0.0, 35.0]);
}

#[test]
fn a_section_that_takes_over_a_page_keeps_the_notes_of_the_page() {
    let mut first = splitting_at(0, 1, 205.0);
    first.lines[0].kind = LineKind::TextThenBreak;
    let pages = made(vec![
        Block::Paragraph(first),
        Block::Section(section(SectionStart::NextPage)),
        Block::Paragraph(text(1)),
    ]);
    assert_eq!(areas(&pages), [89.0, 100.0, 31.0]);
    assert_eq!(pages[1].section, 1);
}

#[test]
fn a_page_with_no_room_for_notes_takes_them_all() {
    let mut document = with_notes(vec![Block::Paragraph(noted(500.0))]);
    document.section.page.height = 4.0;
    let pages = paginate(&document).unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(areas(&pages), [0.0, 505.0]);
}
