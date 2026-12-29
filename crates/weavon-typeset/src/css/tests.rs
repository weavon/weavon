use super::*;

/// The page group of a page in a document without named pages.
fn unnamed() -> PageGroup<'static> {
    PageGroup {
        name: None,
        position: 1,
        blank: false,
    }
}

#[test]
fn parses_vertical_align_units() {
    let shift = |value: &str| VerticalAlign::parse(value).map(|align| align.shift(10.0, 14.0));
    assert_eq!(shift("baseline"), Some(0.0));
    assert_eq!(shift("middle"), Some(0.0));
    assert_eq!(shift("-6pt"), Some(-6.0));
    assert_eq!(shift("-0.2em"), Some(-2.0));
    assert_eq!(shift("1.5em"), Some(15.0));
    assert_eq!(shift("2ex"), Some(10.0));
    assert_eq!(shift("50%"), Some(7.0));
    assert_eq!(shift("-25%"), Some(-3.5));
    assert_eq!(shift("2vw"), None);
    assert_eq!(shift("em"), None);
}

#[test]
fn parses_the_page_body_and_heading_rules() {
    let sheet = parse_sheet(
        "/* x */ @page { size: A4; margin: 2cm 1cm } body { font-size: 12pt; line-height: 1.5; columns: 2; color: #333 }\nh1, h2 { font-size: 2em; color: rgb(255, 0, 0); margin: 10pt 0 4pt }",
    );
    assert_eq!(sheet.page_size, Some(PageSize::A4));
    assert!((sheet.margin.unwrap_or(0.0) - 56.69).abs() < 0.01);
    assert!((sheet.page.default.margin_left.unwrap_or(0.0) - 28.35).abs() < 0.01);
    assert_eq!(sheet.body.font_size, Some(Size::Points(12.0)));
    assert_eq!(sheet.body.line_height, Some(1.5));
    assert_eq!(sheet.body.columns, Some(2));
    assert_eq!(sheet.headings[1].font_size, Some(Size::Relative(2.0)));
    assert_eq!(sheet.headings[0].color, Some([1.0, 0.0, 0.0]));
    assert_eq!(sheet.headings[0].margin_bottom, Some(Size::Points(4.0)));
}

#[test]
fn parses_page_pseudo_classes_and_margin_boxes() {
    let css = r#"
            @page {
                size: A4;
                margin: 72pt 54pt;
                @top-left { content: "Handbook"; font-size: 9pt; color: #555; border-bottom: 0.5pt solid #ccc; }
                @bottom-center { content: "Page " counter(page) " of " counter(pages); font-style: italic; }
            }
            @page :first {
                margin-top: 108pt;
                @top-left { content: none; }
                @bottom-center { content: ""; }
            }
            @page :left {
                margin: 72pt 54pt 72pt 90pt;
                @top-left { content: counter(page); }
                @top-right { content: string(chapter, first); }
            }
            @page :right {
                margin: 72pt 90pt 72pt 54pt;
                @top-left { content: string(chapter); }
                @top-right { content: counter(page); font-weight: bold; }
            }
        "#;
    let sheet = parse_sheet(css);
    // Page 0 (1st page, odd -> :right then :first overrides)
    let p0 = sheet.page.resolve(0, unnamed());
    assert_eq!(p0.margin_top, Some(108.0));
    assert_eq!(p0.margin_left, Some(54.0));
    assert_eq!(p0.margin_right, Some(90.0));
    assert_eq!(
        p0.boxes[MarginBoxPos::TopLeft.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(None)
    );
    assert_eq!(
        p0.boxes[MarginBoxPos::BottomCenter.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![]))
    );

    // Page 1 (2nd page, even -> :left)
    let p1 = sheet.page.resolve(1, unnamed());
    assert_eq!(p1.margin_left, Some(90.0));
    assert_eq!(p1.margin_right, Some(54.0));
    assert_eq!(
        p1.boxes[MarginBoxPos::TopLeft.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::CounterPage(CounterStyle::Decimal)]))
    );
    assert_eq!(
        p1.boxes[MarginBoxPos::TopRight.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::StringRef(
            "chapter".into(),
            StringPolicy::First
        )]))
    );
    assert_eq!(
        p1.boxes[MarginBoxPos::BottomCenter.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![
            ContentItem::Text("Page ".into()),
            ContentItem::CounterPage(CounterStyle::Decimal),
            ContentItem::Text(" of ".into()),
            ContentItem::CounterPages,
        ]))
    );

    // Page 2 (3rd page, odd -> :right)
    let p2 = sheet.page.resolve(2, unnamed());
    assert_eq!(p2.margin_left, Some(54.0));
    assert_eq!(p2.margin_right, Some(90.0));
    assert_eq!(
        p2.boxes[MarginBoxPos::TopRight.index()]
            .as_ref()
            .and_then(|b| b.bold),
        Some(true)
    );
}

