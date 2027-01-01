use super::columns::{column_width_spec, resolve_column_widths};
use super::*;

mod structure;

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
    assert!(lines.expect("no deadline").len() > 1_000);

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
        let stopped = ts.wrap(&pieces, config, Direction::Ltr);
        assert_eq!(stopped.err().map(|error| *error.0), Some(expected));
    }
}

struct EmptyGraphics;

impl crate::graphics::Graphics for EmptyGraphics {
    fn image(
        &mut self,
        _: &mut weavon_core::Context,
        _: &str,
        _: &str,
    ) -> crate::PdfResult<Option<crate::graphics::Graphic>> {
        Ok(None)
    }

    fn data_uri(&mut self, _: &mut weavon_core::Context, _: &str) -> Option<String> {
        None
    }

    fn fragment(
        &mut self,
        _: &mut weavon_core::Context,
        _: &str,
    ) -> std::result::Result<crate::graphics::Graphic, String> {
        Err("no engine".to_owned())
    }
}

fn render_with_css(blocks: Vec<Block>, css_text: &str) -> Rendered {
    let mut settings = Settings {
        page_numbers: false,
        ..Settings::default()
    };
    if !css_text.is_empty() {
        let sheet = css::parse_sheet(css_text);
        if let Some(size) = sheet.body.font_size {
            settings.font_size = size.resolve(settings.font_size);
        }
        settings.sheet = sheet;
    }
    let doc = weavon_ast::Pandoc {
        blocks,
        ..Default::default()
    };
    render(
        &doc,
        &DocInfo::default(),
        &settings,
        Fonts::core().unwrap(),
        crate::display::TEST_CANVAS,
        &mut EmptyGraphics,
        &mut weavon_core::Context::pure(),
    )
    .unwrap()
}

fn test_cell(blocks: Vec<Block>) -> weavon_ast::Cell {
    weavon_ast::Cell {
        attr: Attr::default(),
        align: weavon_ast::Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: blocks,
    }
}

fn test_table(rows: Vec<Vec<Vec<Block>>>) -> Block {
    let cols = rows.first().map_or(0, Vec::len);
    let col_specs = (0..cols)
        .map(|_| weavon_ast::ColSpec {
            align: weavon_ast::Alignment::AlignDefault,
            width: weavon_ast::ColWidth::ColWidthDefault,
        })
        .collect();
    let table_rows = rows
        .into_iter()
        .map(|cells| weavon_ast::Row {
            attr: Attr::default(),
            cells: cells.into_iter().map(test_cell).collect(),
        })
        .collect();
    Block::Table(Box::new(weavon_ast::Table {
        attr: Attr::default(),
        caption: weavon_ast::Caption {
            short: None,
            long: Vec::new(),
        },
        col_specs,
        head: weavon_ast::TableHead {
            attr: Attr::default(),
            rows: Vec::new(),
        },
        bodies: vec![weavon_ast::TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: table_rows,
        }],
        foot: weavon_ast::TableFoot {
            attr: Attr::default(),
            rows: Vec::new(),
        },
    }))
}

