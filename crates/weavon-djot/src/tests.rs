use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::{Context, Extension, ReaderOptions, Sources, WrapOption, WriterOptions};

fn read(source: &str, context: &mut Context) -> weavon_core::Result<Pandoc> {
    super::reader::read(
        &Sources::from_text(source),
        &ReaderOptions::default(),
        context,
    )
    .map_err(Into::into)
}

fn write(doc: &Pandoc, context: &mut Context) -> weavon_core::Result<String> {
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapNone;
    super::unboxed(super::writer::write(doc, &options, context))
}

#[test]
fn section_ids_follow_postorder() {
    let doc = read("# Same\n\n## Same\n\n# Same\n", &mut Context::pure()).unwrap();
    let [Block::Div(first_b), Block::Div(last_b)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    let (first, children) = &**first_b;
    let (last, _) = &**last_b;
    assert_eq!(first.id, "Same-1");
    assert_eq!(last.id, "Same-2");
    let [Block::Header(hdr_b), Block::Div(child_b)] = children.as_slice() else {
        unreachable!()
    };
    assert_eq!(hdr_b.0, 1);
    assert!(hdr_b.1.is_empty());
    assert_eq!(child_b.0.id, "Same");
}

#[test]
fn writer_alternates_bullet_markers_like_pandoc() {
    let item = |text: &str| vec![Block::Plain(vec![plain(text)])];
    let list = |text: &str| Block::BulletList(vec![item(text)]);
    let nested = |text: &str| Block::BulletList(vec![vec![list(text)]]);
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let cell = |blocks| weavon_ast::Cell {
        content: blocks,
        ..Default::default()
    };
    let table = |cells: Vec<Vec<Block>>| {
        Block::Table(Box::new(weavon_ast::Table {
            col_specs: vec![Default::default(); cells.len()],
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row {
                    cells: cells.into_iter().map(cell).collect(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))
    };
    let cases = [
        (vec![list("a"), list("b"), list("c")], "- a\n\n+ b\n\n+ c\n"),
        // Lists in consecutive items switch the marker.
        (
            vec![Block::BulletList(vec![vec![list("a")], vec![list("b")]])],
            "- - a\n- + b\n",
        ),
        // A list inside a div follows the list before the div.
        (
            vec![list("a"), div(vec![list("b")])],
            "- a\n\n:::\n+ b\n\n:::\n",
        ),
        // Another block resets the marker.
        (
            vec![
                list("a"),
                div(vec![Block::Para(vec![plain("p")])]),
                list("b"),
            ],
            "- a\n\n:::\np\n\n:::\n\n- b\n",
        ),
        // A table written as lists takes part in the alternation.
        (
            vec![table(vec![item("x"), vec![list("a")]]), list("b")],
            "{.table}\n- \n\n- + x\n\n  + - a\n\n+ b\n",
        ),
        (vec![nested("a"), list("b")], "- - a\n\n- b\n"),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_keeps_spans_without_attributes_like_pandoc() {
    let span = |nodes| Inline::span(Attr::default(), nodes);
    let cases = [
        (vec![span(vec![plain("x")])], "[x]{}\n"),
        (
            vec![plain("a"), span(vec![plain("x")]), plain("z")],
            "a[x]{}z\n",
        ),
        (vec![span(vec![])], "[]{}\n"),
        (
            vec![Inline::Emph(vec![span(vec![plain("x")])])],
            "_[x]{}_\n",
        ),
        (
            vec![Inline::span(
                Attr::new("i", vec![], vec![]),
                vec![plain("x")],
            )],
            "[x]{#i}\n",
        ),
    ];
    for (nodes, expected) in cases {
        let doc = Pandoc {
            blocks: vec![Block::Para(nodes)],
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_braces_delimiters_like_pandoc() {
    let para = |nodes: Vec<Inline>| {
        let mut all = vec![plain("a")];
        all.extend(nodes);
        all.push(plain("z"));
        Block::Para(all)
    };
    let cases = [
        (para(vec![Inline::Emph(vec![])]), "a{__}z\n"),
        (para(vec![Inline::Strong(vec![Inline::Space])]), "a{* *}z\n"),
        (
            para(vec![Inline::Superscript(vec![Inline::Space, plain("x")])]),
            "a{^ x^}z\n",
        ),
        (
            para(vec![Inline::Subscript(vec![plain("x"), Inline::SoftBreak])]),
            "a{~x ~}z\n",
        ),
        (
            para(vec![Inline::Quoted(
                weavon_ast::QuoteType::DoubleQuote,
                vec![plain("x ")],
            )]),
            "a{\"x \"}z\n",
        ),
        (
            para(vec![Inline::Emph(vec![
                plain("x"),
                Inline::Emph(vec![plain("y")]),
            ])]),
            "a_x{_y_}_z\n",
        ),
        (
            para(vec![Inline::Strong(vec![Inline::Emph(vec![
                Inline::Strong(vec![plain("x")]),
            ])])]),
            "a*_{*x*}_*z\n",
        ),
        (para(vec![Inline::Emph(vec![plain("x")])]), "a_x_z\n"),
    ];
    for (block, expected) in cases {
        let doc = Pandoc {
            blocks: vec![block],
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_always_writes_the_figure_caption_div() {
    let figure = |blocks| {
        Block::Figure(Box::new((
            Attr::default(),
            weavon_ast::Caption::default(),
            blocks,
        )))
    };
    let cases = [
        (
            vec![figure(vec![Block::Plain(vec![plain("a")])])],
            "::::\na\n\n{.caption}\n:::\n:::\n\n::::\n",
        ),
        (vec![figure(vec![])], "::::\n{.caption}\n:::\n:::\n\n::::\n"),
        (
            vec![Block::Div(Box::new((
                Attr::default(),
                vec![figure(vec![Block::Plain(vec![plain("a")])])],
            )))],
            ":::::\n::::\na\n\n{.caption}\n:::\n:::\n\n::::\n\n:::::\n",
        ),
        // A caption that holds an empty block is not an empty caption.
        (
            vec![Block::Figure(Box::new((
                Attr::default(),
                weavon_ast::Caption {
                    short: None,
                    long: vec![Block::Para(vec![])],
                },
                vec![Block::Plain(vec![plain("a")])],
            )))],
            "::::\na\n\n{.caption}\n:::\n\n:::\n\n::::\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_leaves_no_trailing_space_on_empty_blocks() {
    let para = || Block::Para(vec![plain("a")]);
    let ordered = |items| Block::OrderedList(Box::new((Default::default(), items)));
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let cases = [
        (vec![Block::BulletList(vec![vec![]])], "-\n"),
        (
            vec![Block::BulletList(vec![
                vec![],
                vec![Block::Plain(vec![plain("a")])],
            ])],
            "-\n- a\n",
        ),
        (vec![ordered(vec![vec![]])], "1.\n"),
        (vec![Block::BlockQuote(vec![]), para()], ">\n\na\n"),
        (
            vec![Block::BlockQuote(vec![Block::BlockQuote(vec![])])],
            "> >\n",
        ),
        (vec![div(vec![])], ":::\n:::\n"),
        (vec![div(vec![div(vec![])])], "::::\n:::\n:::\n\n::::\n"),
        (
            vec![Block::BulletList(vec![vec![div(vec![])]])],
            "- :::\n  :::\n",
        ),
        (
            vec![Block::BulletList(vec![vec![Block::Plain(vec![])]])],
            "-\n",
        ),
        // Blocks that write nothing are not an empty block list.
        (
            vec![Block::BulletList(vec![vec![Block::Para(vec![])]])],
            "- \n",
        ),
        (
            vec![Block::BulletList(vec![vec![Block::LineBlock(vec![])]])],
            "- \n",
        ),
        (
            vec![para(), Block::BlockQuote(vec![Block::Para(vec![])]), para()],
            "a\n\na\n",
        ),
        (
            vec![
                para(),
                Block::BlockQuote(vec![Block::Plain(vec![])]),
                para(),
            ],
            "a\n\na\n",
        ),
        (
            vec![
                para(),
                Block::BlockQuote(vec![Block::LineBlock(vec![])]),
                para(),
            ],
            "a\n\na\n",
        ),
        (vec![div(vec![Block::Para(vec![])])], ":::\n\n:::\n"),
        (vec![div(vec![Block::Plain(vec![])])], ":::\n\n:::\n"),
        (vec![div(vec![Block::LineBlock(vec![])])], ":::\n\n:::\n"),
        // The marker keeps its space when a block quote follows plain text,
        // or when anything follows a nested list.
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![]),
                Block::BlockQuote(vec![Block::Para(vec![])]),
            ]])],
            "- \n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![plain("")]),
                Block::BlockQuote(vec![Block::Para(vec![])]),
            ]])],
            "- \n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![]),
                Block::BlockQuote(vec![Block::Plain(vec![])]),
            ]])],
            "- \n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::BulletList(vec![]),
                Block::Para(vec![]),
            ]])],
            "- \n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::BulletList(vec![]),
                Block::LineBlock(vec![]),
            ]])],
            "- \n",
        ),
        (
            vec![ordered(vec![vec![
                Block::Plain(vec![]),
                Block::BlockQuote(vec![Block::Para(vec![])]),
            ]])],
            "1. \n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![]),
                Block::Para(vec![]),
            ]])],
            "-\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_keeps_marker_space_for_loose_list_and_wrapped_quote() {
    let ordered = |items| Block::OrderedList(Box::new((Default::default(), items)));
    let wrapper = |child| {
        Block::Div(Box::new((
            Attr::new("", vec![], vec![("wrapper".into(), "1".into())]),
            vec![child],
        )))
    };
    let cases = [
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![]),
                wrapper(Block::BlockQuote(vec![Block::Para(vec![])])),
            ]])],
            "- \n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![plain("")]),
                wrapper(wrapper(Block::BlockQuote(vec![Block::Para(vec![])]))),
            ]])],
            "- \n",
        ),
        (
            vec![Block::BulletList(vec![
                vec![Block::Plain(vec![])],
                vec![Block::BulletList(vec![]), Block::Para(vec![])],
            ])],
            "- \n\n- \n",
        ),
        (
            vec![Block::BulletList(vec![
                vec![Block::BulletList(vec![]), Block::Para(vec![])],
                vec![Block::BulletList(vec![])],
            ])],
            "- \n\n- \n",
        ),
        (
            vec![Block::BulletList(vec![
                vec![Block::Plain(vec![]), Block::Para(vec![])],
                vec![Block::BulletList(vec![vec![Block::Para(vec![plain("a")])]])],
            ])],
            "- \n\n- - a\n",
        ),
        (
            vec![ordered(vec![
                vec![Block::Plain(vec![]), Block::Para(vec![])],
                vec![Block::BulletList(vec![vec![Block::Para(vec![plain("a")])]])],
            ])],
            "1. \n\n2. - a\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_omits_trailing_space_on_empty_headings() {
    let cases = [
        (vec![Block::header(1, Attr::default(), vec![])], "#\n"),
        (vec![Block::header(2, Attr::default(), vec![])], "##\n"),
        (
            vec![Block::header(1, Attr::default(), vec![plain("")])],
            "#\n",
        ),
        (
            vec![Block::header(1, Attr::default(), vec![plain("a")])],
            "# a\n",
        ),
        (
            vec![Block::header(1, Attr::new("hid", vec![], vec![]), vec![])],
            "{#hid}\n#\n",
        ),
        (
            vec![Block::BlockQuote(vec![Block::header(
                1,
                Attr::default(),
                vec![],
            )])],
            "> #\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_matches_pandoc_list_tightness() {
    let cases = [
        // An item starting with a block quote, div, or loose nested list makes the list loose.
        (
            vec![Block::BulletList(vec![
                vec![Block::BlockQuote(vec![Block::Plain(vec![plain("a")])])],
                vec![Block::Plain(vec![plain("b")])],
            ])],
            "- a\n\n- b\n",
        ),
        (
            vec![Block::BulletList(vec![
                vec![Block::Div(Box::new((Attr::default(), vec![])))],
                vec![Block::Plain(vec![plain("b")])],
            ])],
            "- :::\n  :::\n\n- b\n",
        ),
        (
            vec![Block::BulletList(vec![
                vec![Block::BulletList(vec![vec![Block::Para(vec![plain("a")])]])],
                vec![Block::Plain(vec![plain("b")])],
            ])],
            "- - a\n\n- b\n",
        ),
        (
            vec![Block::BulletList(vec![
                vec![
                    Block::BulletList(vec![vec![Block::Plain(vec![plain("a")])]]),
                    Block::Plain(vec![plain("b")]),
                ],
                vec![Block::Plain(vec![plain("c")])],
            ])],
            "- - a\n\n  b\n\n- c\n",
        ),
        // Plain followed by Para, or a lone tight nested list, stays tight.
        (
            vec![Block::BulletList(vec![
                vec![
                    Block::Plain(vec![plain("a")]),
                    Block::Para(vec![plain("b")]),
                ],
                vec![Block::Plain(vec![plain("c")])],
            ])],
            "- a\n\n  b\n- c\n",
        ),
        (
            vec![Block::BulletList(vec![
                vec![Block::BulletList(vec![vec![Block::Plain(vec![plain(
                    "a",
                )])]])],
                vec![Block::Plain(vec![plain("b")])],
            ])],
            "- - a\n- b\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_isolates_div_fence_width_inside_quotes_and_lists() {
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let cases = [
        (
            vec![div(vec![Block::BlockQuote(vec![div(vec![])])])],
            ":::\n> :::\n> :::\n\n:::\n",
        ),
        (
            vec![div(vec![Block::BulletList(vec![vec![div(vec![])]])])],
            ":::\n- :::\n  :::\n\n:::\n",
        ),
        (
            vec![div(vec![Block::BlockQuote(vec![div(vec![div(vec![])])])])],
            ":::\n> ::::\n> :::\n> :::\n>\n> ::::\n\n:::\n",
        ),
        (
            vec![div(vec![Block::DefinitionList(vec![(
                vec![plain("t")],
                vec![vec![div(vec![])]],
            )])])],
            ":::\n: t\n\n  :::\n  :::\n\n:::\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_unwraps_heading_divs_without_section_class() {
    let cases = [
        (
            vec![Block::Div(Box::new((
                Attr::default(),
                vec![Block::header(2, Attr::default(), vec![])],
            )))],
            "##\n",
        ),
        (
            vec![Block::Div(Box::new((
                Attr::new("k", vec!["c".into()], vec![]),
                vec![Block::header(2, Attr::default(), vec![])],
            )))],
            "{#k .c}\n##\n",
        ),
        (
            vec![Block::Div(Box::new((
                Attr::new("d", vec!["c".into()], vec![("k".into(), "v".into())]),
                vec![Block::header(
                    2,
                    Attr::new("h", vec!["hc".into()], vec![]),
                    vec![plain("t")],
                )],
            )))],
            "{#d .hc .c k=\"v\"}\n## t\n",
        ),
        (
            vec![Block::Div(Box::new((
                Attr::default(),
                vec![
                    Block::header(1, Attr::default(), vec![plain("h1")]),
                    Block::header(1, Attr::default(), vec![plain("h2")]),
                ],
            )))],
            ":::\n# h1\n\n# h2\n\n:::\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_writes_raw_djot_blocks_verbatim() {
    let raw = |fmt: &str, text: &str| {
        Block::RawBlock(Box::new((weavon_ast::Format(fmt.into()), text.into())))
    };
    let cases = [
        (vec![raw("djot", "*x*")], "*x*\n"),
        (vec![raw("djot", "*x*\n\n")], "*x*\n"),
        (vec![raw("djot", "a\nb\n")], "a\nb\n"),
        (vec![raw("DJOT", "a")], "```=DJOT\na\n```\n"),
        (vec![Block::BulletList(vec![vec![raw("djot", "")]])], "- \n"),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_keeps_the_extra_blank_lines_of_raw_djot_like_pandoc() {
    let raw =
        |text: &str| Block::RawBlock(Box::new((weavon_ast::Format("djot".into()), text.into())));
    let z = || Block::Para(vec![Inline::Str("z".into())]);
    let cases = [
        (vec![raw("x\n\n\n")], "x\n\n"),
        (vec![raw("x\n\n\n\n"), z()], "x\n\n\nz\n"),
        (vec![raw("x\n\n\n"), z()], "x\n\nz\n"),
        (vec![raw("x\n\ny\n\n\n")], "x\n\ny\n\n"),
        (
            vec![Block::BlockQuote(vec![raw("x\n\n\n\n")])],
            "> x\n>\n>\n",
        ),
        (
            vec![Block::BulletList(vec![vec![raw("x\n\n\n")]])],
            "- x\n\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_puts_empty_braces_before_a_space_that_starts_a_line_like_pandoc() {
    let s = |text: &str| Inline::Str(text.into());
    let emph = |nodes| Inline::Emph(nodes);
    let cases = [
        (vec![emph(vec![s("x"), s("\n ")])], "{_x\n{} _}\n"),
        (vec![emph(vec![s("x\n y")])], "_x\n{} y_\n"),
        (vec![s("a\n b"), s("\n c")], "a\n{} b\n{} c\n"),
        (vec![s("a\n"), Inline::Space, s("b")], "a\n{} b\n"),
        (vec![s("a"), Inline::LineBreak, s(" b")], "a\\\n{} b\n"),
        (vec![s("a\n\tb")], "a\n\tb\n"),
    ];
    for (inlines, expected) in cases {
        let doc = Pandoc {
            blocks: vec![Block::Para(inlines)],
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_drops_a_lone_space_at_the_end_of_a_line_like_pandoc() {
    let s = |text: &str| Inline::Str(text.into());
    let cell = |inlines| {
        let cell = weavon_ast::Cell {
            content: vec![Block::Plain(inlines)],
            ..weavon_ast::Cell::default()
        };
        let row = weavon_ast::Row {
            cells: vec![cell],
            ..weavon_ast::Row::default()
        };
        Block::Table(Box::new(weavon_ast::Table {
            col_specs: vec![weavon_ast::ColSpec::default()],
            bodies: vec![weavon_ast::TableBody {
                body: vec![row],
                ..weavon_ast::TableBody::default()
            }],
            ..weavon_ast::Table::default()
        }))
    };
    let para = |inlines| vec![Block::Para(inlines)];
    let cases = [
        (para(vec![s("a \nb")]), "a\nb\n"),
        (para(vec![s("a\t \nb")]), "a\t\nb\n"),
        (para(vec![s("a ")]), "a\n"),
        (para(vec![s("a "), Inline::SoftBreak, s("b")]), "a b\n"),
        (para(vec![s("a "), Inline::LineBreak, s("b")]), "a\\\nb\n"),
        (para(vec![s("a \t"), Inline::LineBreak, s("b")]), "a\\\nb\n"),
        (para(vec![s("a \n"), Inline::Space, s("b")]), "a\n{} b\n"),
        (
            vec![Block::BlockQuote(para(vec![s("a \nb")]))],
            "> a\n> b\n",
        ),
        (
            vec![Block::Header(Box::new((
                1,
                Attr::default(),
                vec![s("a \nb")],
            )))],
            "# a\nb\n",
        ),
        (para(vec![s("a  \nb")]), "a  \nb\n"),
        (para(vec![s("a"), Inline::Space, s(" \nb")]), "a  \nb\n"),
        (
            para(vec![s("a "), s(" "), Inline::LineBreak, s("b")]),
            "a \\\nb\n",
        ),
        (vec![cell(vec![s("a \nb")])], "| a  |\n| b  |\n"),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_puts_empty_braces_before_a_space_that_starts_a_paragraph_like_pandoc() {
    let s = |text: &str| Inline::Str(text.into());
    let para = |inlines| Block::Para(inlines);
    let cases = [
        (vec![para(vec![s(" a")])], "{} a\n"),
        (vec![para(vec![Inline::Space, s("a")])], "{} a\n"),
        (vec![para(vec![s(""), s("  a")])], "{}  a\n"),
        (vec![para(vec![s(" ")])], "{}\n"),
        (vec![para(vec![s(" \nb")])], "{}\nb\n"),
        (vec![para(vec![s("x")]), para(vec![s(" a")])], "x\n\n{} a\n"),
        (
            vec![Block::BlockQuote(vec![para(vec![s(" a")])])],
            "> {} a\n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                para(vec![s("x")]),
                para(vec![s(" a")]),
            ]])],
            "- x\n\n  {} a\n",
        ),
        (vec![para(vec![s(""), Inline::Space, s("a")])], "{} a\n"),
        (
            vec![para(vec![s(""), s(""), Inline::Space, s("a")])],
            "{} a\n",
        ),
        // Pandoc writes no braces where the space does not start a line.
        (
            vec![Block::BulletList(vec![vec![para(vec![s(" a")])]])],
            "-  a\n",
        ),
        (
            vec![Block::Header(Box::new((1, Attr::default(), vec![s(" a")])))],
            "#  a\n",
        ),
        (vec![para(vec![Inline::Emph(vec![s(" a")])])], "{_ a_}\n"),
        (vec![para(vec![s("\ta")])], "\ta\n"),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_puts_empty_braces_before_a_space_after_a_preserved_soft_break() {
    let s = |text: &str| Inline::Str(text.into());
    let cases = [
        (vec![s("a"), Inline::SoftBreak, s(" b")], "a\n{} b\n"),
        (vec![s("a"), Inline::SoftBreak, s(""), s(" b")], "a\n{} b\n"),
        (
            vec![s("a"), Inline::SoftBreak, Inline::Space, s("b")],
            "a\n{} b\n",
        ),
        (
            vec![
                s("a"),
                Inline::SoftBreak,
                s(" b"),
                Inline::SoftBreak,
                s(" c"),
            ],
            "a\n{} b\n{} c\n",
        ),
    ];
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapPreserve;
    for (inlines, expected) in cases {
        let doc = Pandoc {
            blocks: vec![Block::Para(inlines)],
            ..Pandoc::default()
        };
        let out = super::writer::write(&doc, &options, &mut Context::pure()).unwrap();
        assert_eq!(out, expected);
    }
}

#[test]
fn writer_puts_the_spaces_of_headings_and_line_blocks_like_pandoc() {
    // Each output is from <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    let s = |text: &str| Inline::Str(text.into());
    let (space, soft) = (Inline::Space, Inline::SoftBreak);
    let heading = |inlines| vec![Block::Header(Box::new((1, Attr::default(), inlines)))];
    let lines = |lines| vec![Block::LineBlock(lines)];
    let cases = [
        (heading(vec![soft.clone(), s("x")]), "# x\n"),
        (heading(vec![soft.clone(), soft.clone(), s("x")]), "# x\n"),
        (heading(vec![soft.clone(), space.clone(), s("x")]), "#  x\n"),
        (heading(vec![space.clone(), soft.clone(), s("x")]), "#  x\n"),
        (heading(vec![soft.clone()]), "#\n"),
        (
            heading(vec![s("x"), space.clone(), soft.clone(), s("y")]),
            "# x y\n",
        ),
        (
            heading(vec![s("x"), soft.clone(), space.clone(), s("y")]),
            "# x  y\n",
        ),
        (
            heading(vec![s("x"), soft.clone(), soft.clone(), s("y")]),
            "# x y\n",
        ),
        (
            heading(vec![Inline::Emph(vec![
                s("x"),
                space.clone(),
                soft.clone(),
                s("y"),
            ])]),
            "# _x y_\n",
        ),
        (
            lines(vec![vec![s("x"), space.clone()], vec![s("b")]]),
            "x\\\nb\n",
        ),
        (
            lines(vec![
                vec![s("x"), space.clone(), space.clone()],
                vec![s("b")],
            ]),
            "x\\\nb\n",
        ),
        (lines(vec![vec![s("x  ")], vec![s("b")]]), "x\\\nb\n"),
        (lines(vec![vec![s("x\t")], vec![s("b")]]), "x\\\nb\n"),
        (
            lines(vec![vec![s("x"), space.clone(), s("")], vec![s("b")]]),
            "x\\\nb\n",
        ),
        (
            lines(vec![
                vec![s("x"), soft.clone(), space.clone()],
                vec![s("b")],
            ]),
            "x \\\nb\n",
        ),
        (
            lines(vec![vec![s("x"), space.clone()], vec![], vec![s("b")]]),
            "x\\\n\\\nb\n",
        ),
        (lines(vec![vec![s("x$")], vec![s("b")]]), "x\\$\\\nb\n"),
        (
            vec![Block::Para(vec![s("x$"), Inline::LineBreak, s("b")])],
            "x\\$\\\nb\n",
        ),
        (
            vec![Block::Para(vec![s("x$"), soft.clone(), s("b")])],
            "x\\$ b\n",
        ),
        (
            vec![Block::Para(vec![s("x$"), space.clone(), s("b")])],
            "x$ b\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapPreserve;
    for (inlines, expected) in [
        (vec![soft.clone(), s("x")], "#\nx\n"),
        (
            vec![s("x"), space.clone(), soft.clone(), s("y")],
            "# x\ny\n",
        ),
    ] {
        let doc = Pandoc {
            blocks: heading(inlines),
            ..Pandoc::default()
        };
        let out = super::writer::write(&doc, &options, &mut Context::pure()).unwrap();
        assert_eq!(out, expected);
    }
}

#[test]
fn writer_matches_pandoc_block_blank_lines_and_chomp() {
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let figure = |blocks| {
        Block::Figure(Box::new((
            Attr::default(),
            weavon_ast::Caption::default(),
            blocks,
        )))
    };
    let cases = [
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![]),
                Block::Para(vec![plain("a")]),
            ]])],
            "- \n\n  a\n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![]),
                Block::BulletList(vec![vec![]]),
            ]])],
            "- \n\n  -\n",
        ),
        (
            vec![div(vec![
                Block::Plain(vec![]),
                Block::Para(vec![plain("a")]),
            ])],
            ":::\n\na\n\n:::\n",
        ),
        (
            vec![div(vec![Block::BlockQuote(vec![
                Block::Plain(vec![]),
                Block::BlockQuote(vec![Block::Para(vec![])]),
            ])])],
            ":::\n>\n:::\n",
        ),
        (
            vec![figure(vec![Block::Para(vec![])])],
            "::::\n\n{.caption}\n:::\n:::\n\n::::\n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![plain("o")]),
                Block::BulletList(vec![vec![Block::Para(vec![])]]),
            ]])],
            "- o\n\n  -\n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![plain("o")]),
                Block::BulletList(vec![vec![
                    Block::BlockQuote(vec![Block::Para(vec![])]),
                    Block::Plain(vec![]),
                ]]),
            ]])],
            "- o\n\n  -\n",
        ),
        (
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![plain("o")]),
                Block::BulletList(vec![vec![
                    Block::Plain(vec![]),
                    Block::BlockQuote(vec![Block::Para(vec![])]),
                ]]),
            ]])],
            "- o\n\n  - \n",
        ),
        (
            vec![Block::DefinitionList(vec![(
                vec![plain("t")],
                vec![vec![Block::BlockQuote(vec![Block::Para(vec![])])]],
            )])],
            ": t\n\n",
        ),
        (
            vec![Block::DefinitionList(vec![(
                vec![plain("t")],
                vec![vec![Block::Para(vec![])]],
            )])],
            ": t\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_handles_spaces_and_soft_breaks_around_hard_line_breaks() {
    let cases = [
        (
            vec![Block::Para(vec![
                plain("p"),
                Inline::Space,
                Inline::LineBreak,
            ])],
            "p\\\n",
        ),
        (
            vec![Block::Para(vec![
                plain("p"),
                Inline::Space,
                Inline::Space,
                Inline::LineBreak,
            ])],
            "p \\\n",
        ),
        (
            vec![Block::Para(vec![
                plain("p"),
                Inline::LineBreak,
                Inline::Space,
            ])],
            "p\\\n{}\n",
        ),
        (
            vec![Block::Para(vec![
                plain("p"),
                Inline::LineBreak,
                Inline::Space,
                plain("a"),
            ])],
            "p\\\n{} a\n",
        ),
        (
            vec![Block::Para(vec![
                plain("p"),
                Inline::LineBreak,
                Inline::SoftBreak,
                plain("a"),
            ])],
            "p\\\na\n",
        ),
        (
            vec![Block::header(
                1,
                Attr::default(),
                vec![plain("p"), Inline::LineBreak, Inline::Space],
            )],
            "# p\\\n{}\n",
        ),
        (
            vec![Block::header(
                1,
                Attr::default(),
                vec![plain("p"), Inline::LineBreak, Inline::SoftBreak],
            )],
            "# p\\\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_braces_inline_delimiters_around_spaces_breaks_and_empty() {
    let cases = [
        (vec![Block::Para(vec![Inline::Emph(vec![])])], "{__}\n"),
        (vec![Block::Para(vec![Inline::Strong(vec![])])], "{**}\n"),
        (
            vec![Block::Para(vec![Inline::Emph(vec![
                plain("p"),
                Inline::LineBreak,
            ])])],
            "{_p\\\n_}\n",
        ),
        (
            vec![Block::Para(vec![Inline::Strong(vec![
                plain("p"),
                Inline::LineBreak,
            ])])],
            "{*p\\\n*}\n",
        ),
        (
            vec![Block::Para(vec![Inline::Superscript(vec![
                plain("p"),
                Inline::LineBreak,
            ])])],
            "{^p\\\n^}\n",
        ),
        (
            vec![Block::Para(vec![Inline::Subscript(vec![
                plain("p"),
                Inline::LineBreak,
            ])])],
            "{~p\\\n~}\n",
        ),
        (
            vec![Block::Para(vec![Inline::Quoted(
                weavon_ast::QuoteType::DoubleQuote,
                vec![plain("p"), Inline::LineBreak],
            )])],
            "{\"p\\\n\"}\n",
        ),
        (
            vec![Block::Para(vec![Inline::Emph(vec![
                Inline::Space,
                plain("p"),
            ])])],
            "{_ p_}\n",
        ),
        (
            vec![Block::Para(vec![Inline::Emph(vec![
                Inline::LineBreak,
                plain("p"),
            ])])],
            "_\\\np_\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_writes_empty_tables_like_pandoc() {
    let table = |col_specs| {
        Block::Table(Box::new(weavon_ast::Table {
            col_specs,
            ..Default::default()
        }))
    };
    let cases = [
        (vec![table(vec![])], "|--|\n"),
        (vec![table(vec![Default::default()])], "|--|\n"),
        (
            vec![Block::BulletList(vec![vec![table(vec![])]])],
            "- |--|\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_writes_raw_djot_inlines_and_blocks_verbatim() {
    let raw_i = |fmt: &str, text: &str| {
        Inline::RawInline(Box::new((weavon_ast::Format(fmt.into()), text.into())))
    };
    let raw_b = |fmt: &str, text: &str| {
        Block::RawBlock(Box::new((weavon_ast::Format(fmt.into()), text.into())))
    };
    let cell = |nodes: Vec<Inline>| weavon_ast::Cell {
        content: vec![Block::Plain(nodes)],
        ..Default::default()
    };
    let table = |caption: Vec<Block>, cell_nodes: Vec<Inline>| {
        Block::Table(Box::new(weavon_ast::Table {
            caption: weavon_ast::Caption {
                short: None,
                long: caption,
            },
            col_specs: vec![Default::default()],
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row {
                    cells: vec![cell(cell_nodes)],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))
    };
    let cases = [
        (vec![Block::Para(vec![raw_i("djot", "ri")])], "ri\n"),
        (
            vec![Block::Para(vec![
                plain("a"),
                raw_i("djot", "*r*"),
                plain("b"),
            ])],
            "a*r*b\n",
        ),
        (
            vec![Block::Para(vec![raw_i("djot", "a\nb\n"), plain("c")])],
            "a\nb\nc\n",
        ),
        (
            vec![Block::Para(vec![raw_i("DJOT", "ri")])],
            "`ri`{=DJOT}\n",
        ),
        (
            vec![Block::Para(vec![raw_i("html", "<b>")])],
            "`<b>`{=html}\n",
        ),
        (
            vec![Block::header(1, Attr::default(), vec![raw_i("djot", "ri")])],
            "# ri\n",
        ),
        (
            vec![Block::BlockQuote(vec![Block::Para(vec![raw_i(
                "djot", "a\nb",
            )])])],
            "> a\n> b\n",
        ),
        (
            vec![Block::BlockQuote(vec![raw_b("djot", "a\n\nb")])],
            "> a\n>\n> b\n",
        ),
        (
            vec![Block::BulletList(vec![vec![raw_b("djot", "a\nb")]])],
            "- a\n  b\n",
        ),
        (
            vec![table(
                vec![raw_b("djot", "a\nb")],
                vec![raw_i("djot", "*r*")],
            )],
            "| *r* |\n\n^ a\n  b\n",
        ),
        (
            vec![table(
                vec![Block::Para(vec![plain("x")]), raw_b("djot", "raw")],
                vec![plain("b")],
            )],
            "| b |\n\n^ x\\\n  raw\n",
        ),
        (
            vec![Block::Table(Box::new(weavon_ast::Table {
                col_specs: vec![
                    weavon_ast::ColSpec {
                        align: weavon_ast::Alignment::AlignLeft,
                        width: weavon_ast::ColWidth::ColWidthDefault,
                    },
                    weavon_ast::ColSpec {
                        align: weavon_ast::Alignment::AlignRight,
                        width: weavon_ast::ColWidth::ColWidthDefault,
                    },
                ],
                head: weavon_ast::TableHead {
                    rows: vec![weavon_ast::Row {
                        cells: vec![cell(vec![plain("h1")]), cell(vec![plain("h2")])],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                bodies: vec![weavon_ast::TableBody {
                    body: vec![weavon_ast::Row {
                        cells: vec![
                            cell(vec![raw_i("djot", "ab\nc")]),
                            cell(vec![raw_i("djot", "x\nyz")]),
                        ],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }))],
            "| h1 | h2 |\n|:---|---:|\n| ab |  x |\n| c  | yz |\n",
        ),
    ];
    for (blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_writes_table_captions_as_inline_text() {
    let text = |text: &str| Block::Plain(vec![plain(text)]);
    let table = |caption: Vec<Block>| {
        Block::Table(Box::new(weavon_ast::Table {
            caption: weavon_ast::Caption {
                short: None,
                long: caption,
            },
            col_specs: vec![Default::default()],
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row {
                    cells: vec![weavon_ast::Cell {
                        content: vec![text("a")],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))
    };
    let cases = [
        (vec![Block::BulletList(vec![vec![]])], "| a |\n"),
        (
            vec![Block::Div(Box::new((Attr::default(), vec![])))],
            "| a |\n",
        ),
        (vec![Block::HorizontalRule], "| a |\n"),
        (
            vec![Block::Para(vec![plain("c")]), Block::Para(vec![plain("d")])],
            "| a |\n\n^ c\\\n  d\n",
        ),
        (
            vec![Block::BulletList(vec![vec![text("c")], vec![text("d")]])],
            "| a |\n\n^ cd\n",
        ),
        (
            vec![Block::CodeBlock(Box::new((Attr::default(), "x y".into())))],
            "| a |\n\n^ `x y`\n",
        ),
        // A caption that ends with a hard line break ends the document.
        (
            vec![Block::LineBlock(vec![vec![plain("c")], vec![]])],
            "| a |\n\n^ c\\\n",
        ),
        (
            vec![Block::LineBlock(vec![vec![], vec![]])],
            "| a |\n\n^ \\\n",
        ),
        (
            vec![Block::LineBlock(vec![
                vec![plain("c")],
                vec![plain("d")],
                vec![],
            ])],
            "| a |\n\n^ c\\\n  d\\\n",
        ),
        (
            vec![Block::Para(vec![plain("c")]), Block::Para(vec![])],
            "| a |\n\n^ c\\\n",
        ),
        (
            vec![Block::Plain(vec![plain("c"), Inline::LineBreak])],
            "| a |\n\n^ c\\\n",
        ),
    ];
    for (caption, expected) in cases {
        let doc = Pandoc {
            blocks: vec![table(caption)],
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn writer_keeps_soft_break_before_line_block_break_in_caption() {
    let table = |caption: Vec<Block>| {
        Block::Table(Box::new(weavon_ast::Table {
            caption: weavon_ast::Caption {
                short: None,
                long: caption,
            },
            col_specs: vec![Default::default()],
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row {
                    cells: vec![weavon_ast::Cell {
                        content: vec![Block::Plain(vec![plain("a")])],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))
    };
    let cases = [
        (
            vec![Block::LineBlock(vec![
                vec![plain("a"), Inline::SoftBreak],
                vec![plain("b")],
            ])],
            "| a |\n\n^ a \\\n  b\n",
        ),
        (
            vec![Block::LineBlock(vec![
                vec![plain("a"), Inline::SoftBreak],
                vec![],
            ])],
            "| a |\n\n^ a \\\n",
        ),
    ];
    for (caption, expected) in cases {
        let doc = Pandoc {
            blocks: vec![table(caption)],
            ..Pandoc::default()
        };
        assert_eq!(write(&doc, &mut Context::pure()).unwrap(), expected);
    }
}

#[test]
fn inline_attributes_and_delimiters() {
    let doc = read(
        "word{.w} [_em_]{.span} **strong** {+new+} `x`{=html}",
        &mut Context::pure(),
    )
    .unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    assert!(
        matches!(&nodes[0], Inline::Span(b) if b.0.has_class("w") && b.0.get("wrapper") == Some("1") && b.1.len() == 1)
    );
    assert!(
        matches!(&nodes[2], Inline::Span(b) if b.0.has_class("span") && matches!(&b.1[0], Inline::Emph(_)))
    );
    assert!(matches!(&nodes[4], Inline::Strong(nodes) if matches!(&nodes[0], Inline::Strong(_))));
    assert!(matches!(&nodes[6], Inline::Span(b) if b.0.has_class("inserted")));
    assert!(matches!(&nodes[8], Inline::RawInline(b) if b.0.0 == "html" && b.1 == "x"));
}

#[test]
fn source_positions_and_heading_attributes() {
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::Sourcepos);
    let sources = Sources::from_text("# Heading\n\nA *bold* word.\n");
    let doc = super::reader::read(&sources, &options, &mut Context::pure()).unwrap();
    let [Block::Div(bx)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    let (attr, children) = &**bx;
    assert_eq!(attr.get("data-pos"), Some("1:1-4:0"));
    let [Block::Header(hdr_b), Block::Div(_)] = children.as_slice() else {
        unreachable!()
    };
    assert_eq!(hdr_b.0, 1);
    let (_, attr, title) = &**hdr_b;
    assert_eq!(attr.get("data-pos"), Some("1:1-2:0"));
    assert!(matches!(&title[0], Inline::Span(b) if b.0.get("data-pos") == Some("1:3-1:9")));
}

#[test]
fn repeated_footnotes_use_the_expansion_budget() {
    let source = format!("{}\n\n[^a]: {}\n", "[^a] ".repeat(100), "text ".repeat(100));
    let mut context = Context::pure();
    context.limits.max_input_size = source.len() as u64 + 50;
    assert!(read(&source, &mut context).is_err());
}

#[test]
fn reference_attributes_and_recursion() {
    let source = "[X][key]{.own k=own} and a[^a].\n\n{.ref k=ref}\n[key]: /url\n\n[^a]: self[^a]\n";
    let doc = read(source, &mut Context::pure()).unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    assert!(
        matches!(&nodes[0], Inline::Link(b) if b.0.classes == ["own", "ref"] && b.0.get("k") == Some("ref") && b.2.url == "/url")
    );
    assert!(
        matches!(&nodes[nodes.len() - 2], Inline::Note(blocks) if blocks == &[Block::Para(vec![Inline::Str("self".into())])])
    );
}

#[test]
fn table_cell_budget() {
    let mut context = Context::pure();
    context.limits.max_table_cells = 3;
    assert!(read("| a | b |\n| c | d |\n", &mut context).is_err());
}

#[test]
fn reader_on_two_mib_stack() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 180;
            let headers = (1..=140)
                .map(|n| format!("{} Same\n\n", "#".repeat(n)))
                .collect::<String>();
            assert!(read(&headers, &mut context).is_ok());
            let quotes = format!("{}text", "> ".repeat(132));
            assert!(read(&quotes, &mut context).is_ok());
            let divs = (3..=132)
                .rev()
                .map(|n| format!("{}\n", ":".repeat(n)))
                .collect::<String>();
            assert!(read(&divs, &mut context).is_ok());
            let notes = format!(
                "Note[^0].\n\n{}[^132]: Last.\n",
                (0..132)
                    .map(|n| { format!("[^{n}]: Next[^{}].\n\n", n + 1) })
                    .collect::<String>()
            );
            assert!(read(&notes, &mut context).is_ok());
            let list = format!("{}text", "- ".repeat(132));
            assert!(read(&list, &mut context).is_ok());
            let list = (0..132)
                .map(|n| format!("{}- text\n", "  ".repeat(n)))
                .collect::<String>();
            assert!(read(&list, &mut context).is_ok());
            let brackets = "[".repeat(200);
            assert!(read(&brackets, &mut context).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn writer_on_two_mib_stack() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 180;
            let mut nodes = vec![Inline::Str("nested".into())];
            for _ in 0..130 {
                nodes = vec![Inline::Emph(nodes)];
            }
            let doc = Pandoc {
                blocks: vec![Block::Plain(nodes)],
                ..Pandoc::default()
            };
            assert!(write(&doc, &mut context).is_ok());
            let mut blocks = vec![Block::Plain(vec![Inline::Str("text".into())])];
            for _ in 0..130 {
                blocks = vec![Block::div(Attr::default(), blocks)];
            }
            let doc = Pandoc {
                blocks,
                ..Pandoc::default()
            };
            assert!(write(&doc, &mut context).is_ok());
            context.limits.max_nesting_depth = 24;
            assert!(write(&doc, &mut context).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

fn paragraph(source: &str) -> Vec<Inline> {
    let doc = read(source, &mut Context::pure()).unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    nodes.clone()
}

fn plain(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn attributes_after_openers() {
    for (source, literal, id, classes) in [
        ("_{.a}", "_", "", vec!["a".into()]),
        ("*{#y}", "*", "y", vec![]),
    ] {
        let attr = Attr::new(id, classes, vec![("wrapper".into(), "1".into())]);
        assert_eq!(
            paragraph(source),
            [Inline::span(attr, vec![plain(literal)])]
        );
    }
    assert_eq!(paragraph("[{.a}"), [plain("[")]);
    assert_eq!(paragraph("![{.a}"), [plain("![")]);
    assert!(matches!(
        paragraph("[{.a}some](x)").as_slice(),
        [Inline::Link(b)] if b.0.is_empty() && b.1 == [plain("some")] && b.2.url == "x"
    ));
    assert_eq!(paragraph("*{%comment%}bold*"), [plain("*bold*")]);
}

#[test]
fn doubling_footnotes_use_the_default_expansion_budget() {
    let source = format!(
        "[^0]\n\n{}[^40]: x\n",
        (0..40)
            .map(|n| format!("[^{n}]: [^{next}][^{next}]\n\n", next = n + 1))
            .collect::<String>()
    );
    assert_size_error(read(&source, &mut Context::pure()));
}

fn assert_size_error(result: weavon_core::Result<Pandoc>) {
    assert!(matches!(result, Err(error) if error.to_string() == super::size_error().to_string()));
}

#[test]
fn explicit_and_heading_references_use_the_expansion_budget() {
    for definition in ["[r]: u", "# r"] {
        let source = format!("{}\n\n{definition}\n", "[x][r] ".repeat(500));
        let mut context = Context::pure();
        context.limits.max_input_size = source.len() as u64;
        assert_size_error(read(&source, &mut context));
    }
}

#[test]
fn unclosed_verbatim_ends_with_the_paragraph() {
    for (source, expected) in [
        ("`abc", Inline::code(Attr::default(), "abc".into())),
        ("``abc` d", Inline::code(Attr::default(), "abc` d".into())),
        (
            "` abc\n  line \n",
            Inline::code(Attr::default(), " abc\nline".into()),
        ),
        (
            "`abc \nline \n",
            Inline::code(Attr::default(), "abc \nline".into()),
        ),
        (
            "$`x",
            Inline::Math(weavon_ast::MathType::InlineMath, "x".into()),
        ),
        (
            "$$`x",
            Inline::Math(weavon_ast::MathType::DisplayMath, "x".into()),
        ),
    ] {
        assert_eq!(paragraph(source), [expected], "{source:?}");
    }
}

#[test]
fn symbol_names_and_emoji_aliases() {
    let emoji = |alias: &str, glyph: &str| {
        Inline::span(
            Attr::new(
                "",
                vec!["emoji".into()],
                vec![("data-emoji".into(), alias.into())],
            ),
            vec![plain(glyph)],
        )
    };
    let symbol = |name| {
        Inline::span(
            Attr::new("", vec!["symbol".into()], vec![]),
            vec![plain(name)],
        )
    };
    assert_eq!(paragraph(":smile:"), [emoji("smile", "😄")]);
    assert_eq!(
        paragraph("a:b:c"),
        [plain("a"), emoji("b", "🅱️"), plain("c")]
    );
    assert_eq!(
        paragraph(":smile:{.x data-emoji=z}{.y}"),
        [Inline::span(
            Attr::new(
                "",
                vec!["x".into(), "y".into(), "emoji".into()],
                vec![("data-emoji".into(), "smile".into())]
            ),
            vec![plain("😄")],
        )]
    );
    assert_eq!(paragraph(":+1:"), [emoji("+1", "👍")]);
    for name in ["notanemoji", "a-b", "a_b", "a+b", "A", "0"] {
        assert_eq!(paragraph(&format!(":{name}:")), [symbol(name)]);
    }
    for text in [":é:", ":a.b:", "::", ":foo/bar:", r"\:smile:"] {
        assert_eq!(paragraph(text), [plain(text.trim_start_matches('\\'))]);
    }
}

#[test]
fn writer_escapes_inline_text() {
    let code = Inline::code(Attr::default(), "x".into());
    let cases = [
        (vec![plain(r#"a"b'c"#)], r#"a\"b\'c"#),
        (vec![plain("a$")], r"a\$"),
        (vec![plain("$"), code], "\\$`x`"),
        (vec![plain("a--b...c")], r"a\--b\...c"),
        (vec![plain("a---b....c")], r"a\-\--b\.\...c"),
        (
            vec![plain("a:b http://z :: ::: ]:")],
            r"a\:b http\://z \:: \:\:: \]\:",
        ),
        (vec![plain("a-"), plain("-b")], r"a\--b"),
        (vec![plain(":s"), plain("mile:")], r"\:smile:"),
        (vec![plain("a$"), Inline::Space, plain("b")], "a$ b"),
        (vec![plain(":smile:")], r"\:smile:"),
        (vec![plain("‘a’ “b”")], "‘a' \"b”"),
        (vec![plain("x‘y”z")], "x‘y”z"),
    ];
    for (nodes, expected) in cases {
        let doc = Pandoc {
            blocks: vec![Block::Para(nodes)],
            ..Pandoc::default()
        };
        let actual = write(&doc, &mut Context::pure()).unwrap();
        assert_eq!(actual, format!("{expected}\n"));
        let reparsed = read(&actual, &mut Context::pure()).unwrap();
        let [Block::Para(before)] = doc.blocks.as_slice() else {
            unreachable!()
        };
        let [Block::Para(after)] = reparsed.blocks.as_slice() else {
            unreachable!()
        };
        assert_eq!(
            weavon_core::shared::stringify(before),
            weavon_core::shared::stringify(after)
        );
        if before.iter().any(|node| matches!(node, Inline::Code(..))) {
            assert_eq!(before, after);
        }
    }
}

#[test]
fn writer_omits_only_unsuffixed_heading_ids() {
    for (source, expected) in [
        ("# A\n\n# A\n", "# A\n\n{#A-1}\n# A\n"),
        (
            "# Same\n\n## Same\n\n# Same\n",
            "{#Same-1}\n# Same\n\n## Same\n\n{#Same-2}\n# Same\n",
        ),
    ] {
        let mut context = Context::pure();
        let doc = read(source, &mut context).unwrap();
        assert_eq!(write(&doc, &mut context).unwrap(), expected);
    }
}

#[test]
fn link_destinations_keep_spaces() {
    for (source, url) in [
        ("[a](b c)", "b c"),
        ("[a](b\nc d)", "bc d"),
        ("[a](b \n   c d)", "b c d"),
        ("[a](  b c  )", "  b c  "),
        ("[a](b\r\nc d)", "bc d"),
        ("[a](b\\\nc d)", "bc d"),
        ("[a](b\tc)", "b   c"),
    ] {
        assert!(
            matches!(
                paragraph(source).as_slice(),
                [Inline::Link(b)] if b.2.url == url
            ),
            "{source:?}"
        );
    }
}

#[test]
fn long_dash_runs_follow_djot_rules() {
    for (count, text) in [
        (6, "——"),
        (8, "––––"),
        (11, "———–"),
        (13, "———––"),
        (17, "—————–"),
    ] {
        assert_eq!(
            paragraph(&format!("a{}b", "-".repeat(count))),
            [plain(&format!("a{text}b"))]
        );
    }
}

#[test]
fn unmatched_single_quotes_use_a_right_apostrophe() {
    assert_eq!(paragraph("'tis"), [plain("’tis")]);
    assert_eq!(paragraph("{'tis"), [plain("’tis")]);
    assert_eq!(
        paragraph("'yes'"),
        [Inline::Quoted(
            weavon_ast::QuoteType::SingleQuote,
            vec![plain("yes")]
        )]
    );
    assert_eq!(paragraph("\"yes"), [plain("“yes")]);
}

#[test]
fn attributes_and_comments_keep_one_space() {
    for source in ["a {.c} b", "a {% c %} b", "a {% c %} {.c} b", "a {.c}b"] {
        assert_eq!(paragraph(source), [plain("a"), Inline::Space, plain("b")]);
    }
    assert_eq!(
        paragraph("a {% c %}\nb"),
        [plain("a"), Inline::SoftBreak, plain("b")]
    );
}

#[test]
fn east_asian_breaks_only_disappear_between_east_asian_text() {
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::EastAsianLineBreaks);
    let count = 4096;
    let sources = Sources::from_text(format!("{}日\nword\n本", "日\n".repeat(count)));
    let doc = super::reader::read(&sources, &options, &mut Context::pure()).unwrap();
    let [Block::Para(nodes)] = doc.blocks.as_slice() else {
        unreachable!()
    };
    assert_eq!(nodes.len(), count + 5);
    assert!(nodes[..count].iter().all(|node| node == &plain("日")));
    assert_eq!(
        &nodes[count..],
        [
            plain("日"),
            Inline::SoftBreak,
            plain("word"),
            Inline::SoftBreak,
            plain("本")
        ]
    );
}

#[test]
fn source_positions_track_unicode_columns_and_lines() {
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::Sourcepos);
    let prefix = "é".repeat(400);
    let sources = Sources::from_text(format!("> {prefix} *é*\n> 日\n"));
    let doc = super::reader::read(&sources, &options, &mut Context::pure()).unwrap();
    let mut positions = Vec::new();
    weavon_ast::walk::query_inlines(&doc, |node| {
        if let Inline::Span(b) = node
            && let Some(position) = b.0.get("data-pos")
        {
            positions.push(position.to_string());
        }
    });
    assert_eq!(
        positions,
        [
            "1:3-1:403",
            "1:3-1:403",
            "1:404-1:406",
            "1:405-1:405",
            "1:407-2:2",
            "2:3-2:3"
        ]
    );
}

#[test]
fn footnote_expansion_includes_reference_depth() {
    for reference in [
        format!("{}[^a]", "> ".repeat(8)),
        format!("{}[^a]{}", "*".repeat(8), "*".repeat(8)),
    ] {
        let source = format!("{reference}\n\n[^a]: {}text\n", "> ".repeat(8));
        let mut context = Context::pure();
        context.limits.max_nesting_depth = 20;
        assert!(read(&source, &mut context).is_ok());
        context.limits.max_nesting_depth = 12;
        let error = read(&source, &mut context).unwrap_err();
        assert_eq!(error.to_string(), super::depth_error().to_string());
    }
}

#[test]
fn multiline_block_attributes_and_comments_match_pandoc_and_native() {
    let mut compat = Context::pure();
    let mut native = Context::pure();
    native.set_compat_mode(weavon_core::CompatMode::Native);

    for ctx in [&mut compat, &mut native] {
        let doc = read("{.warning\n #intro}\n# Heading\n", ctx).unwrap();
        let [Block::Div(section)] = doc.blocks.as_slice() else {
            panic!("expected section Div, got {:?}", doc.blocks);
        };
        assert_eq!(section.0.id, "intro");
        assert_eq!(section.0.classes, vec!["warning", "section"]);
        assert!(matches!(section.1.as_slice(), [Block::Header(h)] if h.0 == 1));
    }

    for ctx in [&mut compat, &mut native] {
        let doc = read("{% internal note\n   more %}\n\nPublic text\n", ctx).unwrap();
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![
                plain("Public"),
                Inline::Space,
                plain("text")
            ])]
        );
    }

    let doc = read("{% a\n b %} y\n", &mut compat).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Space, plain("y")])]
    );

    let doc = read("{a\n b\n", &mut compat).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![
            plain("{a"),
            Inline::SoftBreak,
            plain("b")
        ])]
    );

    let doc = read("{a\nb\n", &mut compat).unwrap();
    assert_eq!(
        doc.blocks,
        vec![
            Block::Para(vec![plain("{a")]),
            Block::Para(vec![plain("b")]),
        ]
    );
    let doc = read("{=x=} a\nb\n", &mut compat).unwrap();
    assert_eq!(doc.blocks.len(), 2);

    let doc = read("{key=\"line1\n line2\"}\npara\n", &mut compat).unwrap();
    let [Block::Div(div)] = doc.blocks.as_slice() else {
        panic!("expected wrapper Div, got {:?}", doc.blocks);
    };
    assert_eq!(div.0.get("key"), Some("line1 line2"));

    let doc = read("- {.a\n   .b}\n  para\n", &mut compat).unwrap();
    assert!(matches!(
        doc.blocks.as_slice(),
        [Block::BulletList(items)] if matches!(items[0].as_slice(), [Block::Div(d)] if d.0.classes == vec!["a", "b"])
    ));
}

#[test]
fn closed_djot_attrs_blank_lines_and_multiline_quotes_match_pandoc() {
    let mut compat = Context::pure();

    // R3: closed attribute or comment on line 1 must not absorb indented line 2.
    for (input, second_word) in [
        ("{.a} text\n indented\n", "indented"),
        ("{% comment %} text\n b\n", "b"),
        ("{#id} text\n b\n", "b"),
        ("{k=\"v\"} hi\n b\n", "b"),
        ("{.a .b}foo\n b\n", "b"),
        ("{.a %close%} b\n b\n", "b"),
    ] {
        let doc = read(input, &mut compat).unwrap();
        assert_eq!(
            doc.blocks.len(),
            2,
            "expected 2 paras for {input:?}, got {:?}",
            doc.blocks
        );
        assert_eq!(
            doc.blocks[1],
            Block::Para(vec![plain(second_word)]),
            "{input:?}"
        );
    }

    // R3 in list item and block quote.
    let list_doc = read("- {.a} text\n   b\n- c\n", &mut compat).unwrap();
    assert!(
        matches!(
            list_doc.blocks.as_slice(),
            [Block::BulletList(items)] if items.len() == 2 && items[0].len() == 2
        ),
        "list item split failed: {:?}",
        list_doc.blocks
    );
    let quote_doc = read("> {.a} text\n>  b\n> c\n", &mut compat).unwrap();
    assert!(
        matches!(
            quote_doc.blocks.as_slice(),
            [Block::BlockQuote(blocks)] if blocks.len() == 2
        ),
        "blockquote split failed: {:?}",
        quote_doc.blocks
    );

    // R7: blank line clears pending block attributes.
    for input in ["{.a}\n\nhi\n", "{.a\n .b}\n\nhi\n", "{.a\n .b}\n   \nhi\n"] {
        let doc = read(input, &mut compat).unwrap();
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![plain("hi")])],
            "{input:?}"
        );
    }
    let heading_blank = read("{.a\n .b}\n\n# Hi\n", &mut compat).unwrap();
    let [Block::Div(sec)] = heading_blank.blocks.as_slice() else {
        panic!("expected section div: {:?}", heading_blank.blocks);
    };
    assert_eq!(sec.0.classes, vec!["section"]);

    // Comment without blank line still preserves pending attributes.
    let kept = read("{.a\n .b}\n{% ok %}\nhi\n", &mut compat).unwrap();
    let [Block::Div(div)] = kept.blocks.as_slice() else {
        panic!("expected wrapper div: {:?}", kept.blocks);
    };
    assert_eq!(div.0.classes, vec!["a", "b"]);

    // R7: multiline quoted attributes preserve escaped newlines and collapse unescaped whitespace.
    let esc_nl = read("{k=\"a\\\n b\"}\n# Hi\n", &mut compat).unwrap();
    let [Block::Div(sec)] = esc_nl.blocks.as_slice() else {
        panic!("expected section div: {:?}", esc_nl.blocks);
    };
    assert_eq!(sec.0.get("k"), Some("a\nb"));

    let collapsed = read("{k=\"a  \n b\"}\n# Hi\n", &mut compat).unwrap();
    let [Block::Div(sec)] = collapsed.blocks.as_slice() else {
        panic!("expected section div: {:?}", collapsed.blocks);
    };
    assert_eq!(sec.0.get("k"), Some("a b"));

    // R7: wrapper precedes user attributes.
    let wrapped = read("{k=\"a b\"}\nhi\n", &mut compat).unwrap();
    let [Block::Div(div)] = wrapped.blocks.as_slice() else {
        panic!("expected wrapper div: {:?}", wrapped.blocks);
    };
    assert_eq!(
        div.0.attributes,
        vec![("wrapper".into(), "1".into()), ("k".into(), "a b".into())]
    );

    // R7: closing brace inside multiline comment ends that paragraph on the closing line.
    let comment_brace = read("{.a\n  % a } b %\n  .b}\ntext\n", &mut compat).unwrap();
    assert_eq!(
        comment_brace.blocks,
        vec![
            Block::Para(vec![Inline::Space, plain("b"), Inline::Space, plain("%")]),
            Block::Para(vec![plain(".b}"), Inline::SoftBreak, plain("text")]),
        ]
    );
}
