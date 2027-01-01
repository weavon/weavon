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
            .and_then(|b| b.style.content.clone()),
        Some(None)
    );
    assert_eq!(
        p0.boxes[MarginBoxPos::BottomCenter.index()]
            .as_ref()
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![]))
    );

    // Page 1 (2nd page, even -> :left)
    let p1 = sheet.page.resolve(1, unnamed());
    assert_eq!(p1.margin_left, Some(90.0));
    assert_eq!(p1.margin_right, Some(54.0));
    assert_eq!(
        p1.boxes[MarginBoxPos::TopLeft.index()]
            .as_ref()
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![ContentItem::CounterPage(CounterStyle::Decimal)]))
    );
    assert_eq!(
        p1.boxes[MarginBoxPos::TopRight.index()]
            .as_ref()
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![ContentItem::StringRef(
            "chapter".into(),
            StringPolicy::First
        )]))
    );
    assert_eq!(
        p1.boxes[MarginBoxPos::BottomCenter.index()]
            .as_ref()
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![
            ContentItem::Text("Page ".into()),
            ContentItem::CounterPage(CounterStyle::Decimal),
            ContentItem::Text(" of ".into()),
            ContentItem::CounterPages(CounterStyle::Decimal),
        ]))
    );

    // Page 2 (3rd page, odd -> :right)
    let p2 = sheet.page.resolve(2, unnamed());
    assert_eq!(p2.margin_left, Some(54.0));
    assert_eq!(p2.margin_right, Some(90.0));
    assert_eq!(
        p2.boxes[MarginBoxPos::TopRight.index()]
            .as_ref()
            .and_then(|b| b.style.bold),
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
    assert_eq!(sheet.pseudos.len(), 3);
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
            .and_then(|b| b.style.content.clone()),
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
            .and_then(|b| b.style.content.clone()),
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
        Some(Some(vec![ContentItem::CounterPages(
            CounterStyle::UpperRoman
        )]))
    );
    assert_eq!(
        parse_content("counter(group-pages)"),
        Some(Some(vec![ContentItem::CounterGroupPages(
            CounterStyle::Decimal
        )]))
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
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![ContentItem::Text("Running".into())]))
    );
    assert_eq!(
        sheet.page.resolve(2, unnamed()).boxes[MarginBoxPos::TopCenter.index()]
            .as_ref()
            .and_then(|b| b.style.content.clone()),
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
    assert_eq!(sheet.pseudos.len(), 2);
    assert_eq!(sheet.pseudos[0].style.leader, Some(LeaderKind::Dots));
    assert_eq!(sheet.pseudos[1].style.leader, None);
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
        .map(|b| b.style.content.clone());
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
    let float = |tag: &'static str, class: &str| {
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
        .map(|b| b.style.content.clone());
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
fn parse_sheet_reports_ignored_css_once() {
    let (sheet, warnings) = parse_sheet_with_warnings(
        "article:hover { color: red } body { color: var(--x); position: absolute; columns: 2 100pt } \
         p::first-line { color: red } @page { bleed: 3mm; margin-top: bogus } \
         p { position: static }",
    );
    assert_eq!(sheet.body.columns, Some(2));
    let summaries: Vec<&str> = warnings.iter().map(|w| w.summary.as_str()).collect();
    assert_eq!(
        summaries,
        [
            "the rule 'article:hover { color: red }'",
            "the value 'var(--x)' of 'color' in 'body { color: var(--x) }'",
            "the property 'position' in 'body { position: absolute }'",
            "the value '2 100pt' of 'columns' in 'body { columns: 2 100pt }'",
            "the rule 'p::first-line { color: red }'",
            "the property 'bleed' in '@page { bleed: 3mm }'",
            "the value 'bogus' of 'margin-top' in '@page { margin-top: bogus }'",
        ]
    );
}

#[test]
fn parse_sheet_reports_no_warning_for_supported_css() {
    let (_, warnings) = parse_sheet_with_warnings(
        "body { font-size: 12pt; columns: 2; gap: 1pt 2pt; margin: 1pt 0; color: #333 } \
         .index { columns: 3; column-fill: auto; padding: 1pt 2pt; border-top: 1pt solid #333 } \
         @page :first { size: A4; margin: 1cm; @top-center { content: counter(page); color: #333 } } \
         a::after { content: 'link'; color: #333 }",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn parse_sheet_reports_unknown_page_at_rules_and_declaration_limits() {
    let (_, warnings) = parse_sheet_with_warnings("@page { @unknown { content: 'x'; } }");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].summary.contains("@page @unknown"));

    let decls = (0..=MAX_DECLARATIONS)
        .map(|i| format!("x{i}: 1"))
        .collect::<Vec<_>>()
        .join("; ");
    let (_, warnings) = parse_sheet_with_warnings(&format!("body {{ {decls} }}"));
    assert!(
        warnings
            .iter()
            .any(|w| w.summary == "the CSS after the declaration limit"),
        "{warnings:?}"
    );
}

#[test]
fn css_diagnostics_distinguish_invalid_values_and_preserve_literals() {
    let (sheet, warnings) = parse_sheet_with_warnings(
        r#"@import "missing.css"; p { color: red; color: bad; color: bad; color: bogus; broken; }
           @page { @top-center { content: "var(--literal)"; } }
           .note { font-weight: heavy; font-style: sloping }"#,
    );
    assert_eq!(sheet.para.color, parse_color("red"));
    assert_eq!(warnings.len(), 6, "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.summary.contains("literal")));
}

#[test]
fn ignored_priority_is_reported_once_and_quoted_text_stays_literal() {
    let (sheet, warnings) = parse_sheet_with_warnings(
        r#"p { color: red ! Important }
           @page { margin: 20pt !important; @top-left { content: "!important" } @unknown }"#,
    );
    assert_eq!(sheet.para.color, parse_color("red"));
    assert_eq!(sheet.margin, Some(20.0));
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].summary.contains("!important"));
    assert!(warnings[1].summary.contains("@unknown"));
}

