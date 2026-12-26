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
