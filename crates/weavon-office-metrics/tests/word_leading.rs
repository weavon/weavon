#![cfg(test)]
//! Compares the line rules with Word for Windows.
//!
//! The measured lengths are distances between baselines in PDF files that Word
//! exported. Word rounds each baseline in a PDF file to 1/600 inch, which is
//! 0.12 points.

#![allow(clippy::unwrap_used, reason = "a helper of a test can panic")]

mod common;

use std::num::NonZeroU16;

use common::{Font, Os2, arial};
use weavon_office_metrics::LineSpacing::{AtLeast, Exact, Multiple, Single};
use weavon_office_metrics::{
    Above, Compat, FontMetrics, LineBox, LineMetrics, LineSpacing, ParagraphSpacing, Space,
    office_family,
};

const PDF_ROUNDING: f64 = 0.13;
const WORD: Compat = Compat {
    no_leading: false,
    printer_dpi: None,
    no_html_spacing: false,
};

fn line_box(family: &str, size: f64, spacing: LineSpacing) -> LineBox {
    let line = office_family(family).unwrap().line;
    line.line_box(size, &WORD).spaced(spacing)
}

#[track_caller]
fn assert_near(computed: f64, measured: f64, tolerance: f64) {
    let error = (computed - measured).abs();
    assert!(
        error <= tolerance,
        "computed {computed:.4}, measured {measured}"
    );
}

#[test]
fn a_paragraph_has_the_line_pitch_of_word() {
    let auto = |line: f64| Multiple(line / 240.0);
    for (family, size, spacing, lines, measured) in [
        ("Aptos", 11.0, auto(259.0), 13, 173.9),
        ("Aptos", 12.0, auto(278.0), 10, 152.78),
        ("Arial", 12.0, Single, 13, 165.63),
        ("Arial", 12.0, auto(480.0), 11, 276.05),
        ("Arial", 11.0, AtLeast(18.0), 5, 72.0),
        ("Calibri", 11.0, Single, 12, 147.74),
        ("Calibri", 12.0, auto(259.0), 7, 94.8),
        ("Cambria", 11.0, auto(276.0), 7, 88.94),
        ("Courier New", 12.0, auto(480.0), 17, 435.05),
        ("Palatino Linotype", 12.0, auto(259.0), 8, 122.28),
        ("Times New Roman", 11.5, auto(236.0), 15, 182.07),
        ("Times New Roman", 12.0, Single, 10, 124.1),
        ("Times New Roman", 12.0, AtLeast(13.0), 7, 82.92),
        ("Times New Roman", 14.0, Exact(18.0), 7, 108.02),
        ("Verdana", 10.0, AtLeast(14.0), 9, 112.08),
    ] {
        let pitch = line_box(family, size, spacing).height();
        assert_near(pitch * f64::from(lines - 1), measured, PDF_ROUNDING);
    }
}

#[test]
fn the_baseline_is_at_the_place_of_word() {
    let (arial, times) = ("Arial", "Times New Roman");
    let (tight, loose) = (Multiple(234.0 / 240.0), Multiple(259.0 / 240.0));
    for (rule, first, [after, before], second, measured) in [
        (
            "a multiple above 1 adds space below the text",
            (times, 14.0, Multiple(1.15)),
            [10.0, 0.0],
            (times, 10.5, Single),
            25.2,
        ),
        (
            "a multiple above 1 adds space below the text",
            ("Calibri", 11.0, loose),
            [12.0, 36.0],
            ("Calibri", 22.0, loose),
            60.96,
        ),
        (
            "a multiple below 1 removes space above the text",
            (times, 11.5, Single),
            [2.0, 0.0],
            (times, 11.5, tight),
            14.88,
        ),
        (
            "a minimum height adds space above the text",
            ("Verdana", 16.0, AtLeast(21.0)),
            [16.0, 0.0],
            ("Verdana", 10.0, AtLeast(14.0)),
            31.32,
        ),
        (
            "a minimum height adds space above the text",
            (arial, 11.0, AtLeast(18.0)),
            [10.8, 19.5],
            (arial, 11.0, Single),
            32.04,
        ),
        (
            "the baseline of an exact height is at 80%",
            (times, 14.0, Multiple(1.15)),
            [10.0, 6.0],
            (times, 14.0, Exact(18.0)),
            29.78,
        ),
        (
            "the baseline of an exact height is at 80%",
            (times, 11.0, Exact(12.5)),
            [0.0, 0.0],
            (times, 11.0, Single),
            12.84,
        ),
        (
            "the external leading is above the text",
            (arial, 14.0, Single),
            [5.0, 9.0],
            (times, 12.0, Single),
            23.16,
        ),
    ] {
        let text = |(family, size, spacing)| line_box(family, size, spacing);
        let gap = between(
            spacing(Space::Points(0.0), Space::Points(after)),
            spacing(Space::Points(before), Space::Points(0.0)),
            &WORD,
        );
        let distance = text(first).below + gap + text(second).above;
        let error = (distance - measured).abs();
        assert!(
            error <= PDF_ROUNDING,
            "{rule}: computed {distance:.3}, measured {measured}"
        );
    }
}

