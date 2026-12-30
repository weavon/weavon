//! Page geometry and progress at the limits of the input.

mod common;

use common::{NEW, document, filler, kept, kinds, layout, pages, place, rows, spacing, text};
use weavon_office_pagination::{
    Above, Block, Compat, Gap, KeepRules, LineKind, NoteSplit, Notes, PageKind, PageSetup,
    SectionStart, Space, StoryEnds, paginate,
};

#[test]
fn invalid_page_lengths_leave_a_finite_ordered_body() {
    for height in [-1.0, f64::NAN, f64::INFINITY, 10.0] {
        let body = PageSetup {
            height,
            top: -20.0,
            bottom: f64::NAN,
            footers: StoryEnds {
                default: f64::INFINITY,
                ..Default::default()
            },
            ..Default::default()
        }
        .body(PageKind::Default);
        assert!(
            body.top >= 0.0
                && body.top <= body.bottom
                && body.bottom <= height.clamp(0.0, 10.0).max(0.0),
            "{body:?}"
        );
    }
}

#[test]
fn spaces_ignore_nonfinite_lengths_and_saturate_on_overflow() {
    let sum = Compat::new(Some(15), true);
    assert_eq!(
        Above::Paragraph(spacing(0.0, f64::INFINITY))
            .gap(&spacing(5.0, 0.0), sum)
            .total(),
        5.0
    );
    assert_eq!(
        Gap {
            after: f64::MAX,
            before: f64::MAX
        }
        .total(),
        f64::MAX
    );
    assert_eq!(
        Gap {
            after: f64::NAN,
            before: 4.0
        }
        .total(),
        4.0
    );
}

#[test]
fn additive_spacing_retains_the_next_paragraphs_own_space() {
    let mut previous = spacing(0.0, 8.0);
    previous.contextual = true;
    assert_eq!(
        Above::Paragraph(previous)
            .gap(&spacing(9.0, 0.0), Compat::new(Some(15), true))
            .total(),
        9.0
    );
}

#[test]
fn invalid_line_and_row_lengths_take_no_room() {
    let mut p = text(1);
    p.lines[0].height = f64::INFINITY;
    p.lines[0].text = f64::NAN;
    p.lines[0].notes.height = f64::INFINITY;
    let mut doc = document(
        NEW,
        vec![
            Block::Paragraph(p),
            Block::Table(rows(&[f64::INFINITY, -5.0])),
            Block::Paragraph(text(1)),
        ],
    );
    doc.max_pages = 2;
    let result = paginate(&doc).unwrap();
    assert_eq!(place(&result, 2), (0, 0.0));
}

#[test]
fn a_note_that_cannot_shrink_does_not_repeat_forever() {
    let mut p = text(1);
    p.lines[0].notes.height = f64::MAX;
    let mut doc = document(NEW, vec![Block::Paragraph(p)]);
    doc.max_pages = 3;
    let result = paginate(&doc).unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(result[1].note_area, f64::MAX);
}

#[test]
fn tolerance_does_not_consume_the_minimum_carried_note() {
    let mut blocks = filler(7);
    let mut p = text(1);
    p.lines[0].notes = Notes {
        height: 25.0,
        split: Some(NoteSplit {
            stays: 5.0,
            goes: 10.0,
            line: 0.0,
        }),
    };
    blocks.push(Block::Paragraph(p));
    let result = pages(NEW, blocks);
    assert_eq!(result[1].note_area, 10.0);
}

#[test]
fn text_after_an_internal_break_keeps_its_paragraph_spacing() {
    let mut p = kinds(&[LineKind::TextThenBreak, LineKind::Text]);
    p.spacing = spacing(0.0, 8.0);
    let result = pages(NEW, vec![Block::Paragraph(p), Block::Paragraph(text(1))]);
    assert_eq!(place(&result, 1), (1, 18.0));
}

