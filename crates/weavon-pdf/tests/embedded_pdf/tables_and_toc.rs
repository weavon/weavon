use super::*;

#[test]
fn table_renders_code_blocks_lists_blockquotes_and_tracks_rowspan() {
    let mk_cell = |row_span: i64, content: Vec<Block>| Cell {
        row_span,
        content,
        ..Cell::default()
    };
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default(); 3],
        head: TableHead::default(),
        bodies: vec![TableBody {
            body: vec![
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell(2, vec![Block::Plain(words("Span2"))]),
                        mk_cell(1, vec![Block::Plain(words("R1C2"))]),
                        mk_cell(1, vec![Block::Plain(words("R1C3"))]),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell(1, vec![Block::Plain(words("R2C2"))]),
                        mk_cell(1, vec![Block::Plain(words("R2C3"))]),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell(
                            1,
                            vec![Block::BulletList(vec![
                                vec![Block::Plain(words("Item A"))],
                                vec![Block::Plain(words("Item B"))],
                            ])],
                        ),
                        mk_cell(1, vec![Block::code_block(Attr::default(), "x = 1".into())]),
                        mk_cell(1, vec![Block::Plain(words("End"))]),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell(
                            1,
                            vec![Block::ordered_list(
                                ListAttributes {
                                    start: 1,
                                    style: ListNumberStyle::Decimal,
                                    delim: ListNumberDelim::Period,
                                },
                                vec![
                                    vec![Block::Plain(words("First"))],
                                    vec![Block::Plain(words("Second"))],
                                ],
                            )],
                        ),
                        mk_cell(1, vec![Block::BlockQuote(vec![para("Quoted cell")])]),
                        mk_cell(1, vec![para("Para one"), para("Para two")]),
                    ],
                },
            ],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(
        &doc(
            &[("title", MetaValue::MetaString("Table Test".into()))],
            vec![table],
        ),
        &EmbeddedPdfOptions::default(),
        &mut ctx,
    )
    .unwrap();
    check_structure(&pdf);
    let compliance = weavon_pdf::check_pdf_compliance(&pdf, weavon_pdf::ComplianceStandard::All);
    assert!(
        compliance.passed,
        "Rich rowspan table PDF must pass PDF/A-2u and PDF/UA-1:\n{}",
        compliance.format_human()
    );
    let body = text(&pdf);
    assert!(
        body.contains("/RowSpan 2"),
        "expected /RowSpan 2 in PDF/UA structure tree"
    );
    // Verify R2C2 stays in column 2 (same x as R1C2) rather than shifting left under Span2.
    let (span_x, _) = text_xy(&body, "(Span2)").expect("Span2 coordinates");
    let (r1c2_x, _) = text_xy(&body, "(R1C2)").expect("R1C2 coordinates");
    let (r2c2_x, _) = text_xy(&body, "(R2C2)").expect("R2C2 coordinates");
    let (r1c3_x, _) = text_xy(&body, "(R1C3)").expect("R1C3 coordinates");
    let (r2c3_x, _) = text_xy(&body, "(R2C3)").expect("R2C3 coordinates");
    assert!(
        (r2c2_x - r1c2_x).abs() < 1.0 && r2c2_x > span_x + 20.0,
        "R2C2 ({r2c2_x}) must align with R1C2 ({r1c2_x}), right of Span2 ({span_x})"
    );
    assert!(
        (r2c3_x - r1c3_x).abs() < 1.0,
        "R2C3 ({r2c3_x}) must align with R1C3 ({r1c3_x})"
    );

    // Verify bullet list items are on separate lines and code block `x = 1` is preserved.
    let (_, item_a_y) = text_xy(&body, "Item A)").expect("Item A coordinates");
    let (_, item_b_y) = text_xy(&body, "Item B)").expect("Item B coordinates");
    assert!(
        item_a_y > item_b_y + 4.0,
        "Item A ({item_a_y}) and Item B ({item_b_y}) must be on distinct lines, not smashed together"
    );
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    let all_text: String = surface
        .page_texts
        .iter()
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("x = 1"),
        "CodeBlock inside table cell must be rendered: {all_text}"
    );
    assert!(
        !all_text.contains("Item AItem B"),
        "BulletList items must not be smashed together: {all_text}"
    );
    assert!(all_text.contains("Quoted cell"), "{all_text}");
    assert!(
        all_text.contains("First") && all_text.contains("Second"),
        "{all_text}"
    );
    assert!(
        all_text.contains("Para one") && all_text.contains("Para two"),
        "{all_text}"
    );
}

