use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, ListAttributes, Pandoc, Row,
    Table, TableBody, TableFoot, TableHead, Target,
};
use weavon_core::{Context, LogMessage, PureHost, Source, Sources, WriterOptions};
use weavon_templates::Val;

use super::{parse, read, render};

fn text_cell(text: &str) -> Cell {
    Cell {
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
        ..Cell::default()
    }
}

fn spanned_cell(row_span: i64, col_span: i64, content: Vec<Block>) -> Cell {
    Cell {
        row_span,
        col_span,
        content,
        ..Cell::default()
    }
}

fn plain_row(cells: Vec<Cell>) -> Row {
    Row {
        cells,
        ..Row::default()
    }
}

#[test]
fn man_table_without_te_closes_at_eof() {
    let doc = parse("man", ".TS\nl l.\na\tb\nc\td\n");
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected table, got {:?}", doc.blocks);
    };
    assert_eq!(table.col_specs.len(), 2);
    assert_eq!(table.head.rows.len(), 0);
    assert_eq!(table.bodies.len(), 1);
    assert_eq!(table.bodies[0].body.len(), 3);
    assert_eq!(
        table.bodies[0].body[0].cells[0].content,
        text_cell("a").content
    );
    assert_eq!(
        table.bodies[0].body[1].cells[1].content,
        text_cell("d").content
    );
    assert!(
        table.bodies[0].body[2]
            .cells
            .iter()
            .all(|c| c.content.is_empty())
    );

    let no_nl = parse("man", ".TS\nl l.\na\tb\nc\td");
    let [Block::Table(table)] = no_nl.blocks.as_slice() else {
        panic!("expected table");
    };
    assert_eq!(table.bodies[0].body.len(), 2);
}

#[test]
fn man_table_with_no_rows_returns_empty_table() {
    let doc = parse("man", "x\n.TS\nl l.\n.TE\ny\n");
    assert_eq!(
        doc.blocks,
        vec![
            Block::Para(vec![Inline::Str("x".into())]),
            Block::Table(Box::default()),
            Block::Para(vec![Inline::Str("y".into())]),
        ]
    );
}

#[test]
fn man_ignores_br_inside_code_blocks() {
    let doc = parse("man", ".nf\na\n.br\nb\n.fi\n.EX\nc\n.br\nd\n.EE\n");
    assert_eq!(
        doc.blocks,
        vec![
            Block::code_block(Attr::default(), "a\nb".into()),
            Block::code_block(Attr::default(), "c\nd".into()),
        ]
    );
}

#[test]
fn man_ur_and_mt_use_target_as_link_text_when_empty() {
    let doc = parse("man", ".UR http://x.org\n.UE\n.MT a@b.c\n.ME\n");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::link(
                Attr::default(),
                vec![Inline::Str("http://x.org".into())],
                Target::new("http://x.org", ""),
            ),
            Inline::Space,
            Inline::link(
                Attr::default(),
                vec![Inline::Str("a@b.c".into())],
                Target::new("mailto:a@b.c", ""),
            ),
        ])]
    );
}

#[test]
fn man_supports_sb_sm_and_mr() {
    let doc = parse("man", ".SB bold small\n.SM small\n.MR ls 1 ,\n");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::Strong(vec![
                Inline::Str("bold".into()),
                Inline::Space,
                Inline::Str("small".into()),
            ]),
            Inline::Space,
            Inline::Str("small".into()),
            Inline::Space,
            Inline::Emph(vec![Inline::Str("ls".into())]),
            Inline::Str("(1),".into()),
        ])]
    );
}

#[test]
fn man_renders_op_with_bold_flag_and_italic_argument() {
    let doc = parse("man", ".SY cmd\n.OP \\-a arg\n.OP \\-b\n.YS\n");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::Strong(vec![Inline::Str("cmd".into())]),
            Inline::Space,
            Inline::Str("[".into()),
            Inline::Strong(vec![Inline::Str("-a".into())]),
            Inline::Space,
            Inline::Emph(vec![Inline::Str("arg".into())]),
            Inline::Str("]".into()),
            Inline::Space,
            Inline::Str("[".into()),
            Inline::Strong(vec![Inline::Str("-b".into())]),
            Inline::Str("]".into()),
        ])]
    );
}

