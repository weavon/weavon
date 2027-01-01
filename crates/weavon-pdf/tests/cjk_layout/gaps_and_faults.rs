use super::*;
use weavon_ast::OrderedMap;

// ---------------------------------------------------------------------------
// Gap 1: Justified CJK prose uses Knuth-Plass CJK glue, exact measure, Tz=100
// ---------------------------------------------------------------------------

#[test]
fn gap1_justified_spaceless_chinese_pdf_hits_exact_measure_without_glyph_distortion() {
    let para_text = "现代中文排版引擎在处理没有空格的连续汉字段落时，应当通过汉字之间的可伸缩弹性间距实现平稳均匀的两端对齐，避免回退到贪心断行或通过横向拉伸方块字形来勉强凑满行宽。与此同时，动态规划断行算法能够纵览整段文字的松紧分布，确保相邻行之间字距变化柔和自然，并在标点压缩与禁则约束共同作用下呈现接近专业书籍的版面质感。";
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("10pt".into()));
    meta.0.insert(
        "geometry".into(),
        MetaValue::MetaString("margin=72pt".into()),
    );
    let document = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![Inline::Str(para_text.into())])],
    };
    let (pdf, ctx) = render_with_synth_font(
        &document,
        para_text,
        false,
        Some("body { text-align: justify; }"),
    );
    assert!(
        ctx.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        ctx.diagnostics()
    );

    let pages = inspect_pdf_pages(&pdf);
    assert_eq!(pages.len(), 1);
    let lines = &pages[0].0;
    assert!(lines.len() >= 3, "expected >=3 lines, got {}", lines.len());

    // Default Letter width 612pt - 2 * 72pt = 468pt -> content box [72.0, 540.0].
    let left_margin = 72.0;
    let right_margin = 540.0;
    for (idx, line) in lines[..lines.len() - 1].iter().enumerate() {
        assert!(
            (line.left_x() - left_margin).abs() < 0.5,
            "line {idx} left edge {:.2} != {left_margin}: {:?}",
            line.left_x(),
            line.text()
        );
        // Rightmost glyph ink edge must reach the right margin within 0.5pt
        // (trimmed fullwidth stop/comma has ink ending at x + 0.5*font_size).
        let last = line.glyphs.last().unwrap();
        let last_ch = last.text.chars().next().unwrap_or(' ');
        let right_edge = if is_close_or_stop_punct(last_ch) {
            last.x + last.width_pt * 0.5
        } else {
            last.x + last.width_pt
        };
        assert!(
            (right_edge - right_margin).abs() < 0.6,
            "line {idx} right edge {right_edge:.2} != {right_margin} (greedy fallback?): {:?}",
            line.text()
        );
        for g in &line.glyphs {
            assert!(
                (g.tz - 100.0).abs() < 0.01,
                "line {idx} distorted CJK glyph {:?} with Tz={}",
                g.text,
                g.tz
            );
        }
    }
    assert_no_kinsoku_violations(&pages, "gap1");
    let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
    assert!(report.passed, "PDF/A-2u failed: {report:?}");
    let ua = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
    assert!(ua.passed, "PDF/UA-1 failed: {ua:?}");
}

// ---------------------------------------------------------------------------
// Gap 2: Automatic CJK-Latin & CJK-digit spacing in rendered PDF coordinates
// ---------------------------------------------------------------------------

#[test]
fn gap2_pdf_autospace_measures_quarter_em_and_respects_spaces_punct_footnotes_and_hangul() {
    let corpus = "使用Rust开发2026年系统。使用 Rust 开发 2026 年。中文，Rust。注释点脚内容한국어PDF를2026년에粗体";
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("10pt".into()));
    let document = Pandoc {
        meta,
        blocks: vec![
            // Line 1: auto-spaced CJK <-> Latin & digits (including cross-inline bold)
            Block::Para(vec![
                Inline::Str("使用Rust开发2026年系统。".into()),
                Inline::Strong(vec![Inline::Str("粗体".into())]),
                Inline::Str("API".into()),
            ]),
            // Line 2: explicit source space (must not double-space)
            Block::Para(words("使用 Rust 开发 2026 年。")),
            // Line 3: CJK + footnote superscript (no autospace before marker)
            Block::Para(vec![
                Inline::Str("注释点".into()),
                Inline::Note(vec![Block::Para(vec![Inline::Str("注脚内容。".into())])]),
            ]),
            // Line 4: Korean Hangul + Latin/digits (NO autospace per KLReq / CSS Text 4)
            Block::Para(vec![Inline::Str("한국어PDF를2026년에".into())]),
        ],
    };
    let (pdf, _) =
        render_with_synth_font(&document, corpus, false, Some("body { text-align: left; }"));
    let pages = inspect_pdf_pages(&pdf);
    let lines = &pages[0].0;

    // Helper: find gap `next.x - (prev.x + prev.width_pt)` between consecutive glyphs.
    let gap_between = |line: &VisualLine, a: &str, b: &str| -> f64 {
        for pair in line.glyphs.windows(2) {
            if pair[0].text == a && pair[1].text == b {
                return pair[1].x - (pair[0].x + pair[0].width_pt);
            }
        }
        panic!("pair ({a:?}, {b:?}) not found in line {:?}", line.text());
    };

    // 1. Line with `使用Rust开发2026年系统。粗体API`:
    let l_auto = lines
        .iter()
        .find(|l| l.text().contains("使用Rust"))
        .expect("autospace line");
    let g_cjk_latin = gap_between(l_auto, "用", "R");
    let g_latin_cjk = gap_between(l_auto, "t", "开");
    let g_cjk_digit = gap_between(l_auto, "发", "2");
    let g_digit_cjk = gap_between(l_auto, "6", "年");
    let g_cross_inline = gap_between(l_auto, "体", "A");
    for (label, g) in [
        ("用->R", g_cjk_latin),
        ("t->开", g_latin_cjk),
        ("发->2", g_cjk_digit),
        ("6->年", g_digit_cjk),
        ("**粗体**->API", g_cross_inline),
    ] {
        assert!(
            (g - 2.5).abs() < 0.3,
            "expected ~2.5pt (0.25em) autospace for {label}, got {g:.3}pt"
        );
    }

    // 2. Line with explicit spaces `使用 Rust 开发 2026 年。`: gap is ONE space (~2.78pt), NOT space + 2.5pt (~5.3pt).
    let l_spaced = lines
        .iter()
        .find(|l| l.text().contains("使用 Rust"))
        .expect("spaced line");
    let idx_yong = l_spaced.glyphs.iter().position(|g| g.text == "用").unwrap();
    let idx_r = l_spaced.glyphs.iter().position(|g| g.text == "R").unwrap();
    let explicit_gap = l_spaced.glyphs[idx_r].x
        - (l_spaced.glyphs[idx_yong].x + l_spaced.glyphs[idx_yong].width_pt);
    assert!(
        explicit_gap > 2.0 && explicit_gap < 4.0,
        "explicit source space must not double-add autospace: got {explicit_gap:.3}pt"
    );

    // 3. Footnote superscript marker after `点`: zero autospace gap (superscript sits higher in y).
    let l_note = lines
        .iter()
        .find(|l| l.text().contains("注释点"))
        .expect("footnote line");
    let dian = l_note.glyphs.iter().find(|g| g.text == "点").expect("点");
    let sup_one = lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "1" && g.y > dian.y + 1.0 && g.y < dian.y + 8.0)
        .expect("superscript footnote marker 1");
    let g_note = sup_one.x - (dian.x + dian.width_pt);
    assert!(
        g_note.abs() < 0.35,
        "superscript footnote marker must have 0pt autospace, got {g_note:.3}pt"
    );

    // 4. Korean Hangul `한국어PDF를2026년에`: zero autospace at every boundary.
    let l_ko = lines
        .iter()
        .find(|l| l.text().contains("한국어PDF"))
        .expect("Korean line");
    for (a, b) in [("어", "P"), ("F", "를"), ("를", "2"), ("6", "년")] {
        let g = gap_between(l_ko, a, b);
        assert!(
            g.abs() < 0.3,
            "Hangul boundary ({a}->{b}) must have 0pt autospace per KLReq, got {g:.3}pt"
        );
    }
}