#[test]
fn a_kept_paragraph_can_send_a_tail_from_its_second_page() {
    let result = pages(
        NEW,
        vec![Block::Paragraph(kept(20)), Block::Paragraph(text(1))],
    );
    assert_eq!(layout(&result)[2], [(0, 18, 20), (1, 0, 1)]);
}

#[test]
fn a_removed_space_still_covers_a_smaller_next_space() {
    let mut previous = spacing(0.0, 9.0);
    previous.contextual = true;
    let gap = Above::Paragraph(previous).gap(&spacing(4.0, 0.0), NEW);
    assert_eq!(gap.total(), 0.0);
}

#[test]
fn zero_height_pages_make_progress_on_kept_rows_and_lines() {
    let mut table = rows(&[10.0; 4]);
    table.header_rows = usize::MAX;
    for row in &mut table.rows {
        row.keep_next = true;
    }
    let mut doc = document(NEW, vec![Block::Table(table), Block::Paragraph(kept(4))]);
    doc.section.page.height = 0.0;
    doc.max_pages = 8;
    let result = paginate(&doc).unwrap();
    assert_eq!(result.len(), 8);
    assert!(
        result
            .iter()
            .all(|page| page.fragments.len() == 1 && page.fragments[0].lines.len() == 1)
    );
}

#[test]
fn a_split_note_reserves_the_space_after_its_last_bound_line() {
    let mut p = text(2);
    p.spacing.after = Space::Points(10.0);
    p.lines[0].notes = Notes {
        height: 100.0,
        split: Some(NoteSplit {
            stays: 5.0,
            goes: 10.0,
            line: 0.0,
        }),
    };
    let result = pages(NEW, vec![Block::Paragraph(p)]);
    assert_eq!(result[0].note_area, 70.0);
    assert_eq!(result[1].note_area, 30.0);
}

#[test]
fn only_kept_paragraphs_have_a_tail() {
    assert_eq!(KeepRules::default().tail_lines(4), None);
}

#[test]
fn a_page_with_no_even_header_uses_the_default() {
    assert_eq!(PageSetup::default().kind(2, false), PageKind::Default);
}

#[test]
fn line_fit_uses_the_page_tolerance() {
    for (extra, count) in [(0.005, 1), (0.02, 2)] {
        let result = pages(NEW, vec![Block::Table(rows(&[90.0, 10.0 + extra]))]);
        assert_eq!(result.len(), count);
    }
}

#[test]
fn a_page_that_cannot_hold_three_lines_takes_the_two_that_fit() {
    let mut doc = document(NEW, vec![Block::Paragraph(text(3))]);
    doc.section.page.height = 20.0;
    assert_eq!(layout(&paginate(&doc).unwrap())[0], [(0, 0, 2)]);
}

#[test]
fn a_kept_paragraph_still_avoids_a_single_last_line_on_an_empty_page() {
    let p = common::with(text(11), |keep| keep.lines = true);
    assert_eq!(
        layout(&pages(NEW, vec![Block::Paragraph(p)]))[0],
        [(0, 0, 9)]
    );
}

#[test]
fn old_word_modes_do_not_move_a_tail_to_a_third_page() {
    let result = pages(
        common::OLD,
        vec![Block::Paragraph(kept(20)), Block::Paragraph(text(1))],
    );
    assert_eq!(layout(&result)[1], [(0, 10, 20)]);
}

#[test]
fn an_internal_break_does_not_repeat_the_space_before_text() {
    let mut p = kinds(&[LineKind::TextThenBreak, LineKind::Text]);
    p.spacing = spacing(12.0, 0.0);
    let result = pages(common::OLD, vec![Block::Paragraph(p)]);
    assert_eq!(result[1].fragments[0].top, 0.0);
}

#[test]
fn a_section_can_restart_numbers_on_a_page_opened_by_a_break() {
    let mut section = common::section(SectionStart::NextPage);
    section.first_number = Some(9);
    let result = pages(
        NEW,
        vec![
            Block::Paragraph(kinds(&[LineKind::TextThenBreak])),
            Block::Section(section),
        ],
    );
    assert_eq!(result[1].number, 9);
}

