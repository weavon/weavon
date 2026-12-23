use super::*;

#[test]
fn split_task_item_requires_explicit_space_or_end() {
    let followed_by_strong = vec![Block::Plain(vec![
        Inline::Str("\u{2610}".into()),
        Inline::Strong(vec![Inline::Str("bold".into())]),
    ])];
    assert!(split_task_item(&followed_by_strong).is_none());

    let followed_by_space = vec![Block::Plain(vec![
        Inline::Str("\u{2610}".into()),
        Inline::Space,
        Inline::Strong(vec![Inline::Str("bold".into())]),
    ])];
    let (cb, rest_str, rest_inlines, is_plain) =
        split_task_item(&followed_by_space).expect("task with space");
    assert_eq!(cb, Checkbox::Unchecked);
    assert_eq!(rest_str, "");
    assert_eq!(rest_inlines.len(), 1);
    assert!(is_plain);

    let standalone = vec![Block::Plain(vec![Inline::Str("\u{2611}".into())])];
    let (cb, rest_str, rest_inlines, _) =
        split_task_item(&standalone).expect("standalone checkbox task");
    assert_eq!(cb, Checkbox::Checked);
    assert_eq!(rest_str, "");
    assert!(rest_inlines.is_empty());

    let soft_break = vec![Block::Para(vec![
        Inline::Str("\u{2612}".into()),
        Inline::SoftBreak,
        Inline::Str("next".into()),
    ])];
    let (cb, rest_str, rest_inlines, is_plain) =
        split_task_item(&soft_break).expect("task with soft break");
    assert_eq!(cb, Checkbox::Crossed);
    assert_eq!(rest_str, "");
    assert_eq!(rest_inlines.len(), 1);
    assert!(!is_plain);
}

#[test]
fn resolve_column_widths_handles_extreme_weights_without_overflow() {
    let attr_huge = Attr::new(
        "",
        vec!["column".into()],
        vec![("width".into(), "1e308%".into())],
    );
    let attr_small = Attr::new(
        "",
        vec!["column".into()],
        vec![("width".into(), "1%".into())],
    );
    let avail = 454.0;
    let specs = [
        column_width_spec(&attr_huge, avail),
        column_width_spec(&attr_small, avail),
    ];
    let widths = resolve_column_widths(&specs, avail, MIN_COLUMN_WIDTH);
    assert_eq!(widths.len(), 2);
    assert!(
        widths
            .iter()
            .all(|w| w.is_finite() && *w >= MIN_COLUMN_WIDTH - 0.01)
    );
    assert!(
        (widths.iter().sum::<f64>() - avail).abs() < 0.01,
        "{widths:?}"
    );
    assert!((widths[1] - MIN_COLUMN_WIDTH).abs() < 0.01, "{widths:?}");
    assert!(
        (widths[0] - (avail - MIN_COLUMN_WIDTH)).abs() < 0.01,
        "{widths:?}"
    );

    let equal_huge = resolve_column_widths(&[Some(1e308), Some(1e308)], avail, MIN_COLUMN_WIDTH);
    assert!((equal_huge[0] - avail / 2.0).abs() < 0.01, "{equal_huge:?}");
    assert!((equal_huge[1] - avail / 2.0).abs() < 0.01, "{equal_huge:?}");
}

#[test]
fn rejects_malformed_padding_and_non_finite_rgb() {
    assert_eq!(css::parse_padding_value("10pt junk"), None);
    assert_eq!(css::parse_padding_value("10pt 20pt junk"), None);
    assert_eq!(css::parse_padding_value("10pt -5pt"), None);
    assert_eq!(css::parse_padding_value("1pt 2pt 3pt 4pt 5pt"), None);
    assert_eq!(
        css::parse_padding_value("10pt 20pt"),
        Some([10.0, 20.0, 10.0, 20.0])
    );

    assert_eq!(css::parse_color("rgb(NaN, 0, 0)"), None);
    assert_eq!(css::parse_color("rgb(inf, 0, 0)"), None);
    assert_eq!(css::parse_color("rgb(-inf, 0, 0)"), None);
    assert_eq!(css::parse_color("rgba(NaN%, 50%, 0%, 1)"), None);
    assert_eq!(
        css::parse_color("rgb(255, 0, 128)"),
        Some([1.0, 0.0, 128.0 / 255.0])
    );

    let bad_attr = Attr::new(
        "",
        vec![],
        vec![
            ("padding".into(), "10pt junk".into()),
            ("color".into(), "rgb(NaN, 0, 0)".into()),
            ("background".into(), "rgb(inf, 0, 0)".into()),
            (
                "style".into(),
                "padding: 8pt bad; color: rgb(NaN, 10, 20); background-color: rgb(-inf, 0, 0); border-color: rgb(NaN, 0, 0)".into(),
            ),
        ],
    );
    let style = div_style(&bad_attr);
    assert_eq!(style.pad_top, None);
    assert_eq!(style.pad_right, None);
    assert_eq!(style.pad_bottom, None);
    assert_eq!(style.pad_left, None);
    assert_eq!(style.fill, None);
    assert_eq!(style.text.color, None);
    assert!(style.borders.iter().all(Option::is_none));
}

