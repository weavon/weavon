use super::*;

#[test]
fn round4_tables_inlines_raw_refs_and_escapes_match_pandoc_314() {
    use weavon_ast::{Alignment, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Meta};
    use weavon_core::ReferenceLocation;

    // 1. freeze_space_before inside delimited inlines, headings, and multi-word code tokens.
    assert_eq!(
        write(
            "markdown",
            vec![Block::BulletList(vec![vec![Block::Para(vec![
                Inline::Strikeout(vec![Inline::Space, text("2)"), Inline::Space]),
            ])]])]
        ),
        "- ~~ 2)~~"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![Inline::Emph(vec![
                Inline::SoftBreak,
                text("1."),
                Inline::Space,
            ])])]
        ),
        "* 1.*"
    );
    assert_eq!(
        write(
            "plain",
            vec![Block::Plain(vec![
                Inline::SoftBreak,
                Inline::code(Attr::default(), "> ~".into()),
                Inline::Space,
            ])]
        ),
        " > ~"
    );
    assert_eq!(
        write(
            "plain",
            vec![Block::header(
                4,
                Attr::default(),
                vec![Inline::Subscript(vec![
                    Inline::Space,
                    text(">"),
                    Inline::Space,
                ])],
            )]
        ),
        "_( >)"
    );
    assert_eq!(
        write(
            "markua",
            vec![Block::Para(vec![Inline::Underline(vec![
                Inline::SoftBreak,
                text("*"),
                Inline::SoftBreak,
            ])])]
        ),
        "* **"
    );

    // 2. Table row_head_columns clamps col_span; spanned grid uses only 1-col relative widths.
    let rh_table = Block::Table(Box::new(Table {
        col_specs: vec![ColSpec::default(), ColSpec::default()].into(),
        bodies: vec![TableBody {
            row_head_columns: 1,
            body: vec![Row {
                cells: vec![Cell {
                    col_span: 2,
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        write("markdown", vec![rh_table]),
        "+---+---+\n|   |   |\n+---+---+"
    );
    let rel_span = Block::Table(Box::new(Table {
        col_specs: vec![
            ColSpec::default(),
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(0.5),
            },
            ColSpec::default(),
        ]
        .into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![
                    Cell {
                        col_span: 2,
                        ..Cell::default()
                    },
                    Cell::default(),
                ],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        write("markdown", vec![rel_span]),
        format!(
            "+{}+---+\n|{}|   |\n+{}+---+",
            "-".repeat(39),
            " ".repeat(39),
            "-".repeat(39)
        )
    );

    // 3. Recursive is_simple_cell + heading note breaks_as_spaces in HTML & pipe tables.
    let underline_lb_table = Block::Table(Box::new(Table {
        col_specs: vec![ColSpec::default()].into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![Cell {
                    content: vec![Block::Para(vec![Inline::Underline(vec![
                        Inline::LineBreak,
                    ])])],
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        write("gfm", vec![underline_lb_table]),
        "<table>\n<tbody>\n<tr>\n<td><p><u><br />\n</u></p></td>\n</tr>\n</tbody>\n</table>"
    );
    assert_eq!(
        write(
            "commonmark",
            vec![Block::header(
                3,
                Attr::default(),
                vec![Inline::Note(vec![Block::figure(
                    Attr::default(),
                    Caption::default(),
                    vec![Block::Para(vec![Inline::LineBreak])],
                )])],
            )]
        ),
        "### [1]\n\n[1]\n<figure>\n<p> </p>\n</figure>"
    );

    // 4. Pipe table unpadded consecutive spaces, separate separator threshold, and 0-column tables.
    let mut col2 = WriterOptions::default();
    col2.columns = 2;
    let sp2_table = Block::Table(Box::new(Table {
        col_specs: vec![ColSpec::default()].into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![Cell {
                    content: vec![Block::Plain(vec![
                        text("a"),
                        Inline::Space,
                        Inline::Space,
                        text("b"),
                    ])],
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        render("gfm", document(vec![sp2_table]), col2),
        "|  |\n|----|\n| a  b |"
    );
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    let rel_pipe = Block::Table(Box::new(Table {
        col_specs: vec![ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidth(0.5),
        }]
        .into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![Cell {
                    content: vec![Block::Plain(vec![text(&"x".repeat(19))])],
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        render("markdown_phpextra", document(vec![rel_pipe]), col20),
        format!(
            "|{}|\n|-----------|\n| {} |",
            " ".repeat(21),
            "x".repeat(19)
        )
    );
    let zero_col = Block::Table(Box::new(Table {
        caption: Caption {
            short: None,
            long: vec![Block::Plain(vec![text("cap")])],
        },
        ..Table::default()
    }));
    assert_eq!(write("markdown", vec![zero_col.clone()]), "  : cap");
    assert_eq!(write("gfm", vec![zero_col]), "||\n||\n\ncap");

    // 5. Task list breaks & Div spacing, LineBlock line 0 escape, caption trailing space, bang+Span.
    assert_eq!(
        write(
            "markdown",
            vec![Block::BulletList(vec![vec![Block::Plain(vec![
                text("\u{2610}"),
                Inline::Space,
                Inline::LineBreak,
                text("+"),
            ])]])]
        ),
        "- [ ] \\\n  \\+"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![text("\u{2610}")]),
                Block::div(Attr::default(), vec![]),
            ]])]
        ),
        "- [ ]\n\n  ::: {}\n  :::"
    );
    assert_eq!(
        write("gfm", vec![Block::LineBlock(vec![vec![text("+")], vec![]])]),
        "\\+\\"
    );
    assert_eq!(
        write(
            "gfm",
            vec![Block::Table(Box::new(Table {
                col_specs: vec![ColSpec::default()].into(),
                caption: Caption {
                    short: None,
                    long: vec![Block::Para(vec![Inline::LineBreak]), Block::Para(vec![]),],
                },
                ..Table::default()
            }))]
        ),
        "|     |\n|-----|\n\n\\\n\\"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![
                text("!!"),
                Inline::span(Attr::default(), vec![]),
            ])]
        ),
        "!\\!"
    );
    assert_eq!(
        write(
            "plain",
            vec![Block::Para(vec![
                text("!"),
                Inline::link(Attr::default(), vec![text("a")], Target::new("u", "")),
            ])]
        ),
        "\\!a"
    );

    // 6. Emoji span with non-Str child, empty indented CodeBlock, Figure dedup & list spacing.
    assert_eq!(
        write(
            "markdown",
            vec![Block::Plain(vec![Inline::span(
                Attr::new("", vec!["emoji".into()], vec![]),
                vec![Inline::Space],
            )])]
        ),
        "[ ]{.emoji}"
    );
    assert_eq!(
        write(
            "commonmark",
            vec![Block::BulletList(vec![vec![
                Block::code_block(Attr::default(), "".into()),
                Block::Plain(vec![text("x")]),
            ]])]
        ),
        "- \n\n  x"
    );
    assert_eq!(
        write(
            "commonmark_x-raw_html",
            vec![Block::figure(
                Attr::new("", vec!["figure".into()], vec![]),
                Caption::default(),
                vec![],
            )]
        ),
        "::: {.figure}\n:::"
    );
    assert_eq!(
        write(
            "plain",
            vec![Block::BulletList(vec![vec![
                Block::figure(
                    Attr::default(),
                    Caption::default(),
                    vec![Block::Plain(vec![])],
                ),
                Block::Plain(vec![text("x")]),
            ]])]
        ),
        "- \n  x"
    );

    // 7. SmallCaps/Gutenberg math, RawBlock empty & markdown trimming, OrderedList start=0.
    assert_eq!(
        write(
            "plain",
            vec![Block::Plain(vec![Inline::SmallCaps(vec![Inline::Math(
                MathType::InlineMath,
                "\\frac{1}{2}".into(),
            )])])]
        ),
        "$\\frac{1}{2}$"
    );
    assert_eq!(
        write(
            "plain+gutenberg",
            vec![Block::header(
                1,
                Attr::default(),
                vec![Inline::Math(MathType::DisplayMath, "a\nb".into())],
            )]
        ),
        "\n\n_a__b_"
    );
    assert_eq!(
        write(
            "markdown_strict",
            vec![Block::raw_block(Format::new("markdown"), "<i>\n\n".into())]
        ),
        "<i>"
    );
    assert_eq!(
        write(
            "markdown",
            vec![
                Block::raw_block(Format::new("html"), "</p>".into()),
                Block::code_block(Attr::default(), "\ncode".into()),
            ]
        ),
        "</p>\n\n\n    code"
    );
    assert_eq!(
        write(
            "markdown",
            vec![
                para("p"),
                Block::raw_block(Format::new("markdown"), "\n".into()),
                para("a"),
            ]
        ),
        "p\n\n\na"
    );
    assert_eq!(
        write(
            "markdown_strict",
            vec![Block::BlockQuote(vec![
                Block::raw_block(Format::new("html"), "".into()),
                para("x"),
            ])]
        ),
        "> \n> x"
    );
    assert_eq!(
        write(
            "plain",
            vec![
                Block::raw_block(Format::new("plain"), "".into()),
                Block::code_block(Attr::default(), "x = 1".into()),
            ]
        ),
        "\n    x = 1"
    );
    assert_eq!(
        write(
            "markdown_strict+fancy_lists",
            vec![Block::ordered_list(
                ListAttributes {
                    start: 0,
                    style: ListNumberStyle::UpperAlpha,
                    delim: ListNumberDelim::TwoParens,
                },
                vec![vec![]],
            )]
        ),
        "(A) "
    );

    // 8. Reference links: whitespace label, EndOfSection inside Note, plain+link_attributes.
    let mut ref_sec = WriterOptions::default();
    ref_sec.reference_links = true;
    ref_sec.reference_location = ReferenceLocation::EndOfSection;
    assert_eq!(
        render(
            "markdown_mmd+definition_lists",
            document(vec![Block::Para(vec![
                Inline::link(Attr::default(), vec![], Target::new("page", "")),
                Inline::Note(vec![Block::header(6, Attr::default(), vec![])]),
            ])]),
            ref_sec,
        ),
        "[][1][^1]\n\n[^1]:\n\n      [1]: page\n\n    ###### "
    );
    let mut ref_opts = WriterOptions::default();
    ref_opts.reference_links = true;
    assert_eq!(
        render(
            "commonmark+wikilinks_title_after_pipe-raw_html",
            document(vec![Block::Para(vec![Inline::image(
                Attr::new("", vec!["wikilink".into()], vec![]),
                vec![Inline::SoftBreak],
                Target::new("http://e.x/i.png", "ti"),
            )])]),
            ref_opts.clone(),
        ),
        "![[http://e.x/i.png| ]]\n\n  [1]: http://e.x/i.png \"ti\""
    );
    assert_eq!(
        render(
            "plain+link_attributes",
            document(vec![Block::Para(vec![Inline::link(
                Attr::new("id", vec!["c".into()], vec![]),
                vec![text("a")],
                Target::new("u", ""),
            )])]),
            ref_opts,
        ),
        "a\n\n  [a]: u {#id .c}"
    );

    // 9. Plain standalone author list validation, TOC + FourSpaceRule, escaping @{ / @. / (@a--b).
    let mut meta_bad_auth = Meta::default();
    meta_bad_auth.0.insert(
        "author".into(),
        MetaValue::MetaList(vec![
            MetaValue::MetaInlines(vec![]),
            MetaValue::MetaString("[x]".into()),
            MetaValue::MetaList(vec![]),
        ]),
    );
    let plain_tpl = {
        let src = weavon_data::default_template("plain").unwrap_or_else(|| unreachable!());
        let mut load = |_: &str| Err("no partials");
        weavon_templates::Template::compile("plain", src, 64, &mut load)
            .unwrap_or_else(|_| unreachable!())
    };
    let mut stand_plain = WriterOptions::default();
    stand_plain.template = Some(plain_tpl);
    assert_eq!(
        render(
            "plain",
            Pandoc {
                meta: meta_bad_auth.clone(),
                blocks: vec![],
            },
            stand_plain,
        ),
        "\n\n"
    );
    let md_tpl = {
        let src = weavon_data::default_template("markdown").unwrap_or_else(|| unreachable!());
        let mut load = |_: &str| Err("no partials");
        weavon_templates::Template::compile("markdown", src, 64, &mut load)
            .unwrap_or_else(|_| unreachable!())
    };
    let mut stand_md = WriterOptions::default();
    stand_md.template = Some(md_tpl);
    assert_eq!(
        render(
            "markdown-yaml_metadata_block",
            Pandoc {
                meta: meta_bad_auth,
                blocks: vec![],
            },
            stand_md,
        ),
        "% \n% \n% \n\n"
    );
    assert_eq!(write("markdown", vec![para("@{foo}")]), "\\@{foo}");
    assert_eq!(
        write(
            "markdown",
            vec![
                Block::Para(vec![text("@."), Inline::Space, text("x")]),
                Block::Para(vec![text("(@_a)"), Inline::Space, text("x")]),
                Block::Para(vec![text("(@a--b)"), Inline::Space, text("x")]),
            ]
        ),
        "@\\. x\n\n\\(@_a\\) x\n\n(@a\\--b) x"
    );
    assert_eq!(
        write(
            "plain+four_space_rule",
            vec![Block::DefinitionList(vec![(
                vec![text("term")],
                vec![vec![Block::Plain(vec![text("def")])]],
            )])]
        ),
        "term\n    def"
    );
    let mut col15 = WriterOptions::default();
    col15.columns = 15;
    assert_eq!(
        render(
            "plain",
            document(vec![Block::Para(vec![
                text("aaaaaaaaaa"),
                Inline::Space,
                text("word"),
                Inline::Space,
                Inline::code(Attr::default(), "1".into()),
                text("."),
                Inline::Space,
                text("x"),
            ])]),
            col15,
        ),
        "aaaaaaaaaa word\n1. x"
    );

    // 10. Round 5 fixes: plain code marker, Figure wikilink, commonmark wikilink ref label,
    // Markua unwrapped ref label, list separator + newline CodeBlock, TOC base level,
    // plain+markdown_attribute HTML raw block, plain+fenced_divs figure, grid explicit <= 3 cols.
    assert_eq!(
        write(
            "plain",
            vec![Block::Para(vec![
                Inline::SoftBreak,
                Inline::code(Attr::default(), "1. ]".into()),
                Inline::Space,
            ])]
        ),
        "1. ]"
    );
    assert_eq!(
        write(
            "markdown+wikilinks_title_before_pipe",
            vec![Block::figure(
                Attr::default(),
                Caption::default(),
                vec![Block::Plain(vec![Inline::image(
                    Attr::new("", vec!["wikilink".into()], vec![]),
                    vec![],
                    Target::new("f.png", "ti"),
                )])],
            )]
        ),
        "![[|f.png]]"
    );
    let mut ref_opts2 = WriterOptions::default();
    ref_opts2.reference_links = true;
    assert_eq!(
        render(
            "commonmark+wikilinks_title_after_pipe-raw_html",
            document(vec![Block::Para(vec![Inline::image(
                Attr::new("", vec!["wikilink".into()], vec![]),
                vec![Inline::LineBreak],
                Target::new("http://e.x/i.png", "ti"),
            )])]),
            ref_opts2.clone(),
        ),
        "![[http://e.x/i.png| ]]\n\n  [\\\n  ]: http://e.x/i.png \"ti\""
    );
    let long_alt = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore";
    assert_eq!(
        render(
            "markua",
            document(vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                vec![Inline::Space, text(long_alt)],
                Target::new("f.png", ""),
            )])]),
            ref_opts2,
        ),
        format!("{{alt: \"\n{long_alt}\"}}\n![](f.png)\n\n  [{long_alt}]:\n    f.png")
    );
    assert_eq!(
        write(
            "markdown",
            vec![
                Block::ordered_list(ListAttributes::default(), vec![]),
                Block::code_block(Attr::default(), "\n".into()),
            ]
        ),
        "<!-- -->\n\n"
    );
    assert_eq!(
        write(
            "plain+markdown_attribute",
            vec![Block::raw_block(Format::new("html"), "<!-- c -->".into())]
        ),
        "<!-- c -->"
    );
    assert_eq!(
        write(
            "plain+fenced_divs",
            vec![Block::figure(Attr::default(), Caption::default(), vec![])]
        ),
        "::: figure\n:::"
    );
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    assert_eq!(
        render(
            "markdown-multiline_tables",
            document(vec![Block::Table(Box::new(Table {
                col_specs: vec![ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidth(0.15),
                }]
                .into(),
                bodies: vec![TableBody {
                    attr: Attr::default(),
                    row_head_columns: 0,
                    head: vec![],
                    body: vec![Row {
                        attr: Attr::default(),
                        cells: vec![Cell {
                            attr: Attr::default(),
                            align: Alignment::AlignCenter,
                            row_span: 1,
                            col_span: 1,
                            content: vec![Block::Plain(vec![Inline::Space, Inline::SoftBreak])],
                        }],
                    }],
                }],
                ..Table::default()
            }))]),
            col20,
        ),
        "+----+\n|    |\n+----+"
    );
    let mut toc_opts = WriterOptions::default();
    toc_opts.table_of_contents = true;
    toc_opts.number_sections = true;
    let md_tpl2 = {
        let src = weavon_data::default_template("markdown").unwrap_or_else(|| unreachable!());
        let mut load = |_: &str| Err("no partials");
        weavon_templates::Template::compile("markdown", src, 64, &mut load)
            .unwrap_or_else(|_| unreachable!())
    };
    toc_opts.template = Some(md_tpl2);
    assert_eq!(
        render(
            "markdown",
            document(vec![Block::header(2, Attr::default(), vec![])]),
            toc_opts,
        ),
        "- [1]{.toc-section-number}\n\n## \n"
    );
    assert_eq!(
        write(
            "gfm",
            vec![Block::Para(vec![text("123456789."), text("x")])]
        ),
        "123456789.x"
    );
    assert_eq!(
        write(
            "gfm",
            vec![Block::DefinitionList(vec![(
                vec![Inline::Emph(vec![
                    Inline::SoftBreak,
                    text("A."),
                    Inline::SoftBreak,
                ])],
                vec![vec![]],
            )])]
        ),
        "* A.*  "
    );
    let mut setext_preserve = WriterOptions::default();
    setext_preserve.wrap_text = weavon_core::WrapOption::WrapPreserve;
    setext_preserve.setext_headers = true;
    assert_eq!(
        render(
            "gfm",
            document(vec![Block::header(
                1,
                Attr::default(),
                vec![Inline::SoftBreak],
            )]),
            setext_preserve,
        ),
        ""
    );

    // 11. Seed 101 rare cases: HTML link in heading, meta notes under EndOfBlock,
    // Figure fallback in list, MMD title block key order & blank lines, pipe cell WrapPreserve.
    assert_eq!(
        write(
            "markdown_strict",
            vec![Block::header(
                1,
                Attr::default(),
                vec![Inline::link(
                    Attr::new("", vec!["email".into()], vec![]),
                    vec![Inline::LineBreak],
                    Target::new("#frag", ""),
                )],
            )]
        ),
        "# <a href=\"#frag\" class=\"email\"> </a>"
    );
    let mut meta_note = Meta::default();
    meta_note.0.insert(
        "flag".into(),
        MetaValue::MetaInlines(vec![Inline::Note(vec![])]),
    );
    meta_note
        .0
        .insert("title".into(), MetaValue::MetaBlocks(vec![]));
    let mut refloc_block = WriterOptions::default();
    refloc_block.reference_location = ReferenceLocation::EndOfBlock;
    assert_eq!(
        render(
            "markdown_strict",
            Pandoc {
                meta: meta_note,
                blocks: vec![],
            },
            refloc_block,
        ),
        "[1]"
    );
    assert_eq!(
        write(
            "markdown_mmd-raw_html",
            vec![Block::BulletList(vec![vec![
                Block::figure(
                    Attr::default(),
                    Caption::default(),
                    vec![Block::Plain(vec![])],
                ),
                para("x"),
            ]])]
        ),
        "- \n  x"
    );
    let mut meta_mmd_ord = Meta::default();
    meta_mmd_ord
        .0
        .insert("DOI".into(), MetaValue::MetaString("D".into()));
    meta_mmd_ord
        .0
        .insert("author".into(), MetaValue::MetaString("A".into()));
    meta_mmd_ord
        .0
        .insert("date".into(), MetaValue::MetaString("T".into()));
    let md_tpl3 = {
        let src = weavon_data::default_template("markdown").unwrap_or_else(|| unreachable!());
        let mut load = |_: &str| Err("no partials");
        weavon_templates::Template::compile("markdown", src, 64, &mut load)
            .unwrap_or_else(|_| unreachable!())
    };
    let mut stand_mmd = WriterOptions::default();
    stand_mmd.template = Some(md_tpl3);
    assert_eq!(
        render(
            "markdown_mmd",
            Pandoc {
                meta: meta_mmd_ord,
                blocks: vec![],
            },
            stand_mmd.clone(),
        ),
        "DOI: D\nauthor: A\ndate: T\n\n"
    );
    let mut meta_mmd_div = Meta::default();
    meta_mmd_div.0.insert(
        "nested".into(),
        MetaValue::MetaBlocks(vec![Block::div(
            Attr::default(),
            vec![Block::Plain(vec![])],
        )]),
    );
    assert_eq!(
        render(
            "markdown_mmd",
            Pandoc {
                meta: meta_mmd_div,
                blocks: vec![],
            },
            stand_mmd,
        ),
        "nested: <div markdown=\"1\">\n  .\n  .\n  .\n  </div>\n\n"
    );
    let mut wrap_pres = WriterOptions::default();
    wrap_pres.wrap_text = weavon_core::WrapOption::WrapPreserve;
    assert_eq!(
        render(
            "markdown_phpextra",
            document(vec![Block::Table(Box::new(Table {
                col_specs: vec![ColSpec {
                    align: Alignment::AlignRight,
                    width: ColWidth::ColWidthDefault,
                }]
                .into(),
                head: weavon_ast::TableHead {
                    attr: Attr::default(),
                    rows: vec![Row {
                        attr: Attr::default(),
                        cells: vec![Cell {
                            attr: Attr::default(),
                            align: Alignment::AlignCenter,
                            row_span: 1,
                            col_span: 1,
                            content: vec![Block::Plain(vec![Inline::SoftBreak, text("x")])],
                        }],
                    }],
                },
                ..Table::default()
            }))]),
            wrap_pres,
        ),
        "|   x |\n|----:|"
    );

    // 12. Pipe table alignment padding with leading space/SoftBreak under wrap=preserve.
    let mut wrap_pres2 = WriterOptions::default();
    wrap_pres2.wrap_text = weavon_core::WrapOption::WrapPreserve;
    assert_eq!(
        write(
            "gfm",
            vec![Block::Table(Box::new(Table {
                col_specs: vec![ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                }]
                .into(),
                bodies: vec![TableBody {
                    body: vec![Row {
                        attr: Attr::default(),
                        cells: vec![Cell {
                            attr: Attr::default(),
                            align: Alignment::AlignDefault,
                            row_span: 1,
                            col_span: 1,
                            content: vec![Block::Plain(vec![Inline::Space, text("<")])],
                        }],
                    }],
                    ..TableBody::default()
                }],
                ..Table::default()
            }))],
        ),
        "|     |\n|-----|\n|  \\< |"
    );
    assert_eq!(
        render(
            "gfm",
            document(vec![Block::Table(Box::new(Table {
                col_specs: vec![ColSpec {
                    align: Alignment::AlignLeft,
                    width: ColWidth::ColWidthDefault,
                }]
                .into(),
                head: weavon_ast::TableHead {
                    attr: Attr::default(),
                    rows: vec![Row {
                        attr: Attr::default(),
                        cells: vec![Cell {
                            attr: Attr::default(),
                            align: Alignment::AlignDefault,
                            row_span: 1,
                            col_span: 1,
                            content: vec![Block::Plain(vec![Inline::SoftBreak, text("x")])],
                        }],
                    }],
                },
                ..Table::default()
            }))]),
            wrap_pres2,
        ),
        "|     \n x    |\n|:----|"
    );

    // 13. Literate Haskell ATX heading warning preserves literal spaces in Str.
    {
        let writer = crate::writer("markdown").unwrap();
        let mut opts = WriterOptions::default();
        opts.extensions = FormatSpec::parse("markdown+literate_haskell")
            .extensions()
            .unwrap();
        let mut ctx = Context::pure();
        let Output::Text(lhs_out) = writer
            .write(
                &document(vec![Block::header(1, Attr::default(), vec![text(" ")])]),
                &opts,
                &mut ctx,
            )
            .unwrap()
        else {
            unreachable!()
        };
        assert_eq!(lhs_out, " \n");
        assert!(matches!(
            ctx.log(),
            [weavon_core::LogMessage::AtxHeadingInLhs(1, title)] if title == " "
        ));
    }

    // 14. Spanned grid table: columns covered by an explicit-width span do not expand as defaults.
    assert_eq!(
        write(
            "markdown",
            vec![Block::Table(Box::new(Table {
                col_specs: vec![
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidth(0.15),
                    },
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    },
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    },
                ]
                .into(),
                bodies: vec![TableBody {
                    body: vec![
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                Cell {
                                    attr: Attr::default(),
                                    align: Alignment::AlignRight,
                                    row_span: 1,
                                    col_span: 2,
                                    content: vec![],
                                },
                                Cell {
                                    attr: Attr::default(),
                                    align: Alignment::AlignDefault,
                                    row_span: 1,
                                    col_span: 1,
                                    content: vec![],
                                },
                            ],
                        },
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                Cell {
                                    attr: Attr::default(),
                                    align: Alignment::AlignLeft,
                                    row_span: 1,
                                    col_span: 1,
                                    content: vec![],
                                },
                                Cell {
                                    attr: Attr::default(),
                                    align: Alignment::AlignLeft,
                                    row_span: 1,
                                    col_span: 1,
                                    content: vec![Block::Para(vec![text("&copy;"), Inline::Space])],
                                },
                                Cell {
                                    attr: Attr::default(),
                                    align: Alignment::AlignDefault,
                                    row_span: 1,
                                    col_span: 1,
                                    content: vec![],
                                },
                            ],
                        },
                    ],
                    ..TableBody::default()
                }],
                ..Table::default()
            }))],
        ),
        "+---------+---------+---+\n|                   |   |\n+---------+---------+---+\n|         | \\&copy; |   |\n+---------+---------+---+"
    );

    // 15. Grid table cell keeps trailing blank lines from RawBlock.
    assert_eq!(
        write(
            "markdown",
            vec![Block::Table(Box::new(Table {
                col_specs: vec![
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    },
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    },
                ]
                .into(),
                head: weavon_ast::TableHead {
                    attr: Attr::default(),
                    rows: vec![Row {
                        attr: Attr::default(),
                        cells: vec![
                            Cell {
                                attr: Attr::default(),
                                align: Alignment::AlignDefault,
                                row_span: 1,
                                col_span: 1,
                                content: vec![Block::raw_block(
                                    Format::new("latex"),
                                    "raw\n\n".into(),
                                )],
                            },
                            Cell {
                                attr: Attr::default(),
                                align: Alignment::AlignDefault,
                                row_span: 1,
                                col_span: 1,
                                content: vec![],
                            },
                        ],
                    }],
                },
                ..Table::default()
            }))],
        ),
        "+-----+---+\n| raw |   |\n|     |   |\n+=====+===+"
    );

    // 16. Figure image with existing alt attribute avoids duplicate alt; empty alt="" is replaced.
    assert_eq!(
        write(
            "markdown",
            vec![Block::figure(
                Attr::default(),
                Caption::default(),
                vec![Block::Plain(vec![Inline::image(
                    Attr::new("", vec![], vec![("alt".into(), "altx".into())]),
                    vec![text("x")],
                    Target::new("f.png", "fig:t"),
                )])],
            )],
        ),
        "![](f.png \"t\"){alt=\"altx\"}"
    );
    assert_eq!(
        write(
            "markdown-link_attributes",
            vec![Block::figure(
                Attr::default(),
                Caption::default(),
                vec![Block::Plain(vec![Inline::image(
                    Attr::new("", vec![], vec![("alt".into(), "".into())]),
                    vec![text("x")],
                    Target::new("f.png", "fig:t"),
                )])],
            )],
        ),
        "<img src=\"f.png\" title=\"t\" alt=\"x\" />"
    );

    // 17. Non-implicit Figure fallback delegates to div (blank line when empty, Plain-before-caption spacing).
    assert_eq!(
        write(
            "gfm-raw_html",
            vec![Block::BulletList(vec![vec![
                Block::figure(Attr::default(), Caption::default(), vec![]),
                para("x"),
            ]])],
        ),
        "- \n\n  x"
    );
    assert_eq!(
        write(
            "plain+native_divs",
            vec![Block::DefinitionList(vec![(
                vec![],
                vec![vec![Block::figure(
                    Attr::default(),
                    Caption {
                        short: None,
                        long: vec![Block::Plain(vec![])],
                    },
                    vec![Block::Plain(vec![text("x")])],
                )]],
            )])],
        ),
        "  <div class=\"figure\">\n\n  x\n  <div class=\"caption\">\n\n  </div>\n\n  </div>"
    );

    // 18. TOC base section level scans headings inside lists and other containers.
    let mut toc_opts = WriterOptions::default();
    toc_opts.table_of_contents = true;
    toc_opts.number_sections = true;
    toc_opts.template = Some(
        weavon_templates::Template::compile(
            "toc",
            "$if(toc)$\n$toc$\n\n$endif$\n$body$",
            64,
            &mut |_| Err("no partials"),
        )
        .unwrap(),
    );
    assert_eq!(
        render(
            "markua",
            document(vec![
                Block::header(3, Attr::default(), vec![]),
                Block::ordered_list(
                    ListAttributes {
                        start: 10,
                        style: ListNumberStyle::DefaultStyle,
                        delim: ListNumberDelim::OneParen,
                    },
                    vec![vec![Block::header(1, Attr::default(), vec![])]],
                ),
            ]),
            toc_opts,
        ),
        "* `0.0.1`{class: toc-section-number}\n\n### \n\n10) \n    # \n"
    );

    // 19. Fenced div with empty class name omits trailing space; unwrapped sourceCode div still increments fence depth.
    assert_eq!(
        write(
            "markdown",
            vec![Block::div(Attr::new("", vec!["".into()], vec![]), vec![])]
        ),
        ":::\n:::"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::div(
                Attr::default(),
                vec![Block::div(
                    Attr::new("", vec!["sourceCode".into()], vec![]),
                    vec![Block::code_block(
                        Attr::new("", vec!["sourceCode".into()], vec![]),
                        "print(1)".into(),
                    )],
                )],
            )]
        ),
        ":::: {}\n``` sourceCode\nprint(1)\n```\n::::"
    );

    // 20. AuthorInText citation suffix breaks after semicolon before following citations.
    let mut narrow_cite = WriterOptions::default();
    narrow_cite.columns = 15;
    assert_eq!(
        render(
            "markdown",
            document(vec![Block::Para(vec![
                text("word"),
                Inline::Space,
                Inline::cite(
                    vec![
                        weavon_ast::Citation {
                            id: "alpha_key".into(),
                            prefix: vec![],
                            suffix: vec![text("p."), Inline::Space, text("1")],
                            mode: weavon_ast::CitationMode::AuthorInText,
                            note_num: 1,
                            hash: 0,
                        },
                        weavon_ast::Citation {
                            id: "beta_key".into(),
                            prefix: vec![],
                            suffix: vec![],
                            mode: weavon_ast::CitationMode::SuppressAuthor,
                            note_num: 1,
                            hash: 0,
                        },
                    ],
                    vec![],
                ),
            ])]),
            narrow_cite,
        ),
        "word @alpha_key\n[p. 1;\n-@beta_key]"
    );

    // 21. HTML <img> fallback inside a reference link keeps the HTML tag as the reference label.
    let mut ref_opts = WriterOptions::default();
    ref_opts.reference_links = true;
    assert_eq!(
        render(
            "commonmark",
            document(vec![Block::Plain(vec![Inline::link(
                Attr::default(),
                vec![Inline::image(
                    Attr::new("a:b", vec![], vec![]),
                    vec![],
                    Target::new("i.png", "a \"q\""),
                )],
                Target::new("a b.html", ""),
            )])]),
            ref_opts,
        ),
        "[<img src=\"i.png\" title=\"a &quot;q&quot;\" id=\"a:b\" />]\n\n  [<img src=\"i.png\" title=\"a &quot;q&quot;\" id=\"a:b\" />]: <a b.html>"
    );

    // 22. Underline falling back to emphasis cancels directly nested Emph, matching Pandoc.
    assert_eq!(
        write(
            "markua",
            vec![Block::Para(vec![Inline::Underline(vec![Inline::Emph(
                vec![text("a")]
            )])])]
        ),
        "a"
    );
    assert_eq!(
        write(
            "markua",
            vec![Block::LineBlock(vec![
                vec![],
                vec![Inline::Underline(vec![Inline::Emph(vec![])])],
            ])]
        ),
        ""
    );

    // 23. Pandoc title block keeps author lines unwrapped (preserving trailing spaces).
    let mut meta_author_sp = Meta::default();
    meta_author_sp
        .0
        .insert("author".into(), MetaValue::MetaInlines(vec![Inline::Space]));
    let mut stand_pandoc = WriterOptions::default();
    stand_pandoc.template = Some(markdown_template());
    assert_eq!(
        render(
            "markdown_phpextra+pandoc_title_block",
            Pandoc {
                meta: meta_author_sp,
                blocks: vec![],
            },
            stand_pandoc.clone(),
        ),
        "% \n%  \n% \n\n"
    );

    // 24. MultiMarkdown metadata keeps the trailing blankline of DefinitionList before HR.
    let mut meta_mmd_dl = Meta::default();
    meta_mmd_dl.0.insert(
        "DOI".into(),
        MetaValue::MetaBlocks(vec![
            Block::DefinitionList(vec![(vec![], vec![vec![Block::Plain(vec![])], vec![]])]),
            Block::HorizontalRule,
        ]),
    );
    assert_eq!(
        render(
            "markdown_mmd",
            Pandoc {
                meta: meta_mmd_dl,
                blocks: vec![],
            },
            stand_pandoc,
        ),
        "DOI: \n  .\n  : \n  : \n  .\n  .\n  .\n  ------------------------------------------------------------------------\n\n"
    );

    // 25. Line-start `%` is only escaped when both pandoc_title_block and all_symbols_escapable are on.
    assert_eq!(
        write("markdown-all_symbols_escapable", vec![para("%")]),
        "%"
    );
    assert_eq!(write("markdown", vec![para("%")]), "\\%");

    // 26. Figure div fallback moves class `figure` to the front and deduplicates it.
    assert_eq!(
        write(
            "markdown-raw_html",
            vec![Block::figure(
                Attr::new("", vec!["note".into(), "figure".into()], vec![]),
                Caption::default(),
                vec![],
            )]
        ),
        "::: {.figure .note}\n:::"
    );

    // 27. HTML <img> fallback uppercases alt text inside Gutenberg H1 and SmallCaps.
    assert_eq!(
        write(
            "plain+raw_html+gutenberg",
            vec![Block::header(
                1,
                Attr::default(),
                vec![Inline::image(
                    Attr::new("", vec![], vec![("start".into(), "3".into())]),
                    vec![text("x")],
                    Target::new("a b.jpg", "fig:cap"),
                )],
            )]
        ),
        "\n\n<img src=\"a b.jpg\" title=\"fig:cap\" start=\"3\" alt=\"X\" />"
    );

    // 28. Plain titleblock collapses leading Space on author while YAML literal block wraps leading SoftBreak before >=72-char word.
    let long80 = "a".repeat(80);
    let mut meta_plain_author = Meta::default();
    meta_plain_author.0.insert(
        "author".into(),
        MetaValue::MetaInlines(vec![Inline::Space, text(&long80)]),
    );
    let plain_tpl = plain_template();
    let mut stand_plain = WriterOptions::default();
    stand_plain.template = Some(plain_tpl.clone());
    assert_eq!(
        render(
            "plain",
            Pandoc {
                meta: meta_plain_author,
                blocks: vec![],
            },
            stand_plain,
        ),
        format!("{long80}\n\n\n")
    );
    let mut meta_yaml_sb = Meta::default();
    meta_yaml_sb.0.insert(
        "b".into(),
        MetaValue::MetaBlocks(vec![Block::Plain(vec![Inline::SoftBreak, text(&long80)])]),
    );
    let mut stand_yaml = WriterOptions::default();
    stand_yaml.template = Some(plain_tpl);
    assert_eq!(
        render(
            "markdown",
            Pandoc {
                meta: meta_yaml_sb,
                blocks: vec![],
            },
            stand_yaml,
        ),
        format!("---\nb: |\n\n  {long80}\n---\n\n")
    );

    // 29. Empty default column in a relative-width grid table gets width 0 when no room remains.
    assert_eq!(
        write(
            "markdown",
            vec![Block::Table(Box::new(Table {
                col_specs: vec![
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidth(0.3),
                    },
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    },
                ]
                .into(),
                bodies: vec![TableBody {
                    body: vec![Row {
                        attr: Attr::default(),
                        cells: vec![
                            Cell {
                                attr: Attr::default(),
                                align: Alignment::AlignCenter,
                                row_span: 1,
                                col_span: 1,
                                content: vec![Block::HorizontalRule],
                            },
                            Cell {
                                attr: Attr::default(),
                                align: Alignment::AlignLeft,
                                row_span: 1,
                                col_span: 1,
                                content: vec![],
                            },
                        ],
                    }],
                    ..TableBody::default()
                }],
                ..Table::default()
            }))],
        ),
        "+--------------------------------------------------------------------------+--+\n| ------------------------------------------------------------------------ |  |\n+--------------------------------------------------------------------------+--+"
    );

    // 30. Bare task list marker without a trailing Space emits no extra space (grid width 5, not 6).
    assert_eq!(
        write(
            "markdown",
            vec![Block::Table(Box::new(Table {
                col_specs: vec![
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    },
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    },
                ]
                .into(),
                head: weavon_ast::TableHead {
                    attr: Attr::default(),
                    rows: vec![Row {
                        attr: Attr::default(),
                        cells: vec![
                            Cell {
                                attr: Attr::default(),
                                align: Alignment::AlignLeft,
                                row_span: 1,
                                col_span: 1,
                                content: vec![Block::BulletList(vec![vec![para("\u{2713}")]])],
                            },
                            Cell {
                                attr: Attr::default(),
                                align: Alignment::AlignLeft,
                                row_span: 1,
                                col_span: 1,
                                content: vec![],
                            },
                        ],
                    }],
                },
                ..Table::default()
            }))],
        ),
        "+-------+---+\n| - [x] |   |\n+=======+===+"
    );

    // 31. Plain LineBlock emits a blankline for any line whose rendered inlines are empty (e.g. [Str("")]).
    assert_eq!(
        write(
            "plain",
            vec![Block::DefinitionList(vec![(
                vec![],
                vec![
                    vec![],
                    vec![Block::LineBlock(vec![vec![text("")], vec![text("x")]])],
                ],
            )])],
        ),
        "  \n\n  \n\n  x"
    );

    // 32. Figure implicit-figure attributes check `link_attributes` specifically, not `attributes`.
    assert_eq!(
        write(
            "commonmark_x+implicit_figures",
            vec![Block::figure(
                Attr::new("sec-2", vec![], vec![]),
                Caption::default(),
                vec![Block::Plain(vec![Inline::image(
                    Attr::default(),
                    vec![],
                    Target::new("f.png", ""),
                )])],
            )],
        ),
        "<figure id=\"sec-2\">\n<img src=\"f.png\" />\n</figure>"
    );

    // 33. Nested links inside links and images force numbered reference labels, and collapsed outer links disable shortcut refs inside.
    {
        let mut opts = WriterOptions::default();
        opts.reference_links = true;
        let nested_in_image = document(vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::link(
                Attr::default(),
                vec![text("x")],
                Target::new("http://e.x/x", ""),
            )],
            Target::new("http://e.x/i.png", ""),
        )])]);
        assert_eq!(
            render("markdown_phpextra", nested_in_image, opts.clone()),
            "![[x]][1]\n\n  [x]: http://e.x/x\n  [1]: http://e.x/i.png"
        );
        let collapsed_nested = document(vec![Block::Para(vec![
            Inline::link(
                Attr::default(),
                vec![Inline::link(
                    Attr::default(),
                    vec![text("x")],
                    Target::new("http://a", ""),
                )],
                Target::new("http://b", ""),
            ),
            text("["),
        ])]);
        assert_eq!(
            render("markdown_mmd", collapsed_nested, opts),
            "[[x][]][1]\\[\n\n  [x]: http://a\n  [1]: http://b"
        );
    }

    // 34. Reference collision normalizes outer whitespace, while numeric label reservation checks exact integer text.
    {
        let mut opts = WriterOptions::default();
        opts.reference_links = true;
        let doc_collide = document(vec![Block::Para(vec![
            Inline::link(
                Attr::default(),
                vec![text("x ")],
                Target::new("http://a", ""),
            ),
            Inline::Space,
            Inline::link(
                Attr::default(),
                vec![text("x")],
                Target::new("http://b", ""),
            ),
        ])]);
        assert_eq!(
            render("markdown", doc_collide, opts.clone()),
            "[x ][] [x][1]\n\n  [x ]: http://a\n  [1]: http://b"
        );
        let doc_num = document(vec![Block::Para(vec![
            Inline::link(
                Attr::default(),
                vec![text("1 ")],
                Target::new("http://a", ""),
            ),
            Inline::Space,
            Inline::link(Attr::default(), vec![], Target::new("http://b", "")),
        ])]);
        assert_eq!(
            render("markdown", doc_num, opts),
            "[1 ][] [][1]\n\n  [1 ]: http://a\n  [1]: http://b"
        );
    }

    // 35. Multi-paragraph caption trims one leading Space/SoftBreak after the inter-block LineBreak.
    assert_eq!(
        write(
            "gfm",
            vec![Block::BulletList(vec![vec![Block::Table(Box::new(
                Table {
                    caption: Caption {
                        short: None,
                        long: vec![
                            Block::Para(vec![]),
                            Block::Para(vec![Inline::SoftBreak, text("A."), Inline::SoftBreak]),
                        ],
                    },
                    col_specs: vec![ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    }]
                    .into(),
                    ..Table::default()
                }
            ))]])],
        ),
        "- |     |\n  |-----|\n\n  \\\n  A."
    );

    // 36. Grid tables evaluate head -> foot -> body and pad width-0 columns for non-empty cell Docs.
    {
        let mut opts = WriterOptions::default();
        opts.reference_links = true;
        let tbl = Block::Table(Box::new(Table {
            col_specs: vec![ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            }]
            .into(),
            head: weavon_ast::TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        content: vec![Block::Plain(vec![Inline::link(
                            Attr::default(),
                            vec![],
                            Target::new("http://head", ""),
                        )])],
                        ..Cell::default()
                    }],
                }],
            },
            bodies: vec![TableBody {
                body: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        content: vec![Block::Plain(vec![Inline::link(
                            Attr::default(),
                            vec![],
                            Target::new("http://body", ""),
                        )])],
                        ..Cell::default()
                    }],
                }],
                ..TableBody::default()
            }],
            foot: weavon_ast::TableFoot {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        content: vec![Block::Plain(vec![Inline::link(
                            Attr::default(),
                            vec![],
                            Target::new("http://foot", ""),
                        )])],
                        ..Cell::default()
                    }],
                }],
            },
            ..Table::default()
        }));
        assert_eq!(
            render("markdown", document(vec![tbl]), opts),
            "+-------+\n| [][1] |\n+=======+\n| [][3] |\n+=======+\n| [][2] |\n+=======+\n\n  [1]: http://head\n  [2]: http://foot\n  [3]: http://body"
        );
    }
    {
        let mut opts = WriterOptions::default();
        opts.columns = 20;
        let tbl = Block::Table(Box::new(Table {
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidth(0.9),
                },
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                },
            ]
            .into(),
            bodies: vec![TableBody {
                body: vec![
                    Row {
                        attr: Attr::default(),
                        cells: vec![
                            Cell {
                                content: vec![para("x")],
                                ..Cell::default()
                            },
                            Cell {
                                content: vec![Block::Para(vec![])],
                                ..Cell::default()
                            },
                        ],
                    },
                    Row {
                        attr: Attr::default(),
                        cells: vec![
                            Cell {
                                content: vec![para("y")],
                                ..Cell::default()
                            },
                            Cell {
                                content: vec![],
                                ..Cell::default()
                            },
                        ],
                    },
                ],
                ..TableBody::default()
            }],
            ..Table::default()
        }));
        assert_eq!(
            render("markdown", document(vec![tbl]), opts),
            "+-----------------+--+\n| x               |   |\n+-----------------+--+\n| y               |  |\n+-----------------+--+"
        );
    }

    // 37. Spanned pipe fallback checks simplicity on the flattened grid, not the raw grid.
    {
        let tbl = Block::Table(Box::new(Table {
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                },
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                },
            ]
            .into(),
            head: weavon_ast::TableHead {
                attr: Attr::default(),
                rows: vec![
                    Row {
                        attr: Attr::default(),
                        cells: vec![Cell::default(), Cell::default()],
                    },
                    Row {
                        attr: Attr::default(),
                        cells: vec![
                            Cell::default(),
                            Cell {
                                content: vec![Block::BlockQuote(vec![])],
                                ..Cell::default()
                            },
                        ],
                    },
                ],
            },
            bodies: vec![TableBody {
                body: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        col_span: 2,
                        ..Cell::default()
                    }],
                }],
                ..TableBody::default()
            }],
            ..Table::default()
        }));
        assert_eq!(write("markua", vec![tbl]), "[TABLE]");
    }

    // 38. EndOfSection flushes nested inner notes safely at EOF and suppresses inner flushes while flushing before a section header.
    {
        let mut opts = WriterOptions::default();
        opts.reference_location = ReferenceLocation::EndOfSection;
        opts.reference_links = true;
        let before_h2 = document(vec![
            Block::Para(vec![
                Inline::link(
                    Attr::default(),
                    vec![text("lnk")],
                    Target::new("http://lnk", ""),
                ),
                Inline::Note(vec![Block::header(4, Attr::default(), vec![text("H4")])]),
            ]),
            Block::header(2, Attr::default(), vec![text("H2")]),
        ]);
        assert_eq!(
            render("markdown", before_h2, opts.clone()),
            "[lnk][^1]\n\n[^1]:\n    #### H4\n\n  [lnk]: http://lnk\n\n## H2"
        );
        let eof_nested = document(vec![Block::Para(vec![
            Inline::Note(vec![Block::Para(vec![Inline::Note(vec![])])]),
            Inline::Note(vec![Block::header(2, Attr::default(), vec![])]),
        ])]);
        assert_eq!(
            render("commonmark_x", eof_nested, opts),
            "[^1][^2]\n\n[^1]: [^3]\n\n[^2]:\n\n    [^3]:\n\n    ## "
        );
    }

    // 39. BirdTrack uses `prefixed("> ", ...)` so nested contexts (e.g. DefinitionList) align properly.
    assert_eq!(
        write(
            "markdown+lhs",
            vec![Block::DefinitionList(vec![(
                vec![],
                vec![vec![Block::code_block(
                    Attr::new("", vec!["haskell".into(), "literate".into()], vec![]),
                    "x = 1\ny = 2\n".into(),
                )]],
            )])],
        ),
        ": x = 1\n  > y = 2"
    );

    // 40. GitHub alerts separate the `[!KIND]` header from `prefixed("> ", rest_doc)`.
    {
        let mut opts = WriterOptions::default();
        opts.columns = 40;
        let doc = document(vec![Block::div(
            Attr::new("", vec!["warning".into()], vec![]),
            vec![
                Block::div(Attr::new("", vec!["title".into()], vec![]), vec![]),
                Block::Para(vec![
                    Inline::Space,
                    text("beta river alpha stone verylongwordhere 2."),
                ]),
            ],
        )]);
        assert_eq!(
            render("gfm", doc, opts),
            "> [!WARNING]\n>\n> beta river alpha stone verylongwordhere 2."
        );
    }

    // 41. Plain title block preserves trailing LineBreak in `date` under standalone rendering.
    {
        let mut opts = WriterOptions::default();
        opts.template = Some(plain_template());
        let mut meta = weavon_ast::Meta::default();
        meta.0.insert(
            "date".into(),
            weavon_ast::MetaValue::MetaInlines(vec![text("x"), Inline::LineBreak]),
        );
        let doc = Pandoc {
            meta,
            blocks: vec![para("body")],
        };
        assert_eq!(render("plain", doc, opts), "x\n\n\nbody\n");
    }

    // 42. YAML literal block preserves extra trailing blank lines from raw blocks.
    {
        let mut opts = WriterOptions::default();
        opts.template = Some(markdown_template());
        let mut meta = weavon_ast::Meta::default();
        meta.0.insert(
            "DOI".into(),
            weavon_ast::MetaValue::MetaBlocks(vec![Block::raw_block(
                Format::new("latex"),
                "raw\n\n".into(),
            )]),
        );
        let doc = Pandoc {
            meta,
            blocks: vec![],
        };
        assert_eq!(
            render("markdown", doc, opts),
            "---\nDOI: |\n  raw\n\n---\n\n"
        );
    }

    // 43. Plain RawBlock inside Figure ends with `cr()`, not `blankline()`.
    assert_eq!(
        write(
            "plain",
            vec![
                Block::figure(
                    Attr::default(),
                    Caption::default(),
                    vec![Block::raw_block(Format::new("plain"), "<!-- c -->".into())],
                ),
                Block::BulletList(vec![vec![]]),
            ],
        ),
        "<!-- c -->\n- "
    );

    // 44. Wikilink text respects `self.upper` inside SmallCaps.
    assert_eq!(
        write(
            "commonmark_x-raw_html-bracketed_spans+wikilinks_title_after_pipe",
            vec![Block::Para(vec![Inline::SmallCaps(vec![Inline::link(
                Attr::new("", vec!["wikilink".into()], vec![]),
                vec![text("https://e.x/a b")],
                Target::new("mailto:p@e.x", ""),
            )])])],
        ),
        "[[mailto:p@e.x|HTTPS://E.X/A B]]"
    );

    // 45. MMD metadata table appends trailing blankline so HorizontalRule gets 3 dot lines.
    {
        let mut opts = WriterOptions::default();
        opts.template = Some(markdown_template());
        let mut meta = weavon_ast::Meta::default();
        meta.0.insert(
            "author".into(),
            weavon_ast::MetaValue::MetaBlocks(vec![
                Block::Table(Box::new(Table {
                    col_specs: vec![
                        ColSpec {
                            align: Alignment::AlignDefault,
                            width: ColWidth::ColWidthDefault,
                        },
                        ColSpec {
                            align: Alignment::AlignDefault,
                            width: ColWidth::ColWidthDefault,
                        },
                    ]
                    .into(),
                    ..Table::default()
                })),
                Block::HorizontalRule,
            ]),
        );
        let doc = Pandoc {
            meta,
            blocks: vec![],
        };
        assert_eq!(
            render("markdown_mmd", doc, opts),
            "author: |     |     |\n  |-----|-----|\n  .\n  .\n  .\n  ------------------------------------------------------------------------\n\n"
        );
    }

    // 46. TOC under EndOfBlock flushes pending metadata notes with clean spacing in both standalone and fragment modes.
    {
        let mut opts = WriterOptions::default();
        opts.table_of_contents = true;
        opts.reference_location = ReferenceLocation::EndOfBlock;
        let mut meta = weavon_ast::Meta::default();
        meta.0.insert(
            "k".into(),
            weavon_ast::MetaValue::MetaInlines(vec![Inline::Note(vec![para("n")])]),
        );
        let doc = Pandoc {
            meta: meta.clone(),
            blocks: vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![text("H")],
            )],
        };
        assert_eq!(render("markdown", doc.clone(), opts.clone()), "# H");
        opts.template = Some(markdown_template());
        assert_eq!(
            render("markdown", doc, opts.clone()),
            "---\nk: \"[^1]\"\n---\n\n- [H](#h){#toc-h}\n\n[^1]: n\n\n# H\n"
        );
        let doc_no_hdr = Pandoc {
            meta,
            blocks: vec![para("p")],
        };
        assert_eq!(
            render("markdown", doc_no_hdr, opts),
            "---\nk: \"[^1]\"\n---\n\n[^1]: n\n\np\n"
        );
    }

    // 47. Markua reference-link image with a note in alt text registers the first-pass marker and writes the second-pass alt.
    {
        let mut opts = WriterOptions::default();
        opts.reference_links = true;
        let doc = document(vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Note(vec![])],
            Target::new("", ""),
        )])]);
        assert_eq!(
            render("markua", doc, opts),
            "{alt: \"[^2]\"}\n![]()\n\n[^1]:\n\n[^2]:\n\n  [[^1]]:"
        );
    }
}