// ---------------------------------------------------------------------------
// Gap 3: Fullwidth punctuation compression, line-edge trimming & TC centering
// ---------------------------------------------------------------------------

#[test]
fn gap3_pdf_punctuation_compression_and_line_edge_trimming_measured_from_glyphs() {
    let text = "中文（「测试」），随后进入「引用」与『嵌套』的连续段落。中文中文中文中文中文中文中文。「新起行」结束。";
    let p2 = "「段首引号」与正常文字。";
    let corpus = format!("{text}{p2}");
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("10pt".into()));
    let document = Pandoc {
        meta,
        blocks: vec![
            Block::Para(vec![Inline::Str(text.into())]),
            Block::Para(vec![Inline::Str(p2.into())]),
        ],
    };
    let (pdf, _) = render_with_synth_font(
        &document,
        &corpus,
        false,
        Some("body { text-align: left; }"),
    );
    let pages = inspect_pdf_pages(&pdf);
    let lines = &pages[0].0;

    let l0 = &lines[0];
    // Measure origin-to-origin advance between adjacent compressed punctuation:
    // `（` -> `「`, `」` -> `）`, `）` -> `，` must be ~5.0pt (0.5em), NOT 10.0pt!
    for (a, b) in [("（", "「"), ("」", "）"), ("）", "，")] {
        let pair = l0
            .glyphs
            .windows(2)
            .find(|w| w[0].text == a && w[1].text == b)
            .unwrap_or_else(|| panic!("pair ({a}, {b}) not found in {:?}", l0.text()));
        let dx = pair[1].x - pair[0].x;
        assert!(
            (dx - 5.0).abs() < 0.3,
            "adjacent punctuation ({a}{b}) must compress to ~5.0pt origin step, got {dx:.3}pt"
        );
    }

    // Paragraph-start `「` under default `text-spacing-trim: normal` trims -5.0pt
    // so its ink (which begins at +5.0pt inside the 10pt em box) sits flush at 72.0pt!
    let l_quote = lines
        .iter()
        .find(|l| l.text().starts_with("「段首"))
        .expect("para-start quote line");
    let q0 = &l_quote.glyphs[0];
    assert_eq!(q0.text, "「");
    assert!(
        (q0.x - 67.0).abs() < 0.3,
        "trimmed line-start 「 origin should sit at 72.0 - 5.0 = 67.0pt (ink flush at 72pt), got {:.3}pt",
        q0.x
    );
    let q1 = &l_quote.glyphs[1];
    assert!(
        (q1.x - 77.0).abs() < 0.3,
        "char after trimmed line-start 「 should sit at 72.0 + 5.0 = 77.0pt, got {:.3}pt",
        q1.x
    );
}

// ---------------------------------------------------------------------------
// Gaps 4 & 5: Knuth-Plass CJK table cells & wide portrait merged-column tables
// ---------------------------------------------------------------------------