#[test]
fn parses_target_counter_break_and_flex_rules() {
    let css = r##"
            .toc a::after, a.toc-link::after {
                content: " ... " target-counter(attr(href url), page);
                color: #444;
            }
            a[href^="#"]::after {
                content: " (p. " target-counter(attr(href), page) ")";
            }
            .grid {
                display: flex;
                flex-direction: row;
                flex-wrap: wrap;
                gap: 10pt 12pt;
                justify-content: space-between;
                align-items: stretch;
            }
            .card {
                flex: 0 0 calc(50% - 6pt);
                padding: 8pt 10pt;
                border: 1pt solid #999;
                border-radius: 4pt;
                background: #f5f5f5;
                break-inside: avoid;
            }
            h1 {
                break-before: page;
                break-after: avoid;
                string-set: chapter content(text);
            }
        "##;
    let sheet = parse_sheet(css);
    assert!(sheet.has_target_counters());
    assert_eq!(sheet.link_pseudo.len(), 3);
    assert_eq!(sheet.headings[0].break_before, Some(BreakBefore::Page));
    assert_eq!(sheet.headings[0].break_after, Some(BreakAfter::Avoid));
    assert_eq!(
        sheet.headings[0]
            .string_set
            .as_ref()
            .and_then(|sets| sets.first())
            .map(|set| set.name.as_str()),
        Some("chapter")
    );

    let grid_attr = Attr::new("", vec!["grid".into()], vec![]);
    let grid = sheet.resolve_box("div", &grid_attr, &[]);
    assert_eq!(grid.display, Some(Display::Flex));
    assert_eq!(grid.flex_direction, Some(FlexDirection::Row));
    assert_eq!(grid.flex_wrap, Some(FlexWrap::Wrap));
    assert_eq!(grid.row_gap, Some(Gap::Box(Size::Points(10.0))));
    assert_eq!(grid.column_gap, Some(Gap::Box(Size::Points(12.0))));
    assert_eq!(grid.justify_content, Some(JustifyContent::SpaceBetween));
    assert_eq!(grid.align_items, Some(AlignItems::Stretch));

    let card_attr = Attr::new("", vec!["card".into()], vec![]);
    let card = sheet.resolve_box("div", &card_attr, &["grid".into()]);
    assert_eq!(card.flex_grow, Some(0.0));
    assert_eq!(card.flex_shrink, Some(0.0));
    assert_eq!(
        card.flex_basis,
        Some(FlexBasis::Calc {
            percent: 0.5,
            offset_pt: -6.0
        })
    );
    assert_eq!(card.border_radius, Some(4.0));
    assert_eq!(card.break_inside, Some(BreakInside::Avoid));
}

#[test]
fn parses_page_size_landscape_and_two_lengths() {
    assert_eq!(
        parse_page_size("A4 landscape"),
        Some(PageSize::Custom {
            width_pt: 841.89,
            height_pt: 595.28,
        })
    );
    assert_eq!(
        parse_page_size("6in 9in"),
        Some(PageSize::Custom {
            width_pt: 432.0,
            height_pt: 648.0,
        })
    );
}

#[test]
fn hostile_selector_lists_stay_linear() {
    // 100 000 selectors on one long declaration block.
    let selectors = vec!["p.x"; 100_000].join(",");
    let body = "color: red;".repeat(20_000);
    let css = format!("{selectors}, h2 {{ {body} font-size: 3em }} h3 {{ color: blue }}");
    let started = std::time::Instant::now();
    let sheet = parse_sheet(&css);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
    // The selector budget ends the sheet before `h2`.
    assert_eq!(sheet.headings[1], Rule::default());
    assert_eq!(sheet.headings[2], Rule::default());

    // Many unknown rules with large blocks are skipped without parsing.
    let rule = format!("div {{ {} }}", "margin: 1pt;".repeat(100));
    let css = format!("{}h1, H1, h1 {{ font-size: 20pt }}", rule.repeat(800));
    let sheet = parse_sheet(&css);
    assert_eq!(sheet.headings[0].font_size, Some(Size::Points(20.0)));
    assert_eq!(sheet.body, Rule::default());
}

#[test]
fn the_style_sheet_size_is_bounded() {
    let mut css = " ".repeat(MAX_CSS_BYTES - 4);
    css.push_str("é body { color: red }");
    assert_eq!(parse_sheet(&css).body.color, None);
    let rules = "x { color: red } ".repeat(MAX_RULES);
    let sheet = parse_sheet(&format!("{rules}body {{ color: red }}"));
    assert_eq!(sheet.body.color, None);
    let declarations = "color: red;".repeat(MAX_DECLARATIONS);
    let sheet = parse_sheet(&format!("body {{ {declarations} line-height: 2 }}"));
    assert_eq!(sheet.body.line_height, None);
    assert_eq!(sheet.body.color, Some([1.0, 0.0, 0.0]));
}