#[test]
fn a_section_that_needs_an_even_page_skips_an_odd_page() {
    let mut blocks = filler(11);
    blocks.push(Block::Section(common::section(SectionStart::EvenPage)));
    let result = pages(NEW, blocks);
    assert!(result[2].blank);
    assert_eq!(result[3].number, 4);
}

#[test]
fn a_saturated_page_number_is_not_a_restart() {
    let mut section = common::section(SectionStart::NextPage);
    section.page.headers.even = Some(10.0);
    let mut doc = document(
        NEW,
        vec![Block::Paragraph(text(1)), Block::Section(section)],
    );
    doc.section.first_number = Some(u32::MAX);
    assert_eq!(paginate(&doc).unwrap().len(), 2);
}

#[test]
fn hidden_section_marks_retain_their_spacing_context() {
    let mut mark = kinds(&[LineKind::Mark]);
    mark.spacing = spacing(0.0, 8.0);
    let blocks = vec![
        Block::Paragraph(text(1)),
        Block::Paragraph(mark),
        Block::Section(common::section(SectionStart::Continuous)),
        Block::Paragraph(common::spaced(12.0, 0.0, 1)),
    ];
    assert_eq!(place(&pages(NEW, blocks), 3), (0, 14.0));
}

#[test]
fn visible_section_marks_keep_the_space_before_them() {
    let mut mark = kinds(&[LineKind::Mark]);
    mark.spacing = spacing(12.0, 0.0);
    let blocks = vec![
        Block::Paragraph(text(1)),
        Block::Paragraph(mark),
        Block::Section(common::section(SectionStart::NextPage)),
    ];
    assert_eq!(place(&pages(NEW, blocks), 1), (0, 22.0));
}

#[test]
fn the_chain_includes_the_space_above_a_table() {
    let mut blocks = filler(8);
    let mut p = kept(1);
    p.spacing = spacing(0.0, 5.0);
    blocks.extend([Block::Paragraph(p), Block::Table(rows(&[10.0]))]);
    assert_eq!(place(&pages(NEW, blocks), 8), (1, 0.0));
}

#[test]
fn a_chain_stops_at_the_break_inside_its_second_paragraph() {
    for kind in [LineKind::Break, LineKind::TextThenBreak] {
        let mut blocks = filler(8);
        let mut p = kinds(&[kind, LineKind::Text]);
        p.keep.next = true;
        blocks.extend([
            Block::Paragraph(kept(1)),
            Block::Paragraph(p),
            Block::Paragraph(text(2)),
        ]);
        assert_eq!(place(&pages(NEW, blocks), 8).0, 0);
    }
}

#[test]
fn a_chain_can_end_in_a_section_mark_on_a_full_page() {
    let mut blocks = filler(9);
    blocks.extend([
        Block::Paragraph(kept(1)),
        Block::Paragraph(kinds(&[LineKind::Mark])),
        Block::Section(common::section(SectionStart::NextPage)),
    ]);
    assert_eq!(place(&pages(NEW, blocks), 9).0, 0);
}

/// `above` lines and then a paragraph of `count` lines whose line `at` has
/// footnotes of the height `height` that split at each point.
fn below_a_note(
    above: usize,
    (at, count): (usize, usize),
    height: f64,
    change: impl FnOnce(&mut KeepRules),
) -> Vec<Vec<(usize, usize, usize)>> {
    let mut p = common::with(text(count), change);
    p.lines[at].notes = Notes {
        height,
        split: Some(NoteSplit {
            stays: 5.0,
            goes: 10.0,
            line: 0.0,
        }),
    };
    let blocks = vec![Block::Paragraph(text(above)), Block::Paragraph(p)];
    layout(&pages(NEW, blocks))
}