#[test]
fn code_block_anchors_land_at_frame_top_across_pages_columns_and_table_cells() {
    let jump = |id: &str, label: &str| {
        Block::Para(vec![Inline::link(
            Attr::default(),
            vec![Inline::Str(label.into())],
            weavon_ast::Target::new(format!("#{id}"), ""),
        )])
    };

    let top_code = Block::code_block(
        Attr::new("code-top", vec!["c".into()], vec![]),
        "int a = 1;".into(),
    );
    let cols = Block::div(
        Attr::new("", vec!["columns".into()], vec![]),
        vec![
            Block::div(
                Attr::new("", vec!["column".into()], vec![]),
                vec![Block::Para(vec![Inline::Str("Left".into())])],
            ),
            Block::div(
                Attr::new("", vec!["column".into()], vec![]),
                vec![Block::code_block(
                    Attr::new("code-col", vec!["c".into()], vec![]),
                    "int b = 2;".into(),
                )],
            ),
        ],
    );

    let nested_table = Block::Table(Box::new(weavon_ast::Table {
        attr: Attr::new("cell-tbl", vec![], vec![]),
        caption: weavon_ast::Caption {
            short: None,
            long: Vec::new(),
        },
        col_specs: vec![weavon_ast::ColSpec {
            align: weavon_ast::Alignment::AlignDefault,
            width: weavon_ast::ColWidth::ColWidthDefault,
        }]
        .into(),
        head: weavon_ast::TableHead {
            attr: Attr::default(),
            rows: Vec::new(),
        },
        bodies: vec![weavon_ast::TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: vec![weavon_ast::Row {
                attr: Attr::default(),
                cells: vec![test_cell(vec![Block::Plain(vec![Inline::Str(
                    "nested".into(),
                )])])],
            }],
        }],
        foot: weavon_ast::TableFoot {
            attr: Attr::default(),
            rows: Vec::new(),
        },
    }));
    let tbl = test_table(vec![vec![
        vec![
            Block::code_block(Attr::new("cell-code", vec![], vec![]), "cell_fn();".into()),
            Block::header(
                3,
                Attr::new("cell-hdr", vec![], vec![]),
                vec![Inline::Str("CellHead".into())],
            ),
        ],
        vec![
            Block::div(
                Attr::new("cell-div", vec![], vec![]),
                vec![Block::Plain(vec![Inline::Str("CellDiv".into())])],
            ),
            Block::figure(
                Attr::new("cell-fig", vec![], vec![]),
                weavon_ast::Caption {
                    short: None,
                    long: Vec::new(),
                },
                vec![Block::Plain(vec![Inline::Str("CellFig".into())])],
            ),
            nested_table,
        ],
    ]]);

    let mut blocks = vec![
        jump("code-top", "Top"),
        jump("code-col", "Col"),
        jump("code-p2", "P2"),
        jump("cell-code", "CellCode"),
        jump("cell-hdr", "CellHdr"),
        jump("cell-div", "CellDiv"),
        jump("cell-fig", "CellFig"),
        jump("cell-tbl", "CellTbl"),
        top_code,
        cols,
        tbl,
    ];
    for i in 0..14 {
        blocks.push(Block::Para(vec![Inline::Str(
            format!("Spacer line {i}").into(),
        )]));
    }
    let p2_lines: String = (0..12)
        .map(|i| format!("int line_{i} = {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    blocks.push(Block::code_block(
        Attr::new("code-p2", vec!["c".into()], vec![]),
        p2_lines.into(),
    ));

    let rendered = render_with_css(blocks, "pre { break-inside: avoid; }");
    assert!(rendered.pages.len() >= 2, "expected page 2 spill");

    let dest = |name: &str| {
        rendered
            .named_dests
            .iter()
            .find(|(id, _, _, _)| id == name)
            .map(|(id, p, x, y)| (id.as_str(), *p, *x, *y))
    };

    let (_, top_page, top_x, _) = dest("code-top").expect("code-top anchor");
    assert_eq!(top_page, 0);
    assert!((top_x - 72.0).abs() < 0.5, "top_x={top_x}");

    let (_, col_page, col_x, _) = dest("code-col").expect("code-col anchor");
    assert_eq!(col_page, 0);
    assert!(col_x > 250.0, "right-column code block x={col_x}");

    let (_, p2_page, p2_x, p2_y) = dest("code-p2").expect("code-p2 anchor");
    assert_eq!(p2_page, 1, "pushed code block must anchor on page 2");
    assert!((p2_x - 72.0).abs() < 0.5, "p2_x={p2_x}");
    assert!(
        (p2_y - (792.0 - 72.0)).abs() < 1.0,
        "page-2 code block anchor must sit at frame top, got {p2_y}"
    );

    for id in ["cell-code", "cell-hdr", "cell-div", "cell-fig", "cell-tbl"] {
        assert!(dest(id).is_some(), "missing table-cell anchor {id}");
        let count = rendered
            .named_dests
            .iter()
            .filter(|(name, _, _, _)| name == id)
            .count();
        assert_eq!(count, 1, "table-cell anchor {id} must not duplicate");
    }

    assert_eq!(
        rendered.annots.len(),
        8,
        "all 8 internal links must resolve to annotations"
    );
}