#[test]
fn parses_inline_styles_and_colors() {
    let style = inline_style(
        "color: navy; background-color: #ff0; font-weight: 700; font-style: italic; text-decoration: underline line-through",
    );
    assert_eq!(style.color, Some([0.0, 0.0, 128.0 / 255.0]));
    assert_eq!(style.background, Some([1.0, 1.0, 0.0]));
    assert_eq!(style.bold, Some(true));
    assert_eq!(style.italic, Some(true));
    assert!(style.underline && style.strike);
    assert_eq!(parse_color("nonsense"), None);
}

#[test]
fn parses_typography_rules_for_body_paragraphs_and_headings() {
    let sheet = parse_sheet(
        "body { text-align: justify; hyphens: auto; microtype: on } \
         p { hyphens: manual; hanging-punctuation: none } \
         h1 { text-align: center }",
    );
    assert_eq!(sheet.body.text_align, Some(Align::Justify));
    assert_eq!(sheet.body.hyphens, Some(Hyphens::Auto));
    assert_eq!(sheet.body.protrusion, Some(true));
    assert_eq!(sheet.body.expansion, Some(true));
    assert_eq!(sheet.para.hyphens, Some(Hyphens::Manual));
    assert_eq!(sheet.para.protrusion, Some(false));
    assert_eq!(sheet.headings[0].text_align, Some(Align::Center));
}

#[test]
fn parses_named_page_rules_and_the_page_property() {
    let css = r#"
            @page { @bottom-center { content: counter(page); } }
            @page cover { @bottom-center { content: none; } }
            @page toc { margin-top: 90pt; @bottom-center { content: counter(page, upper-roman); } }
            @page body:first { counter-reset: page 1; }
            @page :nth(1 of toc) { counter-reset: page 1; }
            .cover { page: cover; }
            .toc { page: toc; }
        "#;
    let sheet = parse_sheet(css);
    // `@page body:first` names a group that has no `@page body` rule.
    assert_eq!(sheet.page.named.len(), 3);

    let toc = PageGroup {
        name: Some("toc"),
        position: 1,
        blank: false,
    };
    let rule = sheet.page.resolve(1, toc);
    assert_eq!(rule.margin_top, Some(90.0));
    assert_eq!(rule.page_counter_start, Some(1));
    assert_eq!(
        rule.boxes[MarginBoxPos::BottomCenter.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::CounterPage(
            CounterStyle::UpperRoman
        )]))
    );
    assert_eq!(sheet.page.page_dims(1, toc).margin_top, Some(90.0));

    let cover = PageGroup {
        name: Some("cover"),
        position: 1,
        blank: false,
    };
    let rule = sheet.page.resolve(0, cover);
    assert_eq!(
        rule.boxes[MarginBoxPos::BottomCenter.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(None)
    );
    // The default rule still applies where the named rule says nothing.
    assert_eq!(sheet.page.resolve(0, cover).margin_top, None);

    let body = PageGroup {
        name: Some("body"),
        position: 1,
        blank: false,
    };
    assert_eq!(sheet.page.resolve(2, body).page_counter_start, Some(1));
    let body_later = PageGroup {
        name: Some("body"),
        position: 2,
        blank: false,
    };
    assert_eq!(sheet.page.resolve(3, body_later).page_counter_start, None);

    let cover_attr = Attr::new("", vec!["cover".into()], vec![]);
    assert_eq!(
        sheet.resolve_box("div", &cover_attr, &[]).page,
        Some(Some("cover".into()))
    );
    let toc_attr = Attr::new("", vec!["toc".into()], vec![]);
    assert_eq!(
        sheet.resolve_box("div", &toc_attr, &[]).page,
        Some(Some("toc".into()))
    );
    let auto = Attr::new("", vec![], vec![("style".into(), "page: auto".into())]);
    let mut rule = BoxRule::default();
    parse_box_declarations(&declarations("page: auto"), &mut rule);
    assert_eq!(rule.page, Some(None));
    assert_eq!(sheet.resolve_box("div", &auto, &[]).page, None);
}

