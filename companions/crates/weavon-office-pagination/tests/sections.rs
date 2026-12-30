//! Sections, headers and footers.

mod common;

use common::{
    NEW, OLD, document, filler, kinds, layout, pages, place, rows, section, spaced, text, with,
};
use weavon_office_pagination::{
    Block, Body, Document, LineKind, Page, PageKind, PageSetup, Paragraph, Section, SectionStart,
    StoryEnds, paginate,
};

const ALL_STARTS: [SectionStart; 4] = [
    SectionStart::NextPage,
    SectionStart::Continuous,
    SectionStart::EvenPage,
    SectionStart::OddPage,
];

fn numbered(start: SectionStart, number: u32) -> Section {
    Section {
        first_number: Some(number),
        ..section(start)
    }
}

/// A section with other headers on even pages, as `w:evenAndOddHeaders`
/// makes.
fn two_sided(start: SectionStart) -> Section {
    let mut section = section(start);
    section.page.headers.even = Some(0.0);
    section
}

/// One line, the section, one line.
fn split_by(section: Section) -> Vec<Block> {
    vec![
        Block::Paragraph(text(1)),
        Block::Section(section),
        Block::Paragraph(text(1)),
    ]
}

/// The number, the section and the blank mark of each page.
fn numbers(pages: &[Page]) -> Vec<(u32, usize, bool)> {
    pages
        .iter()
        .map(|page| (page.number, page.section, page.blank))
        .collect()
}

#[test]
fn a_next_page_section_starts_a_page() {
    let made = pages(NEW, split_by(section(SectionStart::NextPage)));
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, false)]);
    assert_eq!(layout(&made), [[(0, 0, 1)], [(2, 0, 1)]]);
}

#[test]
fn a_continuous_section_goes_on_below_the_text() {
    let made = pages(NEW, split_by(section(SectionStart::Continuous)));
    assert_eq!(numbers(&made), [(1, 0, false)]);
    assert_eq!(place(&made, 2), (0, 10.0));
}

#[test]
fn a_continuous_section_of_another_size_starts_a_page() {
    let mut landscape = section(SectionStart::Continuous);
    (landscape.page.width, landscape.page.height) = (100.0, 200.0);
    let made = pages(NEW, split_by(landscape));
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, false)]);
    assert_eq!(made[1].body.bottom, 200.0);
}

#[test]
fn a_continuous_section_gives_its_margins_to_the_next_page() {
    let mut narrow = section(SectionStart::Continuous);
    narrow.page.top = 30.0;
    narrow.page.bottom = 20.0;
    let mut blocks = split_by(narrow);
    blocks.extend(filler(9));
    let made = pages(NEW, blocks);
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, false)]);
    assert_eq!(
        made[0].body,
        Body {
            top: 0.0,
            bottom: 100.0
        }
    );
    assert_eq!(
        made[1].body,
        Body {
            top: 30.0,
            bottom: 80.0
        }
    );
    assert_eq!(made[0].fragments.len(), 10);
    assert_eq!(made[1].fragments.len(), 1);
}

#[test]
fn a_page_shows_the_header_of_its_first_section() {
    let mut blocks = Vec::new();
    for _ in 0..12 {
        blocks.push(Block::Section(section(SectionStart::Continuous)));
        blocks.push(Block::Paragraph(text(1)));
    }
    let made = pages(NEW, blocks);
    assert_eq!(numbers(&made), [(1, 1, false), (2, 11, false)]);
    assert_eq!(made[0].fragments.len(), 10);
}

#[test]
fn a_section_that_follows_a_continuous_one_counts_both() {
    let mut blocks = split_by(section(SectionStart::Continuous));
    blocks.push(Block::Section(section(SectionStart::NextPage)));
    blocks.push(Block::Paragraph(text(1)));
    assert_eq!(numbers(&pages(NEW, blocks)), [(1, 0, false), (2, 2, false)]);
}

#[test]
fn an_even_or_odd_section_adds_at_most_one_blank_page() {
    let made = pages(NEW, split_by(section(SectionStart::EvenPage)));
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, false)]);

    let made = pages(NEW, split_by(section(SectionStart::OddPage)));
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, true), (3, 1, false)]);
    assert_eq!(layout(&made), [vec![(0, 0, 1)], vec![], vec![(2, 0, 1)]]);
}