#[test]
fn a_kept_paragraph_moves_when_a_note_above_its_last_line_must_split() {
    let kept = |line| below_a_note(4, line, 60.0, |keep| keep.lines = true);
    assert_eq!(kept((0, 4))[1], [(1, 0, 4)]);
    assert_eq!(kept((0, 3))[1], [(1, 0, 3)]);
    assert_eq!(kept((3, 4))[0], [(0, 0, 4), (1, 0, 4)]);
    // Widow control alone keeps three lines on the page of the first part.
    let layout = below_a_note(4, (0, 3), 60.0, |_| ());
    assert_eq!(layout[0], [(0, 0, 4), (1, 0, 3)]);
}

#[test]
fn a_note_that_has_room_does_not_split_for_the_lines_below_it() {
    // The note has room below the first line, but not below the second one.
    let layout = below_a_note(1, (0, 5), 75.0, |_| ());
    assert_eq!(layout[..2], [vec![(0, 0, 1)], vec![(1, 0, 2)]]);
    // A note that has no room as a whole leaves room for the second line.
    let layout = below_a_note(1, (0, 5), 85.0, |_| ());
    assert_eq!(layout[0], [(0, 0, 1), (1, 0, 2)]);
}

#[test]
fn only_the_last_line_reserves_the_paragraphs_space_after() {
    let mut p = common::spaced(0.0, 50.0, 6);
    p.lines[0].notes.height = 20.0;
    p.keep.widow_control = false;
    let made = pages(NEW, vec![Block::Paragraph(p)]);
    assert_eq!(layout(&made)[0], [(0, 0, 5)]);
}

#[test]
fn a_chain_allows_room_for_space_above_notes() {
    let mut blocks = filler(6);
    let mut p = common::spaced(0.0, 10.0, 1);
    p.lines[0].notes.height = 15.0;
    blocks.extend([Block::Paragraph(kept(1)), Block::Paragraph(p)]);
    assert_eq!(place(&pages(NEW, blocks), 6).0, 1);
}

#[test]
fn an_automatic_break_after_empty_marks_closes_the_manual_break() {
    let mut blocks = vec![Block::Paragraph(kinds(&[LineKind::Break]))];
    blocks.extend(vec![Block::Paragraph(kinds(&[LineKind::Mark])); 12]);
    blocks.push(Block::Section(common::section(SectionStart::NextPage)));
    let result = pages(NEW, blocks);
    assert_eq!(result.len(), 4);
    assert_eq!(result[3].section, 1);
}

#[test]
fn a_kept_chain_restarts_after_a_manual_break_with_carried_notes() {
    let mut first = kinds(&[LineKind::TextThenBreak]);
    first.keep.next = true;
    first.lines[0].notes.height = 120.0;
    let next = common::with(text(7), |keep| keep.lines = true);
    let result = pages(
        NEW,
        vec![
            Block::Paragraph(first),
            Block::Paragraph(kept(1)),
            Block::Paragraph(next),
        ],
    );
    assert_eq!(place(&result, 1).0, 2);
}

#[test]
fn a_split_kept_paragraph_uses_the_room_above_continued_notes() {
    let mut p = common::with(text(24), |keep| keep.lines = true);
    p.lines[4].notes = Notes {
        height: 80.0,
        split: Some(NoteSplit {
            stays: 10.0,
            goes: 10.0,
            line: 10.0,
        }),
    };
    let result = pages(NEW, vec![Block::Paragraph(p)]);
    assert_eq!(layout(&result)[1], [(0, 5, 12)]);
}

#[test]
fn a_removed_contextual_space_does_not_reserve_footnote_room() {
    let mut p = common::spaced(0.0, 8.0, 1);
    p.spacing.contextual = true;
    p.lines[0].notes.height = 10.0;
    let mut blocks = filler(8);
    blocks.extend([Block::Paragraph(p), Block::Paragraph(text(1))]);
    assert_eq!(place(&pages(NEW, blocks), 8).0, 0);
}