#[test]
fn parses_page_group_selectors() {
    assert_eq!(
        parse_page_selector("@page :nth(1 of toc)"),
        Some(PageTarget::Pseudo(
            None,
            PagePseudo::Nth(NthOf { a: 0, b: 1 }, Some("toc".into()))
        ))
    );
    assert_eq!(
        parse_page_selector("@page toc:nth(2n+1 of toc)"),
        Some(PageTarget::Pseudo(
            Some("toc".into()),
            PagePseudo::Nth(NthOf { a: 2, b: 1 }, Some("toc".into()))
        ))
    );
    assert_eq!(
        parse_page_selector("@page cover:first"),
        Some(PageTarget::Pseudo(Some("cover".into()), PagePseudo::First))
    );
    assert_eq!(
        parse_page_selector("@page body"),
        Some(PageTarget::Named(Some("body".into())))
    );
    assert_eq!(
        parse_page_selector("@page :left"),
        Some(PageTarget::Pseudo(None, PagePseudo::Left))
    );
    assert_eq!(
        parse_page_selector("@page :nth(1)"),
        Some(PageTarget::Pseudo(
            None,
            PagePseudo::Nth(NthOf { a: 0, b: 1 }, None)
        ))
    );
    assert_eq!(parse_page_selector("@page :nth(1 of)"), None);
    assert_eq!(parse_page_selector("@page :nth(x of toc)"), None);

    assert_eq!(parse_an_plus_b("odd"), Some((2, 1)));
    assert_eq!(parse_an_plus_b("even"), Some((2, 0)));
    assert_eq!(parse_an_plus_b(" 2n + 1 "), Some((2, 1)));
    assert_eq!(parse_an_plus_b("-n+3"), Some((-1, 3)));
    assert_eq!(parse_an_plus_b("n"), Some((1, 0)));
    assert_eq!(parse_an_plus_b("3n"), Some((3, 0)));
    assert_eq!(parse_an_plus_b("4"), Some((0, 4)));
    assert_eq!(parse_an_plus_b("4n-"), None);

    assert!(NthOf { a: 0, b: 1 }.matches(1));
    assert!(!NthOf { a: 0, b: 1 }.matches(2));
    assert!(NthOf { a: 2, b: 1 }.matches(3));
    assert!(!NthOf { a: 2, b: 1 }.matches(4));
    assert!(NthOf { a: -1, b: 3 }.matches(2));
    for (a, b) in [
        (-1, i64::MIN),
        (1, i64::MIN),
        (i64::MIN, i64::MIN),
        (-1, i64::MAX),
    ] {
        let _ = NthOf { a, b }.matches(1);
    }
    assert!(NthOf { a: 1, b: i64::MIN }.matches(1));
    assert!(!NthOf { a: -1, b: i64::MIN }.matches(1));
    assert!(!NthOf { a: -1, b: 3 }.matches(4));
}

#[test]
fn formats_counter_styles() {
    assert_eq!(CounterStyle::Decimal.format(4), "4");
    assert_eq!(CounterStyle::UpperRoman.format(4), "IV");
    assert_eq!(CounterStyle::LowerRoman.format(1994), "mcmxciv");
    assert_eq!(CounterStyle::UpperAlpha.format(1), "A");
    assert_eq!(CounterStyle::LowerAlpha.format(26), "z");
    assert_eq!(CounterStyle::LowerAlpha.format(27), "aa");
    assert_eq!(CounterStyle::UpperRoman.format(0), "0");
    assert_eq!(CounterStyle::UpperRoman.format(4000), "4000");

    assert_eq!(
        parse_content("counter(page, upper-roman)"),
        Some(Some(vec![ContentItem::CounterPage(
            CounterStyle::UpperRoman
        )]))
    );
    assert_eq!(
        parse_content("counter(page, lower-alpha)"),
        Some(Some(vec![ContentItem::CounterPage(
            CounterStyle::LowerAlpha
        )]))
    );
    // An unknown style falls back to decimal.
    assert_eq!(
        parse_content("counter(page, cjk-ideographic)"),
        Some(Some(vec![ContentItem::CounterPage(CounterStyle::Decimal)]))
    );
    assert_eq!(
        parse_content("counter(pages, upper-roman)"),
        Some(Some(vec![ContentItem::CounterPages]))
    );
    assert_eq!(
        parse_content("counter(group-pages)"),
        Some(Some(vec![ContentItem::CounterGroupPages]))
    );
    assert_eq!(
        parse_content("target-counter(attr(href), page, upper-roman)"),
        Some(Some(vec![ContentItem::TargetCounterPage(
            CounterStyle::UpperRoman
        )]))
    );
    assert_eq!(
        parse_content("target-counter(attr(href), page, bogus-style)"),
        Some(Some(vec![ContentItem::TargetCounterPage(
            CounterStyle::Decimal
        )]))
    );
    assert_eq!(
        parse_content("target-counter(attr(href), page, bo gus)"),
        None
    );
}

#[test]
fn unicode_selector_never_panics_on_page_prefix_check() {
    let sheet = parse_sheet(".abcé { color: red } @page { margin: 36pt }");
    assert_eq!(sheet.page.default.margin_top, Some(36.0));
    // Also test multi-byte characters right around byte index 5.
    let _ = parse_sheet("aé { color: blue } .abcé, #xyzé, @pägé { margin: 10pt }");
    assert_eq!(parse_page_selector(".abcé"), None);
}

#[test]
fn parses_comma_separated_page_pseudo_class_lists() {
    let sheet = parse_sheet(
        "@page :left, :right { margin-top: 80pt; @top-center { content: \"Running\"; } } \
         @page :first { margin-top: 120pt; }",
    );
    assert_eq!(sheet.page.page_dims(0, unnamed()).margin_top, Some(120.0));
    assert_eq!(sheet.page.page_dims(1, unnamed()).margin_top, Some(80.0));
    assert_eq!(sheet.page.page_dims(2, unnamed()).margin_top, Some(80.0));
    assert_eq!(
        sheet.page.page_dims(0, unnamed()).size,
        sheet.page.resolve(0, unnamed()).size
    );
    assert_eq!(
        sheet.page.resolve(1, unnamed()).boxes[MarginBoxPos::TopCenter.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::Text("Running".into())]))
    );
    assert_eq!(
        sheet.page.resolve(2, unnamed()).boxes[MarginBoxPos::TopCenter.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::Text("Running".into())]))
    );
}