#[test]
fn table_cell_css_background_and_color_are_painted() {
    let document = doc(
        &[(
            "pdf-css",
            MetaValue::MetaString(
                "th { background: #00ff00; color: #0000ff; } td { background: #ff0000; }".into(),
            ),
        )],
        vec![table_of(
            vec![vec![Block::Plain(words("Head"))]],
            vec![vec![vec![Block::Plain(words("Body"))]]],
        )],
    );
    let pdf = render(&document);
    let all = content_streams(&pdf).join("\n");
    let band = all
        .find("0.92 0.94 0.97 rg")
        .expect("missing header band fill");
    let head_fill = all
        .find("0 1 0 rg")
        .expect("missing header cell background fill");
    assert!(
        head_fill > band,
        "the header cell background must paint over the header band: {all}"
    );
    assert!(
        all.contains("1 0 0 rg"),
        "missing body cell background fill: {all}"
    );
    assert!(
        all.contains("0 0 1 rg"),
        "missing header cell text color: {all}"
    );
}

#[test]
fn table_cell_css_class_and_inline_style_apply() {
    let class_attr = Attr::new("", vec!["base".into()], vec![]);
    let inline_attr = Attr::new(
        "",
        vec![],
        vec![("style".into(), "background: #ff0000; color: #0000ff".into())],
    );
    let mk_cell = |attr: Attr, content: Vec<Block>| Cell {
        attr,
        content,
        ..Cell::default()
    };
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default(); 2],
        head: TableHead::default(),
        bodies: vec![TableBody {
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![
                    mk_cell(class_attr, vec![Block::Plain(words("Class"))]),
                    mk_cell(inline_attr, vec![Block::Plain(words("Inline"))]),
                ],
            }],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));
    let document = doc(
        &[(
            "pdf-css",
            MetaValue::MetaString("td.base { background: #00ff00; }".into()),
        )],
        vec![table],
    );
    let pdf = render(&document);
    let all = content_streams(&pdf).join("\n");
    assert!(
        all.contains("0 1 0 rg"),
        "missing class rule background fill: {all}"
    );
    assert_eq!(
        all.matches("1 0 0 rg").count(),
        1,
        "the inline background must paint the cell once and not the text: {all}"
    );
    assert!(all.contains("0 0 1 rg"), "missing inline text color: {all}");
}

#[test]
fn table_rowspan_cell_css_background_covers_each_row() {
    let span_attr = Attr::new("", vec!["span".into()], vec![]);
    let mk_cell = |attr: Attr, row_span: i64, content: Vec<Block>| Cell {
        attr,
        row_span,
        content,
        ..Cell::default()
    };
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default(); 2],
        head: TableHead::default(),
        bodies: vec![TableBody {
            body: vec![
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell(span_attr, 2, vec![Block::Plain(words("Span"))]),
                        mk_cell(Attr::default(), 1, vec![Block::Plain(words("A"))]),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![mk_cell(Attr::default(), 1, vec![Block::Plain(words("B"))])],
                },
            ],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));
    let document = doc(
        &[(
            "pdf-css",
            MetaValue::MetaString("td.span { background: #ff0000; }".into()),
        )],
        vec![table],
    );
    let pdf = render(&document);
    let all = content_streams(&pdf).join("\n");
    assert_eq!(
        all.matches("1 0 0 rg").count(),
        2,
        "the rowspan background must paint on its row and each continuation row: {all}"
    );
}