#[test]
fn man_table_handles_spans_and_rules() {
    let doc = parse(
        "man",
        ".TS\nallbox;\nc s\nl l\n^ l.\nH\na\tb\n\tc\n_\nd\te\n.TE\n",
    );
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected table, got {:?}", doc.blocks);
    };
    assert_eq!(
        table.col_specs,
        vec![
            ColSpec {
                align: Alignment::AlignCenter,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignLeft,
                width: ColWidth::ColWidthDefault,
            },
        ]
    );
    assert!(table.head.rows.is_empty());
    assert_eq!(table.bodies.len(), 1);
    let rows = &table.bodies[0].body;
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].cells.len(), 1);
    assert_eq!(
        (rows[0].cells[0].row_span, rows[0].cells[0].col_span),
        (1, 2)
    );
    assert_eq!(rows[1].cells.len(), 2);
    assert_eq!(
        (rows[1].cells[0].row_span, rows[1].cells[0].col_span),
        (3, 1)
    );
    assert_eq!(rows[2].cells.len(), 1);
    assert_eq!(rows[2].cells[0].content, text_cell("c").content);
    assert_eq!(rows[3].cells.len(), 1);
    assert_eq!(rows[3].cells[0].content, text_cell("e").content);
}

#[test]
fn man_expands_macro_name_and_argument_lists() {
    let doc = parse("man", ".de A\n\\\\$0: \\\\$* / \\\\$@\n..\n.A x \"y z\"\n");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::Str("A:".into()),
            Inline::Space,
            Inline::Str("x".into()),
            Inline::Space,
            Inline::Str("y".into()),
            Inline::Space,
            Inline::Str("z".into()),
            Inline::Space,
            Inline::Str("/".into()),
            Inline::Space,
            Inline::Str("\"x\"".into()),
            Inline::Space,
            Inline::Str("\"y".into()),
            Inline::Space,
            Inline::Str("z\"".into()),
        ])]
    );
}

#[test]
fn man_ignores_ds_and_de_without_arguments() {
    let doc = parse("man", ".ds\n.de\n..\nx\n");
    assert_eq!(doc.blocks, vec![Block::Para(vec![Inline::Str("x".into())])]);
}

#[test]
fn man_evaluates_extended_conditionals() {
    let doc = parse(
        "man",
        ".if !n A\n.if 0 B\n.if d X C\n.ds X q\n.if d X D\n.if \\n(.g E\n.if !0 F\n",
    );
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::Str("D".into()),
            Inline::Space,
            Inline::Str("E".into()),
            Inline::Space,
            Inline::Str("F".into()),
        ])]
    );
    let ie_zero = parse("man", ".ie 0 A\n.el B\n");
    assert_eq!(
        ie_zero.blocks,
        vec![Block::Para(vec![Inline::Str("B".into())])]
    );
}

#[test]
fn man_warns_and_continues_on_recursive_so_include() {
    let mut host = PureHost::default();
    host.files
        .insert("./self.1".into(), b"before\n.so self.1\nafter\n".to_vec());
    let mut ctx = Context::new(Box::new(host));
    let sources = Sources(vec![Source {
        name: "self.1".into(),
        text: "before\n.so self.1\nafter\n".into(),
    }]);
    let doc = read("man", &sources, &mut ctx).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::Str("before".into()),
            Inline::Space,
            Inline::Str("before".into()),
            Inline::Space,
            Inline::Str("after".into()),
            Inline::Space,
            Inline::Str("after".into()),
        ])]
    );
    assert!(
        matches!(ctx.log(), [LogMessage::CircularReference(file, pos)]
            if file == "self.1" && pos.source == "self.1" && pos.line == 2 && pos.column == 1),
        "unexpected log: {:?}",
        ctx.log()
    );

    let mut host = PureHost::default();
    host.files
        .insert("./a.1".into(), b"A1\n.so b.1\nA2\n".to_vec());
    host.files
        .insert("./b.1".into(), b"B1\n.so a.1\nB2\n".to_vec());
    let mut ctx = Context::new(Box::new(host));
    let doc = read("man", &Sources::from_text(".so a.1\n"), &mut ctx).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::Str("A1".into()),
            Inline::Space,
            Inline::Str("B1".into()),
            Inline::Space,
            Inline::Str("B2".into()),
            Inline::Space,
            Inline::Str("A2".into()),
        ])]
    );
    assert!(
        matches!(ctx.log(), [LogMessage::CircularReference(file, pos)]
            if file == "a.1" && pos.source == "b.1" && pos.line == 2 && pos.column == 1),
        "unexpected log: {:?}",
        ctx.log()
    );
}