#[test]
fn gap4_and_gap5_portrait_wide_merged_tables_and_knuth_plass_cjk_cells_have_zero_overflow() {
    let corpus = "区域维度第一季度第二季度第三季度合计华东大区华南大区华北大区西南大区\
                  营收百万增速百分比毛利率说明备注中文Rust2026年（「优化」），\
                  表格单元格内部同样采用最优动态规划断行并自动处理中西文混排间距与标点挤压。\
                  跨列分组一跨列分组二跨列分组三跨列分组四年度总览指标名称";

    // Table A: Dense 10-column Simplified Chinese financial report table with
    // 2-level merged headers (`col_span = 3`, `row_span = 2`) in portrait mode.
    let head_row_1 = Row {
        attr: Attr::default(),
        cells: vec![
            mk_cell("区域", 1, 2, Alignment::AlignLeft),
            mk_cell("第一季度", 3, 1, Alignment::AlignCenter),
            mk_cell("第二季度", 3, 1, Alignment::AlignCenter),
            mk_cell("第三季度", 2, 1, Alignment::AlignCenter),
            mk_cell("合计", 1, 2, Alignment::AlignRight),
        ],
    };
    let head_row_2 = Row {
        attr: Attr::default(),
        cells: vec![
            mk_cell("营收", 1, 1, Alignment::AlignRight),
            mk_cell("增速", 1, 1, Alignment::AlignRight),
            mk_cell("毛利", 1, 1, Alignment::AlignRight),
            mk_cell("营收", 1, 1, Alignment::AlignRight),
            mk_cell("增速", 1, 1, Alignment::AlignRight),
            mk_cell("毛利", 1, 1, Alignment::AlignRight),
            mk_cell("营收", 1, 1, Alignment::AlignRight),
            mk_cell("增速", 1, 1, Alignment::AlignRight),
        ],
    };
    let body_rows = vec![
        Row {
            attr: Attr::default(),
            cells: vec![
                mk_cell("华东大区", 1, 1, Alignment::AlignLeft),
                mk_cell("128.4", 1, 1, Alignment::AlignRight),
                mk_cell("18.2%", 1, 1, Alignment::AlignRight),
                mk_cell("64.5%", 1, 1, Alignment::AlignRight),
                mk_cell("142.6", 1, 1, Alignment::AlignRight),
                mk_cell("21.0%", 1, 1, Alignment::AlignRight),
                mk_cell("65.8%", 1, 1, Alignment::AlignRight),
                mk_cell("156.9", 1, 1, Alignment::AlignRight),
                mk_cell("22.4%", 1, 1, Alignment::AlignRight),
                mk_cell("427.9", 1, 1, Alignment::AlignRight),
            ],
        },
        Row {
            attr: Attr::default(),
            cells: vec![
                mk_cell("说明备注", 2, 1, Alignment::AlignLeft),
                Cell {
                    attr: Attr::new(
                        "",
                        vec![],
                        vec![("style".into(), "text-align: justify".into())],
                    ),
                    align: Alignment::AlignDefault,
                    row_span: 1,
                    col_span: 8,
                    content: vec![Block::Plain(vec![Inline::Str(
                        "中文Rust2026年（「优化」），表格单元格内部同样采用最优动态规划断行并自动处理中西文混排间距与标点挤压。"
                            .into(),
                    )])],
                },
            ],
        },
    ];
    let table_10 = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            };
            10
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![head_row_1, head_row_2],
        },
        bodies: vec![TableBody {
            body: body_rows,
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));

    // Table B: Ultra-wide 16-column merged portrait table (banner + four 4-col groups).
    let banner = Row {
        attr: Attr::default(),
        cells: vec![mk_cell("年度总览", 16, 1, Alignment::AlignCenter)],
    };
    let groups = Row {
        attr: Attr::default(),
        cells: vec![
            mk_cell("跨列分组一", 4, 1, Alignment::AlignCenter),
            mk_cell("跨列分组二", 4, 1, Alignment::AlignCenter),
            mk_cell("跨列分组三", 4, 1, Alignment::AlignCenter),
            mk_cell("跨列分组四", 4, 1, Alignment::AlignCenter),
        ],
    };
    let data_16 = Row {
        attr: Attr::default(),
        cells: (1..=16)
            .map(|i| mk_cell(&format!("C{i:02}:98.5"), 1, 1, Alignment::AlignRight))
            .collect(),
    };
    let table_16 = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            };
            16
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![banner, groups],
        },
        bodies: vec![TableBody {
            body: vec![data_16],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));

    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("10pt".into()));
    meta.0.insert(
        "geometry".into(),
        MetaValue::MetaString("margin=72pt".into()),
    );

    // Render Table A alone first: must fit in portrait with ZERO overflow warning!
    let doc_a = Pandoc {
        meta: meta.clone(),
        blocks: vec![table_10],
    };
    let (pdf_a, ctx_a) = render_with_synth_font(&doc_a, corpus, false, None);
    assert!(
        !ctx_a
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_TABLE_OVERFLOW"),
        "10-col merged portrait table should fit cleanly without W_PDF_TABLE_OVERFLOW: {:?}",
        ctx_a.diagnostics()
    );
    let pages_a = inspect_pdf_pages(&pdf_a);
    // Every glyph stays strictly inside portrait content box [72.0, 540.0]!
    for (lines, rects) in &pages_a {
        assert!(!rects.is_empty(), "expected table grid rectangles");
        for r in rects {
            assert!(
                r.x >= 71.5 && r.x + r.w <= 540.5,
                "table grid overflowed portrait margins: {r:?}"
            );
        }
        for line in lines {
            for g in &line.glyphs {
                assert!(
                    g.x >= 71.0 && g.x + g.width_pt <= 541.5,
                    "table glyph {:?} overflowed portrait margins at x={:.2}, w={:.2}",
                    g.text,
                    g.x,
                    g.width_pt
                );
            }
        }
        // Verify CJK autospace inside the merged table cell (`文` -> `R`).
        if let Some(cell_line) = lines.iter().find(|l| l.text().contains("中文Rust")) {
            let pair = cell_line
                .glyphs
                .windows(2)
                .find(|w| w[0].text == "文" && w[1].text == "R")
                .expect("文->R inside table cell");
            let gap = pair[1].x - (pair[0].x + pair[0].width_pt);
            let expected = pair[0].font_size * 0.25;
            assert!(
                (gap - expected).abs() < 0.35,
                "table cell CJK-Latin autospace expected ~{expected:.2}pt, got {gap:.2}pt"
            );
        }
    }
    assert_no_kinsoku_violations(&pages_a, "table_10");

    // Render Table B (16-col merged banner + 4-col groups) in portrait:
    // must band-split cleanly with ZERO overflow and ALL 16 columns preserved!
    let doc_b = Pandoc {
        meta,
        blocks: vec![table_16],
    };
    let (pdf_b, _) = render_with_synth_font(&doc_b, corpus, false, None);
    let pages_b = inspect_pdf_pages(&pdf_b);
    let mut all_text = String::new();
    for (lines, rects) in &pages_b {
        for r in rects {
            assert!(
                r.x >= 71.5 && r.x + r.w <= 540.5,
                "16-col table band rect overflowed portrait margins: {r:?}"
            );
        }
        for line in lines {
            all_text.push_str(&line.text());
            all_text.push('\n');
            for g in &line.glyphs {
                assert!(
                    g.x >= 71.0 && g.x + g.width_pt <= 541.5,
                    "16-col table glyph {:?} overflowed portrait margins at x={:.2}, w={:.2}",
                    g.text,
                    g.x,
                    g.width_pt
                );
            }
        }
    }
    for i in 1..=16 {
        let needle = format!("C{i:02}:98.5");
        assert!(
            all_text.contains(&needle),
            "16-col merged table dropped column {needle}"
        );
    }
    for grp in ["跨列分组一", "跨列分组二", "跨列分组三", "跨列分组四"] {
        assert!(
            all_text.contains(grp),
            "16-col merged table dropped merged group header {grp}"
        );
    }
}

// ---------------------------------------------------------------------------
// Beyond-the-list: <ruby>, text-emphasis, text-indent (ic/em), CSS controls
// ---------------------------------------------------------------------------