#[test]
fn parses_target_counter_strictly() {
    assert_eq!(
        parse_content("target-counter(attr(href), page)"),
        Some(Some(vec![ContentItem::TargetCounterPage(
            CounterStyle::Decimal
        )]))
    );
    assert_eq!(
        parse_content("target-counter(attr(href url), page)"),
        Some(Some(vec![ContentItem::TargetCounterPage(
            CounterStyle::Decimal
        )]))
    );
    assert_eq!(
        parse_content("target-counter( attr( href  url ) , PAGE , decimal )"),
        Some(Some(vec![ContentItem::TargetCounterPage(
            CounterStyle::Decimal
        )]))
    );
    // Reject substring false positives and unsupported counters/attributes.
    assert_eq!(parse_content("target-counter(attr(data-href), page)"), None);
    assert_eq!(parse_content("target-counter(attr(href), pages)"), None);
    assert_eq!(parse_content("target-counter(attr(href), mypage)"), None);
    assert_eq!(parse_content("target-counter(foo attr(href), page)"), None);
    assert_eq!(
        parse_content("target-counter(attr(href), page, decimal, extra)"),
        None
    );
}

#[test]
fn parses_leader_before_target_counter() {
    assert_eq!(
        parse_content("leader('.') target-counter(attr(href), page)"),
        Some(Some(vec![
            ContentItem::Leader(LeaderKind::Dots),
            ContentItem::TargetCounterPage(CounterStyle::Decimal),
        ]))
    );
    assert_eq!(
        parse_content("leader(\".\") target-counter(attr(href), page)"),
        Some(Some(vec![
            ContentItem::Leader(LeaderKind::Dots),
            ContentItem::TargetCounterPage(CounterStyle::Decimal),
        ]))
    );
    assert_eq!(
        parse_content("leader(\" \") target-counter(attr(href), page)"),
        Some(Some(vec![
            ContentItem::Leader(LeaderKind::Space),
            ContentItem::TargetCounterPage(CounterStyle::Decimal),
        ]))
    );
    // An unsupported leader value yields no item, like other unparsed functions.
    assert_eq!(
        parse_content("leader('*') target-counter(attr(href), page)"),
        Some(Some(vec![ContentItem::TargetCounterPage(
            CounterStyle::Decimal
        )]))
    );
    assert_eq!(parse_content("leader('*')"), None);
    assert_eq!(parse_content("leader('..')"), None);
    assert_eq!(parse_content("leader('')"), None);
    assert_eq!(parse_content("leader(.)"), None);
}

#[test]
fn link_pseudo_rule_records_a_leading_leader() {
    let sheet = parse_sheet(
        ".toc a::after { content: leader('.') target-counter(attr(href), page); } \
         a.plain::after { content: ' ' target-counter(attr(href), page); }",
    );
    assert_eq!(sheet.link_pseudo.len(), 2);
    assert_eq!(sheet.link_pseudo[0].leader, Some(LeaderKind::Dots));
    assert_eq!(sheet.link_pseudo[1].leader, None);
}

#[test]
fn caps_generated_content_items_and_text_length_and_flex_factors() {
    let long_str = format!("\"{}\"", "é".repeat(1000));
    let Some(Some(items)) = parse_content(&long_str) else {
        panic!("expected parsed content");
    };
    assert_eq!(items.len(), 1);
    let ContentItem::Text(text) = &items[0] else {
        panic!("expected text item");
    };
    assert!(text.len() <= MAX_CONTENT_TEXT_BYTES);

    let many = "counter(page) ".repeat(MAX_CONTENT_ITEMS + 20);
    let Some(Some(many_items)) = parse_content(&many) else {
        panic!("expected parsed items");
    };
    assert_eq!(many_items.len(), MAX_CONTENT_ITEMS);

    let sheet = parse_sheet(".huge { flex-grow: 1e300; flex-shrink: 1e300; }");
    let huge = sheet.resolve_box("div", &Attr::new("", vec!["huge".into()], vec![]), &[]);
    assert_eq!(huge.flex_grow, Some(MAX_FLEX_FACTOR));
    assert_eq!(huge.flex_shrink, Some(MAX_FLEX_FACTOR));
}