struct TestChain {
    nodes: Vec<ElementData>,
}

impl ElementChain for TestChain {
    fn element(&self, node: usize) -> ElementData<&Attr> {
        self.nodes[node].borrowed()
    }

    fn parent(&self, node: usize) -> Option<usize> {
        (node + 1 < self.nodes.len()).then_some(node + 1)
    }
}

fn chain_rule(sheet: &Sheet, nodes: Vec<ElementData>) -> BoxRule {
    let chain = TestChain { nodes };
    sheet.resolve_box_in(&chain, 0)
}

fn test_attr(id: &str, classes: &[&str]) -> Attr {
    Attr::new(
        id,
        classes.iter().map(|class| (*class).into()).collect(),
        Vec::new(),
    )
}

fn test_el(tag: &'static str, attr: Attr, index: u32, siblings: u32) -> ElementData {
    ElementData::new(tag, attr, index, siblings)
}

#[test]
fn parses_and_matches_standard_selectors_for_elements() {
    let sheet = parse_sheet(
        "div p { display: none; } \
         .outer > p { color: #ff0000; } \
         .a.b#x { font-size: 14pt; } \
         p:first-child { margin-top: 1pt; } \
         p:last-child { margin-bottom: 2pt; } \
         p:nth-child(even) { color: #0000ff; } \
         * { text-decoration: underline; }",
    );
    let p = || test_el("p", test_attr("", &[]), 1, 2);
    let div = |attr: Attr| test_el("div", attr, 1, 1);

    let under_div = chain_rule(&sheet, vec![p(), div(test_attr("", &[]))]);
    assert_eq!(under_div.display, Some(Display::None));
    let deeper = chain_rule(
        &sheet,
        vec![
            p(),
            test_el("span", test_attr("", &[]), 1, 1),
            div(test_attr("", &[])),
        ],
    );
    assert_eq!(deeper.display, Some(Display::None));
    let outside = chain_rule(&sheet, vec![p()]);
    assert_eq!(outside.display, None);

    let direct = chain_rule(&sheet, vec![p(), div(test_attr("", &["outer"]))]);
    assert_eq!(direct.color, parse_color("#ff0000"));
    let nested = chain_rule(
        &sheet,
        vec![p(), div(test_attr("", &[])), div(test_attr("", &["outer"]))],
    );
    assert_eq!(nested.color, None);

    let compound = chain_rule(
        &sheet,
        vec![test_el("p", test_attr("x", &["a", "b"]), 1, 1)],
    );
    assert_eq!(compound.font_size, Some(Size::Points(14.0)));
    let missing_b = chain_rule(&sheet, vec![test_el("p", test_attr("x", &["a"]), 1, 1)]);
    assert_eq!(missing_b.font_size, None);

    let first = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 1, 2)]);
    assert_eq!(first.margin_top, Some(Gap::Box(Size::Points(1.0))));
    assert_eq!(first.margin_bottom, None);
    let last = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 2, 2)]);
    assert_eq!(last.margin_top, None);
    assert_eq!(last.margin_bottom, Some(Gap::Box(Size::Points(2.0))));
    let even = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 2, 3)]);
    assert_eq!(even.color, parse_color("#0000ff"));
    let odd = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 3, 3)]);
    assert_eq!(odd.color, None);

    assert!(outside.underline);
    let span = chain_rule(&sheet, vec![test_el("span", test_attr("", &[]), 1, 1)]);
    assert!(span.underline);
}