#[test]
fn beyond_list_ruby_emphasis_marks_and_text_indent_ic_render_correctly() {
    let corpus =
        "日本語のと漢字かんじ重要語句重点强调首行缩进两字宽测试段落，确保后续各行对齐版心左边界。";
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("10pt".into()));
    meta.0.insert(
        "geometry".into(),
        MetaValue::MetaString("margin=72pt".into()),
    );
    let document = Pandoc {
        meta,
        blocks: vec![
            Block::Para(vec![
                Inline::Str("日本語の".into()),
                html_inline("<ruby>"),
                Inline::Str("漢字".into()),
                html_inline("<rp>"),
                Inline::Str("(".into()),
                html_inline("</rp>"),
                html_inline("<rt>"),
                Inline::Str("かんじ".into()),
                html_inline("</rt>"),
                html_inline("<rp>"),
                Inline::Str(")".into()),
                html_inline("</rp>"),
                html_inline("</ruby>"),
                Inline::Str("と".into()),
                Inline::span(
                    Attr::new(
                        "",
                        vec![],
                        vec![("style".into(), "text-emphasis: filled sesame".into())],
                    ),
                    vec![Inline::Str("重要語句".into())],
                ),
                Inline::Str("。".into()),
            ]),
            Block::Para(vec![Inline::Str(
                "首行缩进两字宽测试段落，确保后续各行对齐版心左边界。首行缩进两字宽测试段落，确保后续各行对齐版心左边界。首行缩进两字宽测试段落，确保后续各行对齐版心左边界。".into(),
            )]),
        ],
    };
    let (pdf, _) =
        render_with_synth_font(&document, corpus, false, Some("p { text-indent: 2ic; }"));
    let pages = inspect_pdf_pages(&pdf);
    let lines = &pages[0].0;

    // 1. Ruby annotation `かんじ` appears ABOVE base `漢字`, and `<rp>` parens are suppressed.
    let ruby_line = lines
        .iter()
        .find(|l| l.text().contains("かんじ"))
        .expect("ruby annotation line");
    let base_line = lines
        .iter()
        .find(|l| l.text().contains("漢字"))
        .expect("ruby base line");
    assert!(
        ruby_line.y > base_line.y + 4.0,
        "ruby <rt> y ({:.2}) must sit above base y ({:.2})",
        ruby_line.y,
        base_line.y
    );
    assert!(
        !base_line.text().contains('(') && !base_line.text().contains(')'),
        "ruby <rp> fallback parentheses must be suppressed: {:?}",
        base_line.text()
    );

    // 2. Emphasis marks (`filled sesame`) emit vector drawing commands (filled paths).
    let objects = inflate_pdf_objects(&pdf);
    let streams = page_content_streams(&objects);
    assert!(
        streams[0].contains(" m ") && streams[0].contains(" f Q\n"),
        "expected vector path commands for text-emphasis: filled sesame"
    );

    // 3. `text-indent: 2ic` indents line 0 by ~20pt (72 + 20 = 92pt), while line 1 starts at 72pt.
    let indent_l0 = lines
        .iter()
        .find(|l| l.text().starts_with("首行缩进"))
        .expect("indented first line");
    assert!(
        (indent_l0.left_x() - 92.0).abs() < 0.6,
        "text-indent: 2ic line 0 should start at 92.0pt, got {:.2}pt",
        indent_l0.left_x()
    );
    let indent_l0_idx = lines
        .iter()
        .position(|l| l.text().starts_with("首行缩进"))
        .unwrap();
    let indent_l1 = &lines[indent_l0_idx + 1];
    assert!(
        (indent_l1.left_x() - 72.0).abs() < 0.6,
        "wrapped line after text-indent must return to 72.0pt, got {:.2}pt",
        indent_l1.left_x()
    );

    // 4. Compliance holds with ruby and vector emphasis marks.
    assert!(check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u).passed);
    assert!(check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1).passed);
}

#[test]
fn fault1_no_extra_space_before_closing_marks_or_commas_on_justified_lines() {
    let text = "「日本語の組版では、（『連続する括弧類』）、読点・句点の圧縮処理が不可欠である。」と専門書は述べる。さらに——二倍ダーシや……二倍三点リーダーは行末で絶対に分割してはならず、禁則処理および圏点強調はJLReq仕様に準拠する。小書き仮名「っゃゅょァィゥェォ」や踊り字「々」も各々適切に配置され、Rust2026年版エンジンとの混植間隔も0.25emに保たれる。";
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
    let document = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![Inline::Str(text.into())])],
    };

    // Test with synthetic CJK TTF (deterministic on all OSes) and also with real
    // Hiragino Mincho ProN when installed on macOS (tests GPOS kana kerning too).
    let mut runs: Vec<(&str, Vec<u8>)> = Vec::new();
    let (synth_pdf, _) = render_with_synth_font(
        &document,
        text,
        false,
        Some("body { text-align: justify; } p { text-indent: 1em; }"),
    );
    runs.push(("synthetic_cjk", synth_pdf));

    if let Some(bytes) = find_system_font(&["/System/Library/Fonts/ヒラギノ明朝 ProN.ttc"]) {
        let mut host = PureHost::default();
        host.files.insert("/fonts/hira_mincho.ttc".into(), bytes);
        let mut d = document.clone();
        d.meta.0.insert(
            "CJKmainfont".into(),
            MetaValue::MetaString("/fonts/hira_mincho.ttc".into()),
        );
        let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
        ctx.set_source_date_epoch(Some(1_700_000_000));
        let opts = EmbeddedPdfOptions {
            font_size_pt: 10.0,
            margin_pt: 72.0,
            css: Some("body { text-align: justify; } p { text-indent: 1em; }".into()),
            ..EmbeddedPdfOptions::default()
        };
        let real_pdf = write_embedded_pdf(&d, &opts, &mut ctx).unwrap();
        runs.push(("hiragino_mincho", real_pdf));
    }

    let closing_or_comma = |c: char| matches!(c, '、' | '。' | '，' | '）' | '」' | '』');
    for (label, pdf) in runs {
        let pages = inspect_pdf_pages(&pdf);
        let lines = &pages[0].0;
        assert!(lines.len() >= 3, "{label}: expected >= 3 lines");
        let mut max_normal_excess = 0.0f64;
        let mut max_pair_step = 0.0f64;
        for (li, line) in lines.iter().enumerate() {
            for pair in line.glyphs.windows(2) {
                let Some(next_ch) = pair[1].text.chars().next() else {
                    continue;
                };
                if !closing_or_comma(next_ch) {
                    continue;
                }
                let Some(prev_ch) = pair[0].text.chars().next() else {
                    continue;
                };
                let step = pair[1].x - pair[0].x;
                let excess = step - pair[0].width_pt;
                max_normal_excess = max_normal_excess.max(excess);
                assert!(
                    step <= pair[0].width_pt + 0.05,
                    "{label} line {li}: extra space before {next_ch:?} after {prev_ch:?}: step={step:.3}pt > natural={:.3}pt (excess={excess:.3}pt) on {:?}",
                    pair[0].width_pt,
                    line.text()
                );
                if closing_or_comma(prev_ch) {
                    max_pair_step = max_pair_step.max(step);
                    let compressed_cap = pair[0].width_pt * 0.5 + 0.05;
                    assert!(
                        step <= compressed_cap,
                        "{label} line {li}: stretched compressed pair {prev_ch:?}->{next_ch:?}: step={step:.3}pt > compressed={compressed_cap:.3}pt on {:?}",
                        line.text()
                    );
                }
            }
        }
        eprintln!(
            "FAULT1 CHECK {label}: max_excess_before_punct={max_normal_excess:.3}pt max_close_pair_step={max_pair_step:.3}pt"
        );
    }
}

