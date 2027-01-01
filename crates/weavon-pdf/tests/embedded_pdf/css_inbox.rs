use super::*;

/// Builds a document with one style sheet and renders it to PDF, checking the
/// structure and diagnostics like the other embedded PDF tests.
fn render_css(css: &str, blocks: Vec<Block>) -> Vec<u8> {
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    pdf
}

#[test]
fn div_text_style_applies_size_line_height_and_alignment_to_paragraphs() {
    let css = r#"
        .title {
            font-size: 24pt;
            line-height: 1.5;
            text-align: center;
            color: #123456;
        }
    "#;
    let long = (0..80)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![Block::div(
            Attr::new("", vec!["title".into()], vec![]),
            vec![para(&long)],
        )],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    assert!(stream.contains("24 Tf"), "missing 24pt size:\n{stream}");
    let (x, _) = text_xy(stream, "word0").expect("first word");
    assert!(x > 72.0 + 10.0, "centered line starts at {x}");
    let (_, y0) = text_xy(stream, "word0").expect("first word");
    let (_, y1) = text_xy(stream, "word79").expect("last word");
    let lines = ((y0 - y1) / (24.0 * 1.5)).round();
    assert!(
        lines >= 1.0 && ((y0 - y1) - lines * 36.0).abs() < 0.2,
        "line height should follow 24pt * 1.5, y0={y0}, y1={y1}"
    );
}

#[test]
fn a_heading_size_and_line_height_stay_in_the_range_of_the_engine() {
    let heading = |rule: &str| {
        let blocks = vec![header(1, "a", "Topic"), para("Body")];
        let pdf = render_css(&format!("h1 {{ {rule} }}"), blocks);
        let stream = content_streams(&pdf).concat();
        let before = &stream[..stream.find("(Topic)").expect("the heading")];
        let size = before[..before.rfind(" Tf").expect("a font")]
            .rsplit(' ')
            .next()
            .and_then(|size| size.parse::<f64>().ok());
        let (_, top) = text_xy(&stream, "Topic").expect("the heading");
        let (_, below) = text_xy(&stream, "Body").expect("the text");
        (size.expect("a size"), top - below)
    };
    for (rule, size) in [
        ("font-size: 0pt; line-height: 0", 4.0),
        ("font-size: 0.001em", 4.0),
        ("font-size: 900pt", 96.0),
        ("font-size: 30pt", 30.0),
    ] {
        assert_eq!(heading(rule).0, size, "{rule}");
    }
    let (_, flat) = heading("font-size: 20pt; line-height: 0; margin-bottom: 0");
    assert!(flat > 9.0, "the text covers the heading: {flat}");
    let (_, tall) = heading("font-size: 20pt; line-height: 1000; margin-bottom: 0");
    assert!((20.0..90.0).contains(&tall), "{tall}");
}

#[test]
fn div_four_sided_padding_and_single_side_borders_apply() {
    let css = r#"
        .frame {
            padding-top: 20pt;
            padding-right: 30pt;
            padding-bottom: 10pt;
            padding-left: 100pt;
            border-top: 2pt solid #ff0000;
            border-left: 3pt solid #0000ff;
            border-bottom: 1pt solid #00ff00;
            background: #eeeeee;
        }
    "#;
    let pdf = render_css(
        css,
        vec![Block::div(
            Attr::new("", vec!["frame".into()], vec![]),
            vec![para("Inside")],
        )],
    );
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    let (x, _) = text_xy(stream, "Inside").expect("inside text");
    assert!(
        (x - 172.0).abs() < 1.0,
        "left padding of 100pt should move text to x=172, got {x}"
    );
    assert!(
        stream.contains("1 0 0 RG"),
        "missing red top border:\n{stream}"
    );
    assert!(
        stream.contains("0 0 1 RG"),
        "missing blue left border:\n{stream}"
    );
    assert!(
        stream.contains("0 1 0 RG"),
        "missing green bottom border:\n{stream}"
    );
}

#[test]
fn string_set_literal_feeds_the_running_header() {
    let css = r#"
        @page {
            margin: 72pt;
            @top-right { content: string(run); }
        }
        .cover { break-after: page; }
        .toc { page: toc; string-set: run "BOOK-TITLE"; break-after: page; }
    "#;
    let pdf = render_css(
        css,
        vec![
            Block::div(
                Attr::new("", vec!["cover".into()], vec![]),
                vec![para("CoverText")],
            ),
            Block::div(
                Attr::new("", vec!["toc".into()], vec![]),
                vec![para("ContentsText")],
            ),
            para("BodyText"),
        ],
    );
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3, "{pages:?}");
    assert!(
        !pages[0].contains("BOOK-TITLE"),
        "literal string must start on its page: {}",
        pages[0]
    );
    assert!(
        pages[1].contains("(BOOK-TITLE) Tj"),
        "toc header should show the literal: {}",
        pages[1]
    );
}