#[test]
fn css_pre_rules_control_code_block_size_line_height_colors_and_display() {
    let code_text = "int x = 1;\nint y = 2;\nint z = 3;\nint w = 4;";
    let block = Block::code_block(Attr::new("styled-code", vec![], vec![]), code_text.into());

    let default_render = render_with_css(vec![block.clone()], "body { font-size: 10pt; }");
    let styled_render = render_with_css(
        vec![block.clone()],
        "body { font-size: 10pt; }\n\
         pre { font-size: 8pt; line-height: 1.2; color: #112233; background-color: #eeeeee; border: 1.5pt solid #445566; }",
    );
    let default_ops = &default_render.pages[0].drawn().text;
    let styled_ops = &styled_render.pages[0].drawn().text;
    assert!(
        default_ops.contains("size: 8.6,")
            && default_ops.contains("paint: Fill")
            && default_ops.contains("paint: Stroke"),
        "default 10pt body code block should use 8.6pt with fill and stroke: {default_ops}"
    );
    assert!(
        styled_ops.contains("size: 8.0,"),
        "CSS pre font-size: 8pt must apply: {styled_ops}"
    );
    assert!(
        !styled_ops.contains("size: 8.6,"),
        "styled code block must not retain 8.6pt: {styled_ops}"
    );
    assert!(
        styled_ops.contains("width: Some(1.5)")
            && styled_ops.contains("block_size: 50.4")
            && styled_ops.contains("color: [0.06666666666666667, 0.13333333333333333, 0.2]"),
        "CSS pre border width, line-height box height (50.4pt), and color must apply: {styled_ops}"
    );

    let mut spill_blocks = Vec::new();
    for i in 0..27 {
        spill_blocks.push(Block::Para(vec![Inline::Str(format!("Row {i}").into())]));
    }
    let ten_lines = (0..10)
        .map(|i| format!("int v{i} = {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    spill_blocks.push(Block::code_block(
        Attr::new("measure-code", vec![], vec![]),
        ten_lines.into(),
    ));
    let def_spill = render_with_css(
        spill_blocks.clone(),
        "body { font-size: 10pt; } pre { break-inside: avoid; }",
    );
    let compact_fit = render_with_css(
        spill_blocks,
        "body { font-size: 10pt; } pre { font-size: 6pt; line-height: 1.0; break-inside: avoid; }",
    );
    assert_eq!(
        def_spill.pages.len(),
        2,
        "default code block height must spill to page 2 under break-inside: avoid"
    );
    assert_eq!(
        compact_fit.pages.len(),
        1,
        "compact pre font-size/line-height must fit on page 1 via measure_block_height"
    );

    let mut keep_blocks = Vec::new();
    for i in 0..30 {
        keep_blocks.push(Block::Para(vec![Inline::Str(format!("Lead {i}").into())]));
    }
    keep_blocks.push(Block::code_block(
        Attr::new("fit-code", vec![], vec![]),
        "x = 1;".into(),
    ));
    let keep_default = render_with_css(
        keep_blocks.clone(),
        "body { font-size: 10pt; } p { break-after: avoid; }",
    );
    let keep_tall = render_with_css(
        keep_blocks,
        "body { font-size: 10pt; } p { break-after: avoid; } pre { font-size: 40pt; line-height: 2.0; }",
    );
    assert!(
        keep_tall.pages.len() > keep_default.pages.len(),
        "tall CSS pre initial fit height must push kept pair to next page (default={}, tall={})",
        keep_default.pages.len(),
        keep_tall.pages.len()
    );

    let plain_render = render_with_css(
        vec![block.clone()],
        "pre { background-color: transparent; border: none; }",
    );
    let plain_ops = &plain_render.pages[0].drawn().text;
    assert!(
        !plain_ops.contains("paint: Fill") && !plain_ops.contains("paint: Stroke"),
        "transparent background and border: none must omit code frame fill/stroke: {plain_ops}"
    );

    let hidden_render = render_with_css(vec![block.clone()], "pre { display: none; }");
    assert!(
        hidden_render.named_dests.is_empty(),
        "hidden code block must not emit anchor: {:?}",
        hidden_render.named_dests
    );
    let hidden_ops = &hidden_render.pages[0].drawn().text;
    assert!(
        !hidden_ops.contains("Text(") && !hidden_ops.contains("Path("),
        "hidden code block must not draw text or frame: {hidden_ops}"
    );

    let cell_table = test_table(vec![vec![vec![block]]]);
    let cell_render = render_with_css(
        vec![cell_table],
        "body { font-size: 10pt; } pre { font-size: 7pt; }",
    );
    let cell_ops = &cell_render.pages[0].drawn().text;
    assert!(
        cell_ops.contains("size: 7.0,"),
        "table-cell code block must honor pre font-size: {cell_ops}"
    );
}