#[test]
fn fault2_constant_line_pitch_across_ruby_and_emphasis_lines() {
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
    let document = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![
            Inline::Str("「日本語の組版では、（『連続する括弧類』）、読点・句点の圧縮処理が不可欠である。」と専門書は述べる。さらに——二倍ダーシや……二倍三点リーダーは行末で絶対に分割してはならず、".into()),
            html_inline("<ruby>"),
            Inline::Str("禁則処理".into()),
            html_inline("<rp>"),
            Inline::Str("（".into()),
            html_inline("</rp>"),
            html_inline("<rt>"),
            Inline::Str("きんそくしょり".into()),
            html_inline("</rt>"),
            html_inline("<rp>"),
            Inline::Str("）".into()),
            html_inline("</rp>"),
            html_inline("</ruby>"),
            Inline::Str("および日本語組版における行送り維持と".into()),
            Inline::span(
                Attr::new(
                    "",
                    vec![],
                    vec![("style".into(), "text-emphasis: filled sesame".into())],
                ),
                vec![Inline::Str("圏点強調".into())],
            ),
            Inline::Str("はJLReq仕様に準拠する。小書き仮名「っゃゅょァィゥェォ」や踊り字「々」も各々適切に配置され、Rust2026年版エンジンとの混植間隔も0.25emに保たれる。".into()),
        ])],
    };
    let corpus = format!("{document:?}");
    let (pdf, _) = render_with_synth_font(
        &document,
        &corpus,
        false,
        Some("body { text-align: justify; } p { text-indent: 1em; }"),
    );
    let pages = inspect_pdf_pages(&pdf);
    let ruby_y = pages[0]
        .0
        .iter()
        .find(|l| l.text().contains("きんそくしょり"))
        .expect("ruby line")
        .y;
    let body_lines: Vec<&VisualLine> = pages[0]
        .0
        .iter()
        .filter(|l| l.glyphs.iter().any(|g| g.font_size >= 9.0))
        .collect();
    assert!(
        body_lines.len() >= 4,
        "expected >= 4 body lines, got {}",
        body_lines.len()
    );
    let ruby_base_idx = body_lines
        .iter()
        .position(|l| l.text().contains("禁則処理"))
        .expect("ruby base body line");
    let em_idx = body_lines
        .iter()
        .position(|l| l.text().contains("圏点強調"))
        .expect("emphasis body line");
    assert_ne!(
        ruby_base_idx, em_idx,
        "test fixture must place ruby (line {ruby_base_idx}) and emphasis (line {em_idx}) on separate lines"
    );
    assert!(
        ruby_y > body_lines[ruby_base_idx].y + 4.0 && ruby_y < body_lines[ruby_base_idx - 1].y,
        "ruby y={ruby_y:.2} must sit cleanly between line {} ({:.2}) and line {} ({:.2})",
        ruby_base_idx,
        body_lines[ruby_base_idx].y,
        ruby_base_idx - 1,
        body_lines[ruby_base_idx - 1].y
    );
    let pitches: Vec<f64> = body_lines.windows(2).map(|w| w[0].y - w[1].y).collect();
    let min_p = pitches.iter().copied().fold(f64::INFINITY, f64::min);
    let max_p = pitches.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    eprintln!(
        "FAULT2 PITCHES: {pitches:?} (spread={:.3}pt)",
        max_p - min_p
    );
    assert!(
        (max_p - min_p) <= 0.1,
        "baseline-to-baseline pitch varied by {:.3}pt (> 0.1pt) across ruby/emphasis lines: {pitches:?}",
        max_p - min_p
    );
}