#[test]
fn paragraph_margins_collapse_with_heading_margins_and_links_take_css_color() {
    let css = r#"
        p { margin: 0 0 60pt; }
        h1 { margin: 5pt 0 4pt; }
        a { color: #ff0000; }
    "#;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            para("FirstLine"),
            header(1, "", "HeadingLine"),
            para("SecondLine"),
            Block::Para(vec![link("https://example.com/", "Redlink")]),
        ],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    let (_, first_y) = text_xy(stream, "FirstLine").expect("first paragraph");
    let (_, heading_y) = text_xy(stream, "HeadingLine").expect("heading");
    assert!(
        first_y - heading_y > 80.0,
        "p margin-bottom 60pt should collapse with h1 margin-top 5pt, got gap {}",
        first_y - heading_y
    );
    let red_line = stream
        .lines()
        .find(|line| line.contains("Redlink"))
        .expect("link text line");
    assert!(
        red_line.contains("1 0 0 rg"),
        "link should use the CSS color: {red_line}"
    );
}

#[test]
fn ignored_css_warns_once_per_rule_or_property() {
    let css = r#"
        body { color: var(--ink); position: absolute; columns: 2 100pt; }
        p { position: sticky; }
        p::first-line { color: red; }
        @page { bleed: 3mm; }
    "#;
    let document = doc(&[("pdf-css", meta_text(css))], vec![para("Body")]);
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let diagnostics = context.diagnostics();
    assert_eq!(diagnostics.len(), 5, "{:?}", codes(&context));
    assert!(diagnostics.iter().all(|d| d.code == "W_PDF_CSS_IGNORED"));
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity == weavon_core::Severity::Warning)
    );
    assert!(diagnostics.iter().all(|d| d.help.is_some()));
    let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert!(messages.iter().any(|m| m.contains("var(--ink)")));
    assert!(messages.iter().any(|m| m.contains("'position'")));
    assert!(messages.iter().any(|m| m.contains("2 100pt")));
    assert!(messages.iter().any(|m| m.contains("p::first-line")));
    assert!(messages.iter().any(|m| m.contains("'bleed'")));
}

#[test]
fn strict_mode_treats_ignored_css_as_errors() {
    let css = r#"
        body { color: var(--ink); position: absolute; columns: 2 100pt; }
        p::first-line { color: red; }
        @page { bleed: 3mm; }
    "#;
    let document = doc(&[("pdf-css", meta_text(css))], vec![para("Body")]);
    let mut writer_options = WriterOptions::default();
    writer_options.variables.insert("pdf-css-strict", "true");
    let mut context = Context::pure();
    let result = write_embedded_pdf_from_writer_options(&document, &writer_options, &mut context);
    let error = result.expect_err("strict mode fails");
    let diagnostics = context.diagnostics();
    assert_eq!(diagnostics.len(), 5, "{:?}", codes(&context));
    assert!(
        diagnostics
            .iter()
            .all(|d| d.code == "E_PDF_CSS_IGNORED" && d.severity == weavon_core::Severity::Error)
    );
    assert!(error.to_string().contains("pdf-css-strict"), "{error}");
}

