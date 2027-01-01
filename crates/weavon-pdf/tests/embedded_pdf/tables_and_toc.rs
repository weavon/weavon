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
        col_specs: vec![ColSpec::default(); 3].into(),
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
        col_specs: vec![ColSpec::default(); 100].into(),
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
        col_specs: vec![ColSpec::default(); 2].into(),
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
fn each_contents_list_has_a_caption_and_entries_only() {
    let caption = |text| Caption {
        short: None,
        long: vec![para(text)],
    };
    let cell = Cell {
        content: vec![Block::Plain(words("12ms"))],
        ..Cell::default()
    };
    let row = Row {
        attr: Attr::default(),
        cells: vec![cell],
    };
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: caption("Latency"),
        col_specs: vec![ColSpec::default()].into(),
        head: TableHead::default(),
        bodies: vec![TableBody {
            body: vec![row],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));
    let picture = Block::Plain(vec![image("diagram.png", "Diagram", &[])]);
    let source = doc(
        &[("title", meta_text("Contract"))],
        vec![
            header(1, "terms", "Terms"),
            header(2, "delivery", "Delivery"),
            Block::figure(Attr::default(), caption("Architecture"), vec![picture]),
            table,
        ],
    );
    let lists: [fn(&mut WriterOptions); 4] = [
        |options| options.table_of_contents = true,
        |options| {
            options.table_of_contents = true;
            options.number_sections = true;
        },
        |options| options.list_of_figures = true,
        |options| options.list_of_tables = true,
    ];
    let failed = |pdf: &[u8]| -> Vec<String> {
        let report = weavon_pdf::check_pdf_compliance(pdf, weavon_pdf::ComplianceStandard::All);
        let failed = report.checks.iter().filter(|check| !check.passed);
        failed.map(|check| check.id.clone()).collect()
    };
    for (index, select) in lists.into_iter().enumerate() {
        let mut options = WriterOptions::default();
        select(&mut options);
        let mut context = Context::pure();
        let contents = png(1, 1, 8, 2, &[0, 20, 120, 200], &[]);
        let mime_type = "image/png".into();
        let item = MediaItem {
            mime_type,
            contents,
        };
        context.media.insert("diagram.png", item);
        let mut pdf =
            write_embedded_pdf_from_writer_options(&source, &options, &mut context).unwrap();
        assert_eq!(failed(&pdf), [""; 0], "list {index}");

        let entry = find(&pdf, b"/S /TOCI", 0).unwrap();
        pdf[entry..entry + 8].copy_from_slice(b"/S /P   ");
        assert_eq!(failed(&pdf), ["pdfua.contents_list"], "list {index}");
    }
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

    // 3. `--pdf-prepend` without explicit `ua-1` preserves body /Info /Title and emits
    // W_PDF_ASSEMBLY_UNTAGGED for a cover without the PDF/UA-1 claim.
    let no_claim = EmbeddedPdfOptions {
        standards: Some(Vec::new()),
        ..EmbeddedPdfOptions::default()
    };
    let cover = doc(&[], vec![para("Cover Page")]);
    let cover = write_embedded_pdf(&cover, &no_claim, &mut Context::pure()).unwrap();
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

/// A table with the header cells `A` and `B` and the body cells `1` and
/// `2`. `head` and `body` are the attributes of the cells.
fn styled_cells_table(head: [Attr; 2], body: [Attr; 2]) -> Block {
    let cell = |text: &str| vec![Block::Plain(words(text))];
    let mut table = table_of(vec![cell("A"), cell("B")], vec![vec![cell("1"), cell("2")]]);
    if let Block::Table(table) = &mut table {
        for (cell, attr) in table.head.rows[0].cells.iter_mut().zip(head) {
            cell.attr = attr;
        }
        for (cell, attr) in table.bodies[0].body[0].cells.iter_mut().zip(body) {
            cell.attr = attr;
        }
    }
    table
}

/// A PDF of `table` with the style sheet `css`. The PDF passes the
/// PDF/A-2u and PDF/UA-1 checks.
fn table_pdf(table: Block, css: &str) -> Vec<u8> {
    let options = EmbeddedPdfOptions {
        css: Some(css.to_owned()),
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(&doc(&[], vec![table]), &options, &mut Context::pure()).unwrap();
    check_structure(&pdf);
    check_pdfa2u_pdfua1(&pdf);
    pdf
}

/// The rectangles `[x, y, w, h]` that `body` fills with `color`, and
/// whether each fill is artifact content.
fn filled_rects(body: &str, color: &str) -> Vec<([f64; 4], bool)> {
    let needle = format!("{color} rg ");
    body.match_indices(&needle)
        .filter_map(|(at, _)| {
            let (numbers, _) = body[at + needle.len()..].split_once(" re f")?;
            let rect: Vec<f64> = numbers
                .split_whitespace()
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let artifact = body[..at]
                .rfind("/Artifact BMC")
                .is_some_and(|start| !body[start..at].contains("EMC"));
            Some((rect.try_into().ok()?, artifact))
        })
        .collect()
}

/// The fill color of the text `needle`, from the last `rg` before it.
fn text_color(body: &str, needle: &str) -> String {
    let before = &body[..body.find(needle).expect("the text")];
    let end = before.rfind(" rg").expect("a color");
    let words: Vec<&str> = before[..end].split_whitespace().collect();
    words[words.len().saturating_sub(3)..].join(" ")
}

/// The font of the text `needle`, from the last `Tf` before it.
fn text_font(body: &str, needle: &str) -> String {
    let before = &body[..body.find(needle).expect("the text")];
    let end = before.rfind(" Tf").expect("a font");
    let words: Vec<&str> = before[..end].split_whitespace().collect();
    words[words.len().saturating_sub(2)].to_owned()
}

fn style_attr(style: &str) -> Attr {
    Attr::new("", vec![], vec![("style".into(), style.into())])
}

#[test]
fn table_cells_take_the_background_and_color_of_their_css_rules() {
    let css = "td { background: #ffeeee; color: #112233; } \
               th { background: #eeeeff; color: #332211; }";
    let body = text(&table_pdf(
        styled_cells_table(Default::default(), Default::default()),
        css,
    ));
    for (color, cells) in [("0.93 0.93 1", "th"), ("1 0.93 0.93", "td")] {
        let fills = filled_rects(&body, color);
        assert_eq!(fills.len(), 2, "{cells} fills {fills:?}");
        let [(left, left_artifact), (right, right_artifact)] = fills[..] else {
            unreachable!()
        };
        assert!(
            left_artifact && right_artifact,
            "{cells} fills are artifacts"
        );
        assert!(
            left[0] + left[2] <= right[0] + 0.01,
            "{cells} fills {fills:?}"
        );
        assert_eq!((left[1], left[3]), (right[1], right[3]), "{cells} rows");
    }
    assert_eq!(text_color(&body, "(A) Tj"), "0.2 0.13 0.07");
    assert_eq!(text_color(&body, "(1) Tj"), "0.07 0.13 0.2");
}

#[test]
fn a_cell_class_rule_and_style_attribute_override_the_element_rule() {
    let css = "td { background: #ffeeee; color: #112233; } \
               td.hl { background: #ffff99; }";
    let body_cells = [
        Attr::new("", vec!["hl".into()], vec![]),
        style_attr("background: #ccffcc; color: #004400"),
    ];
    let body = text(&table_pdf(
        styled_cells_table(Default::default(), body_cells),
        css,
    ));
    assert_eq!(filled_rects(&body, "1 0.93 0.93"), vec![]);
    assert_eq!(filled_rects(&body, "1 1 0.6").len(), 1, "class fill");
    assert_eq!(filled_rects(&body, "0.8 1 0.8").len(), 1, "style fill");
    assert_eq!(text_color(&body, "(1) Tj"), "0.07 0.13 0.2");
    assert_eq!(text_color(&body, "(2) Tj"), "0 0.27 0");
}

#[test]
fn a_table_without_cell_css_keeps_its_default_colors() {
    let body = text(&table_pdf(
        styled_cells_table(Default::default(), Default::default()),
        "",
    ));
    let head = filled_rects(&body, "0.92 0.94 0.97");
    let [
        ([left_x, y, left_w, h], true),
        ([right_x, right_y, _, right_h], true),
    ] = head[..]
    else {
        panic!("a header fill for each header cell {head:?}");
    };
    assert!((left_x + left_w - right_x).abs() < 0.01, "{head:?}");
    assert_eq!((y, h), (right_y, right_h), "{head:?}");
    assert_eq!(body.matches(" re f").count(), 2, "no body fill");
}

#[test]
fn a_cell_without_a_background_clears_the_header_tint_and_shows_its_row() {
    let table = || styled_cells_table(Default::default(), Default::default());
    for css in [
        "th { background: none; }",
        "th { background: transparent; }",
    ] {
        let body = text(&table_pdf(table(), css));
        assert_eq!(body.matches(" re f").count(), 0, "{css}");
    }
    let css = "tr { background: #ffeeee; } td { background: none; }";
    let body = text(&table_pdf(table(), css));
    assert_eq!(filled_rects(&body, "0.92 0.94 0.97"), vec![], "header tint");
    assert_eq!(filled_rects(&body, "1 0.93 0.93").len(), 4, "row fills");
}

#[test]
fn a_row_head_column_cell_is_a_header_cell() {
    let table = || {
        let mut table = styled_cells_table(Default::default(), Default::default());
        if let Block::Table(table) = &mut table {
            table.bodies[0].row_head_columns = 1;
        }
        table
    };
    let css = "th { background: #eeeeff; color: #332211; } td { color: #112233; }";
    let body = text(&table_pdf(table(), css));
    assert_eq!(text_color(&body, "(1) Tj"), "0.2 0.13 0.07");
    assert_eq!(text_color(&body, "(2) Tj"), "0.07 0.13 0.2");
    assert_eq!(filled_rects(&body, "0.93 0.93 1").len(), 3, "th fills");

    let body = text(&table_pdf(table(), ""));
    assert_eq!(filled_rects(&body, "0.92 0.94 0.97").len(), 3, "tint");
    assert_eq!(text_font(&body, "(1) Tj"), text_font(&body, "(A) Tj"));
    assert_ne!(text_font(&body, "(1) Tj"), text_font(&body, "(2) Tj"));
    assert_eq!(body.matches("/Scope /Column").count(), 2);
    assert_eq!(body.matches("/Scope /Row").count(), 1);
}

#[test]
fn an_html_header_cell_takes_the_th_rule_its_tint_and_its_scope() {
    let render = |css: &str| {
        let table = Block::raw_block(
            Format::new("html"),
            "<table><thead><tr><th>A</th><th>B</th></tr></thead><tbody>\
             <tr><th scope=\"row\">1</th><td>2</td></tr>\
             <tr><td>3</td><th scope=\"row\" class=\"clear\">4</th></tr></tbody></table>"
                .into(),
        );
        let options = EmbeddedPdfOptions {
            css: Some(css.to_owned()),
            ..EmbeddedPdfOptions::default()
        };
        let mut context = Context::pure();
        context.set_compat_mode(CompatMode::Native);
        let pdf = write_embedded_pdf(&doc(&[], vec![table]), &options, &mut context).unwrap();
        check_structure(&pdf);
        check_pdfa2u_pdfua1(&pdf);
        text(&pdf)
    };
    let css = "th { background: #eeeeff; color: #332211; } td { color: #112233; } \
               th.clear { background: none; }";
    let body = render(css);
    assert_eq!(text_color(&body, "(1) Tj"), "0.2 0.13 0.07");
    assert_eq!(text_color(&body, "(4) Tj"), "0.2 0.13 0.07");
    assert_eq!(text_color(&body, "(2) Tj"), "0.07 0.13 0.2");
    assert_eq!(filled_rects(&body, "0.93 0.93 1").len(), 3, "th fills");

    let body = render("");
    assert_eq!(filled_rects(&body, "0.92 0.94 0.97").len(), 4, "tint");
    assert_eq!(text_font(&body, "(1) Tj"), text_font(&body, "(A) Tj"));
    assert_eq!(text_font(&body, "(4) Tj"), text_font(&body, "(A) Tj"));
    assert_ne!(text_font(&body, "(1) Tj"), text_font(&body, "(2) Tj"));
    assert_eq!(body.matches("/Scope /Column").count(), 2);
    assert_eq!(body.matches("/Scope /Row").count(), 2);
    assert_eq!(body.matches("/S /TH").count(), 4);
}

#[test]
fn a_row_span_background_fills_each_row_of_the_span() {
    let cell = |text: &str| vec![Block::Plain(words(text))];
    let mut table = table_of(
        vec![cell("A"), cell("B")],
        vec![vec![cell("Span"), cell("1")], vec![cell("2")]],
    );
    if let Block::Table(table) = &mut table {
        let span = &mut table.bodies[0].body[0].cells[0];
        span.row_span = 2;
        span.attr = Attr::new("", vec!["span".into()], vec![]);
    }
    let body = text(&table_pdf(table, "td.span { background: #ff0000; }"));
    let fills = filled_rects(&body, "1 0 0");
    let [(first, true), (second, true)] = fills[..] else {
        panic!("a fill for each row {fills:?}");
    };
    assert_eq!((first[0], first[2]), (second[0], second[2]), "{fills:?}");
    assert!((second[1] + second[3] - first[1]).abs() < 0.01, "{fills:?}");
}

#[test]
fn a_cell_background_fills_each_page_of_a_split_row() {
    let cell = |text: &str| vec![Block::Plain(words(text))];
    let long = (1..=90).map(|line| para(&format!("Line {line}"))).collect();
    let table = table_of(vec![cell("A"), cell("B")], vec![vec![long, cell("short")]]);
    let pages = content_streams(&table_pdf(table, "td { background: #ffeeee; }"));
    let split: Vec<&String> = pages.iter().filter(|page| page.contains("(Line")).collect();
    assert!(split.len() > 1, "the row splits");
    for page in split {
        let fills = filled_rects(page, "1 0.93 0.93");
        assert_eq!(fills.len(), 2, "a fill for each cell {fills:?}");
        assert!(fills.iter().all(|(_, artifact)| *artifact), "{fills:?}");
        let fill = page.find("1 0.93 0.93 rg").unwrap();
        assert!(fill < page.find("(Line").unwrap(), "the text is on top");
    }
}

#[test]
fn a_banner_cell_background_is_clipped_to_each_column_band() {
    let cells = |label: &str| {
        (1..=40)
            .map(|column| vec![Block::Plain(words(&format!("{label}{column}")))])
            .collect::<Vec<_>>()
    };
    let mut table = table_of(cells("Head"), vec![cells("Value")]);
    if let Block::Table(table) = &mut table {
        let banner = &mut table.head.rows[0].cells;
        banner.truncate(1);
        banner[0].col_span = 40;
    }
    let body = text(&table_pdf(table, "th { background: #eeeeff; }"));
    let page_width: f64 = body
        .split_once("/MediaBox [0 0 ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .and_then(|width| width.parse().ok())
        .expect("a media box");
    let fills = filled_rects(&body, "0.93 0.93 1");
    assert!(fills.len() > 1, "a fill for each band {fills:?}");
    let left = fills[0].0[0];
    for ([x, _, width, _], artifact) in &fills {
        assert!(*artifact && *x == left, "{fills:?}");
        assert!(x + width <= page_width - left + 0.01, "{fills:?}");
    }
}

#[test]
fn wide_markdown_pipe_table_reclaims_unused_column_width_for_prose() {
    let cell = |s: &str| weavon_ast::Cell {
        content: vec![Block::Plain(words(s))],
        ..weavon_ast::Cell::default()
    };
    let row = |cells: &[&str]| weavon_ast::Row {
        attr: Attr::default(),
        cells: cells.iter().map(|s| cell(s)).collect(),
    };
    let col_specs = vec![
        ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidth(3.0 / 14.0),
        },
        ColSpec {
            align: Alignment::AlignRight,
            width: ColWidth::ColWidth(4.0 / 14.0),
        },
        ColSpec {
            align: Alignment::AlignRight,
            width: ColWidth::ColWidth(4.0 / 14.0),
        },
        ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidth(3.0 / 14.0),
        },
    ];
    let table = Block::Table(Box::new(weavon_ast::Table {
        attr: Attr::default(),
        caption: weavon_ast::Caption::default(),
        col_specs: weavon_ast::ColSpecs::automatic(col_specs),
        head: weavon_ast::TableHead {
            attr: Attr::default(),
            rows: vec![row(&[
                "Component",
                "Throughput (docs/s)",
                "Peak RSS (MiB)",
                "Notes",
            ])],
        },
        bodies: vec![weavon_ast::TableBody {
            body: vec![
                row(&[
                    "Markdown reader",
                    "1240",
                    "18.4",
                    "Handles CommonMark + GFM + Pandoc extensions",
                ]),
                row(&[
                    "DOCX reader",
                    "410",
                    "15.7",
                    "Preserves styles, comments, footnotes, and OMML math",
                ]),
                row(&[
                    "PDF reader",
                    "85",
                    "42.1",
                    "Multi-column academic papers with dense tables and figures",
                ]),
            ],
            ..weavon_ast::TableBody::default()
        }],
        foot: weavon_ast::TableFoot::default(),
    }));
    let pipe_doc = doc(&[], vec![table]);
    let mut pipe_ctx = Context::pure();
    let pdf = write_embedded_pdf(
        &pipe_doc,
        &EmbeddedPdfOptions {
            css: Some("th { background: #eeeeff; }".to_owned()),
            ..EmbeddedPdfOptions::default()
        },
        &mut pipe_ctx,
    )
    .unwrap();
    check_structure(&pdf);
    let page = &content_streams(&pdf)[0];
    let mut cols: Vec<(f64, f64)> = filled_rects(page, "0.93 0.93 1")
        .into_iter()
        .map(|([x, _, w, _], _)| (x, w))
        .collect();
    cols.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(cols.len(), 4, "expected 4 columns, got {cols:?}");
    let notes_w = cols[3].1;
    let rss_w = cols[2].1;
    assert!(
        notes_w > rss_w * 1.8 && notes_w >= 180.0,
        "prose Notes column ({notes_w:.1}pt) must reclaim unused width from narrow numeric columns (Peak RSS={rss_w:.1}pt); cols={cols:?}"
    );

    let short_first_30_70 = Block::Table(Box::new(weavon_ast::Table {
        attr: Attr::default(),
        caption: weavon_ast::Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(0.30),
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(0.70),
            },
        ]
        .into(),
        head: weavon_ast::TableHead {
            attr: Attr::default(),
            rows: vec![row(&["Left", "Right"])],
        },
        bodies: vec![weavon_ast::TableBody {
            body: vec![row(&[
                "X",
                "This is a longer paragraph with many small words to wrap over multiple lines. This is a longer paragraph with many small words to wrap over multiple lines.",
            ])],
            ..weavon_ast::TableBody::default()
        }],
        foot: weavon_ast::TableFoot::default(),
    }));
    let explicit_pdf = table_pdf(short_first_30_70, "th { background: #eeeeff; }");
    let explicit_page = &content_streams(&explicit_pdf)[0];
    let mut explicit_cols: Vec<(f64, f64)> = filled_rects(explicit_page, "0.93 0.93 1")
        .into_iter()
        .map(|([x, _, w, _], _)| (x, w))
        .collect();
    explicit_cols.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(
        explicit_cols.len(),
        2,
        "expected 2 columns, got {explicit_cols:?}"
    );
    assert!(
        (explicit_cols[0].1 - 140.4).abs() < 0.2 && (explicit_cols[1].1 - 327.6).abs() < 0.2,
        "explicit 30/70 table with short first column must keep 140.4/327.6 pt widths, got {explicit_cols:?}"
    );

    let explicit_doc = doc(
        &[],
        vec![Block::Table(Box::new(weavon_ast::Table {
            attr: Attr::default(),
            caption: weavon_ast::Caption::default(),
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidth(0.30),
                },
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidth(0.70),
                },
            ]
            .into(),
            head: weavon_ast::TableHead {
                attr: Attr::default(),
                rows: vec![row(&["Left", "Right"])],
            },
            bodies: vec![weavon_ast::TableBody {
                body: vec![row(&[
                    "X",
                    "This is a longer paragraph with many small words to wrap over multiple lines. This is a longer paragraph with many small words to wrap over multiple lines.",
                ])],
                ..weavon_ast::TableBody::default()
            }],
            foot: weavon_ast::TableFoot::default(),
        }))],
    );
    let reused_pdf = write_embedded_pdf(
        &explicit_doc,
        &EmbeddedPdfOptions {
            css: Some("th { background: #eeeeff; }".to_owned()),
            ..EmbeddedPdfOptions::default()
        },
        &mut pipe_ctx,
    )
    .unwrap();
    let reused_page = &content_streams(&reused_pdf)[0];
    let mut reused_cols: Vec<(f64, f64)> = filled_rects(reused_page, "0.93 0.93 1")
        .into_iter()
        .map(|([x, _, w, _], _)| (x, w))
        .collect();
    reused_cols.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(reused_cols.len(), 2);
    assert!(
        (reused_cols[0].1 - 140.4).abs() < 0.2 && (reused_cols[1].1 - 327.6).abs() < 0.2,
        "reused Context must not leak auto table widths to a different document, got {reused_cols:?}"
    );
}