#[test]
fn wide_100_column_table_preserves_all_columns_and_warns_overflow() {
    let head_cells: Vec<Cell> = (1..=100)
        .map(|i| {
            let label = if i == 100 {
                "FINALHEAD".to_owned()
            } else {
                format!("H{i}")
            };
            Cell {
                content: vec![Block::Plain(words(&label))],
                ..Cell::default()
            }
        })
        .collect();
    let body_cells: Vec<Cell> = (1..=100)
        .map(|i| {
            let label = if i == 100 {
                "FINALVALUE".to_owned()
            } else {
                format!("V{i}")
            };
            Cell {
                content: vec![Block::Plain(words(&label))],
                ..Cell::default()
            }
        })
        .collect();
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default(); 100],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: head_cells,
            }],
        },
        bodies: vec![TableBody {
            body: vec![Row {
                attr: Attr::default(),
                cells: body_cells,
            }],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(
        &doc(&[], vec![table]),
        &EmbeddedPdfOptions::default(),
        &mut ctx,
    )
    .unwrap();
    assert!(
        ctx.diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_TABLE_OVERFLOW"),
        "100-column table must emit W_PDF_TABLE_OVERFLOW, got: {:?}",
        codes(&ctx)
    );
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    let all_text: String = surface
        .page_texts
        .iter()
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("FINALHEAD"),
        "column 100 header FINALHEAD must not be silently dropped"
    );
    assert!(
        all_text.contains("FINALVALUE"),
        "column 100 value FINALVALUE must not be silently dropped"
    );
}

#[test]
fn honors_toc_number_sections_offset_abstract_caption_below_lof_and_lot() {
    let mut ctx = Context::pure();
    ctx.media.insert(
        "diagram.png",
        MediaItem {
            mime_type: "image/png".into(),
            contents: png(1, 1, 8, 2, &[0, 20, 120, 200], &[]),
        },
    );
    let figure = Block::figure(
        Attr::new("fig-sys", Vec::new(), Vec::new()),
        Caption {
            short: None,
            long: vec![para("System Architecture Diagram")],
        },
        vec![Block::Plain(vec![image("diagram.png", "Diagram", &[])])],
    );
    let table = Block::Table(Box::new(Table {
        attr: Attr::new("tbl-metrics", Vec::new(), Vec::new()),
        caption: Caption {
            short: None,
            long: vec![para("Quarterly Metrics Table")],
        },
        col_specs: vec![ColSpec::default(); 2],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![
                    Cell {
                        content: vec![Block::Plain(words("Metric"))],
                        ..Cell::default()
                    },
                    Cell {
                        content: vec![Block::Plain(words("Value"))],
                        ..Cell::default()
                    },
                ],
            }],
        },
        bodies: vec![TableBody {
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![
                    Cell {
                        content: vec![Block::Plain(words("Latency"))],
                        ..Cell::default()
                    },
                    Cell {
                        content: vec![Block::Plain(words("12ms"))],
                        ..Cell::default()
                    },
                ],
            }],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));
    let document = doc(
        &[
            (
                "title",
                MetaValue::MetaString("Annual Technical Report".into()),
            ),
            (
                "abstract",
                MetaValue::MetaBlocks(vec![para("Executive summary of key findings.")]),
            ),
        ],
        vec![
            header(1, "intro", "Introduction"),
            para("Opening body paragraph."),
            header(2, "sub", "Background Details"),
            figure,
            table,
            header(3, "deep", "Deep Subsection"),
            Block::header(
                1,
                Attr::new("app", vec!["unnumbered".into()], Vec::new()),
                words("Appendix"),
            ),
        ],
    );
    let mut writer_options = WriterOptions::default();
    writer_options.table_of_contents = true;
    writer_options.toc_depth = 2;
    writer_options.number_sections = true;
    writer_options.number_offset = vec![2, 0];
    writer_options.table_caption_position = weavon_core::CaptionPosition::CaptionBelow;
    writer_options.list_of_figures = true;
    writer_options.list_of_tables = true;

    let pdf = write_embedded_pdf_from_writer_options(&document, &writer_options, &mut ctx).unwrap();
    check_structure(&pdf);
    let compliance = weavon_pdf::check_pdf_compliance(&pdf, weavon_pdf::ComplianceStandard::All);
    assert!(
        compliance.passed,
        "PDF with TOC/LOF/LOT/abstract/numbering must pass PDF/A-2u and PDF/UA-1:\n{}",
        compliance.format_human()
    );

    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    let all_text: String = surface
        .page_texts
        .iter()
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("Abstract"),
        "missing Abstract heading: {all_text}"
    );
    assert!(
        all_text.contains("Executive summary of key findings."),
        "missing abstract body: {all_text}"
    );
    assert!(
        all_text.contains("Contents"),
        "missing TOC heading: {all_text}"
    );
    assert!(
        all_text.contains("3 Introduction"),
        "missing numbered H1 with offset: {all_text}"
    );
    assert!(
        all_text.contains("3.1 Background Details"),
        "missing numbered H2 with offset: {all_text}"
    );
    assert!(
        all_text.contains("Appendix") && !all_text.contains("4 Appendix"),
        "unnumbered heading must not receive a section number: {all_text}"
    );
    assert!(
        all_text.contains("List of Figures")
            && all_text.contains("Figure 1: System Architecture Diagram"),
        "missing LOF entry: {all_text}"
    );
    assert!(
        all_text.contains("List of Tables")
            && all_text.contains("Table 1: Quarterly Metrics Table"),
        "missing LOT entry: {all_text}"
    );
    // Verify toc_depth = 2 excluded H3 "Deep Subsection" from TOC (it appears only once as heading).
    assert_eq!(
        all_text.matches("Deep Subsection").count(),
        1,
        "Deep Subsection should not appear in TOC when toc_depth=2: {all_text}"
    );
    // Verify table caption appears BELOW the table body row ("Latency").
    let body = text(&pdf);
    let (_, row_y) = text_xy(&body, "(Latency)").expect("table body row");
    let (_, cap_y) = text_xy(&body, "(Quarterly Metrics Table)").expect("table caption");
    assert!(
        cap_y < row_y,
        "table caption ({cap_y}) must render below table body row ({row_y}) when CaptionBelow is set"
    );

    // Empty LOF/LOT on a document with no figures or captioned tables must cleanly no-op.
    let mut empty_opts = WriterOptions::default();
    empty_opts.list_of_figures = true;
    empty_opts.list_of_tables = true;
    let empty_pdf = write_embedded_pdf_from_writer_options(
        &doc(&[], vec![para("Plain document.")]),
        &empty_opts,
        &mut Context::pure(),
    )
    .unwrap();
    let empty_surface = weavon_pdf::extract_pdf_audit_surface(&empty_pdf).unwrap();
    let empty_text = &empty_surface.page_texts[0].1;
    assert!(!empty_text.contains("List of Figures"));
    assert!(!empty_text.contains("List of Tables"));
}

