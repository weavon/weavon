use super::*;

#[test]
fn header_row_span_never_drops_body_cells_in_pptx() {
    use weavon_ast::{Alignment, Caption, ColSpec, ColWidth, Table, TableBody, TableFoot};

    let cell = |text: &str, row_span: i64| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let doc = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            }],
            head: TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![cell("Region", 2)],
                }],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body: vec![
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("North100", 1)],
                    },
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("South200", 1)],
                    },
                ],
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    for mut ctx in [Context::pure(), native()] {
        let bytes = write(&doc, &WriterOptions::default(), &mut ctx).unwrap();
        let parts = pptx_parts(&bytes);
        let slide = pptx_xml(&parts, "ppt/slides/slide1.xml");
        assert!(
            slide.contains("Region") && slide.contains("North100") && slide.contains("South200"),
            "{:?}: body cell dropped:\n{slide}",
            ctx.compat_mode()
        );
    }
}

#[test]
fn pptx_figure_without_caption_preserves_image_alt_text() {
    use weavon_ast::Caption;

    let source = "dot.svg";
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="8"><rect width="12" height="8" /></svg>"#;
    let doc = Pandoc {
        blocks: vec![Block::figure(
            Attr::default(),
            Caption::default(),
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                words("bar baz"),
                Target::new(source, ""),
            )])],
        )],
        ..Pandoc::default()
    };
    for mut ctx in [Context::pure(), native()] {
        ctx.media.insert(
            source,
            weavon_core::MediaItem {
                mime_type: "image/svg+xml".into(),
                contents: svg.to_vec(),
            },
        );
        let bytes = write(&doc, &WriterOptions::default(), &mut ctx).unwrap();
        let parts = pptx_parts(&bytes);
        let slide = pptx_xml(&parts, "ppt/slides/slide1.xml");
        assert!(
            slide.contains(r#"descr="bar baz""#) && slide.contains("bar baz"),
            "{:?}: figure alt text lost:\n{slide}",
            ctx.compat_mode()
        );
    }
}

#[test]
fn pptx_table_caption_emits_footnote_on_notes_slide() {
    use weavon_ast::{Alignment, Caption, ColSpec, ColWidth, Table, TableBody, TableFoot};

    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let doc = Pandoc {
        blocks: vec![
            header(1, "Slide 1"),
            Block::Table(Box::new(Table {
                attr: Attr::default(),
                caption: Caption {
                    short: None,
                    long: vec![Block::Plain(vec![
                        Inline::Str("CapMark".into()),
                        Inline::Note(vec![Block::Para(vec![Inline::Str("HiddenNote".into())])]),
                    ])],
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
                        cells: vec![cell("A"), cell("B")],
                    }],
                },
                bodies: vec![TableBody {
                    attr: Attr::default(),
                    row_head_columns: 0,
                    head: Vec::new(),
                    body: vec![Row {
                        attr: Attr::default(),
                        cells: vec![cell("1"), cell("2")],
                    }],
                }],
                foot: TableFoot::default(),
            })),
        ],
        ..Pandoc::default()
    };
    for mut ctx in [Context::pure(), native()] {
        let bytes = write(&doc, &WriterOptions::default(), &mut ctx).unwrap();
        let parts = pptx_parts(&bytes);
        let slide1 = pptx_xml(&parts, "ppt/slides/slide1.xml");
        assert!(
            slide1.contains("CapMark") && slide1.contains("ppaction://hlinksldjump"),
            "{:?}: table caption footnote marker missing:\n{slide1}",
            ctx.compat_mode()
        );
        let slide2 = parts
            .get("ppt/slides/slide2.xml")
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or_else(|| panic!("{:?}: missing endnote slide2.xml", ctx.compat_mode()));
        assert!(
            slide2.contains("1. HiddenNote"),
            "{:?}: table caption footnote text missing:\n{slide2}",
            ctx.compat_mode()
        );
    }
}