#[test]
fn empty_anchored_blocks_in_table_cells_keep_row_height_and_record_anchors() {
    let jump = |id: &str| {
        Block::Para(vec![Inline::link(
            Attr::default(),
            vec![Inline::Str(id.into())],
            weavon_ast::Target::new(format!("#{id}"), ""),
        )])
    };
    let make_doc = |with_ids: bool, with_link: bool| {
        let mut blocks = vec![
            Block::Para(vec![Inline::Str("R1".into())]),
            Block::Para(vec![Inline::Str("R2".into())]),
            Block::Para(vec![Inline::Str("R3".into())]),
            if with_link {
                jump("a0")
            } else {
                Block::Para(vec![Inline::Str("R4".into())])
            },
        ];
        let rows: Vec<Vec<Vec<Block>>> = (0..6)
            .map(|i| {
                let div_attr = if with_ids {
                    Attr::new(format!("a{i}"), vec![], vec![])
                } else {
                    Attr::default()
                };
                vec![
                    vec![
                        Block::Para(vec![Inline::Str("x".into())]),
                        Block::div(div_attr, vec![]),
                    ],
                    vec![Block::Para(vec![Inline::Str("y".into())])],
                ]
            })
            .collect();
        blocks.push(test_table(rows));
        blocks
    };
    let css = "@page { size: 400pt 320pt; margin: 40pt; } table { break-inside: avoid; }";
    let with_ids = render_with_css(make_doc(true, false), css);
    let without_ids = render_with_css(make_doc(false, false), css);
    let with_link = render_with_css(make_doc(true, true), css);
    assert_eq!(without_ids.pages.len(), 1);
    assert_eq!(
        with_ids.pages.len(),
        1,
        "empty anchored div in cell must not add a blank line or split keep-together table"
    );
    assert_eq!(with_link.pages.len(), 1);
    assert_eq!(
        with_ids.pages[0].drawn().text,
        without_ids.pages[0].drawn().text,
        "cell geometry must match when trailing empty div has an id"
    );
    for i in 0..6 {
        let id = format!("a{i}");
        assert!(
            with_ids
                .named_dests
                .iter()
                .any(|(name, _, _, _)| name == &id),
            "missing destination {id}: {:?}",
            with_ids.named_dests
        );
    }
    assert_eq!(with_link.annots.len(), 1, "link to #a0 must resolve");

    let placement_table = |with_ids: bool| {
        let div = |id: &str, children: Vec<Block>| {
            let attr = if with_ids {
                Attr::new(id, vec![], vec![])
            } else {
                Attr::default()
            };
            Block::div(attr, children)
        };
        test_table(vec![
            vec![
                vec![
                    div("before", vec![]),
                    Block::Para(vec![Inline::Str("x".into())]),
                ],
                vec![Block::Para(vec![Inline::Str("y".into())])],
            ],
            vec![
                vec![div("only", vec![])],
                vec![Block::Para(vec![Inline::Str("y".into())])],
            ],
            vec![
                vec![
                    Block::Para(vec![Inline::Str("x".into())]),
                    div("mid", vec![]),
                    Block::Para(vec![Inline::Str("z".into())]),
                ],
                vec![Block::Para(vec![Inline::Str("y".into())])],
            ],
            vec![
                vec![
                    Block::Para(vec![Inline::Str("x".into())]),
                    div("outer", vec![div("inner", vec![])]),
                ],
                vec![Block::Para(vec![Inline::Str("y".into())])],
            ],
        ])
    };
    let placed_with = render_with_css(vec![placement_table(true)], "");
    let placed_without = render_with_css(vec![placement_table(false)], "");
    assert_eq!(
        placed_with.pages[0].drawn().text,
        placed_without.pages[0].drawn().text,
        "leading, sole, middle, and nested empty anchored divs must match no-id geometry"
    );
    for id in ["before", "only", "mid", "outer", "inner"] {
        assert!(
            placed_with
                .named_dests
                .iter()
                .any(|(name, _, _, _)| name == id),
            "missing destination {id}: {:?}",
            placed_with.named_dests
        );
    }
}

#[test]
fn css_pre_per_side_borders_draw_configured_sides() {
    let block = Block::code_block(Attr::default(), "plain code".into());

    let left_only = render_with_css(
        vec![block.clone()],
        "pre { border-left: 3pt solid #ff0000; }",
    );
    let left_ops = &left_only.pages[0].drawn().text;
    assert!(
        left_ops.contains("paint: Fill")
            && left_ops.contains("stroke: Some([1.0, 0.0, 0.0])")
            && left_ops.contains("width: Some(3.0)")
            && left_ops.contains("paint: Stroke"),
        "pre border-left must draw red 3pt stroke: {left_ops}"
    );

    let top_bottom = render_with_css(
        vec![block.clone()],
        "pre { border-top: 1pt solid #0000ff; border-bottom: 2pt solid #00ff00; }",
    );
    let tb_ops = &top_bottom.pages[0].drawn().text;
    assert!(
        tb_ops.contains("stroke: Some([0.0, 0.0, 1.0])")
            && tb_ops.contains("width: Some(1.0)")
            && tb_ops.contains("stroke: Some([0.0, 1.0, 0.0])")
            && tb_ops.contains("width: Some(2.0)"),
        "pre border-top and border-bottom must draw both sides: {tb_ops}"
    );

    let mixed = render_with_css(
        vec![block],
        "pre { border: 1pt solid #000000; border-left: 3pt solid #ff0000; }",
    );
    let mixed_ops = &mixed.pages[0].drawn().text;
    assert!(
        mixed_ops.contains("stroke: Some([0.0, 0.0, 0.0])")
            && mixed_ops.contains("width: Some(1.0)")
            && mixed_ops.contains("stroke: Some([1.0, 0.0, 0.0])")
            && mixed_ops.contains("width: Some(3.0)"),
        "pre mixed shorthand and per-side override must draw all configured sides: {mixed_ops}"
    );
}

