//! The space between two paragraphs.

use weavon_office_pagination::{Above, Compat, ListId, ParagraphSpacing, Space, StyleId, WordMode};

const LARGER: Compat = Compat::new(Some(15), false);
const SUM: Compat = Compat::new(Some(15), true);
const OLD: Compat = Compat::new(None, false);

fn spacing(before: f64, after: f64) -> ParagraphSpacing {
    ParagraphSpacing {
        before: Space::Points(before),
        after: Space::Points(after),
        ..ParagraphSpacing::default()
    }
}

fn auto() -> ParagraphSpacing {
    ParagraphSpacing {
        before: Space::Auto,
        after: Space::Auto,
        ..ParagraphSpacing::default()
    }
}

fn between(above: ParagraphSpacing, next: ParagraphSpacing, compat: Compat) -> (f64, f64) {
    let gap = Above::Paragraph(above).gap(&next, compat);
    (gap.after, gap.before)
}

#[test]
fn the_mode_of_word_2013_starts_at_15() {
    let mode = |number| Compat::new(number, false).mode;
    assert_eq!(mode(None), WordMode::Before2013);
    assert_eq!(mode(Some(14)), WordMode::Before2013);
    assert_eq!(mode(Some(15)), WordMode::Since2013);
    assert_eq!(mode(Some(16)), WordMode::Since2013);
}

#[test]
fn two_paragraphs_have_the_larger_space() {
    assert_eq!(
        between(spacing(0.0, 6.0), spacing(12.0, 0.0), LARGER),
        (6.0, 6.0)
    );
    assert_eq!(
        between(spacing(0.0, 12.0), spacing(6.0, 0.0), LARGER),
        (12.0, 0.0)
    );
    assert_eq!(
        between(spacing(0.0, 8.0), spacing(8.0, 0.0), LARGER),
        (8.0, 0.0)
    );
}

#[test]
fn the_compatibility_option_adds_the_two_spaces() {
    assert_eq!(
        between(spacing(0.0, 6.0), spacing(12.0, 0.0), SUM),
        (6.0, 12.0)
    );
    assert_eq!(between(auto(), auto(), SUM), (5.0, 5.0));
}

#[test]
fn an_automatic_space_is_14_points() {
    assert_eq!(between(auto(), auto(), LARGER), (14.0, 0.0));
    assert_eq!(between(spacing(0.0, 20.0), auto(), LARGER), (20.0, 0.0));
    assert_eq!(between(spacing(0.0, 0.0), auto(), LARGER), (0.0, 14.0));
}

#[test]
fn one_list_has_no_automatic_space_between_its_paragraphs() {
    let item = |list| ParagraphSpacing {
        list: Some(ListId(list)),
        ..auto()
    };
    let written = ParagraphSpacing {
        before: Space::Points(3.0),
        ..item(1)
    };
    assert_eq!(between(item(1), item(1), LARGER), (0.0, 0.0));
    assert_eq!(between(item(1), written, LARGER), (0.0, 3.0));
    assert_eq!(between(item(1), item(2), LARGER), (14.0, 0.0));
    assert_eq!(between(auto(), auto(), LARGER), (14.0, 0.0));
    assert_eq!(between(item(1), item(1), SUM), (5.0, 5.0));
}

#[test]
fn contextual_spacing_removes_the_space_of_its_own_paragraph_next_to_the_same_style() {
    let plain = spacing(9.0, 8.0);
    let contextual = ParagraphSpacing {
        contextual: true,
        ..plain
    };
    let other_style = ParagraphSpacing {
        style: StyleId(1),
        ..contextual
    };
    assert_eq!(between(contextual, contextual, LARGER), (0.0, 0.0));
    assert_eq!(between(contextual, contextual, SUM), (0.0, 0.0));
    assert_eq!(between(contextual, other_style, LARGER), (8.0, 1.0));
    assert_eq!(between(plain, contextual, LARGER), (8.0, 0.0));
    // Only the part of the next space above the removed space of 8 stays.
    assert_eq!(between(contextual, plain, LARGER), (0.0, 1.0));
}

#[test]
fn the_document_start_keeps_a_written_space_and_drops_an_automatic_one() {
    let top = |next, compat| Above::DocumentStart.gap(&next, compat).total();
    assert_eq!(top(spacing(12.0, 0.0), LARGER), 12.0);
    assert_eq!(top(auto(), LARGER), 0.0);
    assert_eq!(top(auto(), SUM), 5.0);
}

#[test]
fn a_full_page_drops_the_space_before() {
    for compat in [LARGER, SUM, OLD] {
        assert_eq!(
            Above::FullPage.gap(&spacing(12.0, 0.0), compat).total(),
            0.0
        );
    }
}

#[test]
fn a_page_break_drops_the_space_before_only_since_word_2013() {
    let top = |previous, compat| {
        let gap = Above::PageBreak(previous).gap(&spacing(12.0, 0.0), compat);
        (gap.after, gap.before)
    };
    assert_eq!(top(None, LARGER), (0.0, 0.0));
    assert_eq!(top(None, OLD), (0.0, 12.0));
    // The space after the paragraph above stays on the page before.
    assert_eq!(top(Some(spacing(0.0, 5.0)), OLD), (0.0, 7.0));
    assert_eq!(top(Some(spacing(0.0, 15.0)), OLD), (0.0, 0.0));
}

#[test]
fn a_section_keeps_the_space_above_the_space_after_in_each_mode() {
    for compat in [LARGER, OLD] {
        let top = |previous| {
            Above::Section(previous)
                .gap(&spacing(12.0, 0.0), compat)
                .total()
        };
        assert_eq!(top(Some(spacing(0.0, 5.0))), 7.0);
        assert_eq!(top(None), 12.0);
    }
}

#[test]
fn a_table_takes_the_space_after_above_it_and_gives_none_below_it() {
    assert_eq!(
        Above::Paragraph(spacing(0.0, 8.0)).gap_to_table(LARGER),
        8.0
    );
    assert_eq!(Above::Paragraph(auto()).gap_to_table(LARGER), 14.0);
    assert_eq!(Above::FullPage.gap_to_table(LARGER), 0.0);
    let below = Above::Table.gap(&spacing(12.0, 0.0), LARGER);
    assert_eq!((below.after, below.before), (0.0, 12.0));
}

#[test]
fn a_space_below_zero_counts_as_none() {
    assert_eq!(
        between(spacing(0.0, -4.0), spacing(-9.0, 0.0), SUM),
        (0.0, 0.0)
    );
    assert_eq!(
        between(spacing(0.0, f64::NAN), spacing(3.0, 0.0), LARGER),
        (0.0, 3.0)
    );
}
