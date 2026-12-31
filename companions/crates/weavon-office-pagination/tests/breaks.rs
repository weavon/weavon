//! `w:pageBreakBefore` and `w:br w:type="page"`.

mod common;

use common::{NEW, OLD, filler, kinds, layout, pages, place, rows, text, with};
use weavon_office_pagination::{Block, LineKind, Paragraph, SectionStart};

fn break_before() -> Paragraph {
    with(text(1), |keep| keep.break_before = true)
}

#[test]
fn page_breaks_before_make_no_blank_page() {
    let made = pages(NEW, vec![Block::Paragraph(break_before()); 5]);
    assert_eq!(
        layout(&made),
        [
            [(0, 0, 1)],
            [(1, 0, 1)],
            [(2, 0, 1)],
            [(3, 0, 1)],
            [(4, 0, 1)]
        ]
    );
}

#[test]
fn a_page_break_before_at_the_top_of_a_page_makes_no_page() {
    let after_break = vec![
        Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
        Block::Paragraph(break_before()),
    ];
    assert_eq!(layout(&pages(NEW, after_break)), [[(0, 0, 1)], [(1, 0, 1)]]);

    let after_section = vec![
        Block::Paragraph(text(1)),
        Block::Section(common::section(SectionStart::NextPage)),
        Block::Paragraph(break_before()),
    ];
    assert_eq!(
        layout(&pages(NEW, after_section)),
        [[(0, 0, 1)], [(2, 0, 1)]]
    );

    let mut after_full_page = filler(10);
    after_full_page.push(Block::Paragraph(break_before()));
    assert_eq!(pages(NEW, after_full_page).len(), 2);
}

#[test]
fn two_page_breaks_leave_the_page_between_them_empty() {
    let blocks = vec![Block::Paragraph(kinds(&[
        LineKind::TextThenBreak,
        LineKind::Break,
        LineKind::Text,
    ]))];
    let made = pages(NEW, blocks);
    assert_eq!(layout(&made), [[(0, 0, 1)], [(0, 1, 2)], [(0, 2, 3)]]);
    assert!(made.iter().all(|page| !page.blank));
}

#[test]
fn a_break_alone_stays_on_a_full_page() {
    let mut blocks = filler(10);
    blocks.push(Block::Paragraph(kinds(&[LineKind::Break, LineKind::Text])));
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made.len(), 2);
    assert_eq!(made[0][10], (10, 0, 1));
    assert_eq!(made[1], [(10, 1, 2)]);
}

#[test]
fn a_break_after_text_moves_with_its_text() {
    let mut blocks = filler(10);
    blocks.push(Block::Paragraph(kinds(&[
        LineKind::TextThenBreak,
        LineKind::Text,
    ])));
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made[1..], [[(10, 0, 1)], [(10, 1, 2)]]);
}

#[test]
fn the_lines_on_each_side_of_a_break_have_their_own_widow_control() {
    let mut lines = vec![LineKind::Text; 3];
    lines[2] = LineKind::TextThenBreak;
    lines.extend([LineKind::Text; 2]);
    let mut blocks = filler(8);
    blocks.push(Block::Paragraph(kinds(&lines)));
    let made = layout(&pages(NEW, blocks));
    assert_eq!(made[1..], [[(8, 0, 3)], [(8, 3, 5)]]);
}

#[test]
fn a_break_at_the_end_of_a_kept_paragraph_ends_the_chain() {
    let heading = with(kinds(&[LineKind::TextThenBreak]), |keep| keep.next = true);
    let blocks = vec![Block::Paragraph(heading), Block::Paragraph(text(2))];
    assert_eq!(layout(&pages(NEW, blocks)), [[(0, 0, 1)], [(1, 0, 2)]]);
}

#[test]
fn a_table_after_a_break_starts_at_the_top() {
    for compat in [OLD, NEW] {
        let blocks = vec![
            Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
            Block::Table(rows(&[10.0])),
        ];
        assert_eq!(place(&pages(compat, blocks), 1), (1, 0.0));
    }
}