#[test]
fn matches_table_rows_and_cells_with_ancestor_positions() {
    let sheet = parse_sheet(
        "tbody tr:nth-child(even) td { display: none; } \
         tbody > tr:nth-child(3) { color: #ff0000; } \
         tbody tr:nth-child(2n+1) td { font-size: 13pt; }",
    );
    let td = test_el("td", test_attr("", &[]), 1, 1);
    let row = |index: u32| test_el("tr", test_attr("", &[]), index, 3);
    let tbody = test_el("tbody", test_attr("", &[]), 1, 1);
    let table = test_el("table", test_attr("", &[]), 1, 1);
    let rule = |index| {
        chain_rule(
            &sheet,
            vec![td.clone(), row(index), tbody.clone(), table.clone()],
        )
    };
    assert_eq!(rule(1).display, None);
    assert_eq!(rule(2).display, Some(Display::None));
    assert_eq!(rule(3).display, None);
    assert_eq!(rule(1).font_size, Some(Size::Points(13.0)));
    assert_eq!(rule(3).font_size, Some(Size::Points(13.0)));
    assert_eq!(rule(2).font_size, None);

    let row_rule = chain_rule(&sheet, vec![row(3), tbody, table]);
    assert_eq!(row_rule.color, parse_color("#ff0000"));
}

#[test]
fn selector_specificity_and_source_order_follow_the_cascade() {
    let sheet = parse_sheet(
        ".outer p { color: #0000ff; } \
         .outer > p { font-size: 16pt; } \
         * { margin: 0; } \
         p:first-child { color: #00aa00; } \
         #lead p { color: #ff0000; }",
    );
    let nodes = vec![
        test_el("p", test_attr("p1", &[]), 1, 2),
        test_el("div", test_attr("", &["outer"]), 1, 1),
        test_el("div", test_attr("lead", &[]), 1, 2),
    ];
    let rule = chain_rule(&sheet, nodes);
    assert_eq!(rule.color, parse_color("#ff0000"));
    assert_eq!(rule.font_size, Some(Size::Points(16.0)));
    assert_eq!(rule.margin_top, Some(Gap::Box(Size::Points(0.0))));
    assert_eq!(rule.margin_bottom, Some(Gap::Box(Size::Points(0.0))));

    let ordered = parse_sheet("p { color: #0000ff; } p { color: #ff0000; }");
    let rule = chain_rule(&ordered, vec![test_el("p", test_attr("", &[]), 1, 1)]);
    assert_eq!(rule.color, parse_color("#ff0000"));
}

#[test]
fn unsupported_selectors_are_skipped_without_hiding_supported_rules() {
    let sheet = parse_sheet(
        "p[class] { color: #ff0000; } \
         p:hover { color: #0000ff; } \
         p:not(.x) { color: #00aa00; } \
         div + p { color: #0000ff; } \
         div ~ p { color: #0000ff; } \
         p::before { content: \"x\"; } \
         p { font-size: 12pt; }",
    );
    let rule = chain_rule(
        &sheet,
        vec![
            test_el("p", test_attr("", &["x"]), 1, 1),
            test_el("div", test_attr("", &[]), 1, 1),
        ],
    );
    assert_eq!(rule.font_size, Some(Size::Points(12.0)));
    assert_eq!(rule.color, None);
}