#[test]
fn inline_style_preserves_valid_colors_when_later_declaration_is_invalid() {
    let style =
        inline_style("color: red; color: bogus; background-color: #00ff00; background-color: nope");
    assert_eq!(style.color, parse_color("red"));
    assert_eq!(style.background, parse_color("#00ff00"));

    let bg_shorthand = inline_style("background: blue; background: invalid");
    assert_eq!(bg_shorthand.background, parse_color("blue"));

    let bg_transparent = inline_style("background-color: #00ff00; background-color: transparent");
    assert_eq!(bg_transparent.background, None);

    let bg_multi_invalid = inline_style("background-color: #00ff00; background-color: red bogus");
    assert_eq!(bg_multi_invalid.background, parse_color("#00ff00"));

    let shorthand_multi_invalid = inline_style("background: #00ff00; background: red bogus");
    assert_eq!(shorthand_multi_invalid.background, parse_color("#00ff00"));

    let shorthand_transparent = inline_style("background: #00ff00; background: transparent");
    assert_eq!(shorthand_transparent.background, None);

    let trailing_slash = inline_style("background-color: lime; background: center /");
    assert_eq!(trailing_slash.background, parse_color("lime"));

    let leading_slash = inline_style("background-color: lime; background: / cover");
    assert_eq!(leading_slash.background, parse_color("lime"));

    let valid_slash_url = inline_style(
        "background-color: lime; background: url(https://example.com/a.png) center / cover red",
    );
    assert_eq!(valid_slash_url.background, parse_color("red"));
}

#[test]
fn box_border_style_cascade_preserves_earlier_color_and_width() {
    let sheet = parse_sheet(
        "div { border: 2pt solid red; background-color: yellow; } \
         .box { border-style: solid; } \
         .clear { background-color: transparent; } \
         .badbg { background: center /; } \
         .noborder { border-style: none; }",
    );
    let default_color = [0.78, 0.80, 0.84];
    let box_rule = sheet.resolve_box("div", &Attr::new("", vec!["box".into()], vec![]), &[]);
    assert_eq!(
        box_rule.resolved_border(default_color),
        Some(([1.0, 0.0, 0.0], 2.0))
    );
    assert_eq!(box_rule.fill, Some(parse_color("yellow")));

    let bad_bg = sheet.resolve_box("div", &Attr::new("", vec!["badbg".into()], vec![]), &[]);
    assert_eq!(bad_bg.fill, Some(parse_color("yellow")));

    let clear_rule = sheet.resolve_box("div", &Attr::new("", vec!["clear".into()], vec![]), &[]);
    assert_eq!(clear_rule.fill, Some(None));

    let no_border = sheet.resolve_box("div", &Attr::new("", vec!["noborder".into()], vec![]), &[]);
    assert_eq!(no_border.resolved_border(default_color), None);
}

#[test]
fn collects_the_distinct_font_family_names_of_the_sheet() {
    let sheet = parse_sheet(
        "body { font-family: \"Body Face\", serif } \
         p { font-family: Para Face, \"serif\" } \
         h1 { font-family: BODY FACE, sans-serif, inherit } \
         .note { font-family: Note Face } \
         @page { @top-left { font-family: Head Face } }",
    );
    assert_eq!(
        sheet.font_family_names(),
        ["Body Face", "Para Face", "serif", "Note Face", "Head Face"]
    );
    assert_eq!(
        sheet.body.family.unwrap().names,
        [
            FamilyName::Literal("Body Face".into()),
            FamilyName::Generic(GenericFamily::Serif)
        ]
    );
}

#[test]
fn a_named_page_rule_wins_over_the_page_side_and_the_first_page() {
    let sheet = parse_sheet(
        r#"
            @page { margin: 50pt; @bottom-right { content: "all" } }
            @page :right { margin-left: 60pt; @bottom-right { content: "right" } }
            @page :first { margin-left: 70pt; }
            @page cover { margin-left: 80pt; @bottom-right { content: none } }
            @page :nth(2 of cover) { margin-left: 90pt }
        "#,
    );
    let group = |position| PageGroup {
        name: Some("cover"),
        position,
        blank: false,
    };
    let bottom_right = MarginBoxPos::BottomRight.index();
    let first = sheet.page.resolve(0, group(1));
    assert_eq!(first.margin_left, Some(80.0));
    let content = first.boxes[bottom_right]
        .as_ref()
        .map(|b| b.content.clone());
    assert_eq!(content, Some(Some(None)));
    for (page, position) in [(0, 1), (1, 2), (2, 3)] {
        let rule = sheet.page.resolve(page, group(position));
        let dims = sheet.page.page_dims(page, group(position));
        assert_eq!(dims.margin_left, rule.margin_left, "page {page}");
    }
    assert_eq!(sheet.page.page_dims(1, group(2)).margin_left, Some(90.0));
}

#[test]
fn parses_page_floats_recto_breaks_and_first_except_strings() {
    let sheet = parse_sheet(
        "table { float: top } figure { float: left; break-before: recto } \
         .foot { float: bottom } @page { @top-left { content: string(name, first-except) } }",
    );
    let float = |tag: &str, class: &str| {
        let attr = Attr::new("", vec![class.into()], vec![]);
        sheet.resolve_box(tag, &attr, &[]).float
    };
    assert_eq!(float("table", ""), Some(PageFloat::Top));
    assert_eq!(float("figure", ""), None);
    assert_eq!(float("figure", "foot"), Some(PageFloat::Bottom));
    let figure = sheet.resolve_box("figure", &Attr::default(), &[]);
    assert_eq!(figure.break_before, Some(BreakBefore::Right));
    let content = sheet.page.default.boxes[0]
        .as_ref()
        .map(|b| b.content.clone());
    let name = ContentItem::StringRef("name".to_owned(), StringPolicy::FirstExcept);
    assert_eq!(content, Some(Some(Some(vec![name]))));
}