#[test]
fn fault3_cjk_fallback_matches_latin_font_class_for_all_four_languages_body_bold_and_headings() {
    let samples: [(&str, &str, &str, &str); 4] = [
        ("zh-CN", "中文标题", "简体正文内容", "重点加粗"),
        ("zh-TW", "繁體標題", "繁體正文內容", "重點粗體"),
        ("ja-JP", "日本語見出し", "日本語の本文組版", "強調太字"),
        ("ko-KR", "한글 제목", "한글 본문 조판", "강조 굵게"),
    ];
    let all_chars: String = samples
        .iter()
        .flat_map(|(_, h, b, s)| [h, b, s])
        .copied()
        .collect();

    // 1. Deterministic cross-platform check using PureHost virtual platform font folder.
    let sys_dir = if cfg!(target_os = "macos") {
        "/System/Library/Fonts"
    } else if cfg!(target_os = "windows") {
        "C:/Windows/Fonts"
    } else {
        "/usr/share/fonts"
    };
    let serif_latin =
        build_synthetic_named_ttf("", "TimesCustom-Regular", false, 400, Some(true), true);

    let virtual_fonts: &[(&str, &str, u16, bool)] = &[
        ("STHeiti-Regular.ttf", "STHeitiSC-Regular", 400, false),
        ("STHeiti-Bold.ttf", "STHeitiSC-Bold", 700, false),
        ("SongtiSC-Regular.ttf", "STSongtiSC-Regular", 400, true),
        ("SongtiSC-Bold.ttf", "STSongtiSC-Bold", 700, true),
        ("MSJH-Regular.ttf", "MicrosoftJhengHei-Regular", 400, false),
        ("MSJH-Bold.ttf", "MicrosoftJhengHei-Bold", 700, false),
        ("MingLiU-Regular.ttf", "MingLiU-Regular", 400, true),
        ("MingLiU-Bold.ttf", "MingLiU-Bold", 700, true),
        ("YuGothR.ttf", "YuGothic-Regular", 400, false),
        ("YuGothB.ttf", "YuGothic-Bold", 700, false),
        ("MSMincho-Regular.ttf", "MSMincho-Regular", 400, true),
        ("MSMincho-Bold.ttf", "MSMincho-Bold", 700, true),
        ("AppleGothic-Regular.ttf", "AppleGothic-Regular", 400, false),
        ("AppleGothic-Bold.ttf", "AppleGothic-Bold", 700, false),
        (
            "AppleMyungjo-Regular.ttf",
            "AppleMyungjo-Regular",
            400,
            true,
        ),
        ("AppleMyungjo-Bold.ttf", "AppleMyungjo-Bold", 700, true),
    ];

    let mut failures = Vec::new();
    let mut check_pdf_pairing = |label: &str,
                                 lang: &str,
                                 expect_serif: bool,
                                 pdf: &[u8],
                                 heading_ch: char,
                                 body_ch: char,
                                 bold_ch: char,
                                 require_distinct_bold: bool| {
        let pages = inspect_pdf_pages(pdf);
        let glyphs: Vec<&PlacedGlyph> = pages
            .iter()
            .flat_map(|(lines, _)| lines.iter().flat_map(|l| l.glyphs.iter()))
            .collect();
        let find_font = |ch: char, min_size: f64, max_size: f64| -> String {
            let s = ch.to_string();
            glyphs
                .iter()
                .find(|g| g.text == s && g.font_size >= min_size && g.font_size <= max_size)
                .map(|g| g.base_font.clone())
                .unwrap_or_else(|| format!("<missing {ch:?}>"))
        };
        let latin_bf = find_font('L', 9.0, 11.0);
        let body_bf = find_font(body_ch, 9.0, 11.0);
        let bold_bf = find_font(bold_ch, 9.0, 11.0);
        let head_bf = find_font(heading_ch, 14.0, 30.0);
        eprintln!(
            "FAULT3 {label} {lang} expect_serif={expect_serif}: latin={latin_bf} body={body_bf} bold={bold_bf} heading={head_bf}"
        );
        if classify_pdf_base_font_is_serif(&latin_bf) != Some(expect_serif) {
            failures.push(format!(
                "{label}/{lang}: Latin body font {latin_bf} did not classify as serif={expect_serif}"
            ));
        }
        if classify_pdf_base_font_is_serif(&body_bf) != Some(expect_serif) {
            failures.push(format!(
                "{label}/{lang}: CJK body font {body_bf} mismatched Latin class (expect_serif={expect_serif})"
            ));
        }
        if classify_pdf_base_font_is_serif(&bold_bf) != Some(expect_serif) {
            failures.push(format!(
                "{label}/{lang}: CJK bold font {bold_bf} mismatched Latin class (expect_serif={expect_serif})"
            ));
        }
        if classify_pdf_base_font_is_serif(&head_bf) != Some(expect_serif) {
            failures.push(format!(
                "{label}/{lang}: CJK heading font {head_bf} mismatched Latin class (expect_serif={expect_serif})"
            ));
        }
        if require_distinct_bold {
            let synthetic_bold_name = format!("{body_bf}-Bold");
            if bold_bf == body_bf || bold_bf == synthetic_bold_name {
                failures.push(format!(
                    "{label}/{lang}: bold CJK used synthetic/regular {bold_bf} instead of real bold face"
                ));
            }
            if head_bf == body_bf || head_bf == synthetic_bold_name {
                failures.push(format!(
                    "{label}/{lang}: heading CJK used synthetic/regular {head_bf} instead of real bold face"
                ));
            }
        }
        if label == "macos_real" && lang == "ja-JP" && body_bf.contains("ArialUnicode") {
            failures.push(format!(
                "{label}/{lang}: Japanese body font fell back to generic {body_bf}"
            ));
        }
    };

    for &(lang, heading, body, bold) in &samples {
        let heading_ch = heading.chars().next().unwrap();
        let body_ch = body.chars().next().unwrap();
        let bold_ch = bold.chars().next().unwrap();
        for expect_serif in [false, true] {
            let mut host = PureHost::default();
            for &(fname, ps, weight, is_serif) in virtual_fonts {
                host.files.insert(
                    format!("{sys_dir}/{fname}").into(),
                    build_synthetic_named_ttf(&all_chars, ps, false, weight, Some(is_serif), false),
                );
            }
            let mut meta = Meta(OrderedMap::from([
                ("lang".into(), MetaValue::MetaString(lang.into())),
                ("fontsize".into(), MetaValue::MetaString("10pt".into())),
            ]));
            if expect_serif {
                host.files
                    .insert("/latin/TimesCustom.ttf".into(), serif_latin.clone());
                meta.0.insert(
                    "mainfont".into(),
                    MetaValue::MetaString("/latin/TimesCustom.ttf".into()),
                );
            }
            let doc = Pandoc {
                meta,
                blocks: vec![
                    Block::header(1, Attr::default(), vec![Inline::Str(heading.into())]),
                    Block::Para(vec![
                        Inline::Str("Latin ".into()),
                        Inline::Str(body.into()),
                        Inline::Strong(vec![Inline::Str(bold.into())]),
                    ]),
                ],
            };
            let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
            ctx.set_source_date_epoch(Some(1_700_000_000));
            let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
            check_pdf_pairing(
                "pure_host",
                lang,
                expect_serif,
                &pdf,
                heading_ch,
                body_ch,
                bold_ch,
                true,
            );
        }
    }

    // 2. Real macOS system fonts check when installed on this host.
    if super::system_page::system_fonts_enabled()
        && Path::new("/System/Library/Fonts/Times.ttc").is_file()
        && Path::new("/System/Library/Fonts/Supplemental/Songti.ttc").exists()
        && Path::new("/System/Library/Fonts/STHeiti Medium.ttc").exists()
        && Path::new("/System/Library/Fonts/ヒラギノ明朝 ProN.ttc").exists()
        && Path::new("/System/Library/Fonts/Supplemental/AppleMyungjo.ttf").exists()
    {
        for &(lang, heading, body, bold) in &samples {
            let heading_ch = heading.chars().next().unwrap();
            let body_ch = body.chars().next().unwrap();
            let bold_ch = bold.chars().next().unwrap();
            for expect_serif in [false, true] {
                let mut meta = Meta(OrderedMap::from([
                    ("lang".into(), MetaValue::MetaString(lang.into())),
                    ("fontsize".into(), MetaValue::MetaString("10pt".into())),
                ]));
                if expect_serif {
                    meta.0.insert(
                        "mainfont".into(),
                        MetaValue::MetaString("/System/Library/Fonts/Times.ttc".into()),
                    );
                }
                let doc = Pandoc {
                    meta,
                    blocks: vec![
                        Block::header(1, Attr::default(), vec![Inline::Str(heading.into())]),
                        Block::Para(vec![
                            Inline::Str("Latin ".into()),
                            Inline::Str(body.into()),
                            Inline::Strong(vec![Inline::Str(bold.into())]),
                        ]),
                    ],
                };
                let mut ctx = Context::new(Box::new(NativeHost)).with_compat(CompatMode::Native);
                ctx.set_source_date_epoch(Some(1_700_000_000));
                let pdf =
                    write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
                let require_bold = (expect_serif && matches!(lang, "zh-CN" | "zh-TW" | "ja-JP"))
                    || (!expect_serif && lang == "ja-JP");
                check_pdf_pairing(
                    "macos_real",
                    lang,
                    expect_serif,
                    &pdf,
                    heading_ch,
                    body_ch,
                    bold_ch,
                    require_bold,
                );
            }
        }
    }
    assert!(
        failures.is_empty(),
        "CJK/Latin font class pairing failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn fault4_shared_cjk_dashes_ellipses_and_quotes_use_cjk_font() {
    let ja_text = "さらに——二倍ダーシや……二倍三点リーダーは“引用”と「括弧」で日本語フォントを使い、don’tはラテン文字のまま保持する。";
    let mut host = PureHost::default();
    let font_bytes = find_system_font(&["/System/Library/Fonts/ヒラギノ明朝 ProN.ttc"])
        .unwrap_or_else(|| build_synthetic_cjk_ttf(ja_text, false));
    host.files.insert("/fonts/cjk.ttc".into(), font_bytes);
    let mut meta = Meta(OrderedMap::from([
        ("lang".into(), MetaValue::MetaString("ja-JP".into())),
        ("fontsize".into(), MetaValue::MetaString("10pt".into())),
        (
            "CJKmainfont".into(),
            MetaValue::MetaString("/fonts/cjk.ttc".into()),
        ),
    ]));
    if let Some(times) = find_system_font(&["/System/Library/Fonts/Times.ttc"]) {
        host.files.insert("/fonts/times.ttc".into(), times);
        meta.0.insert(
            "mainfont".into(),
            MetaValue::MetaString("/fonts/times.ttc".into()),
        );
    }
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![Inline::Str(ja_text.into())])],
    };
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    ctx.set_source_date_epoch(Some(1_700_000_000));
    let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let pages = inspect_pdf_pages(&pdf);
    let glyphs: Vec<&PlacedGlyph> = pages
        .iter()
        .flat_map(|(lines, _)| lines.iter().flat_map(|l| l.glyphs.iter()))
        .collect();
    let cjk_bf = glyphs
        .iter()
        .find(|g| g.text == "二")
        .map(|g| g.base_font.clone())
        .expect("kanji glyph");
    let latin_bf = glyphs
        .iter()
        .find(|g| g.text == "d")
        .map(|g| g.base_font.clone())
        .expect("latin glyph");
    assert_ne!(
        cjk_bf, latin_bf,
        "test requires distinct Latin and CJK fonts"
    );
    for mark in ["—", "…", "“", "”"] {
        let g = glyphs
            .iter()
            .find(|g| g.text == mark)
            .unwrap_or_else(|| panic!("missing mark {mark:?}"));
        assert_eq!(
            g.base_font, cjk_bf,
            "shared CJK mark {mark:?} rendered in {} instead of CJK font {cjk_bf}",
            g.base_font
        );
        if matches!(mark, "—" | "…") {
            assert!(
                g.width_pt >= 9.5,
                "shared CJK mark {mark:?} expected fullwidth >= 9.5pt, got {:.2}pt",
                g.width_pt
            );
        }
    }
    // English contraction apostrophe `don’t` must remain in the Latin font.
    let apos = glyphs
        .iter()
        .find(|g| g.text == "’")
        .expect("contraction apostrophe");
    assert_eq!(
        apos.base_font, latin_bf,
        "English contraction apostrophe should stay in Latin font {latin_bf}, got {}",
        apos.base_font
    );

    // Simplified Chinese curly quotes `“”` also resolve in the CJK font at fullwidth 1.0em.
    let sc_text = "中文正文中的“引号”与——破折号应使用中文字体。";
    let mut sc_host = PureHost::default();
    let sc_bytes = find_system_font(&[
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
    ])
    .unwrap_or_else(|| build_synthetic_cjk_ttf(sc_text, false));
    sc_host.files.insert("/fonts/sc.ttc".into(), sc_bytes);
    let sc_doc = Pandoc {
        meta: Meta(OrderedMap::from([
            ("lang".into(), MetaValue::MetaString("zh-CN".into())),
            ("fontsize".into(), MetaValue::MetaString("10pt".into())),
            (
                "CJKmainfont".into(),
                MetaValue::MetaString("/fonts/sc.ttc".into()),
            ),
        ])),
        blocks: vec![Block::Para(vec![Inline::Str(sc_text.into())])],
    };
    let mut sc_ctx = Context::new(Box::new(sc_host)).with_compat(CompatMode::Native);
    sc_ctx.set_source_date_epoch(Some(1_700_000_000));
    let sc_pdf = write_embedded_pdf(&sc_doc, &EmbeddedPdfOptions::default(), &mut sc_ctx).unwrap();
    let sc_pages = inspect_pdf_pages(&sc_pdf);
    let sc_glyphs: Vec<&PlacedGlyph> = sc_pages
        .iter()
        .flat_map(|(lines, _)| lines.iter().flat_map(|l| l.glyphs.iter()))
        .collect();
    let sc_cjk_bf = sc_glyphs
        .iter()
        .find(|g| g.text == "中")
        .map(|g| g.base_font.clone())
        .expect("sc hanzi");
    for mark in ["“", "”", "—"] {
        let g = sc_glyphs
            .iter()
            .find(|g| g.text == mark)
            .unwrap_or_else(|| panic!("missing sc mark {mark:?}"));
        assert_eq!(
            g.base_font, sc_cjk_bf,
            "SC mark {mark:?} rendered in {} instead of CJK font {sc_cjk_bf}",
            g.base_font
        );
        assert!(
            g.width_pt >= 9.5,
            "SC mark {mark:?} expected fullwidth >= 9.5pt, got {:.2}pt",
            g.width_pt
        );
    }
}

