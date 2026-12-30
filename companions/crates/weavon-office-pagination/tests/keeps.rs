//! `w:keepNext` and chains of kept blocks.

mod common;

use common::{NEW, OLD, filler, kept, kinds, layout, pages, place, rows, text, with};
use weavon_office_pagination::{Block, LineKind, SectionStart};

fn after_filler(count: usize, blocks: impl IntoIterator<Item = Block>) -> Vec<Block> {
    let mut all = filler(count);
    all.extend(blocks);
    all
}

#[test]
fn a_heading_moves_to_the_page_of_its_text() {
    let blocks = after_filler(9, [Block::Paragraph(kept(1)), Block::Paragraph(text(3))]);
    for compat in [OLD, NEW] {
        let made = pages(compat, blocks.clone());
        assert_eq!(place(&made, 9), (1, 0.0));
        assert_eq!(place(&made, 10), (1, 10.0));
    }
}

#[test]
fn a_heading_stays_when_the_first_two_lines_have_room() {
    let blocks = after_filler(7, [Block::Paragraph(kept(1)), Block::Paragraph(text(6))]);
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made[0][7..], [(7, 0, 1), (8, 0, 2)]);
    assert_eq!(made[1], [(8, 2, 6)]);
}

#[test]
fn a_heading_moves_when_only_one_line_has_room() {
    let blocks = after_filler(8, [Block::Paragraph(kept(1)), Block::Paragraph(text(6))]);
    assert_eq!(layout(&pages(NEW, blocks))[1], [(8, 0, 1), (9, 0, 6)]);
    let one_line = with(text(6), |keep| keep.widow_control = false);
    let blocks = after_filler(8, [Block::Paragraph(kept(1)), Block::Paragraph(one_line)]);
    assert_eq!(layout(&pages(NEW, blocks))[0][8..], [(8, 0, 1), (9, 0, 1)]);
}

#[test]
fn a_heading_needs_all_of_a_kept_paragraph() {
    let whole = with(text(4), |keep| keep.lines = true);
    let blocks = after_filler(6, [Block::Paragraph(kept(1)), Block::Paragraph(whole)]);
    assert_eq!(layout(&pages(NEW, blocks))[1], [(6, 0, 1), (7, 0, 4)]);
}

#[test]
fn a_chain_moves_as_a_whole() {
    let blocks = after_filler(
        7,
        [
            Block::Paragraph(kept(1)),
            Block::Paragraph(kept(2)),
            Block::Paragraph(text(1)),
        ],
    );
    for compat in [OLD, NEW] {
        let made = layout(&pages(compat, blocks.clone()));
        assert_eq!(made[1], [(7, 0, 1), (8, 0, 2), (9, 0, 1)]);
    }
}

#[test]
fn a_chain_that_fits_stays() {
    let blocks = after_filler(
        6,
        [
            Block::Paragraph(kept(1)),
            Block::Paragraph(kept(2)),
            Block::Paragraph(text(1)),
        ],
    );
    assert_eq!(pages(NEW, blocks).len(), 1);
}

#[test]
fn a_chain_higher_than_a_page_moves_once_and_breaks_at_the_foot() {
    let mut blocks = filler(4);
    blocks.extend(vec![Block::Paragraph(kept(1)); 25]);
    for compat in [OLD, NEW] {
        let made = pages(compat, blocks.clone());
        let counts: Vec<usize> = made.iter().map(|page| page.fragments.len()).collect();
        assert_eq!(counts, [4, 10, 10, 5]);
    }
}

#[test]
fn a_document_of_kept_paragraphs_fills_each_page() {
    let made = pages(NEW, vec![Block::Paragraph(kept(1)); 1_000]);
    assert_eq!(made.len(), 100);
    assert!(made.iter().all(|page| page.fragments.len() == 10));
}

#[test]
fn the_last_two_lines_of_a_kept_paragraph_go_to_its_next_paragraph_in_mode_15() {
    let blocks = after_filler(4, [Block::Paragraph(kept(6)), Block::Paragraph(text(1))]);
    let made = layout(&pages(NEW, blocks.clone()));
    assert_eq!(made[0][4..], [(4, 0, 4)]);
    assert_eq!(made[1], [(4, 4, 6), (5, 0, 1)]);
    // An older mode moves the whole paragraph.
    let made = layout(&pages(OLD, blocks));
    assert_eq!(made[1], [(4, 0, 6), (5, 0, 1)]);
}

#[test]
fn a_kept_paragraph_of_three_lines_moves_as_a_whole_in_mode_15() {
    let blocks = after_filler(7, [Block::Paragraph(kept(3)), Block::Paragraph(text(1))]);
    assert_eq!(layout(&pages(NEW, blocks))[1], [(7, 0, 3), (8, 0, 1)]);
}

#[test]
fn a_kept_paragraph_without_a_next_block_stays() {
    let blocks = after_filler(9, [Block::Paragraph(kept(1))]);
    assert_eq!(pages(NEW, blocks).len(), 1);
}

#[test]
fn a_chain_ends_before_a_page_break() {
    let next = with(text(1), |keep| keep.break_before = true);
    let blocks = after_filler(9, [Block::Paragraph(kept(1)), Block::Paragraph(next)]);
    assert_eq!(place(&pages(NEW, blocks), 9).0, 0);

    let leading = kinds(&[LineKind::Break, LineKind::Text]);
    let blocks = after_filler(9, [Block::Paragraph(kept(1)), Block::Paragraph(leading)]);
    assert_eq!(place(&pages(NEW, blocks), 9).0, 0);

    let section = common::section(SectionStart::NextPage);
    let blocks = after_filler(
        9,
        [
            Block::Paragraph(kept(1)),
            Block::Section(section),
            Block::Paragraph(text(1)),
        ],
    );
    assert_eq!(place(&pages(NEW, blocks), 9).0, 0);
}

#[test]
fn a_caption_moves_to_the_page_of_its_table() {
    let blocks = after_filler(
        8,
        [Block::Paragraph(kept(1)), Block::Table(rows(&[15.0, 5.0]))],
    );
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made[1], [(8, 0, 1), (9, 0, 2)]);
}

#[test]
fn kept_rows_stay_with_the_block_after_them() {
    let mut table = rows(&[10.0, 10.0, 10.0]);
    table.rows[1].keep_next = true;
    table.rows[2].keep_next = true;
    let blocks = after_filler(7, [Block::Table(table), Block::Paragraph(text(1))]);
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made[0][7..], [(7, 0, 1)]);
    assert_eq!(made[1], [(7, 1, 3), (8, 0, 1)]);
}

#[test]
fn a_table_of_kept_rows_higher_than_a_page_moves_once() {
    let mut table = rows(&[10.0; 25]);
    for row in &mut table.rows {
        row.keep_next = true;
    }
    let made = layout(&pages(NEW, after_filler(4, [Block::Table(table)])));
    assert_eq!(made[1..], [[(4, 0, 10)], [(4, 10, 20)], [(4, 20, 25)]]);
}