#[test]
fn man_logs_skipped_number_register_with_column() {
    let mut ctx = Context::pure();
    let doc = read("man", &Sources::from_text("a \\n(xx b\n"), &mut ctx).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("b".into()),
        ])]
    );
    assert!(
        matches!(ctx.log(), [LogMessage::SkippedContent(text, pos)]
            if text == "\\n(xx" && pos.line == 1 && pos.column == 5),
        "unexpected log: {:?}",
        ctx.log()
    );
}

#[test]
fn man_line_that_becomes_empty_does_not_end_the_paragraph() {
    let para = |text: &[&str]| {
        let words = text.iter().map(|word| Inline::Str((*word).into()));
        let mut items = Vec::new();
        for word in words {
            if !items.is_empty() {
                items.push(Inline::Space);
            }
            items.push(word);
        }
        Block::Para(items)
    };
    for input in [
        "The\n\\n(XX\nend\n",
        ".nr XX 1\nThe\n\\n(XX\nend\n",
        "The\n\\n(XX \\n[a]\nend\n",
        "The\n\\*x\nend\n",
        ".ds x \"\nThe\n\\*x\nend\n",
        ".de m\nThe\n\\\\$1\nend\n..\n.m \"\"\n",
        "The\n \nend\n",
        "The\n \t \nend\n",
        "The\n\\n(XX \nend\n",
        "The\n\t\\n(XX\nend\n",
        "The\n\\*x \nend\n",
    ] {
        assert_eq!(
            parse("man", input).blocks,
            vec![para(&["The", "end"])],
            "{input:?}"
        );
    }
    for input in ["The\n\nend\n", "The\n\\n(XX\n\nend\n", "The\n \n\nend\n"] {
        assert_eq!(
            parse("man", input).blocks,
            vec![para(&["The"]), para(&["end"])],
            "{input:?}"
        );
    }
    let doc = parse("man", ".TS\nl.\na\n\\n(XX\nb\n.TE\n");
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected a table, found {:?}", doc.blocks);
    };
    assert_eq!(table.bodies[0].body.len(), 3);
    for blank in ["\\n(XX", "", " "] {
        let doc = parse("mdoc", &format!(".Sh D\nThe\n{blank}\nend\n"));
        assert_eq!(
            doc.blocks[1..],
            [para(&["The"]), para(&["end"])],
            "{blank:?}"
        );
    }
}

#[test]
fn man_code_keeps_the_white_space_of_a_line_that_loses_its_escapes() {
    for (start, end) in [(".nf", ".fi"), (".EX", ".EE")] {
        for (line, code) in [
            ("\\n(XX", "a\nb"),
            ("\\*x", "a\nb"),
            ("\\n(XX\n\\n(XX", "a\nb"),
            ("\\n(XX\n", "a\n\nb"),
            ("\\n(XX ", "a\n \nb"),
            (" \\n(XX", "a\n \nb"),
            ("\\n(XX\t", "a\n\t\nb"),
            ("\t\\n(XX", "a\n\t\nb"),
            (" \\*x ", "a\n  \nb"),
            (" ", "a\n \nb"),
        ] {
            let input = format!("{start}\na\n{line}\nb\n{end}\n");
            assert_eq!(
                parse("man", &input).blocks,
                vec![Block::code_block(Attr::default(), code.into())],
                "{input:?}"
            );
        }
    }
}