#[test]
fn empty_paragraphs_and_empty_blocks_in_table_cells_keep_lines() {
    let cell_table = |blocks: Vec<Block>| test_table(vec![vec![blocks]]);
    let base_ops = render_with_css(
        vec![cell_table(vec![
            Block::Para(vec![Inline::Str("x".into())]),
            Block::Para(vec![Inline::Str("z".into())]),
        ])],
        "",
    )
    .pages[0]
        .drawn()
        .text
        .clone();
    let empty_para = render_with_css(
        vec![cell_table(vec![
            Block::Para(vec![Inline::Str("x".into())]),
            Block::Para(vec![]),
            Block::Para(vec![Inline::Str("z".into())]),
        ])],
        "",
    );
    let empty_para_ops = &empty_para.pages[0].drawn().text;
    assert_ne!(
        empty_para_ops, &base_ops,
        "empty Para between x and z in a cell must keep its blank line"
    );

    let span_anchor = render_with_css(
        vec![cell_table(vec![
            Block::Para(vec![Inline::Str("x".into())]),
            Block::Para(vec![Inline::span(
                Attr::new("k", vec![], vec![]),
                Vec::new(),
            )]),
            Block::Para(vec![Inline::Str("z".into())]),
        ])],
        "",
    );
    assert_eq!(
        &span_anchor.pages[0].drawn().text,
        empty_para_ops,
        "inline-anchor-only Para between x and z must match empty Para geometry"
    );
    assert!(
        span_anchor
            .named_dests
            .iter()
            .any(|(name, _, _, _)| name == "k"),
        "missing inline anchor destination k: {:?}",
        span_anchor.named_dests
    );

    for (label, mid) in [
        (
            "empty code block",
            Block::code_block(Attr::default(), String::new().into()),
        ),
        (
            "empty header",
            Block::header(2, Attr::new("h", vec![], vec![]), Vec::new()),
        ),
        ("empty line block", Block::LineBlock(vec![Vec::new()])),
    ] {
        let rendered = render_with_css(
            vec![cell_table(vec![
                Block::Para(vec![Inline::Str("x".into())]),
                mid,
                Block::Para(vec![Inline::Str("z".into())]),
            ])],
            "",
        );
        assert_eq!(
            &rendered.pages[0].drawn().text,
            empty_para_ops,
            "{label} between x and z must preserve its blank line"
        );
    }

    let empty_div = render_with_css(
        vec![cell_table(vec![
            Block::Para(vec![Inline::Str("x".into())]),
            Block::div(Attr::new("d1", vec![], vec![]), Vec::new()),
            Block::Para(vec![Inline::Str("z".into())]),
        ])],
        "",
    );
    assert_eq!(
        empty_div.pages[0].drawn().text,
        base_ops,
        "empty anchored Div between x and z must not add a blank line"
    );
    assert!(
        empty_div
            .named_dests
            .iter()
            .any(|(name, _, _, _)| name == "d1")
    );

    let nested_div = render_with_css(
        vec![cell_table(vec![
            Block::Para(vec![Inline::Str("x".into())]),
            Block::div(
                Attr::new("outer", vec![], vec![]),
                vec![Block::div(Attr::new("inner", vec![], vec![]), Vec::new())],
            ),
            Block::Para(vec![Inline::Str("z".into())]),
        ])],
        "",
    );
    assert_eq!(
        nested_div.pages[0].drawn().text,
        base_ops,
        "nested empty anchored Divs between x and z must not add a blank line"
    );
    for id in ["outer", "inner"] {
        assert!(
            nested_div
                .named_dests
                .iter()
                .any(|(name, _, _, _)| name == id),
            "missing nested div destination {id}: {:?}",
            nested_div.named_dests
        );
    }
}