#[test]
fn pptx_table_caption_image_short_and_note_order_match_pandoc() {
    use weavon_ast::{Alignment, Caption, ColSpec, ColWidth, Table, TableBody, TableFoot};

    let cell = |inlines: Vec<Inline>| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(inlines)],
    };
    let two_cols = vec![
        ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        },
        ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        },
    ];

    let img_cap_doc = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption {
                short: None,
                long: vec![Block::Plain(vec![Inline::image(
                    Attr::default(),
                    vec![Inline::Str("Dot".into())],
                    Target::new("dot.svg", ""),
                )])],
            },
            col_specs: two_cols.clone(),
            head: TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![
                        cell(vec![Inline::Str("H1".into())]),
                        cell(vec![Inline::Str("H2".into())]),
                    ],
                }],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body: vec![Row {
                    attr: Attr::default(),
                    cells: vec![
                        cell(vec![Inline::Str("A".into())]),
                        cell(vec![Inline::Str("B".into())]),
                    ],
                }],
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    for mut ctx in [Context::pure(), native()] {
        let bytes = write(&img_cap_doc, &WriterOptions::default(), &mut ctx).unwrap();
        let parts = pptx_parts(&bytes);
        let slide1 = pptx_xml(&parts, "ppt/slides/slide1.xml");
        assert!(
            slide1.contains(">Dot</a:t>"),
            "{:?}: image-only table caption alt text lost:\n{slide1}",
            ctx.compat_mode()
        );
    }

    for short in [
        None,
        Some(vec![Inline::Str("Short".into())]),
        Some(Vec::new()),
    ] {
        let note_doc = Pandoc {
            blocks: vec![Block::Table(Box::new(Table {
                attr: Attr::default(),
                caption: Caption {
                    short,
                    long: vec![Block::Plain(vec![
                        Inline::Str("Cap".into()),
                        Inline::Note(vec![Block::Para(vec![Inline::Str("FirstCap".into())])]),
                        Inline::Space,
                        Inline::Str("plus".into()),
                        Inline::Note(vec![Block::Para(vec![Inline::Str("SecondCap".into())])]),
                    ])],
                },
                col_specs: two_cols.clone(),
                head: TableHead {
                    attr: Attr::default(),
                    rows: vec![Row {
                        attr: Attr::default(),
                        cells: vec![
                            cell(vec![Inline::Str("Name".into())]),
                            cell(vec![Inline::Str("Id".into())]),
                        ],
                    }],
                },
                bodies: vec![TableBody {
                    attr: Attr::default(),
                    row_head_columns: 0,
                    head: Vec::new(),
                    body: vec![Row {
                        attr: Attr::default(),
                        cells: vec![
                            cell(vec![
                                Inline::Str("Red".into()),
                                Inline::Note(vec![Block::Para(vec![Inline::Str(
                                    "CellNote".into(),
                                )])]),
                            ]),
                            cell(vec![Inline::Str("7".into())]),
                        ],
                    }],
                }],
                foot: TableFoot::default(),
            }))],
            ..Pandoc::default()
        };
        for mut ctx in [Context::pure(), native()] {
            let bytes = write(&note_doc, &WriterOptions::default(), &mut ctx).unwrap();
            let parts = pptx_parts(&bytes);
            let slide2 = pptx_xml(&parts, "ppt/slides/slide2.xml");
            assert!(
                slide2.contains("1. FirstCap")
                    && slide2.contains("2. SecondCap")
                    && slide2.contains("3. CellNote"),
                "{:?}: caption notes must precede cell notes:\n{slide2}",
                ctx.compat_mode()
            );
        }
    }
}

#[test]
fn pptx_figure_preserves_distinct_alt_text_and_caption() {
    use weavon_ast::Caption;

    let source = "dot.svg";
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="8"><rect width="12" height="8" /></svg>"#;
    let doc = Pandoc {
        blocks: vec![Block::figure(
            Attr::default(),
            Caption {
                short: None,
                long: vec![Block::Para(vec![Inline::Str("Caption".into())])],
            },
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                vec![Inline::Str("AltText".into())],
                Target::new(source, ""),
            )])],
        )],
        ..Pandoc::default()
    };
    for mut ctx in [Context::pure(), native()] {
        ctx.media.insert(
            source,
            weavon_core::MediaItem {
                mime_type: "image/svg+xml".into(),
                contents: svg.to_vec(),
            },
        );
        let bytes = write(&doc, &WriterOptions::default(), &mut ctx).unwrap();
        let parts = pptx_parts(&bytes);
        let slide = pptx_xml(&parts, "ppt/slides/slide1.xml");
        assert!(
            slide.contains(r#"descr="AltText""#) && slide.contains(">Caption</a:t>"),
            "{:?}: expected descr=AltText and visible Caption:\n{slide}",
            ctx.compat_mode()
        );
    }
}

#[test]
fn pptx_mixed_header_and_body_row_spans_never_drop_later_cells() {
    use weavon_ast::{Alignment, Caption, ColSpec, ColWidth, Table, TableBody, TableFoot};

    let cell = |text: &str, row_span: i64| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let doc = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                };
                3
            ],
            head: TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![cell("H1", 3), cell("H2", 1), cell("H3", 1)],
                }],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body: vec![
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("B", 2), cell("C", 1)],
                    },
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("E", 1), cell("F", 1)],
                    },
                ],
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    for mut ctx in [Context::pure(), native()] {
        let bytes = write(&doc, &WriterOptions::default(), &mut ctx).unwrap();
        let parts = pptx_parts(&bytes);
        let slide = pptx_xml(&parts, "ppt/slides/slide1.xml");
        for label in ["H1", "H2", "H3", "B", "C", "E", "F"] {
            assert!(
                slide.contains(&format!(">{label}</a:t>")),
                "{:?}: missing cell {label}:\n{slide}",
                ctx.compat_mode()
            );
        }
    }
}