fn metrics(font: &Font) -> LineMetrics {
    LineMetrics::of(&FontMetrics::parse(&font.build(), 0).unwrap())
}

fn parts(line: LineMetrics) -> [i32; 3] {
    [line.ascent, line.descent, line.leading]
}

fn os2(version: u16, selection: u16, typo: [i16; 3], win: [u16; 2]) -> Option<Os2> {
    Some(Os2 {
        version,
        weight: 400,
        selection,
        typo,
        win,
    })
}

#[test]
fn the_external_leading_is_the_part_of_hhea_that_win_does_not_cover() {
    assert_eq!(parts(metrics(&arial())), [1854, 434, 67]);

    let calibri = Font {
        hhea: [1536, -512, 452],
        os2: os2(3, 0x40, [1536, -512, 452], [1950, 550]),
        ..arial()
    };
    assert_eq!(parts(metrics(&calibri)), [1950, 550, 0]);

    let bookman = Font {
        hhea: [1929, -475, 0],
        os2: os2(1, 0x40, [1467, -461, 263], [1831, 473]),
        ..arial()
    };
    let line = metrics(&bookman);
    assert_eq!(parts(line), [1831, 473, 100]);
    let pitch = line.line_box(14.0, &WORD).spaced(Multiple(1.15)).height();
    let six_lines_in_word = 113.4;
    assert_near(pitch * 6.0, six_lines_in_word, PDF_ROUNDING);
}

#[test]
fn typo_metrics_apply_from_version_4_of_os2() {
    let aptos = Font {
        hhea: [1923, -577, 0],
        os2: os2(4, 0xC0, [1923, -577, 0], [2068, 563]),
        ..arial()
    };
    assert_eq!(parts(metrics(&aptos)), [1923, 577, 0]);

    let cambria_math = Font {
        hhea: [1595, -455, 353],
        os2: os2(3, 0xC0, [1593, -455, 353], [6383, 5045]),
        ..arial()
    };
    assert_eq!(parts(metrics(&cambria_math)), [6383, 5045, 0]);
}

#[test]
fn a_font_without_win_metrics_takes_hhea() {
    let without_os2 = Font {
        os2: None,
        ..arial()
    };
    assert_eq!(parts(metrics(&without_os2)), [1854, 434, 67]);
    let zero_win = Font {
        os2: os2(3, 0x40, [1491, -431, 307], [0, 0]),
        ..arial()
    };
    assert_eq!(parts(metrics(&zero_win)), [1854, 434, 67]);
}

#[test]
fn a_font_with_wrong_signs_has_no_negative_part() {
    let wrong = Font {
        hhea: [-1854, 434, -67],
        os2: None,
        ..arial()
    };
    assert_eq!(parts(metrics(&wrong)), [0, 0, 0]);
}

#[test]
fn no_leading_removes_only_the_external_leading() {
    let compat = Compat {
        no_leading: true,
        ..WORD
    };
    let height = |family: &str| {
        let line = office_family(family).unwrap().line;
        line.line_box(2048.0, &compat).height()
    };
    assert_near(height("Arial"), 1854.0 + 434.0, 1e-9);
    assert_near(height("Calibri"), 1950.0 + 550.0, 1e-9);
}

#[test]
fn printer_metrics_have_whole_dots() {
    let compat = Compat {
        printer_dpi: NonZeroU16::new(600),
        ..WORD
    };
    let line = office_family("Courier New").unwrap().line;
    let dot = 72.0 / 600.0;
    let exact = line.line_box(12.0, &WORD);
    assert_near(exact.above / dot, 83.25, 0.01);
    let rounded = line.line_box(12.0, &compat);
    assert_near(rounded.above / dot, 83.0, 1e-9);
    assert_near(rounded.below / dot, 30.0, 1e-9);
}

fn spacing(before: Space, after: Space) -> ParagraphSpacing {
    ParagraphSpacing {
        before,
        after,
        ..ParagraphSpacing::default()
    }
}

fn between(previous: ParagraphSpacing, next: ParagraphSpacing, compat: &Compat) -> f64 {
    let above = Above::Paragraph {
        spacing: previous,
        same_style: true,
    };
    next.space_above(above, compat)
}

const FIXED: Compat = Compat {
    no_html_spacing: true,
    ..WORD
};

#[test]
fn the_larger_space_counts_unless_the_document_turns_it_off() {
    use Space::{Auto, Points};
    let own = |points| spacing(Points(points), Points(points));
    assert_eq!(between(own(6.0), own(19.5), &WORD), 19.5);
    assert_eq!(between(own(19.5), own(6.0), &WORD), 19.5);
    assert_eq!(between(own(6.0), own(19.5), &FIXED), 25.5);

    let auto = spacing(Auto, Auto);
    assert_eq!(between(auto, auto, &WORD), 14.0);
    assert_eq!(between(auto, auto, &FIXED), 10.0);
}