#[test]
fn css_display_none_geometry_landscape_invalid_papersize_assembly_warning_and_scrubbed_title() {
    // 1. CSS `display: none` omits hidden divs, spans, inline styles, and raw HTML spans.
    let hidden_doc = doc(
        &[(
            "pdf-css",
            MetaValue::MetaString(".hidden { display: none; }".into()),
        )],
        vec![
            Block::div(
                Attr::new("", vec!["hidden".into()], Vec::new()),
                vec![para("SECRET_DIV_HIDDEN")],
            ),
            Block::div(
                Attr::new(
                    "",
                    Vec::new(),
                    vec![("style".into(), "display: none".into())],
                ),
                vec![para("SECRET_INLINE_HIDDEN")],
            ),
            Block::Para(vec![
                Inline::Str("VISIBLE_PROSE ".into()),
                Inline::span(
                    Attr::new("", vec!["hidden".into()], Vec::new()),
                    words("SECRET_SPAN_HIDDEN"),
                ),
                Inline::raw_inline(Format("html".into()), "<span class=\"hidden\">".into()),
                Inline::Str("SECRET_RAW_HIDDEN".into()),
                Inline::raw_inline(Format("html".into()), "</span>".into()),
            ]),
        ],
    );
    let hidden_pdf = render(&hidden_doc);
    let hidden_text = weavon_pdf::extract_pdf_audit_surface(&hidden_pdf)
        .unwrap()
        .page_texts[0]
        .1
        .clone();
    assert!(hidden_text.contains("VISIBLE_PROSE"), "{hidden_text}");
    assert!(!hidden_text.contains("SECRET_DIV_HIDDEN"), "{hidden_text}");
    assert!(
        !hidden_text.contains("SECRET_INLINE_HIDDEN"),
        "{hidden_text}"
    );
    assert!(!hidden_text.contains("SECRET_SPAN_HIDDEN"), "{hidden_text}");
    assert!(!hidden_text.contains("SECRET_RAW_HIDDEN"), "{hidden_text}");

    // 2. `-V geometry:landscape` swaps page width & height; invalid `-V papersize:invalid` warns.
    let mut land_opts = WriterOptions::default();
    land_opts.variables.insert("geometry", "landscape");
    let land_pdf = write_embedded_pdf_from_writer_options(
        &doc(&[], vec![para("Landscape page.")]),
        &land_opts,
        &mut Context::pure(),
    )
    .unwrap();
    assert!(
        text(&land_pdf).contains("/MediaBox [0 0 792 612]"),
        "geometry:landscape must swap Letter dimensions to 792x612"
    );

    let mut bad_paper_opts = WriterOptions::default();
    bad_paper_opts.variables.insert("papersize", "invalid");
    let mut bad_ctx = Context::pure();
    let _ = write_embedded_pdf_from_writer_options(
        &doc(&[], vec![para("Fallback page.")]),
        &bad_paper_opts,
        &mut bad_ctx,
    )
    .unwrap();
    assert!(
        bad_ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_PAPERSIZE_INVALID"),
        "invalid papersize must emit W_PDF_PAPERSIZE_INVALID: {:?}",
        codes(&bad_ctx)
    );

    // 3. `--pdf-prepend` without explicit `ua-1` preserves body /Info /Title and emits W_PDF_ASSEMBLY_UNTAGGED.
    let cover = render(&doc(&[], vec![para("Cover Page")]));
    let body_doc = doc(
        &[(
            "title",
            MetaValue::MetaString("Preserved Body Title".into()),
        )],
        vec![header(1, "h1", "Body Section"), para("Body content.")],
    );
    let mut asm_ctx = Context::pure();
    let assembled = write_embedded_pdf(
        &body_doc,
        &EmbeddedPdfOptions {
            prepend_pdfs: vec![cover.clone()],
            ..EmbeddedPdfOptions::default()
        },
        &mut asm_ctx,
    )
    .unwrap();
    assert!(
        asm_ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_ASSEMBLY_UNTAGGED"),
        "assembled PDF must emit W_PDF_ASSEMBLY_UNTAGGED: {:?}",
        codes(&asm_ctx)
    );
    let asm_raw = text(&assembled);
    assert!(
        asm_raw.contains(&format!("/Title {}", utf16_hex("Preserved Body Title"))),
        "assembled PDF must preserve body /Info /Title"
    );
    assert!(
        asm_raw.contains("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Preserved Body Title</rdf:li></rdf:Alt></dc:title>"),
        "assembled PDF must preserve XMP dc:title"
    );

    // 4. Scrubbed title (`title: ""` or `weavon-suppress-title: "true"`) must NOT auto-derive from first heading.
    let info_has_title = |raw: &str| {
        raw.find(" /Creator (Weavon)").is_some_and(|end| {
            raw[..end]
                .rfind("<<")
                .is_some_and(|start| raw[start..end].contains("/Title "))
        })
    };
    let empty_title_doc = doc(
        &[("title", MetaValue::MetaString("".into()))],
        vec![header(1, "secret", "Confidential Heading"), para("Body.")],
    );
    let empty_title_raw = text(&render(&empty_title_doc));
    assert!(
        !info_has_title(&empty_title_raw),
        "explicit empty title must suppress /Info /Title auto-derivation"
    );
    assert!(
        !empty_title_raw.contains("<dc:title>"),
        "explicit empty title must suppress XMP dc:title auto-derivation"
    );

    let suppressed_doc = doc(
        &[(
            "weavon-suppress-title",
            MetaValue::MetaString("true".into()),
        )],
        vec![header(1, "secret", "Confidential Heading"), para("Body.")],
    );
    let suppressed_raw = text(&render(&suppressed_doc));
    assert!(
        !info_has_title(&suppressed_raw),
        "weavon-suppress-title must suppress /Info /Title auto-derivation"
    );
    assert!(
        !suppressed_raw.contains("<dc:title>"),
        "weavon-suppress-title must suppress XMP dc:title auto-derivation"
    );
}

