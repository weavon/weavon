#![cfg(test)]
//! The run splitter and the height of each wrapped line.

#![allow(clippy::unwrap_used, reason = "a helper of a test can panic")]

use weavon_office_metrics::{
    Compat, EastAsiaHint, LineBox, LineSpacing, Run, RunFonts, RunFormat, SlotFormat, TextStyle,
    line_boxes, office_family, segments,
};

fn format(family: &str, size: f64) -> RunFormat<'_> {
    let plain = SlotFormat {
        bold: false,
        italic: false,
        size,
    };
    RunFormat {
        fonts: RunFonts {
            ascii: family,
            high_ansi: family,
            ..RunFonts::default()
        },
        hint: EastAsiaHint::Off,
        text: plain,
        complex: plain,
        is_complex: false,
    }
}

fn run<'a>(text: &'a str, family: &'a str, size: f64) -> Run<'a> {
    Run {
        text,
        format: format(family, size),
    }
}

fn office_box(style: &TextStyle<'_>) -> LineBox {
    office_family(style.family)
        .unwrap()
        .line
        .line_box(style.size, &Compat::default())
}

fn single(family: &str, size: f64) -> LineBox {
    let line = office_family(family).unwrap().line;
    line.line_box(size, &Compat::default())
}

/// The box of each line of `lines`, which are the wrapped lines of `runs`.
fn boxes(runs: &[Run<'_>], lines: &[&str], mark: LineBox) -> Vec<LineBox> {
    let text: String = runs.iter().map(|run| run.text).collect();
    assert_eq!(text, lines.concat(), "the lines have the text of the runs");
    let ends: Vec<usize> = lines
        .iter()
        .scan(0, |end, line| {
            *end += line.len();
            Some(*end)
        })
        .collect();
    line_boxes(&segments(runs), &ends, mark, office_box)
}

fn families<'a>(format: RunFormat<'a>, text: &'a str) -> Vec<(&'a str, &'a str)> {
    segments(&[Run { text, format }])
        .iter()
        .map(|segment| (segment.text, segment.style.family))
        .collect()
}

#[test]
fn each_run_keeps_its_font_its_weight_and_its_size() {
    let mut bold = format("Cambria", 14.0);
    bold.text.bold = true;
    let runs = [
        run("Main text ", "Calibri", 11.0),
        Run {
            text: "bold",
            format: bold,
        },
    ];
    let segments = segments(&runs);
    let found: Vec<_> = segments
        .iter()
        .map(|s| (s.run, s.range.clone(), s.text, s.style.family, s.style.bold))
        .collect();
    assert_eq!(
        found,
        [
            (0, 0..10, "Main text ", "Calibri", false),
            (1, 10..14, "bold", "Cambria", true),
        ]
    );
    assert_eq!(segments[1].style.size, 14.0);
}

#[test]
fn each_script_takes_the_font_of_its_slot() {
    let mut mixed = format("Calibri", 11.0);
    mixed.fonts.high_ansi = "Cambria";
    mixed.fonts.east_asia = "SimSun";
    mixed.fonts.complex = "Arial";
    assert_eq!(
        families(mixed, "ab é 中文 א"),
        [
            ("ab ", "Calibri"),
            ("é", "Cambria"),
            (" ", "Calibri"),
            ("中文", "SimSun"),
            (" א", "Calibri"),
        ]
    );
}

#[test]
fn the_hint_moves_shared_characters_to_the_east_asian_font() {
    let mut mixed = format("Calibri", 11.0);
    mixed.fonts.east_asia = "SimSun";
    let font_of = |hint, text| {
        let format = RunFormat { hint, ..mixed };
        families(format, text)[0].1
    };
    use EastAsiaHint::{Chinese, Off, On};
    for shared in ["“", "Я", "×", "⺀"] {
        assert_eq!(font_of(Off, shared), "Calibri", "{shared}");
        assert_eq!(font_of(On, shared), "SimSun", "{shared}");
    }
    for pinyin in ["é", "ǎ"] {
        assert_eq!(font_of(On, pinyin), "Calibri", "{pinyin}");
        assert_eq!(font_of(Chinese, pinyin), "SimSun", "{pinyin}");
    }
    assert_eq!(font_of(Chinese, "a"), "Calibri");
}

#[test]
fn east_asian_text_takes_the_latin_font_when_its_font_is_times_new_roman() {
    assert_eq!(
        families(format("Calibri", 11.0), "中a"),
        [("中a", "Calibri")]
    );
    let mut different = format("Calibri", 11.0);
    different.fonts.high_ansi = "Cambria";
    assert_eq!(families(different, "中")[0].1, "Times New Roman");
}