#[test]
fn contextual_spacing_removes_only_the_space_of_its_own_paragraph() {
    let plain = spacing(Space::Points(4.0), Space::Points(9.0));
    let contextual = ParagraphSpacing {
        contextual: true,
        ..plain
    };
    assert_eq!(between(contextual, contextual, &WORD), 0.0);
    assert_eq!(between(contextual, plain, &WORD), 4.0);
    assert_eq!(between(plain, contextual, &WORD), 9.0);
    let different_style = Above::Paragraph {
        spacing: contextual,
        same_style: false,
    };
    assert_eq!(contextual.space_above(different_style, &WORD), 9.0);
}

#[test]
fn two_list_items_have_no_automatic_space() {
    let item = ParagraphSpacing {
        list_item: true,
        ..spacing(Space::Auto, Space::Auto)
    };
    let text = spacing(Space::Auto, Space::Auto);
    assert_eq!(between(item, item, &WORD), 0.0);
    assert_eq!(between(item, text, &WORD), 14.0);
}

#[test]
fn the_space_before_stays_only_at_the_start_of_the_document() {
    let heading = spacing(Space::Points(24.0), Space::Points(6.0));
    assert_eq!(heading.space_above(Above::DocumentStart, &WORD), 24.0);
    assert_eq!(heading.space_above(Above::PageTop, &WORD), 0.0);
}

#[test]
fn a_font_height_can_exceed_i32() {
    let mut line = metrics(&arial());
    line.ascent = i32::MAX;
    line.descent = 1;
    line.leading = 0;
    assert_eq!(line.height(), 2_147_483_648);
    line.ascent = i32::MIN;
    line.leading = -1;
    assert_eq!(line.height(), 1);
    assert_eq!(
        line.line_box(2048.0, &WORD),
        LineBox {
            above: 0.0,
            below: 1.0
        }
    );
}

#[test]
fn scaling_avoids_intermediate_overflow_even_with_printer_rounding() {
    let mut line = metrics(&arial());
    line.ascent = 1024;
    line.descent = 512;
    line.leading = 0;
    for printer_dpi in [None, NonZeroU16::new(600)] {
        let b = line.line_box(
            f64::MAX,
            &Compat {
                printer_dpi,
                ..WORD
            },
        );
        assert_eq!(b.above, f64::MAX / 2.0);
        assert_eq!(b.below, f64::MAX / 4.0);
    }
    let b = metrics(&arial()).line_box(f64::MAX, &WORD);
    assert!(b.above.is_finite() && b.below.is_finite() && b.height().is_finite());
}

#[test]
fn invalid_font_sizes_have_no_height() {
    for size in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(metrics(&arial()).line_box(size, &WORD), LineBox::default());
    }
}

#[test]
fn invalid_spacing_values_count_as_zero() {
    let line = LineBox {
        above: 8.0,
        below: 2.0,
    };
    for value in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(line.spaced(Multiple(value)), LineBox::default());
        assert_eq!(line.spaced(Exact(value)), LineBox::default());
        assert_eq!(line.spaced(AtLeast(value)), line);
        let paragraph = spacing(Space::Points(value), Space::Points(value));
        assert_eq!(paragraph.space_above(Above::DocumentStart, &WORD), 0.0);
        assert_eq!(between(paragraph, paragraph, &FIXED), 0.0);
    }
}

#[test]
fn tight_spacing_keeps_the_baseline_inside_the_line() {
    let line = LineBox {
        above: 8.0,
        below: 2.0,
    };
    assert_eq!(
        line.spaced(Multiple(0.1)),
        LineBox {
            above: 0.0,
            below: 1.0
        }
    );
    assert_eq!(
        line.spaced(Multiple(0.5)),
        LineBox {
            above: 3.0,
            below: 2.0
        }
    );
}

#[test]
fn fixed_auto_spacing_applies_to_both_list_items() {
    let item = ParagraphSpacing {
        list_item: true,
        ..spacing(Space::Auto, Space::Auto)
    };
    assert_eq!(between(item, item, &FIXED), 10.0);
    assert_eq!(
        between(
            ParagraphSpacing {
                contextual: true,
                ..item
            },
            item,
            &FIXED
        ),
        5.0
    );
}

#[test]
fn extremely_large_spacing_keeps_finite_geometry() {
    let line = LineBox {
        above: 8.0,
        below: 2.0,
    };
    for spacing in [Multiple(f64::MAX), Exact(f64::MAX), AtLeast(f64::MAX)] {
        let spaced = line.spaced(spacing);
        assert!(spaced.above.is_finite() && spaced.below.is_finite());
        assert_eq!(spaced.height(), f64::MAX);
    }
}