#[test]
fn paragraph_and_heading_selectors_are_stored_as_box_rules() {
    let sheet = parse_sheet(
        "p { color: #ff0000; } .note { font-size: 12pt; } h1.title { color: #0000ff; }",
    );
    let plain = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 1, 1)]);
    assert_eq!(plain.color, parse_color("#ff0000"));
    let note = chain_rule(&sheet, vec![test_el("p", test_attr("", &["note"]), 1, 1)]);
    assert_eq!(note.color, parse_color("#ff0000"));
    assert_eq!(note.font_size, Some(Size::Points(12.0)));
    let heading = chain_rule(&sheet, vec![test_el("h1", test_attr("", &["title"]), 1, 1)]);
    assert_eq!(heading.color, parse_color("#0000ff"));
}

#[test]
fn media_queries_expand_print_and_skip_screen_rules() {
    assert_eq!(evaluate_media_query_list("print"), MediaEval::Applies);
    assert_eq!(evaluate_media_query_list("only print"), MediaEval::Applies);
    assert_eq!(evaluate_media_query_list("all"), MediaEval::Applies);
    assert_eq!(evaluate_media_query_list("not screen"), MediaEval::Applies);
    assert_eq!(
        evaluate_media_query_list("screen, print"),
        MediaEval::Applies
    );
    assert_eq!(evaluate_media_query_list("screen"), MediaEval::Skipped);
    assert_eq!(evaluate_media_query_list("not print"), MediaEval::Skipped);
    assert_eq!(evaluate_media_query_list("speech"), MediaEval::Skipped);
    assert_eq!(
        evaluate_media_query_list("print and (color)"),
        MediaEval::Unsupported
    );
    assert_eq!(
        evaluate_media_query_list("(min-width: 10pt)"),
        MediaEval::Unsupported
    );
    assert_eq!(evaluate_media_query_list(""), MediaEval::Applies);

    let sheet = parse_sheet(
        "@media print { p { color: #ff0000; } } \
         @media screen { p { color: #0000ff; display: none; } } \
         @media not print { p { font-size: 3pt; } } \
         @media all { p { margin-top: 2pt; } }",
    );
    let rule = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 1, 1)]);
    assert_eq!(rule.color, parse_color("#ff0000"));
    assert_eq!(rule.display, None);
    assert_eq!(rule.font_size, None);
    assert_eq!(rule.margin_top, Some(Gap::Box(Size::Points(2.0))));
    assert_eq!(sheet.para.color, parse_color("#ff0000"));
    assert_eq!(sheet.para.display, None);
}

#[test]
fn unsupported_media_features_skip_the_block_and_keep_other_rules() {
    for prelude in [
        "print and (min-width: 10pt)",
        "(color)",
        "not print and (color)",
    ] {
        let sheet = parse_sheet(&format!(
            "@media {prelude} {{ p {{ color: #ff0000; }} }} p {{ font-size: 12pt; }}"
        ));
        let rule = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 1, 1)]);
        assert_eq!(rule.color, None, "{prelude}");
        assert_eq!(rule.font_size, Some(Size::Points(12.0)), "{prelude}");
    }
}

#[test]
fn nested_media_and_page_rules_follow_the_medium() {
    let sheet = parse_sheet(
        "@media print { \
            @media screen { p { color: #ff0000; } } \
            p { font-size: 12pt; } \
            @page { margin: 50pt; } \
         } \
         @media screen { @page { margin: 99pt; } p { display: none; } }",
    );
    let rule = chain_rule(&sheet, vec![test_el("p", test_attr("", &[]), 1, 1)]);
    assert_eq!(rule.font_size, Some(Size::Points(12.0)));
    assert_eq!(rule.color, None);
    assert_eq!(rule.display, None);
    assert_eq!(sheet.margin, Some(50.0));
}

#[test]
fn repeated_selectors_keep_the_order_of_each_declaration() {
    let sheet = parse_sheet(".a { color: red } .b { color: blue } .a { font-size: 8pt }");
    let rule = chain_rule(&sheet, vec![test_el("p", test_attr("", &["a", "b"]), 1, 1)]);
    assert_eq!(rule.color, parse_color("blue"));
    assert_eq!(rule.font_size, Some(Size::Points(8.0)));
}