#[test]
fn a_new_page_number_applies_to_the_first_page_of_the_section() {
    let made = pages(NEW, split_by(numbered(SectionStart::NextPage, 7)));
    assert_eq!(numbers(&made), [(1, 0, false), (7, 1, false)]);

    let mut blocks = split_by(numbered(SectionStart::Continuous, 7));
    blocks.extend(filler(9));
    let made = pages(NEW, blocks);
    assert_eq!(numbers(&made), [(1, 0, false), (7, 1, false)]);

    let mut first = document(NEW, filler(11));
    first.section.first_number = Some(5);
    assert_eq!(
        numbers(&paginate(&first).unwrap()),
        [(5, 0, false), (6, 0, false)]
    );
}

#[test]
fn a_new_number_on_the_same_side_adds_a_blank_page_with_even_headers() {
    let restart = Section {
        first_number: Some(1),
        ..two_sided(SectionStart::NextPage)
    };
    let made = pages(NEW, split_by(restart));
    assert_eq!(numbers(&made), [(1, 0, false), (1, 1, true), (1, 1, false)]);
    let other_side = Section {
        first_number: Some(2),
        ..restart
    };
    assert_eq!(pages(NEW, split_by(other_side)).len(), 2);
    assert_eq!(
        pages(NEW, split_by(numbered(SectionStart::NextPage, 1))).len(),
        2
    );
}

#[test]
fn an_empty_paragraph_that_ends_a_section_needs_no_room() {
    for start in ALL_STARTS {
        let mut blocks = filler(10);
        blocks.push(Block::Paragraph(kinds(&[LineKind::Mark])));
        blocks.push(Block::Section(section(start)));
        blocks.push(Block::Paragraph(text(1)));
        let made = pages(NEW, blocks);
        assert_eq!(place(&made, 10).0, 0, "{start:?}");
        assert_eq!(
            made.iter().filter(|page| !page.blank).count(),
            2,
            "{start:?}"
        );
    }
}

#[test]
fn an_empty_paragraph_before_a_continuous_section_has_no_line() {
    let mark = Paragraph {
        spacing: common::spacing(4.0, 6.0),
        ..kinds(&[LineKind::Mark])
    };
    let blocks = vec![
        Block::Paragraph(spaced(0.0, 5.0, 1)),
        Block::Paragraph(mark.clone()),
        Block::Section(section(SectionStart::Continuous)),
        Block::Paragraph(text(1)),
    ];
    assert_eq!(place(&pages(NEW, blocks), 3), (0, 15.0));

    // Below a table only an older mode hides the line.
    let blocks = vec![
        Block::Table(rows(&[10.0])),
        Block::Paragraph(mark),
        Block::Section(section(SectionStart::Continuous)),
        Block::Paragraph(text(1)),
    ];
    assert_eq!(place(&pages(OLD, blocks.clone()), 3), (0, 10.0));
    // Mode 15 gives it 4 + 10 + 6 points.
    assert_eq!(place(&pages(NEW, blocks), 3), (0, 30.0));
}

#[test]
fn a_section_uses_the_page_that_a_page_break_opened() {
    let blocks = vec![
        Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
        Block::Paragraph(kinds(&[LineKind::Mark])),
        Block::Section(section(SectionStart::NextPage)),
        Block::Paragraph(text(1)),
    ];
    let made = pages(NEW, blocks);
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, false)]);
    assert_eq!(layout(&made)[1], [(1, 0, 1), (3, 0, 1)]);
    assert_eq!(place(&made, 3), (1, 0.0));
}

#[test]
fn a_section_does_not_use_a_page_with_text() {
    let blocks = vec![
        Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
        Block::Paragraph(text(1)),
        Block::Section(section(SectionStart::NextPage)),
        Block::Paragraph(text(1)),
    ];
    assert_eq!(pages(NEW, blocks).len(), 3);
    let blocks = vec![
        Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
        Block::Table(rows(&[10.0])),
        Block::Section(section(SectionStart::NextPage)),
        Block::Paragraph(text(1)),
    ];
    assert_eq!(pages(NEW, blocks).len(), 3);
}

#[test]
fn two_sections_without_text_between_them_use_one_page() {
    let mut blocks = split_by(section(SectionStart::NextPage));
    blocks.insert(1, Block::Section(section(SectionStart::NextPage)));
    assert_eq!(numbers(&pages(NEW, blocks)), [(1, 0, false), (2, 2, false)]);
}