#[test]
fn div_border_shorthand_uses_default_stroke_and_overrides_prior_longhands() {
    let solid = div_style(&Attr::new(
        "",
        vec![],
        vec![("style".into(), "border: solid".into())],
    ));
    assert_eq!(solid.borders, [Some((CODE_BORDER, 0.75)); 4]);

    let bool_attr = div_style(&Attr::new(
        "",
        vec![],
        vec![("border".into(), "true".into())],
    ));
    assert_eq!(bool_attr.borders, [Some((CODE_BORDER, 0.75)); 4]);

    let override_zero = div_style(&Attr::new(
        "",
        vec![],
        vec![(
            "style".into(),
            "border-width: 0; border: 1pt solid red".into(),
        )],
    ));
    assert_eq!(override_zero.borders, [Some(([1.0, 0.0, 0.0], 1.0)); 4]);

    let override_color_and_width = div_style(&Attr::new(
        "",
        vec![],
        vec![(
            "style".into(),
            "border-color: blue; border-width: 4pt; border: solid".into(),
        )],
    ));
    assert_eq!(
        override_color_and_width.borders,
        [Some((CODE_BORDER, 0.75)); 4]
    );

    let longhand_after_shorthand = div_style(&Attr::new(
        "",
        vec![],
        vec![(
            "style".into(),
            "border: 1pt solid red; border-width: 2pt; border-color: #0000ff".into(),
        )],
    ));
    assert_eq!(
        longhand_after_shorthand.borders,
        [Some(([0.0, 0.0, 1.0], 2.0)); 4]
    );
}

#[test]
fn checkbox_stroke_caps_proportionally_for_tiny_sizes() {
    for size in [0.5, 1.0, 2.0, 3.0, 5.0, 11.0, 24.0] {
        let side = Checkbox::box_size(size);
        let stroke = checkbox_stroke_width(size, side);
        assert!(stroke.is_finite() && stroke > 0.0);
        assert!(
            stroke <= side * 0.14 + 1e-9,
            "size={size}, side={side}, stroke={stroke}"
        );
    }
    assert!(checkbox_stroke_width(0.5, Checkbox::box_size(0.5)) < 0.1);
    assert!((checkbox_stroke_width(11.0, Checkbox::box_size(11.0)) - 0.88).abs() < 1e-6);
}

#[test]
fn grapheme_clusters_preserve_cyrillic_combining_marks() {
    assert_eq!(grapheme_clusters("а\u{0483}б"), vec!["а\u{0483}", "б"]);
    assert_eq!(
        grapheme_clusters("в\u{0483}\u{0489}г"),
        vec!["в\u{0483}\u{0489}", "г"]
    );
}

fn plain_typeset() -> (Typeset, StyleId) {
    let mut ctx = weavon_core::Context::pure();
    let fonts = Fonts::load(&mut ctx, &[], None).expect("load bundled fonts");
    let mut ts = Typeset::new(fonts);
    let style = ts
        .intern(&RunStyle {
            cjk: 0,
            size: 11.0,
            bold: false,
            italic: false,
            mono: false,
            family: None,
            caps: false,
            color: TEXT,
            underline: false,
            strike: false,
            bg: None,
            code_box: None,
            scale: 1.0,
            rise: 0.0,
            link: None,
            emphasis: None,
        })
        .expect("intern style");
    (ts, style)
}

#[test]
fn push_char_broken_segs_handles_thousands_of_zero_width_chars_linearly() {
    let (mut ts, style) = plain_typeset();
    let zws: String = std::iter::repeat_n('\u{2060}', 8_000).collect();
    let text = format!("AAAA{zws}BBBBCCCCDDDD");
    let seg = Seg::text(text.as_str().into(), style, &mut ts);
    let mut line = Line::default();
    let mut lines = Vec::new();
    push_char_broken_segs(vec![seg], &mut line, &mut lines, 40.0, &mut ts);
    if !line.segs.is_empty() {
        lines.push(line);
    }
    assert!(lines.len() >= 2, "expected wrapped lines: {}", lines.len());
    let rebuilt: String = lines
        .iter()
        .flat_map(|l| l.segs.iter())
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(rebuilt, text);
}

#[test]
fn a_long_paragraph_stops_at_the_deadline_and_at_a_cancel() {
    let (mut ts, style) = plain_typeset();
    let mut pieces = Vec::new();
    let text = "some words of a long text ".repeat(4_000);
    push_words(&mut pieces, &text, style, false);
    let config = BreakConfig {
        width: 200.0,
        base_size: 11.0,
        align: Align::Left,
        hyphens: Hyphens::None,
        lang: None,
        protrusion: false,
        expansion: false,
        max_left_protrusion: 0.0,
        max_right_protrusion: 0.0,
        autospace: TextAutospace::Normal,
        spacing_trim: TextSpacingTrim::Normal,
        line_break: LineBreakStrictness::Normal,
        word_break: WordBreak::Normal,
        text_indent: 0.0,
    };
    let lines = ts.wrap(&pieces, config, Direction::Ltr);
    let whole = lines.expect("no deadline").len();

    let mut late = weavon_core::Context::pure();
    late.set_deadline(Some(std::time::Instant::now()));
    let token = weavon_core::CancelToken::new();
    token.cancel();
    let mut cancelled = weavon_core::Context::pure();
    cancelled.set_cancel_token(Some(token));
    for (context, expected) in [
        (late, weavon_core::Error::Timeout),
        (cancelled, weavon_core::Error::Cancelled),
    ] {
        ts.stop = StopSignal::of(&context);
        let lines = knuth_plass::break_paragraph(&pieces, config, &mut ts).len();
        assert!(lines * 10 < whole, "{lines} of {whole} lines");
        let stopped = ts.wrap(&pieces, config, Direction::Ltr);
        assert_eq!(stopped.err().map(|error| *error.0), Some(expected));
    }
}