#[test]
fn nth_child_handles_signed_limits_and_rejects_malformed_expressions() {
    for bad in ["n1", "2 n", "n + -1", "o dd", "2 3", "n --2", "- n"] {
        assert!(parse_an_plus_b(bad).is_none(), "{bad}");
    }
    assert_eq!(parse_an_plus_b("-2N + 5"), Some((-2, 5)));
    let sheet = parse_sheet("p:nth-child(n-9223372036854775808) { display: none }");
    let rule = chain_rule(&sheet, vec![test_el("p", Attr::default(), 1, 1)]);
    assert_eq!(rule.display, Some(Display::None));
}

#[test]
fn deep_selectors_and_media_are_bounded_and_the_next_rule_survives() {
    let nested = "@media print {".repeat(1000);
    let closing = "}".repeat(1000);
    let deep = "div > ".repeat(256);
    let compound = ".a".repeat(500);
    let css = format!(
        "{nested} p {{display:none}} {closing} {deep}p, {compound} {{display:none}} p {{ color: red }}"
    );
    let (sheet, notes) = parse_sheet_with_warnings(&css);
    assert_eq!(notes.len(), 3);
    let rule = chain_rule(&sheet, vec![test_el("p", test_attr("", &["a"]), 1, 1)]);
    assert_eq!(rule.display, None);
    assert_eq!(rule.color, parse_color("red"));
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
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![ContentItem::Text("BLANK".into())]))
    );
    assert_eq!(
        sheet.page.resolve(1, plain).boxes[MarginBoxPos::BottomLeft.index()]
            .as_ref()
            .and_then(|b| b.style.content.clone()),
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
        rule.margin_box(MarginBoxPos::TopLeftCorner)
            .as_ref()
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![ContentItem::Text("TLC".into())]))
    );
    let left = rule
        .margin_box(MarginBoxPos::LeftTop)
        .as_ref()
        .expect("left-top box");
    assert_eq!(left.style.width, Some(FlexBasis::Percent(0.5)));
    assert_eq!(left.style.height, Some(FlexBasis::Points(20.0)));
    assert_eq!(left.style.vertical_align, Some(MarginVAlign::Bottom));
    assert_eq!(left.style.pad, [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]);
    assert_eq!(
        left.style.margin,
        [Some(5.0), Some(6.0), Some(7.0), Some(8.0)]
    );
    assert_eq!(left.style.line_height, Some(1.5));
    assert_eq!(left.style.white_space, Some(WhiteSpace::Nowrap));
    assert_eq!(left.style.overflow, Some(Overflow::Hidden));
    assert_eq!(left.style.text_overflow, Some(TextOverflow::Ellipsis));
    assert_eq!(left.style.fill, Some(Some([1.0, 0.0, 0.0])));
    let borders = left.style.resolved_borders([0.0, 0.0, 0.0]);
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
            .and_then(|b| b.style.content.clone()),
        Some(Some(vec![
            ContentItem::Attr("data-x".into()),
            ContentItem::CounterNamed("section".into(), CounterStyle::UpperRoman),
        ]))
    );
}

#[test]
fn page_cascade_compares_names_before_pseudos_and_preserves_equal_specificity_order() {
    let sheet = parse_sheet(
        "@page cover { margin: 30pt } @page :nth(1) { margin: 5pt } @page :first { margin: 8pt } @page :right { margin: 3pt } @page :nth(1 of cover) { margin-top: 10pt } @page cover:first { margin-top: 12pt }",
    );
    let group = PageGroup {
        name: Some("cover"),
        position: 1,
        blank: false,
    };
    let page = sheet.page.resolve(0, group);
    assert_eq!(page.margin_top, Some(12.));
    assert_eq!(page.margin_left, Some(30.));
    assert_eq!(sheet.page.resolve(0, unnamed()).margin_top, Some(8.));
    assert_eq!(sheet.page.resolve(2, unnamed()).margin_top, Some(3.));
}

#[test]
fn malformed_generated_content_is_reported_even_beside_a_valid_literal() {
    for token in [
        "counter(page,)",
        "counter(x, decimal, y)",
        "string(title, junk)",
        "string(title,last,x)",
        "bogus(foo)",
        "attr()",
    ] {
        let css = format!("@page {{ @top-left {{ content: 'title' {token} }} }}");
        let (_, notes) = parse_sheet_with_warnings(&css);
        assert_eq!(notes.len(), 1, "{css}");
    }
}

