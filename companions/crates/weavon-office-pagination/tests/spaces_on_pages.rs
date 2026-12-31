//! The space between blocks and at the top of a page, on real pages.

mod common;

use common::{
    LINE, NEW, OLD, document, filler, kinds, layout, pages, place, rows, section, spaced, text,
};
use weavon_office_pagination::{
    Block, Compat, LineKind, Paragraph, ParagraphSpacing, SectionStart, Space, StyleId, paginate,
};

fn paragraphs(count: usize, paragraph: &Paragraph) -> Vec<Block> {
    vec![Block::Paragraph(paragraph.clone()); count]
}

#[test]
fn the_larger_space_saves_a_page() {
    // Four paragraphs need 4 x 15 + 3 x 10 = 90 points with the larger
    // space, and 4 x 15 + 3 x 20 = 120 points with the sum.
    let mut paragraph = spaced(10.0, 10.0, 1);
    paragraph.lines[0].height = 15.0;
    paragraph.lines[0].text = 15.0;
    let mut blocks = paragraphs(4, &paragraph);
    if let Block::Paragraph(first) = &mut blocks[0] {
        first.spacing.before = Space::Points(0.0);
    }
    assert_eq!(pages(NEW, blocks.clone()).len(), 1);
    assert_eq!(pages(Compat::new(Some(15), true), blocks).len(), 2);
}

#[test]
fn contextual_spacing_saves_a_page() {
    let mut paragraph = spaced(0.0, 10.0, 1);
    assert_eq!(pages(NEW, paragraphs(6, &paragraph)).len(), 2);
    paragraph.spacing.contextual = true;
    assert_eq!(pages(NEW, paragraphs(6, &paragraph)).len(), 1);
    paragraph.spacing.style = StyleId(2);
    let mut blocks = paragraphs(6, &paragraph);
    if let Block::Paragraph(third) = &mut blocks[2] {
        third.spacing.style = StyleId(3);
    }
    let made = pages(NEW, blocks);
    assert_eq!(place(&made, 1), (0, 10.0));
    assert_eq!(place(&made, 2), (0, 30.0));
    assert_eq!(place(&made, 3), (0, 50.0));
}

#[test]
fn the_document_start_keeps_the_space_before() {
    let made = pages(NEW, paragraphs(1, &spaced(12.0, 0.0, 1)));
    assert_eq!(place(&made, 0), (0, 12.0));
    let automatic = Paragraph {
        spacing: ParagraphSpacing {
            before: Space::Auto,
            ..ParagraphSpacing::default()
        },
        ..text(1)
    };
    assert_eq!(place(&pages(NEW, paragraphs(1, &automatic)), 0), (0, 0.0));
    assert_eq!(
        place(
            &pages(Compat::new(Some(15), true), paragraphs(1, &automatic)),
            0
        ),
        (0, 5.0)
    );
}

#[test]
fn a_full_page_drops_the_space_before() {
    for compat in [OLD, NEW] {
        let mut blocks = filler(10);
        blocks.push(Block::Paragraph(spaced(12.0, 0.0, 1)));
        assert_eq!(place(&pages(compat, blocks), 10), (1, 0.0));
    }
}

#[test]
fn a_space_before_that_does_not_fit_moves_the_paragraph() {
    let mut blocks = filler(9);
    blocks.push(Block::Paragraph(spaced(1.0, 0.0, 1)));
    assert_eq!(place(&pages(NEW, blocks), 9), (1, 0.0));
}

#[test]
fn the_space_after_needs_no_room_at_the_foot() {
    let mut blocks = filler(9);
    blocks.push(Block::Paragraph(spaced(0.0, 50.0, 1)));
    assert_eq!(pages(NEW, blocks).len(), 1);
}

#[test]
fn a_page_break_keeps_the_space_before_only_below_mode_15() {
    let blocks = vec![
        Block::Paragraph(Paragraph {
            spacing: common::spacing(0.0, 5.0),
            ..kinds(&[LineKind::TextThenBreak])
        }),
        Block::Paragraph(spaced(12.0, 0.0, 1)),
    ];
    assert_eq!(place(&pages(NEW, blocks.clone()), 1), (1, 0.0));
    assert_eq!(place(&pages(OLD, blocks), 1), (1, 7.0));
}

#[test]
fn a_leading_break_moves_the_space_before_below_mode_15() {
    let blocks = vec![
        Block::Paragraph(text(1)),
        Block::Paragraph(Paragraph {
            spacing: common::spacing(12.0, 0.0),
            ..kinds(&[LineKind::Break, LineKind::Text])
        }),
    ];
    let top = |compat| {
        let made = pages(compat, blocks.clone());
        assert_eq!(made.len(), 2);
        made[1].fragments[0].top
    };
    assert_eq!(top(NEW), 0.0);
    assert_eq!(top(OLD), 12.0);
}

#[test]
fn a_section_keeps_the_space_before_on_its_first_page() {
    for compat in [OLD, NEW] {
        let blocks = vec![
            Block::Paragraph(spaced(0.0, 5.0, 1)),
            Block::Section(section(SectionStart::NextPage)),
            Block::Paragraph(spaced(12.0, 0.0, 1)),
        ];
        assert_eq!(place(&pages(compat, blocks), 2), (1, 7.0));
    }
}

#[test]
fn a_table_has_the_space_after_above_it_and_the_space_before_below_it() {
    let blocks = vec![
        Block::Paragraph(spaced(0.0, 8.0, 1)),
        Block::Table(rows(&[LINE])),
        Block::Paragraph(spaced(12.0, 0.0, 1)),
    ];
    let made = pages(NEW, blocks);
    assert_eq!(place(&made, 1), (0, 18.0));
    assert_eq!(place(&made, 2), (0, 40.0));
}

#[test]
fn an_empty_paragraph_has_the_same_spaces_as_text() {
    let mut empty = spaced(6.0, 6.0, 1);
    empty.lines[0].kind = LineKind::Mark;
    let made = pages(NEW, paragraphs(4, &empty));
    let tops: Vec<f64> = (0..4).map(|block| place(&made, block).1).collect();
    assert_eq!(tops, [6.0, 22.0, 38.0, 54.0]);
}

#[test]
fn an_empty_document_has_one_page() {
    let made = pages(NEW, Vec::new());
    assert_eq!(layout(&made), [vec![]]);
    assert_eq!(made[0].number, 1);
}

#[test]
fn the_page_limit_is_an_error() {
    let mut limited = document(NEW, filler(11));
    limited.max_pages = 1;
    let error = paginate(&limited).unwrap_err();
    assert_eq!(error.limit, 1);
    assert_eq!(error.to_string(), "the document needs more than 1 pages");
    limited.max_pages = 2;
    assert_eq!(paginate(&limited).unwrap().len(), 2);
    limited.max_pages = 0;
    assert!(paginate(&limited).is_err());
}