fn build_ruby_clearance_ttf(chars: &str) -> Vec<u8> {
    let mut uniq: Vec<char> = chars.chars().collect();
    uniq.sort_unstable();
    uniq.dedup();
    let n = u16::try_from(1 + uniq.len()).unwrap_or(1);

    let make_rect = |x0: i16, y0: i16, x1: i16, y1: i16| -> Vec<u8> {
        let pts = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)];
        let mut g = Vec::new();
        g.extend(1i16.to_be_bytes());
        for v in [x0, y0, x1, y1] {
            g.extend(v.to_be_bytes());
        }
        g.extend(3u16.to_be_bytes());
        g.extend(0u16.to_be_bytes());
        g.extend([1u8; 4]);
        let mut px = 0i16;
        for &(x, _) in &pts {
            g.extend((x - px).to_be_bytes());
            px = x;
        }
        let mut py = 0i16;
        for &(_, y) in &pts {
            g.extend((y - py).to_be_bytes());
            py = y;
        }
        g
    };

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();
    let mut push = |adv: u16, x0: i16, y0: i16, x1: i16, y1: i16| {
        loca.extend(u32::try_from(glyf.len()).unwrap_or(0).to_be_bytes());
        glyf.extend(make_rect(x0, y0, x1, y1));
        while !glyf.len().is_multiple_of(4) {
            glyf.push(0);
        }
        hmtx.extend(adv.to_be_bytes());
        hmtx.extend(x0.to_be_bytes());
    };
    push(500, 50, 0, 450, 700);
    for &c in &uniq {
        let (adv, x0, y0, x1, y1) = match c {
            ' ' => (278, 0, 0, 0, 0),
            'g' | 'y' | 'p' => (556, 40, -250, 516, 550),
            'W' | 'h' | 'i' | 's' => (556, 40, 0, 516, 750),
            'ね' | 'こ' => (1000, 80, -60, 920, 780),
            _ => (1000, 50, -80, 950, 880),
        };
        push(adv, x0, y0, x1, y1);
    }
    loca.extend(u32::try_from(glyf.len()).unwrap_or(0).to_be_bytes());

    let mut sub = Vec::new();
    sub.extend(12u16.to_be_bytes());
    sub.extend(0u16.to_be_bytes());
    sub.extend(
        u32::try_from(16 + uniq.len() * 12)
            .unwrap_or(16)
            .to_be_bytes(),
    );
    sub.extend(0u32.to_be_bytes());
    sub.extend(u32::try_from(uniq.len()).unwrap_or(0).to_be_bytes());
    for (i, &c) in uniq.iter().enumerate() {
        sub.extend(u32::from(c).to_be_bytes());
        sub.extend(u32::from(c).to_be_bytes());
        sub.extend(u32::try_from(i + 1).unwrap_or(1).to_be_bytes());
    }
    let mut cmap = Vec::new();
    for v in [0u16, 1, 3, 10] {
        cmap.extend(v.to_be_bytes());
    }
    cmap.extend(12u32.to_be_bytes());
    cmap.extend(sub);

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[38..40].copy_from_slice(&(-250i16).to_be_bytes());
    head[40..42].copy_from_slice(&1000i16.to_be_bytes());
    head[42..44].copy_from_slice(&880i16.to_be_bytes());
    head[50..52].copy_from_slice(&1u16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&880i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-250i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&n.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&n.to_be_bytes());

    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&4u16.to_be_bytes());
    os2[4..6].copy_from_slice(&400u16.to_be_bytes());
    os2[6..8].copy_from_slice(&5u16.to_be_bytes());
    os2[68..70].copy_from_slice(&880i16.to_be_bytes());
    os2[70..72].copy_from_slice(&(-250i16).to_be_bytes());
    os2[74..76].copy_from_slice(&880u16.to_be_bytes());
    os2[76..78].copy_from_slice(&250u16.to_be_bytes());

    let mut name = Vec::new();
    let label = b"RubyClearance";
    let utf16: Vec<u8> = label.iter().flat_map(|&b| [0u8, b]).collect();
    name.extend(0u16.to_be_bytes());
    name.extend(2u16.to_be_bytes());
    name.extend((6u16 + 24).to_be_bytes());
    for (nid, bytes) in [(1u16, &utf16), (6u16, &utf16)] {
        name.extend(3u16.to_be_bytes());
        name.extend(1u16.to_be_bytes());
        name.extend(0x0409u16.to_be_bytes());
        name.extend(nid.to_be_bytes());
        name.extend(u16::try_from(bytes.len()).unwrap_or(0).to_be_bytes());
        name.extend(0u16.to_be_bytes());
    }
    name.extend_from_slice(&utf16);

    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

    let tables: &[(&[u8; 4], Vec<u8>)] = &[
        (b"OS/2", os2),
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name),
        (b"post", post),
    ];
    let num = tables.len() as u16;
    let mut out = Vec::new();
    out.extend(0x0001_0000u32.to_be_bytes());
    out.extend(num.to_be_bytes());
    out.extend(128u16.to_be_bytes());
    out.extend(3u16.to_be_bytes());
    out.extend((num * 16 - 128).to_be_bytes());
    let mut offset = 12 + usize::from(num) * 16;
    for (tag, data) in tables {
        out.extend(*tag);
        out.extend(0u32.to_be_bytes());
        out.extend(u32::try_from(offset).unwrap_or(0).to_be_bytes());
        out.extend(u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
        offset += (data.len() + 3) & !3;
    }
    for (_, data) in tables {
        out.extend(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    out
}

#[test]
fn ruby_annotation_clears_base_glyph_and_preceding_line_descenders() {
    let font_bytes = build_ruby_clearance_ttf("gypsy田WWW高high吾輩は猫ねこである。 ");
    let render = |fontsize_pt: f64, blocks: Vec<Block>| {
        let mut host = PureHost::default();
        host.files
            .insert("/fonts/ruby.ttf".into(), font_bytes.clone());
        let mut meta = Meta::default();
        meta.0
            .insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
        meta.0
            .insert("linestretch".into(), MetaValue::MetaString("1.4".into()));
        meta.0.insert(
            "mainfont".into(),
            MetaValue::MetaString("/fonts/ruby.ttf".into()),
        );
        meta.0.insert(
            "CJKmainfont".into(),
            MetaValue::MetaString("/fonts/ruby.ttf".into()),
        );
        let doc = Pandoc { meta, blocks };
        let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
        ctx.set_source_date_epoch(Some(1_700_000_000));
        let opts = EmbeddedPdfOptions {
            font_size_pt: fontsize_pt,
            ..EmbeddedPdfOptions::default()
        };
        let pdf = write_embedded_pdf(&doc, &opts, &mut ctx).unwrap();
        inspect_pdf_pages(&pdf)[0].0.clone()
    };

    let simple_lines = render(
        22.0,
        vec![Block::Para(vec![
            Inline::Str("gypsy".into()),
            Inline::LineBreak,
            html_inline("<ruby>"),
            Inline::Str("田".into()),
            html_inline("<rt>"),
            Inline::Str("WWW".into()),
            html_inline("</rt>"),
            html_inline("</ruby>"),
        ])],
    );
    let g_prev = simple_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "g")
        .expect("preceding line g");
    let base_tian = simple_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "田")
        .expect("base 田");
    let rt_w = simple_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "W")
        .expect("ruby W");
    let prev_ink_bottom = g_prev.y - 0.25 * g_prev.font_size;
    let rt_ink_top = rt_w.y + 0.75 * rt_w.font_size;
    let rt_ink_bottom = rt_w.y;
    let base_ink_top = base_tian.y + 0.88 * base_tian.font_size;
    assert!(
        prev_ink_bottom > rt_ink_top + 0.5,
        "ruby top ({rt_ink_top:.2}) collided with preceding descender bottom ({prev_ink_bottom:.2})"
    );
    assert!(
        rt_ink_bottom > base_ink_top + 0.5,
        "ruby bottom ({rt_ink_bottom:.2}) collided with base top ({base_ink_top:.2})"
    );

    let solo_lines = render(
        22.0,
        vec![Block::Para(vec![
            html_inline("<ruby>"),
            Inline::Str("高".into()),
            html_inline("<rt>"),
            Inline::Str("high".into()),
            html_inline("</rt>"),
            html_inline("</ruby>"),
        ])],
    );
    let base_tall = solo_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "高")
        .expect("base 高");
    let rt_g = solo_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "g")
        .expect("ruby g");
    assert!(
        rt_g.y - 0.25 * rt_g.font_size > base_tall.y + 0.88 * base_tall.font_size + 0.5,
        "ruby descender g ({:.2}) collided with base 高 top ({:.2})",
        rt_g.y - 0.25 * rt_g.font_size,
        base_tall.y + 0.88 * base_tall.font_size
    );

    let neko_lines = render(
        11.0,
        vec![Block::Para(vec![
            Inline::Str("吾輩は".into()),
            Inline::LineBreak,
            html_inline("<ruby>"),
            Inline::Str("猫".into()),
            html_inline("<rt>"),
            Inline::Str("ねこ".into()),
            html_inline("</rt>"),
            html_inline("</ruby>"),
            Inline::Str("である。".into()),
        ])],
    );
    let prev_cjk = neko_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "吾")
        .expect("line 0 吾");
    let base_neko = neko_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "猫")
        .expect("base 猫");
    let rt_ne = neko_lines
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .find(|g| g.text == "ね")
        .expect("ruby ね");
    assert!(
        (prev_cjk.y - base_neko.y - 15.4).abs() < 0.05,
        "11pt CJK ruby pitch drifted from 15.4pt: {:.3}pt",
        prev_cjk.y - base_neko.y
    );
    assert!(
        prev_cjk.y - 0.08 * prev_cjk.font_size > rt_ne.y + 0.78 * rt_ne.font_size + 0.25,
        "11pt CJK ruby collided with previous line"
    );
    assert!(
        rt_ne.y - 0.06 * rt_ne.font_size > base_neko.y + 0.88 * base_neko.font_size + 0.25,
        "11pt CJK ruby collided with base 猫"
    );
}