#[test]
fn supported_css_emits_no_ignored_warnings() {
    let pdf = render_css(
        r#"
            body { font-size: 12pt; color: #333; columns: 2; gap: 1pt 2pt; }
            @page { margin: 72pt; @top-center { content: counter(page); } }
            a::after { content: 'note'; color: #333; }
        "#,
        vec![para("Body")],
    );
    check_structure(&pdf);
}

#[test]
fn zero_area_margin_boxes_keep_balanced_graphics_state_and_hide_overflow() {
    let cases = [
        (
            "@page { margin-left: 0; @left-middle { content: \"SideLeak\"; } }",
            "SideLeak",
        ),
        (
            "@page { margin: 10pt; @top-left { content: \"PadLeak\"; padding: 6pt; overflow: hidden; } }",
            "PadLeak",
        ),
        (
            "@page { margin: 40pt; @top-left { content: \"ZeroWLeak\"; width: 0pt; overflow: hidden; } }",
            "ZeroWLeak",
        ),
    ];
    for (css, hidden) in cases {
        let pdf = render_css(css, vec![para("Body")]);
        let pages = content_streams(&pdf);
        for page in &pages {
            check_marked_content(page);
        }
        let stream = pages.concat();
        assert!(stream.contains("Body"), "missing body text for {css}");
        assert!(
            !stream.contains(hidden),
            "zero-area margin box leaked {hidden} for {css}:\n{stream}"
        );
    }
}

#[test]
fn wrapper_paragraph_div_matches_p_selectors_and_applies_styles_once() {
    let wrapped = |class: &str, text: &str| {
        Block::div(
            Attr::new("", vec![class.into()], vec![("wrapper".into(), "1".into())]),
            vec![para(text)],
        )
    };

    let pdf_hidden = render_css(
        "div { display: none; }",
        vec![
            wrapped("big", "WrappedCM"),
            Block::div(Attr::default(), vec![para("RealDiv")]),
            para("PlainCM"),
        ],
    );
    let stream_hidden = content_streams(&pdf_hidden).concat();
    assert!(stream_hidden.contains("WrappedCM"), "{stream_hidden}");
    assert!(stream_hidden.contains("PlainCM"), "{stream_hidden}");
    assert!(!stream_hidden.contains("RealDiv"), "{stream_hidden}");

    let pdf_scale = render_css(
        ".big { font-size: 1.5em; }",
        vec![wrapped("big", "WrappedPara"), para("PlainPara")],
    );
    let stream_scale = content_streams(&pdf_scale).concat();
    assert!(
        stream_scale.contains("16.5 Tf"),
        "expected single 1.5em scale (16.5pt):\n{stream_scale}"
    );
    assert!(
        !stream_scale.contains("24.75 Tf"),
        "font-size must not compound twice:\n{stream_scale}"
    );

    let pdf_wrap_margin = render_css(
        ".lead { margin-top: 30pt; }",
        vec![para("First"), wrapped("lead", "Second")],
    );
    let pdf_div_margin = render_css(
        ".lead { margin-top: 30pt; }",
        vec![
            para("First"),
            Block::div(
                Attr::new("", vec!["lead".into()], vec![]),
                vec![para("Second")],
            ),
        ],
    );
    let wrap_stream = content_streams(&pdf_wrap_margin).concat();
    let div_stream = content_streams(&pdf_div_margin).concat();
    let (_, w_first) = text_xy(&wrap_stream, "First").expect("wrap First");
    let (_, w_second) = text_xy(&wrap_stream, "Second").expect("wrap Second");
    let (_, d_first) = text_xy(&div_stream, "First").expect("div First");
    let (_, d_second) = text_xy(&div_stream, "Second").expect("div Second");
    let wrap_gap = w_first - w_second;
    let div_gap = d_first - d_second;
    assert!(
        (wrap_gap - div_gap).abs() < 0.1,
        "wrapper gap {wrap_gap} diverged from real div gap {div_gap}"
    );
}

#[test]
fn heading_inside_container_honors_selector_matched_page_rule() {
    let css = r#"
        @page chapter { size: a5; @top-center { content: "CHAP"; } }
        .part h1 { page: chapter; }
    "#;
    let pdf = render_css(
        css,
        vec![
            para("First."),
            Block::div(
                Attr::new("", vec!["part".into()], vec![]),
                vec![header(1, "", "SubHeading"), para("Body.")],
            ),
        ],
    );
    let boxes = super::css_paged_media::media_boxes(&pdf);
    assert!(
        boxes.len() >= 2,
        "expected page break to chapter: {boxes:?}"
    );
    let (w, h) = boxes[1];
    assert!(
        (w - 419.53).abs() < 0.5 && (h - 595.28).abs() < 0.5,
        "expected A5 chapter page, got {boxes:?}"
    );
    let pages = content_streams(&pdf);
    assert!(
        pages[1].contains("CHAP"),
        "missing CHAP header: {}",
        pages[1]
    );
    assert!(
        pages[1].contains("SubHeading"),
        "missing SubHeading on chapter page: {}",
        pages[1]
    );
}

#[test]
fn forward_target_counter_honors_blank_page_counter_increment() {
    let css = r#"
        @page { margin: 72pt; @bottom-center { content: counter(page); } }
        @page :blank { counter-increment: page 0; @top-center { content: "BLANK"; } }
        h1 { break-before: right; }
        a::after { content: " -> p." target-counter(attr(href), page); }
    "#;
    let pdf = render_css(
        css,
        vec![
            Block::Para(vec![link("#ch2", "Jump")]),
            header(1, "ch2", "Ch2"),
            para("Body"),
        ],
    );
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3, "{pages:?}");
    assert!(
        pages[0].contains("-> p.2"),
        "forward target-counter should match printed page 2:\n{}",
        pages[0]
    );
    assert!(
        pages[1].contains("BLANK"),
        "page 2 should be blank:\n{}",
        pages[1]
    );
    assert!(
        pages[2].contains("Ch2") && pages[2].contains("(2) Tj"),
        "target page should print page 2:\n{}",
        pages[2]
    );
}

#[test]
fn table_row_head_columns_match_th_selectors_in_css_tree() {
    let cell = |text: &str, row_span: i64| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span,
        col_span: 1,
        content: vec![Block::Plain(words(text))],
    };
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
        ],
        head: TableHead::default(),
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 1,
            head: Vec::new(),
            body: vec![
                Row {
                    attr: Attr::default(),
                    cells: vec![cell("RowHead", 2), cell("DataOne", 1)],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![cell("DataTwo", 1)],
                },
            ],
        }],
        foot: TableFoot::default(),
    }));
    let css = "tbody tr > th { color: #ff0000; } tbody td th { color: #0000ff; }";
    let pdf = render_css(css, vec![table]);
    let stream = content_streams(&pdf).concat();
    let row_head_line = stream
        .lines()
        .find(|line| line.contains("RowHead"))
        .expect("RowHead line");
    assert!(
        row_head_line.contains("1 0 0 rg") && !row_head_line.contains("0 0 1 rg"),
        "row_head_columns cell should match tbody tr > th: {row_head_line}"
    );
    for data_word in ["DataOne", "DataTwo"] {
        let data_line = stream
            .lines()
            .find(|line| line.contains(data_word))
            .unwrap_or_else(|| panic!("{data_word} line"));
        assert!(
            !data_line.contains("1 0 0 rg") && !data_line.contains("0 0 1 rg"),
            "data cell {data_word} must stay td: {data_line}"
        );
    }
}