#[test]
fn descendant_matching_keeps_alternative_ancestors_without_recursing() {
    let css = format!(
        "section > div p {{ color: red }} {}p {{ display:none }}",
        "div ".repeat(31)
    );
    let sheet = parse_sheet(&css);
    let div = || test_el("div", Attr::default(), 1, 1);
    let mut nodes = vec![test_el("p", Attr::default(), 1, 1)];
    nodes.extend((0..31).map(|_| div()));
    nodes.push(test_el("section", Attr::default(), 1, 1));
    let rule = chain_rule(&sheet, nodes);
    assert_eq!(rule.color, parse_color("red"));
    assert_eq!(rule.display, Some(Display::None));
}

#[test]
fn media_lists_match_any_valid_query_and_an_empty_list_matches_all() {
    for media in ["", "print,", "(unknown), print", "not screen", "only PRINT"] {
        let sheet = parse_sheet(&format!("@media {media} {{ .标题 {{color:blue}} }}"));
        let node = test_el("p", test_attr("", &["标题"]), 1, 1);
        assert_eq!(
            chain_rule(&sheet, vec![node]).color,
            parse_color("blue"),
            "{media}"
        );
    }
}

#[test]
fn generated_content_uses_the_same_ancestry_and_specificity_as_box_styles() {
    let sheet = parse_sheet(
        r##"#toc > p a[href ^= "#"]::after { content:"specific" }
        .list a::after {content:"other"} a::after {content:"generic"}"##,
    );
    let mut chain = TestChain {
        nodes: vec![
            test_el("a", Attr::default(), 1, 1),
            test_el("p", Attr::default(), 1, 1),
            test_el("div", test_attr("toc", &["list"]), 1, 1),
        ],
    };
    let text = |chain: &TestChain, internal| {
        sheet
            .pseudo_style(LinkPseudoPos::After, chain, 0, internal)
            .unwrap()
            .content
            .clone()
    };
    assert_eq!(text(&chain, true), [ContentItem::Text("specific".into())]);
    assert_eq!(text(&chain, false), [ContentItem::Text("other".into())]);
    chain.nodes.insert(2, test_el("div", Attr::default(), 1, 1));
    assert_eq!(text(&chain, true), [ContentItem::Text("other".into())]);
}

#[test]
fn parse_sheet_reports_pseudo_rules_missing_content() {
    let (_, warnings) =
        parse_sheet_with_warnings("p::before { color: red; } p::after { font-weight: bold; }");
    let summaries: Vec<&str> = warnings.iter().map(|w| w.summary.as_str()).collect();
    assert_eq!(
        summaries,
        [
            "the rule 'p::before { color: red }'",
            "the rule 'p::after { font-weight: bold }'",
        ]
    );

    let (_, ok_warnings) = parse_sheet_with_warnings(
        "p::before { } p::after { } p::before { content: none; } p::after { content: 'ok'; color: red; }",
    );
    assert!(ok_warnings.is_empty(), "{ok_warnings:?}");
}

#[test]
fn parses_document_counters_list_style_and_content_functions() {
    let sheet = parse_sheet(
        "ol { counter-reset: item; list-style: none; } \
         li { counter-increment: item 2; list-style-type: lower-alpha; } \
         li::before { content: counter(item, lower-alpha) \") \"; color: #ff0000; } \
         p.note::after { content: counters(item, \".\", upper-roman) attr(data-x); }",
    );
    let ol = sheet.resolve_box("ol", &test_attr("", &[]), &[]);
    assert_eq!(ol.counter_reset, Some(vec![("item".into(), 0)]));
    assert_eq!(ol.list_style, Some(ListStyleType::None));
    let li = sheet.resolve_box("li", &test_attr("", &[]), &[]);
    assert_eq!(li.counter_increment, Some(vec![("item".into(), 2)]));
    assert_eq!(li.list_style, Some(ListStyleType::LowerAlpha));

    assert_eq!(sheet.pseudos.len(), 2);
    let before = &sheet.pseudos[0].style;
    assert_eq!(
        before.content,
        vec![
            ContentItem::CounterNamed("item".into(), CounterStyle::LowerAlpha),
            ContentItem::Text(") ".into()),
        ]
    );
    assert_eq!(before.rule.color, parse_color("#ff0000"));
    let after = &sheet.pseudos[1].style;
    assert_eq!(
        after.content,
        vec![
            ContentItem::Counters("item".into(), ".".into(), CounterStyle::UpperRoman),
            ContentItem::Attr("data-x".into()),
        ]
    );
    assert_eq!(
        parse_content("counter(item, lower-alpha)"),
        Some(Some(vec![ContentItem::CounterNamed(
            "item".into(),
            CounterStyle::LowerAlpha
        )]))
    );
    assert_eq!(
        parse_content("attr(data-label)"),
        Some(Some(vec![ContentItem::Attr("data-label".into())]))
    );
    assert_eq!(
        parse_content("counter(page)"),
        Some(Some(vec![ContentItem::CounterPage(CounterStyle::Decimal)]))
    );
}