#[test]
fn a_chain_ends_at_a_continuous_section() {
    let mut blocks = filler(9);
    blocks.push(Block::Paragraph(common::kept(1)));
    blocks.push(Block::Section(section(SectionStart::Continuous)));
    blocks.push(Block::Paragraph(text(2)));
    assert_eq!(place(&pages(NEW, blocks), 9).0, 0);
}

#[test]
fn a_higher_header_or_footer_makes_the_body_smaller() {
    let reach = |default| StoryEnds {
        default,
        ..StoryEnds::default()
    };
    let page = PageSetup {
        width: 200.0,
        height: 100.0,
        top: 20.0,
        bottom: 10.0,
        headers: reach(15.0),
        footers: reach(25.0),
    };
    assert_eq!(
        page.body(PageKind::Default),
        Body {
            top: 20.0,
            bottom: 75.0
        }
    );
    let higher = PageSetup {
        headers: reach(35.0),
        footers: reach(5.0),
        ..page
    };
    assert_eq!(
        higher.body(PageKind::Default),
        Body {
            top: 35.0,
            bottom: 90.0
        }
    );
    let fixed = PageSetup {
        top: -20.0,
        bottom: -10.0,
        ..higher
    };
    assert_eq!(
        fixed.body(PageKind::Default),
        Body {
            top: 20.0,
            bottom: 90.0
        }
    );
}

#[test]
fn title_and_even_pages_have_their_own_body() {
    let mut first = section(SectionStart::NextPage);
    first.page.headers = StoryEnds {
        default: 10.0,
        first: Some(50.0),
        even: Some(30.0),
    };
    let mut document = document(NEW, filler(25));
    document.section = first;
    let tops = |document: &Document| {
        let made = paginate(document).unwrap();
        made.iter().map(|page| page.body.top).collect::<Vec<_>>()
    };
    assert_eq!(tops(&document), [50.0, 30.0, 10.0, 30.0]);

    // Without a title page the first page is a normal odd page.
    document.section.page.headers.first = None;
    assert_eq!(tops(&document), [10.0, 30.0, 10.0]);

    // A footer of its own is sufficient for each kind.
    document.section.page.headers = StoryEnds::default();
    document.section.page.footers = StoryEnds {
        default: 0.0,
        first: Some(50.0),
        even: Some(30.0),
    };
    let made = paginate(&document).unwrap();
    let bottoms: Vec<f64> = made.iter().map(|page| page.body.bottom).collect();
    assert_eq!(bottoms, [50.0, 70.0, 100.0, 70.0]);
}

#[test]
fn a_continuous_section_shows_no_title_page_later() {
    let mut title = section(SectionStart::Continuous);
    title.page.headers.first = Some(50.0);
    let mut blocks = split_by(title);
    blocks.extend(filler(9));
    let made = pages(NEW, blocks);
    assert_eq!(made[1].body.top, 0.0);
    let mut title = section(SectionStart::NextPage);
    title.page.headers.first = Some(50.0);
    assert_eq!(pages(NEW, split_by(title))[1].body.top, 50.0);
}

#[test]
fn a_break_before_at_the_start_of_a_section_makes_no_page() {
    let before = with(text(1), |keep| keep.break_before = true);
    for start in [SectionStart::NextPage, SectionStart::EvenPage] {
        let mut blocks = split_by(section(start));
        blocks[2] = Block::Paragraph(before.clone());
        assert_eq!(pages(NEW, blocks).len(), 2);
    }
}

#[test]
fn an_odd_section_makes_an_even_page_that_a_page_break_opened_blank() {
    let blocks = |start| {
        vec![
            Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
            Block::Paragraph(kinds(&[LineKind::Mark])),
            Block::Section(section(start)),
            Block::Paragraph(text(1)),
        ]
    };
    let made = pages(NEW, blocks(SectionStart::OddPage));
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, true), (3, 1, false)]);
    let made = pages(NEW, blocks(SectionStart::EvenPage));
    assert_eq!(numbers(&made), [(1, 0, false), (2, 1, false)]);
}

#[test]
fn an_empty_paragraph_moves_to_the_body_of_the_section_that_uses_its_page() {
    let mut lower = section(SectionStart::NextPage);
    lower.page.top = 30.0;
    let blocks = vec![
        Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
        Block::Paragraph(kinds(&[LineKind::Mark])),
        Block::Section(lower),
        Block::Paragraph(text(1)),
    ];
    let made = pages(NEW, blocks);
    assert_eq!(place(&made, 1), (1, 30.0));
    assert_eq!(place(&made, 3), (1, 30.0));
}