#[test]
fn div_column_lengths_and_fill_follow_the_cascade() {
    for (length, points) in [
        ("25.4mm", 72.0),
        ("2.54cm", 72.0),
        ("1in", 72.0),
        ("72pt", 72.0),
        ("96px", 72.0),
        ("2em", 22.0),
        ("1rem", 11.0),
    ] {
        let sheet = parse_sheet(&format!(
            "div {{ columns:2; column-fill:auto }} .index {{ column-count:4; gap:0 {length}; column-fill:balance }}"
        ));
        let attr = Attr::new("", vec!["index".into()], vec![]);
        let style = sheet.resolve_box("div", &attr, &[]);
        assert_eq!(style.columns, Some(4));
        assert_eq!(style.balance, Some(true));
        assert!((style.column_gap.unwrap().resolve(11.0, 11.0) - points).abs() < 0.001);
    }
}

#[test]
fn an_invalid_column_count_keeps_the_earlier_count() {
    for invalid in [
        "column-count: 0",
        "columns: 0",
        "columns: 0 100pt",
        "columns: -2",
    ] {
        let sheet = parse_sheet(&format!(
            "body {{ columns: 3; {invalid} }} .index {{ columns: 3 }} .index {{ {invalid} }}"
        ));
        let attr = Attr::new("", vec!["index".into()], vec![]);
        assert_eq!(sheet.body.columns, Some(3), "{invalid}");
        assert_eq!(
            sheet.resolve_box("div", &attr, &[]).columns,
            Some(3),
            "{invalid}"
        );
    }
    let sheet = parse_sheet("body { columns: 2 100pt }");
    assert_eq!(sheet.body.columns, Some(2));
}

#[test]
fn an_invalid_gap_changes_neither_axis() {
    let gaps = |css: &str| {
        let attr = Attr::new("", vec!["index".into()], vec![]);
        let style = parse_sheet(css).resolve_box("div", &attr, &[]);
        (style.row_gap, style.column_gap)
    };
    let base = ".index { gap: 3pt 4pt }";
    let kept = gaps(base);
    for invalid in [
        "12pt -5pt",
        "-5pt 12pt",
        "1pt 2pt 3pt",
        "1pt 2pt junk",
        "12pt junk",
        "",
    ] {
        let css = format!("{base} .index {{ gap: {invalid} }}");
        assert_eq!(gaps(&css), kept, "{invalid}");
    }
    let both = gaps(".index { gap: 1em }");
    assert!(both.0.is_some() && both.1.is_some());
}

#[test]
fn parses_blank_unnamed_nth_and_the_page_box() {
    let sheet = parse_sheet(
        r#"
            @page {
                size: 300pt 420pt;
                margin: 40pt;
                padding: 6pt;
                background-color: #eeeeee;
                border: 2pt solid #ff0000;
            }
            @page :blank { @top-center { content: "BLANK"; } }
            @page :nth(2) { @bottom-left { content: "N2"; } }
            @page :nth(1 of body) { counter-reset: page 1; }
            @page body:blank { counter-reset: page 3; }
        "#,
    );
    let plain = PageGroup {
        name: None,
        position: 1,
        blank: false,
    };
    let dims = sheet.page.page_dims(0, plain);
    assert_eq!(dims.border, [2.0; 4]);
    assert_eq!(dims.pad, [6.0; 4]);
    let rule = sheet.page.resolve(0, plain);
    let fill = rule.fill.flatten().expect("page background");
    assert!((fill[0] - 0xee as f64 / 255.0).abs() < 0.01);
    let borders = rule.resolved_borders([0.0, 0.0, 0.0]);
    assert!(
        borders
            .iter()
            .all(|side| side.is_some_and(|(_, width)| width == 2.0))
    );

    let blank = PageGroup {
        name: None,
        position: 1,
        blank: true,
    };
    assert_eq!(
        sheet.page.resolve(1, blank).boxes[MarginBoxPos::TopCenter.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::Text("BLANK".into())]))
    );
    assert_eq!(
        sheet.page.resolve(1, plain).boxes[MarginBoxPos::BottomLeft.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::Text("N2".into())]))
    );
    assert!(
        sheet.page.resolve(0, plain).boxes[MarginBoxPos::BottomLeft.index()]
            .as_ref()
            .is_none()
    );
    let body_blank = PageGroup {
        name: Some("body"),
        position: 2,
        blank: true,
    };
    assert_eq!(
        sheet.page.resolve(5, body_blank).page_counter_start,
        Some(3)
    );
    let body = PageGroup {
        name: Some("body"),
        position: 1,
        blank: false,
    };
    assert_eq!(sheet.page.resolve(4, body).page_counter_start, Some(1));
    let body_second = PageGroup {
        name: Some("body"),
        position: 2,
        blank: false,
    };
    assert_eq!(sheet.page.resolve(5, body_second).page_counter_start, None);
}