fn paged_doc(meta: &[(&str, MetaValue)], pages: usize) -> Pandoc {
    let mut blocks = Vec::with_capacity(pages * 2);
    for idx in 0..pages {
        if idx > 0 {
            blocks.push(Block::raw_block(Format("latex".into()), "\\newpage".into()));
        }
        blocks.push(para(&format!("Page {}", idx + 1)));
    }
    doc(meta, blocks)
}

#[test]
fn pdf_max_pages_variable_validation_and_bounds() {
    let one_page = doc(&[], vec![para("Hello")]);
    for valid in ["1", "5", "1000", "10000", " 42 "] {
        let mut opts = WriterOptions::default();
        opts.variables
            .insert("pdf-max-pages", weavon_core::templates::Val::text(valid));
        let pdf = write_embedded_pdf_from_writer_options(&one_page, &opts, &mut Context::pure())
            .unwrap_or_else(|err| panic!("expected '{valid}' to succeed, got {err:?}"));
        assert!(pdf.starts_with(b"%PDF-1.7"));
    }

    // Repeated -V flags accumulate into a list; the last value wins.
    let four_pages = paged_doc(&[], 4);
    let mut repeated_opts = WriterOptions::default();
    repeated_opts.variables.insert(
        "pdf-max-pages",
        weavon_core::templates::Val::List(vec![
            weavon_core::templates::Val::text("2"),
            weavon_core::templates::Val::text("4"),
        ]),
    );
    let pdf =
        write_embedded_pdf_from_writer_options(&four_pages, &repeated_opts, &mut Context::pure())
            .unwrap();
    assert_eq!(page_count(&pdf), 4);

    // Lowering the limit below the document's page count produces an actionable error.
    let mut tight_opts = WriterOptions::default();
    tight_opts
        .variables
        .insert("pdf-max-pages", weavon_core::templates::Val::text("3"));
    let err =
        write_embedded_pdf_from_writer_options(&four_pages, &tight_opts, &mut Context::pure())
            .unwrap_err()
            .to_string();
    assert!(err.contains("more than 3 pages"), "{err}");
    assert!(
        err.contains("-V pdf-max-pages=N (up to 10000)"),
        "error should explain how to raise the page limit: {err}"
    );

    // Invalid string values are rejected.
    for invalid in [
        "0",
        "10001",
        "99999999999999999999999",
        "-5",
        "+5",
        "abc",
        "10.5",
        "",
    ] {
        let mut opts = WriterOptions::default();
        opts.variables
            .insert("pdf-max-pages", weavon_core::templates::Val::text(invalid));
        let err = write_embedded_pdf_from_writer_options(&one_page, &opts, &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("pdf-max-pages") && err.contains("10000"),
            "invalid '{invalid}' gave unexpected error: {err}"
        );
    }

    // Invalid non-scalar template values are rejected.
    for invalid_val in [
        weavon_core::templates::Val::Bool(true),
        weavon_core::templates::Val::Null,
        weavon_core::templates::Val::List(Vec::new()),
    ] {
        let mut opts = WriterOptions::default();
        opts.variables.insert("pdf-max-pages", invalid_val);
        let err = write_embedded_pdf_from_writer_options(&one_page, &opts, &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(err.contains("pdf-max-pages"), "{err}");
    }

    // Direct EmbeddedPdfOptions also enforces 1..=10000.
    for bad_pages in [0, 10_001] {
        let opts = EmbeddedPdfOptions {
            max_pages: bad_pages,
            ..EmbeddedPdfOptions::default()
        };
        let err = write_embedded_pdf(&one_page, &opts, &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(err.contains("from 1 to 10000"), "{err}");
    }
}

#[test]
fn pdf_max_pages_ignores_document_metadata_and_allows_cli_variable() {
    let over_default = paged_doc(
        &[("pdf-max-pages", MetaValue::MetaString("5000".into()))],
        1001,
    );

    // Neither default nor sandboxed hosts allow document YAML metadata to raise max_pages.
    for sandboxed in [false, true] {
        let mut ctx = Context::new(Box::new(PureHost::default().with_sandboxed(sandboxed)));
        let err = write_embedded_pdf_from_writer_options(
            &over_default,
            &WriterOptions::default(),
            &mut ctx,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("more than 1000 pages"), "{err}");
        assert!(err.contains("-V pdf-max-pages=N (up to 10000)"), "{err}");
    }

    // Caller-supplied template variable (-V pdf-max-pages=2000) raises the limit under sandbox too.
    let mut opts = WriterOptions::default();
    opts.variables
        .insert("pdf-max-pages", weavon_core::templates::Val::text("2000"));
    let mut sandbox_ctx = Context::new(Box::new(PureHost::sandboxed()));
    let pdf =
        write_embedded_pdf_from_writer_options(&over_default, &opts, &mut sandbox_ctx).unwrap();
    assert_eq!(page_count(&pdf), 1001);
}

#[test]
fn typesets_less_greater_and_cdot_without_question_mark_fallback() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![Block::Para(vec![
            math(weavon_ast::MathType::InlineMath, r"a \less b"),
            Inline::Str(",".into()),
            Inline::Space,
            math(weavon_ast::MathType::InlineMath, r"a \greater b"),
            Inline::Str(",".into()),
            Inline::Space,
            math(weavon_ast::MathType::InlineMath, r"a \lt b"),
            Inline::Str(",".into()),
            Inline::Space,
            math(weavon_ast::MathType::InlineMath, r"a \gt b"),
            Inline::Str(",".into()),
            Inline::Space,
            math(weavon_ast::MathType::InlineMath, r"a \cdot b"),
            Inline::Str(",".into()),
            Inline::Space,
            math(
                weavon_ast::MathType::InlineMath,
                r"a + \cdots + b \sim c \circ d \mid e \parallel f \setminus g \ast h",
            ),
        ])],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(
        context.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        codes(&context)
    );
    let body = text(&pdf);
    assert_eq!(body.matches("/S /Formula").count(), 6);
    assert!(body.contains("(<) Tj"), "{body}");
    assert!(body.contains("(>) Tj"), "{body}");
    assert!(body.contains("(\u{B7}) Tj"), "{body}");
    assert!(body.contains("(\u{B7}\u{B7}\u{B7}) Tj"), "{body}");
    assert!(body.contains("(~) Tj"), "{body}");
    assert!(body.contains("(\u{25E6}) Tj"), "{body}");
    assert!(body.contains("(|) Tj"), "{body}");
    assert!(body.contains("(\u{2016}) Tj"), "{body}");
    assert!(body.contains(r"(\\) Tj"), "{body}");
    assert!(body.contains("(*) Tj"), "{body}");
    assert!(
        !body.contains("(?) Tj"),
        "missing-glyph `?` fallback emitted in PDF: {body}"
    );
    assert!(
        body.contains("/Span << /ActualText <FEFF22C5> >> BDC "),
        "expected U+22C5 ActualText for \\cdot"
    );
    assert!(
        body.contains("/Span << /ActualText <FEFF22EF> >> BDC "),
        "expected U+22EF ActualText for \\cdots"
    );
    // Verify ToUnicode CMap maps the middle-dot glyph to U+00B7, never U+003F (`?`).
    let maps = unicode_maps(&String::from_utf8_lossy(&inflate_streams(&pdf)));
    let all_mapped: Vec<&str> = maps
        .values()
        .flat_map(|m| m.values().map(String::as_str))
        .collect();
    assert!(all_mapped.contains(&"\u{00B7}"), "{all_mapped:?}");
    assert!(all_mapped.contains(&"<"), "{all_mapped:?}");
    assert!(all_mapped.contains(&">"), "{all_mapped:?}");
    assert!(!all_mapped.contains(&"?"), "{all_mapped:?}");
}