#[test]
fn mdoc_allows_os_arguments_xo_xc_outside_it_ig_and_eof_synopsis() {
    let os_doc = parse(
        "mdoc",
        ".Dd January 1, 2020\n.Dt FOO 1\n.Os BSD 4.4\n.Sh NAME\n.Nm foo\n.Nd bar\n",
    );
    assert_eq!(os_doc.blocks.len(), 2);

    let xo_doc = parse(
        "mdoc",
        ".Dd January 1, 2020\n.Dt FOO 1\n.Os\n.Sh DESCRIPTION\na\n.Xo\nb\n.Ar c\n.Xc\nd\n",
    );
    assert_eq!(
        xo_doc.blocks[1],
        Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("b".into()),
            Inline::Space,
            Inline::code(crate::escape::attr("variable"), "c".into()),
            Inline::Space,
            Inline::Str("d".into()),
        ])
    );

    let ig_doc = parse(
        "mdoc",
        ".Dd January 1, 2020\n.Dt FOO 1\n.Os\n.Sh DESCRIPTION\na\n.ig\nhidden\n..\nb\n",
    );
    assert_eq!(
        ig_doc.blocks[1],
        Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("b".into()),
        ])
    );

    let mut ctx = Context::pure();
    assert!(ctx.compat_mode().is_compat());
    let syn_doc = read(
        "mdoc",
        &Sources::from_text(
            ".Dd November 18, 2026\n.Dt PUMP 1\n.Os\n.Sh NAME\n.Nm pump\n.Nd check\n.Sh SYNOPSIS\n.Nm pump\n.Op Fl v\n",
        ),
        &mut ctx,
    )
    .unwrap();
    assert!(matches!(syn_doc.blocks.last(), Some(Block::LineBlock(_))));
}

#[test]
fn man_and_ms_bullet_items_starting_with_non_paragraph_emit_ip_then_rs() {
    let doc = Pandoc {
        blocks: vec![Block::BulletList(vec![
            vec![Block::code_block(Attr::default(), "a".into())],
            vec![Block::BlockQuote(vec![Block::Para(vec![Inline::Str(
                "q".into(),
            )])])],
            vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![Inline::Str("h".into())],
            )],
        ])],
        ..Pandoc::default()
    };
    assert_eq!(
        render("man", &doc, &WriterOptions::default(), &mut Context::pure()).unwrap(),
        ".IP \\(bu 2\n.RS 2\n.IP\n.EX\na\n.EE\n.RE\n.IP \\(bu 2\n.RS 2\n.RS\n.PP\nq\n.RE\n.RE\n.IP \\(bu 2\n.RS 2\n.SH h\n.RE"
    );
    assert_eq!(
        render("ms", &doc, &WriterOptions::default(), &mut Context::pure()).unwrap(),
        ".IP \\(bu 3\n.RS 3\n.IP\n.nf\n\\f[CR]\na\n\\f[]\n.fi\n.RE\n.IP \\(bu 3\n.RS 3\n.QS\n.LP\nq\n.QE\n.RE\n.IP \\(bu 3\n.RS 3\n.SH 1\nh\n.RE"
    );
}

#[test]
fn man_headings_stay_bold_and_strip_links_in_headings_and_terms() {
    let headings = Pandoc {
        blocks: vec![
            Block::header(
                1,
                Attr::default(),
                vec![
                    Inline::Str("a".into()),
                    Inline::Space,
                    Inline::Emph(vec![Inline::Str("b".into())]),
                    Inline::Space,
                    Inline::Str("c".into()),
                    Inline::Space,
                    Inline::code(Attr::default(), "d".into()),
                    Inline::Space,
                    Inline::Str("e".into()),
                    Inline::Space,
                    Inline::Strong(vec![Inline::Str("f".into())]),
                    Inline::Space,
                    Inline::Str("g".into()),
                ],
            ),
            Block::header(
                2,
                Attr::default(),
                vec![
                    Inline::Str("x".into()),
                    Inline::Space,
                    Inline::Emph(vec![Inline::Str("y".into())]),
                    Inline::Space,
                    Inline::Str("z".into()),
                ],
            ),
        ],
        ..Pandoc::default()
    };
    assert_eq!(
        render(
            "man",
            &headings,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".SH a \\f[BI]b\\f[B] c \\f[CB]d\\f[B] e \\f[B]f\\f[B] g\n.SS x \\f[BI]y\\f[B] z"
    );

    let links = Pandoc {
        blocks: vec![
            Block::header(
                1,
                Attr::default(),
                vec![
                    Inline::Str("See".into()),
                    Inline::Space,
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str("http://x.org".into())],
                        Target::new("http://x.org", ""),
                    ),
                    Inline::Space,
                    Inline::Str("now".into()),
                    Inline::Space,
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str("t".into())],
                        Target::new("u", ""),
                    ),
                    Inline::Space,
                    Inline::image(
                        Attr::default(),
                        vec![Inline::Str("alt".into())],
                        Target::new("i.png", ""),
                    ),
                ],
            ),
            Block::DefinitionList(vec![(
                vec![
                    Inline::Str("Term".into()),
                    Inline::Space,
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str("a".into())],
                        Target::new("b", ""),
                    ),
                    Inline::Space,
                    Inline::Str("x".into()),
                ],
                vec![vec![Block::Plain(vec![Inline::Str("def".into())])]],
            )]),
        ],
        ..Pandoc::default()
    };
    assert_eq!(
        render(
            "man",
            &links,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".SH See http://x.org now t alt\n.TP\nTerm a x\ndef"
    );
}