#[test]
fn parses_all_sixteen_margin_boxes_and_their_box_properties() {
    for name in [
        "@top-left",
        "@top-center",
        "@top-right",
        "@bottom-left",
        "@bottom-center",
        "@bottom-right",
        "@top-left-corner",
        "@top-right-corner",
        "@bottom-left-corner",
        "@bottom-right-corner",
        "@left-top",
        "@left-middle",
        "@left-bottom",
        "@right-top",
        "@right-middle",
        "@right-bottom",
    ] {
        assert!(MarginBoxPos::parse(name).is_some(), "{name}");
    }
    let sheet = parse_sheet(
        r#"
            @page {
                margin: 40pt;
                @top-left-corner { content: "TLC"; }
                @left-top {
                    content: "LT";
                    vertical-align: bottom;
                    width: 50%;
                    height: 20pt;
                    padding: 1pt 2pt 3pt 4pt;
                    margin: 5pt 6pt 7pt 8pt;
                    line-height: 1.5;
                    white-space: nowrap;
                    overflow: hidden;
                    text-overflow: ellipsis;
                    background: #ff0000;
                    border-top: 1pt solid #000000;
                    border-right-color: #00ff00;
                    border-left: 2pt solid #0000ff;
                }
            }
        "#,
    );
    let rule = &sheet.page.default;
    assert_eq!(
        rule.boxes[MarginBoxPos::TopLeftCorner.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![ContentItem::Text("TLC".into())]))
    );
    let left = rule.boxes[MarginBoxPos::LeftTop.index()]
        .as_ref()
        .expect("left-top box");
    assert_eq!(left.width, Some(FlexBasis::Percent(0.5)));
    assert_eq!(left.height, Some(FlexBasis::Points(20.0)));
    assert_eq!(left.vertical_align, Some(MarginVAlign::Bottom));
    assert_eq!(
        [left.pad_top, left.pad_right, left.pad_bottom, left.pad_left],
        [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]
    );
    assert_eq!(
        [
            left.margin_top,
            left.margin_right,
            left.margin_bottom,
            left.margin_left
        ],
        [Some(5.0), Some(6.0), Some(7.0), Some(8.0)]
    );
    assert_eq!(left.line_height, Some(1.5));
    assert_eq!(left.white_space, Some(WhiteSpace::Nowrap));
    assert_eq!(left.overflow, Some(Overflow::Hidden));
    assert_eq!(left.text_overflow, Some(TextOverflow::Ellipsis));
    assert_eq!(left.fill, Some(Some([1.0, 0.0, 0.0])));
    let borders = left.resolved_borders([0.0, 0.0, 0.0]);
    assert_eq!(borders[0], Some(([0.0, 0.0, 0.0], 1.0)));
    assert_eq!(borders[1], Some(([0.0, 1.0, 0.0], 0.75)));
    assert_eq!(borders[2], None);
    assert_eq!(borders[3], Some(([0.0, 0.0, 1.0], 2.0)));
}

#[test]
fn parses_string_set_lists_and_content_functions() {
    let sheet = parse_sheet(
        r#"
            h1 { string-set: ch attr(data-short) "-" content(text), first content(first-letter); }
            .note { string-set: before content(before), after content(after), lit "A" "B"; }
            @page { @top-left { content: attr(data-x) counter(section, upper-roman); } }
        "#,
    );
    let sets = sheet.headings[0].string_set.as_ref().expect("string-set");
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].name, "ch");
    assert_eq!(
        sets[0].pieces,
        vec![
            StringPiece::Attr("data-short".into()),
            StringPiece::Text("-".into()),
            StringPiece::ContentText,
        ]
    );
    assert_eq!(sets[1].name, "first");
    assert_eq!(sets[1].pieces, vec![StringPiece::FirstLetter]);
    let note = sheet.resolve_box("div", &Attr::new("", vec!["note".into()], vec![]), &[]);
    let sets = note.string_set.as_ref().expect("note string-set");
    assert_eq!(sets.len(), 3);
    assert_eq!(sets[0].pieces, vec![StringPiece::Before]);
    assert_eq!(sets[1].pieces, vec![StringPiece::After]);
    assert_eq!(
        sets[2].pieces,
        vec![StringPiece::Text("A".into()), StringPiece::Text("B".into())]
    );
    assert_eq!(
        sheet.page.default.boxes[MarginBoxPos::TopLeft.index()]
            .as_ref()
            .and_then(|b| b.content.clone()),
        Some(Some(vec![
            ContentItem::Attr("data-x".into()),
            ContentItem::CounterNamed("section".into(), CounterStyle::UpperRoman),
        ]))
    );
}