#[test]
fn resolves_custom_properties_and_var_fallbacks() {
    let sheet = parse_sheet(
        ":root { --accent: #ff0000; --pad: 120pt; } \
         p.accent { color: var(--accent); } \
         p.fallback { color: var(--missing, #0000ff); } \
         p.bad { color: var(--missing); } \
         .shift { padding-left: var(--pad); }",
    );
    let accent = sheet.resolve_box("p", &test_attr("", &["accent"]), &[]);
    assert_eq!(accent.color, parse_color("#ff0000"));
    let fallback = sheet.resolve_box("p", &test_attr("", &["fallback"]), &[]);
    assert_eq!(fallback.color, parse_color("#0000ff"));
    let bad = sheet.resolve_box("p", &test_attr("", &["bad"]), &[]);
    assert_eq!(bad.color, None);
    let shift = sheet.resolve_box("div", &test_attr("", &["shift"]), &[]);
    assert_eq!(shift.pad[3], Some(120.0));
}

#[test]
fn custom_properties_inherit_and_cycles_are_invalid() {
    let sheet = parse_sheet(
        "div { --a: #00aa00; --b: var(--a); --c: var(--c); } \
         p.ok { color: var(--b); } p.cycle { color: var(--c, #112233); }",
    );
    let root = sheet.root_vars();
    let div_chain = TestChain {
        nodes: vec![test_el("div", test_attr("", &[]), 1, 1)],
    };
    let div_env = sheet.resolve_custom_in(&div_chain, 0, &root);
    let ok_chain = TestChain {
        nodes: vec![
            test_el("p", test_attr("", &["ok"]), 1, 2),
            test_el("div", test_attr("", &[]), 1, 1),
        ],
    };
    let ok_env = sheet.resolve_custom_in(&ok_chain, 0, &div_env);
    let green = sheet.resolve_box_in_env(&ok_chain, 0, &ok_env);
    assert_eq!(green.color, parse_color("#00aa00"));
    let cycle_chain = TestChain {
        nodes: vec![
            test_el("p", test_attr("", &["cycle"]), 2, 2),
            test_el("div", test_attr("", &[]), 1, 1),
        ],
    };
    let cycle_env = sheet.resolve_custom_in(&cycle_chain, 0, &div_env);
    let fallback = sheet.resolve_box_in_env(&cycle_chain, 0, &cycle_env);
    assert_eq!(fallback.color, parse_color("#112233"));
}

#[test]
fn pseudo_content_substitutes_custom_properties() {
    let sheet = parse_sheet(
        ":root { --prefix: \"PRE_\"; } \
         p::before { content: var(--prefix) var(--suffix, \"POST\"); } \
         p::after { content: var(--missing); color: #ff0000; }",
    );
    let chain = TestChain {
        nodes: vec![test_el("p", test_attr("", &[]), 1, 1)],
    };
    let env = sheet.resolve_custom_in(&chain, 0, &sheet.root_vars());
    let before = sheet
        .resolve_pseudo_in(&chain, 0, LinkPseudoPos::Before, false, &env)
        .expect("before rule");
    assert_eq!(
        before.content,
        vec![
            ContentItem::Text("PRE_".into()),
            ContentItem::Text("POST".into()),
        ]
    );
    let after = sheet
        .resolve_pseudo_in(&chain, 0, LinkPseudoPos::After, false, &env)
        .expect("after rule");
    assert!(after.content.is_empty());
    assert_eq!(after.style.color, parse_color("#ff0000"));
}