#[test]
fn man_ordered_list_continuation_uses_marker_indent_and_linebreak_uses_br() {
    let doc = Pandoc {
        blocks: vec![Block::ordered_list(
            ListAttributes::default(),
            vec![
                vec![
                    Block::Para(vec![Inline::Str("a".into())]),
                    Block::Para(vec![Inline::Str("b".into())]),
                ],
                vec![Block::Para(vec![
                    Inline::Str("c".into()),
                    Inline::LineBreak,
                    Inline::Str("d".into()),
                ])],
            ],
        )],
        ..Pandoc::default()
    };
    assert_eq!(
        render("man", &doc, &WriterOptions::default(), &mut Context::pure()).unwrap(),
        ".IP \"1.\" 3\na\n.RS 3\n.PP\nb\n.RE\n.IP \"2.\" 3\nc\n.br\nd"
    );
}

#[test]
fn man_and_ms_tables_support_bold_headers_spans_multiple_header_rows_and_t_close_escape() {
    let span_table = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignLeft,
                    width: ColWidth::ColWidth(4.0 / 72.0),
                },
                ColSpec {
                    align: Alignment::AlignLeft,
                    width: ColWidth::ColWidth(4.0 / 72.0),
                },
            ]
            .into(),
            head: TableHead::default(),
            bodies: vec![TableBody {
                body: vec![
                    plain_row(vec![spanned_cell(
                        1,
                        2,
                        vec![Block::Plain(vec![Inline::Str("a".into())])],
                    )]),
                    plain_row(vec![
                        spanned_cell(2, 1, vec![Block::Plain(vec![Inline::Str("b".into())])]),
                        text_cell("c"),
                    ]),
                    plain_row(vec![text_cell("d")]),
                ],
                ..TableBody::default()
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    assert_eq!(
        render(
            "man",
            &span_table,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".PP\n.TS\ntab(@);\nlw(3.9n) s\nlw(3.9n) lw(3.9n)\n^ lw(3.9n).\nT{\na\nT}\nT{\nb\nT}@T{\nc\nT}\n@T{\nd\nT}\n.TE"
    );
    assert_eq!(
        render(
            "ms",
            &span_table,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".PP\n.na\n.nr LLold \\n[LL]\n.TS\ndelim(@@) tab(\t);\nlw(3.9n) s\nlw(3.9n) lw(3.9n)\n^ lw(3.9n).\nT{\n.nr LL 7.8n\na\nT}\nT{\n.nr LL 3.9n\nb\nT}\tT{\n.nr LL 3.9n\nc\nT}\n\tT{\n.nr LL 3.9n\nd\nT}\n.TE\n.nr LL \\n[LLold]\n.ad"
    );

    let two_heads = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignLeft,
                    width: ColWidth::ColWidthDefault,
                },
                ColSpec {
                    align: Alignment::AlignLeft,
                    width: ColWidth::ColWidthDefault,
                },
            ]
            .into(),
            head: TableHead {
                rows: vec![
                    plain_row(vec![text_cell("a"), text_cell("b")]),
                    plain_row(vec![text_cell("c"), text_cell("d")]),
                ],
                ..TableHead::default()
            },
            bodies: vec![TableBody {
                body: vec![plain_row(vec![
                    spanned_cell(1, 1, vec![Block::Plain(vec![Inline::Str("T} x".into())])]),
                    text_cell("y"),
                ])],
                ..TableBody::default()
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    assert_eq!(
        render(
            "man",
            &two_heads,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".PP\n.TS\ntab(@);\nlb lb\nlb lb\nl l.\nT{\na\nT}@T{\nb\nT}\nT{\nc\nT}@T{\nd\nT}\n_\nT{\n\\&T} x\nT}@T{\ny\nT}\n.TE"
    );
    assert_eq!(
        render(
            "ms",
            &two_heads,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".PP\n.na\n.TS\ndelim(@@) tab(\t);\nlb lb\nlb lb\nl l.\nT{\na\nT}\tT{\nb\nT}\nT{\nc\nT}\tT{\nd\nT}\n_\nT{\n\\&T} x\nT}\tT{\ny\nT}\n.TE\n.ad"
    );

    let man_cells = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![ColSpec::default(), ColSpec::default()].into(),
            head: TableHead::default(),
            bodies: vec![TableBody {
                body: vec![plain_row(vec![
                    spanned_cell(
                        1,
                        1,
                        vec![Block::BulletList(vec![
                            vec![Block::Plain(vec![Inline::Str("x".into())])],
                            vec![Block::Plain(vec![Inline::Str("y".into())])],
                        ])],
                    ),
                    spanned_cell(
                        1,
                        1,
                        vec![
                            Block::Para(vec![Inline::Str("p1".into())]),
                            Block::Para(vec![Inline::Str("p2".into())]),
                        ],
                    ),
                ])],
                ..TableBody::default()
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    assert_eq!(
        render(
            "man",
            &man_cells,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".PP\n.TS\ntab(@);\nl l.\nT{\n.PD 0\n.IP \\(bu 2\nx\n.IP \\(bu 2\ny\n.PD\nT}@T{\np1\n.sp\np2\nT}\n.TE"
    );
}

#[test]
fn ms_notes_preserve_order_box_term_footnotes_and_emit_pdf_toc() {
    let notes_doc = Pandoc {
        blocks: vec![
            Block::Para(vec![
                Inline::Str("a".into()),
                Inline::Note(vec![Block::Para(vec![Inline::Str("one".into())])]),
                Inline::Note(vec![Block::Para(vec![Inline::Str("two".into())])]),
                Inline::Space,
                Inline::Str("b".into()),
            ]),
            Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![
                    Inline::Str("H".into()),
                    Inline::Note(vec![Block::Para(vec![Inline::Str("three".into())])]),
                ],
            ),
            Block::DefinitionList(vec![(
                vec![
                    Inline::Str("Term".into()),
                    Inline::Note(vec![Block::Para(vec![Inline::Str("four".into())])]),
                ],
                vec![vec![Block::Plain(vec![Inline::Str("d".into())])]],
            )]),
        ],
        ..Pandoc::default()
    };
    assert_eq!(
        render(
            "ms",
            &notes_doc,
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap(),
        ".LP\na\\**\\**\n.FS\none\n.FE\n.FS\ntwo\n.FE\nb\n.SH 1\nH\\**\n.FS\nthree\n.FE\n.box pandoc*fn1\n.ev pandoc*fn1\n\\**\n.br\n.ev\n.box\n.chop pandoc*fn1\n.IP \"\\f[B]Term\\*[pandoc*fn1]\\f[R]\" 3\nd\n.FS\nfour\n.FE\n.RS 3\n.RE"
    );

    let toc_doc = Pandoc {
        blocks: vec![Block::header(
            1,
            Attr::new("a-t-b", vec![], vec![]),
            vec![
                Inline::Str("a".into()),
                Inline::Space,
                Inline::link(
                    Attr::default(),
                    vec![Inline::Str("t".into())],
                    Target::new("http://x.org", ""),
                ),
                Inline::Space,
                Inline::Str("b".into()),
                Inline::Note(vec![Block::Para(vec![Inline::Str("n".into())])]),
            ],
        )],
        ..Pandoc::default()
    };
    let mut opts = WriterOptions::default();
    opts.table_of_contents = true;
    opts.variables.insert("pdf-engine", Val::text("groff"));
    assert_eq!(
        render("ms", &toc_doc, &opts, &mut Context::pure()).unwrap(),
        ".SH 1\na \\c\n.pdfhref W -D \"http://x.org\" -A \"\\c\" \\\n -- \"t\"\n\\& b\\**\n.FS\nn\n.FE\n.pdfhref O 1 \"a t b\"\n.pdfhref M \"a-t-b\"\n.XS\n.pdfhref L -D \"a-t-b\" \\\n -- \"\ta t b\"\n.XE"
    );
}