#[test]
fn strict_mode_rejects_pseudo_rules_without_content() {
    for css in [
        "p::before { color: red; }",
        "p::after { font-weight: bold; }",
    ] {
        let document = doc(&[("pdf-css", meta_text(css))], vec![para("Hello")]);
        let mut writer_options = WriterOptions::default();
        writer_options.variables.insert("pdf-css-strict", "true");
        let mut context = Context::pure();
        let error =
            write_embedded_pdf_from_writer_options(&document, &writer_options, &mut context)
                .expect_err("strict mode should reject pseudo rule missing content");
        assert!(error.to_string().contains("pdf-css-strict"), "{error}");
        let diagnostics = context.diagnostics();
        assert_eq!(diagnostics.len(), 1, "{:?}", codes(&context));
        assert_eq!(diagnostics[0].code, "E_PDF_CSS_IGNORED");
    }

    let document = doc(
        &[("pdf-css", meta_text("p::before { } p::after { }"))],
        vec![para("Hello")],
    );
    let mut writer_options = WriterOptions::default();
    writer_options.variables.insert("pdf-css-strict", "true");
    let mut context = Context::pure();
    let pdf = write_embedded_pdf_from_writer_options(&document, &writer_options, &mut context)
        .expect("empty pseudo rules should pass strict mode");
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn wrapper_paragraph_keeps_box_border_padding_and_inline_style() {
    let css = ".box { border: 1pt solid #ff0000; padding: 10pt; }";
    let blocks = vec![
        para("Before"),
        Block::div(
            Attr::new("", vec!["box".into()], vec![("wrapper".into(), "1".into())]),
            vec![para("Boxed")],
        ),
        Block::div(
            Attr::new(
                "",
                vec![],
                vec![
                    ("wrapper".into(), "1".into()),
                    (
                        "style".into(),
                        "border: 1pt solid #0000ff; padding: 12pt;".into(),
                    ),
                ],
            ),
            vec![para("InlineBoxed")],
        ),
        para("After"),
    ];
    let pdf = render_css(css, blocks);
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    check_marked_content(stream);
    assert!(stream.contains("1 0 0 RG"), "missing red border:\n{stream}");
    assert!(
        stream.contains("0 0 1 RG"),
        "missing blue inline-style border:\n{stream}"
    );
    let (boxed_x, _) = text_xy(stream, "Boxed").expect("Boxed");
    assert!(
        (boxed_x - 82.0).abs() < 0.5,
        "expected Boxed at x=82 (72+10), got {boxed_x}"
    );
    let (inline_x, _) = text_xy(stream, "InlineBoxed").expect("InlineBoxed");
    assert!(
        (inline_x - 84.0).abs() < 0.5,
        "expected InlineBoxed at x=84 (72+12), got {inline_x}"
    );
}

#[test]
fn wrapper_paragraph_keeps_callout_title_and_box() {
    let blocks = vec![Block::div(
        Attr::new(
            "warn-1",
            vec!["callout".into()],
            vec![
                ("kind".into(), "warning".into()),
                ("title".into(), "Careful".into()),
                ("wrapper".into(), "1".into()),
            ],
        ),
        vec![para("Body")],
    )];
    let pdf = render_css("", blocks);
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    check_marked_content(stream);
    assert!(
        stream.contains("(Careful) Tj"),
        "callout title missing:\n{stream}"
    );
    assert!(
        stream.contains("(Body) Tj"),
        "callout body missing:\n{stream}"
    );
    assert!(
        stream.contains("1 0.97 0.9 rg") && stream.contains("0.86 0.58 0.08"),
        "warning callout box fill/accent missing:\n{stream}"
    );
}

#[test]
fn wrapper_paragraph_keeps_string_set_running_header() {
    let css = r#"
        .chap { string-set: chap content(text); }
        @page { @top-center { content: "S=" string(chap); } }
    "#;
    let blocks = vec![Block::div(
        Attr::new(
            "",
            vec!["chap".into()],
            vec![("wrapper".into(), "1".into())],
        ),
        vec![para("Name")],
    )];
    let pdf = render_css(css, blocks);
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    check_marked_content(stream);
    assert!(
        stream.contains("(S=Name) Tj"),
        "running header lost wrapper string-set:\n{stream}"
    );
}

#[test]
fn wrapper_paragraph_keeps_tracked_change_marks() {
    let blocks = vec![
        Block::div(
            Attr::new(
                "",
                vec!["insertion".into()],
                vec![("wrapper".into(), "1".into())],
            ),
            vec![para("AddedWords")],
        ),
        Block::div(
            Attr::new(
                "",
                vec!["deletion".into()],
                vec![("wrapper".into(), "1".into())],
            ),
            vec![para("RemovedWords")],
        ),
    ];
    let pdf = render_css("", blocks);
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    check_marked_content(stream);
    let added_line = stream
        .lines()
        .find(|line| line.contains("AddedWords"))
        .expect("AddedWords");
    assert!(
        added_line.contains("0 0.47 0.2 rg"),
        "insertion color missing: {added_line}"
    );
    assert!(
        stream.contains("0 0.47 0.2 RG"),
        "insertion underline stroke missing:\n{stream}"
    );
    let removed_line = stream
        .lines()
        .find(|line| line.contains("RemovedWords"))
        .expect("RemovedWords");
    assert!(
        removed_line.contains("0.74 0.07 0.2 rg"),
        "deletion color missing: {removed_line}"
    );
    assert!(
        stream.contains("0.74 0.07 0.2 RG"),
        "deletion strikeout stroke missing:\n{stream}"
    );
}

#[test]
fn wrapper_paragraph_keeps_flex_item_styles() {
    let css = r#"
        .row { display: flex; }
        .a { width: 100pt; padding: 5pt; }
        .b { flex-grow: 1; padding: 5pt; }
    "#;
    let blocks = vec![Block::div(
        Attr::new("", vec!["row".into()], vec![]),
        vec![
            Block::div(
                Attr::new("", vec!["a".into()], vec![("wrapper".into(), "1".into())]),
                vec![para("ItemA")],
            ),
            Block::div(
                Attr::new("", vec!["b".into()], vec![("wrapper".into(), "1".into())]),
                vec![para("ItemB")],
            ),
        ],
    )];
    let pdf = render_css(css, blocks);
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    check_marked_content(stream);
    let (a_x, _) = text_xy(stream, "ItemA").expect("ItemA");
    let (b_x, _) = text_xy(stream, "ItemB").expect("ItemB");
    assert!(
        (a_x - 77.0).abs() < 0.5,
        "expected ItemA at x=77 (72+5), got {a_x}"
    );
    assert!(
        (b_x - 177.0).abs() < 0.5,
        "expected ItemB at x=177 (72+100+5), got {b_x}"
    );
}

#[test]
fn wrapper_paragraph_single_image_keeps_id_anchor_and_page_rule() {
    let dot = png_rows(
        4,
        2,
        &[
            vec![255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0],
            vec![255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0],
            vec![255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0],
            vec![255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0],
        ],
        0,
    );

    let css_link = r#"
        a::after { content: " p" target-counter(attr(href), page); }
        .later { break-before: page; }
    "#;
    let doc_link = doc(
        &[("pdf-css", meta_text(css_link))],
        vec![
            Block::Para(vec![link("#tgt", "go")]),
            Block::div(
                Attr::new(
                    "tgt",
                    vec!["later".into()],
                    vec![("wrapper".into(), "1".into())],
                ),
                vec![Block::Para(vec![image("dot.png", "alt", &[])])],
            ),
        ],
    );
    let mut ctx_link = media_context(&[("dot.png", &dot)]);
    let pdf_link = render_with(&doc_link, &mut ctx_link);
    assert!(ctx_link.diagnostics().is_empty(), "{:?}", codes(&ctx_link));
    let raw_link = text(&pdf_link);
    assert!(
        raw_link.contains("/Subtype /Link"),
        "wrapped single-image target lost its link annotation"
    );
    let pages_link = content_streams(&pdf_link);
    assert_eq!(pages_link.len(), 2, "{pages_link:?}");
    assert!(
        pages_link[0].contains("p2"),
        "wrapped single-image target-counter should print p2:\n{}",
        pages_link[0]
    );
    assert!(
        !pages_link[0].contains("p0"),
        "wrapped single-image target-counter printed p0:\n{}",
        pages_link[0]
    );

    let css_page = r#"
        @page chapter { size: a5; @top-center { content: "CHAP"; } }
        .chap-img { page: chapter; }
    "#;
    let doc_page = doc(
        &[("pdf-css", meta_text(css_page))],
        vec![
            para("First."),
            Block::div(
                Attr::new("", vec!["outer".into()], vec![]),
                vec![Block::div(
                    Attr::new(
                        "",
                        vec!["chap-img".into()],
                        vec![("wrapper".into(), "1".into())],
                    ),
                    vec![Block::Para(vec![image("dot.png", "alt", &[])])],
                )],
            ),
        ],
    );
    let mut ctx_page = media_context(&[("dot.png", &dot)]);
    let pdf_page = render_with(&doc_page, &mut ctx_page);
    assert!(ctx_page.diagnostics().is_empty(), "{:?}", codes(&ctx_page));
    let boxes = super::css_paged_media::media_boxes(&pdf_page);
    assert!(
        boxes.len() >= 2,
        "wrapped image inside Div should break to chapter page: {boxes:?}"
    );
    let (w, h) = boxes[1];
    assert!(
        (w - 419.53).abs() < 0.5 && (h - 595.28).abs() < 0.5,
        "expected A5 chapter page for wrapped image, got {boxes:?}"
    );
    let pages_page = content_streams(&pdf_page);
    assert!(
        pages_page[1].contains("CHAP") && pages_page[1].contains(" Do"),
        "expected CHAP header and drawn image on page 2:\n{}",
        pages_page[1]
    );
}

#[test]
fn wrapper_paragraph_keeps_multicol_layout_and_section_start() {
    let find_x = |page: &super::footnotes::Page, needle: &str| {
        page.texts
            .iter()
            .find(|glyphs| glyphs.text.contains(needle))
            .map(|glyphs| glyphs.x)
    };
    let body = (0..120)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");

    let wrapper_blocks = vec![
        Block::div(
            Attr::new("", vec!["two".into()], vec![("wrapper".into(), "1".into())]),
            vec![para(&body)],
        ),
        para("After"),
    ];
    let div_blocks = vec![
        Block::div(Attr::new("", vec!["two".into()], vec![]), vec![para(&body)]),
        para("After"),
    ];
    let wrapper_pdf = render_css(".two { column-count: 2; }", wrapper_blocks);
    let div_pdf = render_css(".two { column-count: 2; }", div_blocks);
    assert_eq!(content_streams(&wrapper_pdf), content_streams(&div_pdf));
    let wrapper_pages = super::footnotes::read_pages(&wrapper_pdf, 72.0);
    let first_x = find_x(&wrapper_pages[0], "word0").expect("word0");
    let last_x = find_x(&wrapper_pages[0], "word119").expect("word119");
    assert!(
        first_x < 100.0 && last_x > 250.0,
        "expected two columns for wrapper paragraph, got word0 x={first_x}, word119 x={last_x}"
    );

    let gap_blocks = vec![
        Block::div(
            Attr::new("", vec!["two".into()], vec![("wrapper".into(), "1".into())]),
            vec![para(&body)],
        ),
        para("After"),
    ];
    let gap_pdf = render_css(".two { columns: 2; column-gap: 20pt; }", gap_blocks);
    let gap_pages = super::footnotes::read_pages(&gap_pdf, 72.0);
    let gap_last_x = find_x(&gap_pages[0], "word119").expect("word119");
    let expected_right = 72.0 + (468.0 + 20.0) / 2.0;
    assert!(
        (gap_last_x - expected_right).abs() < 1.0,
        "expected second column near {expected_right} for 20pt gap, got {gap_last_x}"
    );

    let inline_blocks = vec![
        Block::div(
            Attr::new(
                "",
                vec![],
                vec![
                    ("style".into(), "column-count: 2".into()),
                    ("wrapper".into(), "1".into()),
                ],
            ),
            vec![para(&body)],
        ),
        para("After"),
    ];
    let inline_pdf = render_css("", inline_blocks);
    let inline_pages = super::footnotes::read_pages(&inline_pdf, 72.0);
    let inline_last_x = find_x(&inline_pages[0], "word119").expect("word119");
    assert!(
        inline_last_x > 250.0,
        "expected two columns for inline column-count, got word119 x={inline_last_x}"
    );

    let foot_css = "@page { margin: 78pt; } .two { column-count: 2; }";
    let mut foot_wrapper: Vec<Block> = (0..28).map(|i| para(&format!("Filler line {i}"))).collect();
    let mut foot_div = foot_wrapper.clone();
    foot_wrapper.push(Block::div(
        Attr::new("", vec!["two".into()], vec![("wrapper".into(), "1".into())]),
        vec![para(&body)],
    ));
    foot_div.push(Block::div(
        Attr::new("", vec!["two".into()], vec![]),
        vec![para(&body)],
    ));
    let foot_wrapper_pdf = render_css(foot_css, foot_wrapper);
    let foot_div_pdf = render_css(foot_css, foot_div);
    let foot_wrapper_streams = content_streams(&foot_wrapper_pdf);
    let foot_div_streams = content_streams(&foot_div_pdf);
    assert_eq!(foot_wrapper_streams.len(), 2);
    assert_eq!(foot_wrapper_streams, foot_div_streams);
    let foot_pages = super::footnotes::read_pages(&foot_wrapper_pdf, 78.0);
    assert!(
        find_x(&foot_pages[0], "word0").is_none()
            && find_x(&foot_pages[1], "word0").expect("word0 on page 2") < 100.0
            && find_x(&foot_pages[1], "word119").expect("word119 on page 2") > 250.0,
        "multicol wrapper near page foot should start cleanly in two columns on page 2"
    );
}

#[test]
fn wrapper_paragraph_matches_plain_para_em_margins_and_p_box_rules() {
    let em_css = "p { font-size: 1.5em; margin-top: 2em; }";
    let plain_pdf = render_css(em_css, vec![para("First"), para("Second")]);
    let wrapped_pdf = render_css(
        em_css,
        vec![
            para("First"),
            Block::div(
                Attr::new("", vec!["tag".into()], vec![("wrapper".into(), "1".into())]),
                vec![para("Second")],
            ),
        ],
    );
    let plain_stream = &content_streams(&plain_pdf)[0];
    let wrapped_stream = &content_streams(&wrapped_pdf)[0];
    let (_, plain_y1) = text_xy(plain_stream, "First").expect("First");
    let (_, plain_y2) = text_xy(plain_stream, "Second").expect("Second");
    let (_, wrapped_y1) = text_xy(wrapped_stream, "First").expect("First");
    let (_, wrapped_y2) = text_xy(wrapped_stream, "Second").expect("Second");
    assert!(
        ((plain_y1 - plain_y2) - (wrapped_y1 - wrapped_y2)).abs() < 0.1,
        "em margin diverged: plain={} wrapped={}",
        plain_y1 - plain_y2,
        wrapped_y1 - wrapped_y2
    );

    let p_box_css = "p { border: 1pt solid #ff0000; padding: 6pt; background: #eeeeee; }";
    let p_box_pdf = render_css(
        p_box_css,
        vec![
            para("Plain"),
            Block::div(
                Attr::new("", vec!["tag".into()], vec![("wrapper".into(), "1".into())]),
                vec![para("Tagged")],
            ),
        ],
    );
    let p_box_stream = &content_streams(&p_box_pdf)[0];
    let (plain_x, _) = text_xy(p_box_stream, "Plain").expect("Plain");
    let (tagged_x, _) = text_xy(p_box_stream, "Tagged").expect("Tagged");
    assert!(
        (plain_x - tagged_x).abs() < 0.1,
        "p box rule padded attributed paragraph: plain_x={plain_x} tagged_x={tagged_x}"
    );
    assert!(
        !p_box_stream.contains("1 0 0 RG"),
        "p border rule should not draw a box frame on an attributed paragraph:\n{p_box_stream}"
    );

    let class_box_css = ".box { border: 1pt solid #ff0000; padding: 6pt; background: #eeeeee; }";
    let class_box_pdf = render_css(
        class_box_css,
        vec![Block::div(
            Attr::new("", vec!["box".into()], vec![("wrapper".into(), "1".into())]),
            vec![para("Boxed")],
        )],
    );
    let class_box_stream = &content_streams(&class_box_pdf)[0];
    let (boxed_x, _) = text_xy(class_box_stream, "Boxed").expect("Boxed");
    assert!(
        (boxed_x - 78.0).abs() < 0.5 && class_box_stream.contains("1 0 0 RG"),
        "class box rule lost frame or padding: boxed_x={boxed_x}"
    );
}

#[test]
fn wrapper_paragraph_resolves_rem_margins_from_body_and_em_from_own_size() {
    let measure_gaps = |css: &str, middle: Block| {
        let pdf = render_css(css, vec![para("First"), middle, para("Last")]);
        let stream = &content_streams(&pdf)[0];
        let (_, y1) = text_xy(stream, "First").expect("First");
        let (_, y2) = text_xy(stream, "Middle").expect("Middle");
        let (_, y3) = text_xy(stream, "Last").expect("Last");
        (y1 - y2, y2 - y3)
    };
    let wrapped = |id: &str, classes: &[&str], style: Option<&str>| {
        let mut attrs = vec![("wrapper".into(), "1".into())];
        if let Some(inline) = style {
            attrs.push(("style".into(), inline.into()));
        }
        Block::div(
            Attr::new(id, classes.iter().map(|c| (*c).into()).collect(), attrs),
            vec![para("Middle")],
        )
    };
    let real_div = |classes: &[&str]| {
        Block::div(
            Attr::new("", classes.iter().map(|c| (*c).into()).collect(), vec![]),
            vec![para("Middle")],
        )
    };

    let (ref_11_top, ref_16_5_bot) = measure_gaps(
        ".tag { font-size: 18pt; margin-top: 11pt; margin-bottom: 16.5pt; }",
        wrapped("", &["tag"], None),
    );
    let (ref_18_top, _) = measure_gaps(
        ".tag { font-size: 18pt; margin-top: 18pt; }",
        wrapped("", &["tag"], None),
    );

    let (div_rem_top, div_rem_bot) = measure_gaps(
        ".tag { font-size: 18pt; margin-top: 1rem; margin-bottom: 1.5rem; }",
        real_div(&["tag"]),
    );
    let (class_rem_top, class_rem_bot) = measure_gaps(
        ".tag { font-size: 18pt; margin-top: 1rem; margin-bottom: 1.5rem; }",
        wrapped("", &["tag"], None),
    );
    assert!(
        (class_rem_top - ref_11_top).abs() < 0.1 && (class_rem_top - div_rem_top).abs() < 0.1,
        "class rem margin-top should match 11pt and Div: got={class_rem_top} ref_11pt={ref_11_top} div={div_rem_top}"
    );
    assert!(
        (class_rem_bot - ref_16_5_bot).abs() < 0.1 && (class_rem_bot - div_rem_bot).abs() < 0.1,
        "class rem margin-bottom should match 16.5pt and Div: got={class_rem_bot} ref_16_5pt={ref_16_5_bot} div={div_rem_bot}"
    );

    let (short_rem_top, short_rem_bot) = measure_gaps(
        ".tag { font-size: 18pt; margin: 1rem 0 1.5rem; }",
        wrapped("", &["tag"], None),
    );
    assert!(
        (short_rem_top - ref_11_top).abs() < 0.1 && (short_rem_bot - ref_16_5_bot).abs() < 0.1,
        "margin shorthand rem should match 11pt/16.5pt: top={short_rem_top} bot={short_rem_bot} ref=({ref_11_top}, {ref_16_5_bot})"
    );

    let (id_rem_top, id_rem_bot) = measure_gaps(
        "#t { font-size: 18pt; margin-top: 1rem; margin-bottom: 1.5rem; }",
        wrapped("t", &[], None),
    );
    assert!(
        (id_rem_top - ref_11_top).abs() < 0.1 && (id_rem_bot - ref_16_5_bot).abs() < 0.1,
        "id rem margins should match 11pt/16.5pt: top={id_rem_top} bot={id_rem_bot} ref=({ref_11_top}, {ref_16_5_bot})"
    );

    let (inline_rem_top, inline_rem_bot) = measure_gaps(
        "",
        wrapped(
            "",
            &[],
            Some("font-size: 18pt; margin-top: 1rem; margin-bottom: 1.5rem;"),
        ),
    );
    assert!(
        (inline_rem_top - ref_11_top).abs() < 0.1 && (inline_rem_bot - ref_16_5_bot).abs() < 0.1,
        "inline style rem margins should match 11pt/16.5pt: top={inline_rem_top} bot={inline_rem_bot} ref=({ref_11_top}, {ref_16_5_bot})"
    );

    let (class_em_top, _) = measure_gaps(
        ".tag { font-size: 18pt; margin-top: 1em; }",
        wrapped("", &["tag"], None),
    );
    assert!(
        (class_em_top - ref_18_top).abs() < 0.1,
        "class em margin-top should match 18pt own font size: got={class_em_top} ref_18pt={ref_18_top}"
    );

    let (p_plain_rem_top, _) =
        measure_gaps("p { font-size: 18pt; margin-top: 1rem; }", para("Middle"));
    let (p_wrapped_rem_top, _) = measure_gaps(
        "p { font-size: 18pt; margin-top: 1rem; }",
        wrapped("", &["tag"], None),
    );
    let (p_ref_11_top, _) =
        measure_gaps("p { font-size: 18pt; margin-top: 11pt; }", para("Middle"));
    assert!(
        (p_plain_rem_top - p_ref_11_top).abs() < 0.1
            && (p_wrapped_rem_top - p_plain_rem_top).abs() < 0.1,
        "p rem margin-top should match 11pt on plain and wrapped paragraphs: plain={p_plain_rem_top} wrapped={p_wrapped_rem_top} ref_11pt={p_ref_11_top}"
    );
}

#[test]
fn heading_resolves_rem_margins_from_body_and_em_from_own_size() {
    let measure_gaps = |css: &str| {
        let pdf = render_css(
            css,
            vec![para("First"), header(2, "sec", "Heading"), para("Last")],
        );
        let stream = &content_streams(&pdf)[0];
        let (_, y1) = text_xy(stream, "First").expect("First");
        let (_, y2) = text_xy(stream, "Heading").expect("Heading");
        let (_, y3) = text_xy(stream, "Last").expect("Last");
        (y1 - y2, y2 - y3)
    };

    let (ref_11_top, ref_16_5_bot) =
        measure_gaps("h2 { font-size: 18pt; margin-top: 11pt; margin-bottom: 16.5pt; }");
    let (ref_18_top, ref_27_bot) =
        measure_gaps("h2 { font-size: 18pt; margin-top: 18pt; margin-bottom: 27pt; }");

    let (rem_top, rem_bot) =
        measure_gaps("h2 { font-size: 18pt; margin-top: 1rem; margin-bottom: 1.5rem; }");
    assert!(
        (rem_top - ref_11_top).abs() < 0.1,
        "h2 rem margin-top should resolve against 11pt body size: got={rem_top} ref_11pt={ref_11_top}"
    );
    assert!(
        (rem_bot - ref_16_5_bot).abs() < 0.1,
        "h2 rem margin-bottom should resolve against 11pt body size: got={rem_bot} ref_16_5pt={ref_16_5_bot}"
    );

    let (em_top, em_bot) =
        measure_gaps("h2 { font-size: 18pt; margin-top: 1em; margin-bottom: 1.5em; }");
    assert!(
        (em_top - ref_18_top).abs() < 0.1,
        "h2 em margin-top should resolve against 18pt heading size: got={em_top} ref_18pt={ref_18_top}"
    );
    assert!(
        (em_bot - ref_27_bot).abs() < 0.1,
        "h2 em margin-bottom should resolve against 18pt heading size: got={em_bot} ref_27pt={ref_27_bot}"
    );
    assert!(
        ((em_top - rem_top) - 7.0).abs() < 0.1 && ((em_bot - rem_bot) - 10.5).abs() < 0.1,
        "em and rem gaps should differ by 7pt top and 10.5pt bottom: em=({em_top}, {em_bot}) rem=({rem_top}, {rem_bot})"
    );
}

#[test]
fn table_css_cell_padding_borders_and_text_align_apply() {
    let make_cell = |class: &str, text: &str| Cell {
        attr: if class.is_empty() {
            Attr::default()
        } else {
            Attr::new("", vec![class.into()], vec![])
        },
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![para(text)],
    };
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption {
            short: None,
            long: Vec::new(),
        },
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
        ],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![make_cell("", "Item"), make_cell("num", "Price")],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: vec![
                Row {
                    attr: Attr::default(),
                    cells: vec![make_cell("", "Widget"), make_cell("num", "42.00")],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![make_cell("", "Total"), make_cell("num", "42.00")],
                },
            ],
        }],
        foot: TableFoot::default(),
    }));

    let styled = render_css(
        "th { background: #1e3a5f; color: #ffffff; padding: 10pt 12pt; }\n\
         td { padding: 10pt 12pt; border-bottom: 2pt solid #cc0000; }\n\
         td.num { text-align: right; }",
        vec![table.clone()],
    );
    let plain = render_css("", vec![table]);
    let styled_stream = &content_streams(&styled)[0];
    let plain_stream = &content_streams(&plain)[0];

    assert!(
        styled_stream.contains("0.8 0 0 RG 2 w"),
        "expected custom red bottom border:\n{styled_stream}"
    );
    let (_, styled_w_y) = text_xy(styled_stream, "Widget").expect("Widget styled");
    let (_, styled_t_y) = text_xy(styled_stream, "Total").expect("Total styled");
    let (_, plain_w_y) = text_xy(plain_stream, "Widget").expect("Widget plain");
    let (_, plain_t_y) = text_xy(plain_stream, "Total").expect("Total plain");
    assert!(
        (styled_w_y - styled_t_y) > (plain_w_y - plain_t_y) + 6.0,
        "10pt cell padding should increase row height"
    );
    let (styled_num_x, _) = text_xy(styled_stream, "42.00").expect("42.00 styled");
    let (plain_num_x, _) = text_xy(plain_stream, "42.00").expect("42.00 plain");
    assert!(
        styled_num_x > plain_num_x + 40.0,
        "td.num text-align:right should shift x right: styled={styled_num_x}, plain={plain_num_x}"
    );
}