#[test]
fn a_complex_script_run_takes_its_own_font_and_size() {
    let mut rtl = format("Calibri", 11.0);
    rtl.fonts.complex = "Arial";
    rtl.complex.size = 16.0;
    rtl.complex.italic = true;
    rtl.is_complex = true;
    let segments = segments(&[Run {
        text: "שלום 12",
        format: rtl,
    }]);
    assert_eq!(segments.len(), 1);
    let style = segments[0].style;
    assert_eq!(
        (style.family, style.size, style.italic),
        ("Arial", 16.0, true)
    );
}

#[test]
fn a_line_has_the_largest_ascent_and_the_largest_descent_of_its_text() {
    let runs = [
        run("Text in Times ", "Times New Roman", 12.0),
        run("and Calibri", "Calibri", 11.0),
        run(" and more", "Times New Roman", 12.0),
    ];
    let mark = single("Times New Roman", 12.0);
    let lines = boxes(&runs, &["Text in ", "Times and ", "Calibri and more"], mark);

    let times = single("Times New Roman", 12.0);
    let calibri = single("Calibri", 11.0);
    assert!(times.above > calibri.above && calibri.below > times.below);
    let mixed = LineBox {
        above: times.above,
        below: calibri.below,
    };
    assert_eq!(lines, [times, mixed, mixed]);
}

#[test]
fn a_large_run_raises_only_the_line_that_it_is_on() {
    let runs = [
        run("small small ", "Arial", 10.0),
        run("BIG", "Arial", 24.0),
        run(" small small", "Arial", 10.0),
    ];
    let (small, big) = (single("Arial", 10.0), single("Arial", 24.0));
    let lines = boxes(&runs, &["small ", "small BIG ", "small small"], small);
    assert_eq!(lines, [small, big, small]);
    let double = lines[1].spaced(LineSpacing::Multiple(2.0));
    assert!((double.height() - 2.0 * big.height()).abs() < 1e-9);
}

#[test]
fn a_blank_run_and_the_mark_do_not_raise_a_line_with_text() {
    let verdana = single("Verdana", 9.0);
    let runs = [
        run("Call 0800 5665", "Verdana", 9.0),
        run(" ", "Arial", 14.5),
        run("between 9 and 5", "Verdana", 9.0),
    ];
    let line = ["Call 0800 5665 between 9 and 5"];
    assert_eq!(boxes(&runs, &line, single("Arial", 20.0)), [verdana]);
}

#[test]
fn a_blank_line_takes_the_height_of_its_blank_text() {
    let mark = single("Calibri", 11.0);
    assert_eq!(boxes(&[], &[""], mark), [mark]);

    let runs = [run("\n", "Arial", 24.0), run("text", "Calibri", 11.0)];
    assert_eq!(
        boxes(&runs, &["\n", "text"], mark),
        [single("Arial", 24.0), mark]
    );
}

#[test]
fn only_a_font_change_splits_a_run_with_an_invalid_size() {
    let mut fmt = format("Arial", f64::NAN);
    fmt.fonts.east_asia = "SimSun";
    fmt.fonts.complex = "Calibri";
    assert_eq!(
        families(fmt, "ab中文"),
        [("ab", "Arial"), ("中文", "SimSun")]
    );
    fmt.is_complex = true;
    assert_eq!(families(fmt, "ab中文"), [("ab中文", "Calibri")]);
}

#[test]
fn an_empty_line_inside_a_segment_uses_the_mark() {
    let mark = single("Calibri", 11.0);
    let big = single("Arial", 24.0);
    let parts = segments(&[run("hello world", "Arial", 24.0)]);
    for ends in [[5, 5, 11], [5, 3, 11]] {
        assert_eq!(
            line_boxes(&parts, &ends, mark, office_box),
            [big, mark, big]
        );
    }
}

#[test]
fn empty_and_reversed_segments_do_not_contribute_to_a_line() {
    let mark = single("Calibri", 11.0);
    let mut parts = segments(&[run("x", "Arial", 24.0)]);
    for end in [1, 2] {
        parts[0].range = 2..end;
        assert_eq!(line_boxes(&parts, &[3], mark, office_box), [mark]);
    }
}

#[test]
fn unordered_segments_can_overlap_across_line_breaks() {
    let mark = single("Calibri", 11.0);
    let big = single("Arial", 24.0);
    let mut parts = segments(&[
        run("abcdef", "Arial", 24.0),
        run("xy", "Arial", 9.0),
        run("z", "Arial", 10.0),
    ]);
    parts[1].range = 0..2;
    parts[2].range = 4..5;
    for _ in 0..2 {
        assert_eq!(
            line_boxes(&parts, &[2, 4, 6], mark, office_box),
            [big, big, big]
        );
        parts.reverse();
    }
}

#[test]
fn a_decreasing_line_end_does_not_repeat_text() {
    let parts = segments(&[run("abc  ", "Arial", 24.0), run("de", "Arial", 9.0)]);
    let mark = single("Calibri", 11.0);
    assert_eq!(
        line_boxes(&parts, &[5, 1, 7], mark, office_box),
        [single("Arial", 24.0), mark, single("Arial", 9.0)]
    );
}
