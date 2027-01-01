use super::*;

#[test]
fn preserved_soft_break_escapes_heading_openers_like_pandoc_314() {
    let para_heading = vec![Block::Para(vec![
        text("intro"),
        Inline::SoftBreak,
        text("# Heading"),
    ])];
    let mut preserve = WriterOptions::default();
    preserve.wrap_text = WrapOption::WrapPreserve;
    assert_eq!(
        render(
            "markdown-blank_before_header",
            document(para_heading.clone()),
            preserve.clone(),
        ),
        "intro\n\\# Heading"
    );
    assert_eq!(
        render("markdown", document(para_heading.clone()), preserve.clone()),
        "intro\n\\# Heading"
    );
    assert_eq!(
        render(
            "markdown",
            document(para_heading.clone()),
            WriterOptions::default(),
        ),
        "intro \\# Heading"
    );
    assert_eq!(
        render(
            "markdown",
            document(vec![Block::Para(vec![
                text("intro"),
                Inline::SoftBreak,
                text("#Heading"),
            ])]),
            preserve.clone(),
        ),
        "intro\n#Heading"
    );
    assert_eq!(
        render(
            "markdown-space_in_atx_header",
            document(vec![Block::Para(vec![
                text("intro"),
                Inline::SoftBreak,
                text("#Heading"),
            ])]),
            preserve.clone(),
        ),
        "intro\n\\#Heading"
    );
    assert_eq!(
        render(
            "markdown",
            document(vec![Block::Para(vec![
                text("intro"),
                Inline::SoftBreak,
                text("-"),
                Inline::Space,
                text("item"),
            ])]),
            preserve,
        ),
        "intro\n- item"
    );
}

#[test]
fn markua_writer_matches_pandoc_314_rules() {
    // Aside and blurb divs (blurb takes precedence over aside).
    assert_eq!(
        write(
            "markua",
            vec![
                Block::div(
                    Attr::new("i", vec!["aside".into()], vec![]),
                    vec![para("a"), para("b")],
                ),
                Block::div(
                    Attr::new("", vec!["aside".into(), "blurb".into()], vec![]),
                    vec![para("c")],
                ),
            ]
        ),
        "A> a\nA>\nA> b\n\nB> c"
    );
    // Double-dash escaping and line-start ordered marker dropping.
    assert_eq!(
        write(
            "markua",
            vec![
                para("a--b --- //"),
                Block::Para(vec![text("1."), Inline::Space, text("kept")]),
            ]
        ),
        "a~-~-b ~-~-- ~/~/\n\nkept"
    );
    // Spans, inline code attributes, and quoted title/alt/caption keys.
    assert_eq!(
        write(
            "markua",
            vec![
                Block::Para(vec![
                    Inline::span(Attr::new("s1", vec!["c".into()], vec![]), vec![text("sp")]),
                    Inline::Space,
                    Inline::code(
                        Attr::new("c1", vec!["py".into()], vec![("title".into(), "ti".into())]),
                        "x".into(),
                    ),
                ]),
                Block::code_block(
                    Attr::new(
                        "",
                        vec!["py".into()],
                        vec![("caption".into(), "cap".into())]
                    ),
                    "code".into(),
                ),
            ]
        ),
        "`sp`{id: s1, class: c} `x`{id: c1, class: py, title: \"ti\"}\n\n{class: py, caption: \"cap\"}\n```\ncode\n```"
    );
    // Display math uses 3 backticks; inline math before digits needs no HTML comment.
    assert_eq!(
        write(
            "markua",
            vec![Block::Para(vec![
                Inline::Math(weavon_ast::MathType::InlineMath, "x".into()),
                text("5"),
                Inline::Math(weavon_ast::MathType::DisplayMath, "```\na\n```".into()),
            ])]
        ),
        "`x`$5\n\n{format: latex}\n```\n```\na\n```\n```"
    );
    // Setext headers, empty setext header, and TOC bullets.
    let mut setext = WriterOptions::default();
    setext.setext_headers = true;
    assert_eq!(
        render(
            "markua",
            document(vec![
                Block::header(1, Attr::new("h1", vec![], vec![]), vec![text("Hi")]),
                Block::header(1, Attr::new("h2", vec![], vec![]), vec![]),
            ]),
            setext,
        ),
        "Hi{id: h1}\n==\n\n{id: h2}"
    );
    // Image reference links and figure with blurb class.
    let mut reflinks = WriterOptions::default();
    reflinks.reference_links = true;
    assert_eq!(
        render(
            "markua",
            document(vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                vec![],
                Target::new("f.png", ""),
            )])]),
            reflinks,
        ),
        "![](f.png)\n\n  [1]: f.png"
    );
    assert_eq!(
        write(
            "markua",
            vec![Block::figure(
                Attr::new("", vec!["blurb".into()], vec![]),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![text("cap")])],
                },
                vec![para("body")],
            )]
        ),
        "B> body\nB>\nB> cap"
    );
}

#[test]
fn delimited_edge_peeling_headings_code_blocks_and_notes_match_pandoc_314() {
    // Line breaks and multi-spaces peeled outside delimiters.
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![
                text("p"),
                Inline::Strong(vec![text("a"), Inline::LineBreak]),
                text("q"),
            ])]
        ),
        "p**a\\**\nq"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![
                text("p"),
                Inline::Superscript(vec![Inline::LineBreak]),
                text("q"),
            ])]
        ),
        "p^\\^\nq"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::DefinitionList(vec![(
                vec![Inline::Strong(vec![Inline::Space, Inline::SoftBreak])],
                vec![vec![]],
            )])]
        ),
        "  ****\n\n: "
    );
    // Heading spaces, LineBreak hoisting, level 0, and mmd_header_identifiers.
    assert_eq!(
        write(
            "markdown",
            vec![
                Block::header(1, Attr::default(), vec![Inline::Emph(vec![Inline::Space])]),
                Block::header(
                    3,
                    Attr::default(),
                    vec![Inline::Underline(vec![Inline::LineBreak])],
                ),
                Block::header(0, Attr::default(), vec![text("hi")]),
            ]
        ),
        "#  **\n\n###  []{.underline}\n\n hi"
    );
    assert_eq!(
        write(
            "markdown+mmd_header_identifiers",
            vec![
                Block::header(
                    5,
                    Attr::new("", vec![], vec![("alt".into(), "x".into())]),
                    vec![],
                ),
                Block::header(
                    5,
                    Attr::new("myid", vec!["c".into()], vec![]),
                    vec![text("hi")],
                ),
            ]
        ),
        "#####  []\n\n##### hi [myid]"
    );
    let mut pre = WriterOptions::default();
    pre.identifier_prefix = "p-".into();
    assert_eq!(
        render(
            "markdown_mmd",
            document(vec![Block::header(
                1,
                Attr::new("myid", vec![], vec![]),
                vec![text("Hi")],
            )]),
            pre,
        ),
        "# Hi [myid]"
    );
    assert_eq!(
        write(
            "commonmark",
            vec![Block::header(
                1,
                Attr::default(),
                vec![Inline::Strong(vec![Inline::LineBreak])],
            )]
        ),
        "**\\**\n====="
    );
    // Fenced code block preserves newlines; indented code block trims empty/trailing newlines.
    assert_eq!(
        write(
            "markdown",
            vec![
                Block::code_block(Attr::new("", vec!["py".into()], vec![]), "\n".into()),
                Block::code_block(Attr::default(), "\n\n".into()),
            ]
        ),
        "``` py\n\n```"
    );
    // Note marker padding and continuation indent follow tab_stop.
    let mut tab8 = WriterOptions::default();
    tab8.tab_stop = 8;
    assert_eq!(
        render(
            "markdown",
            document(vec![Block::Para(vec![
                text("a"),
                Inline::Note(vec![para("x"), para("y")]),
            ])]),
            tab8,
        ),
        "a[^1]\n\n[^1]:   x\n\n        y"
    );
    // Subscript under --ascii skips Unicode subscript mapping as Pandoc does.
    let mut ascii = WriterOptions::default();
    ascii.prefer_ascii = true;
    assert_eq!(
        render(
            "plain",
            document(vec![Block::Para(vec![Inline::Subscript(vec![text("2")])])]),
            ascii,
        ),
        "²"
    );
}

#[test]
fn html_links_tag_wrapping_and_yaml_metadata_match_pandoc_314() {
    use weavon_ast::{MathType, Meta};
    // HTML link fallback uses the HTML writer for inner content and forwards logs.
    let link_doc = document(vec![Block::Para(vec![Inline::link(
        Attr::new("myid", vec!["cls".into()], vec![("k".into(), "v".into())]),
        vec![Inline::Emph(vec![text("hi")])],
        Target::new("https://example.com", "tit"),
    )])]);
    assert_eq!(
        render("gfm", link_doc, WriterOptions::default()),
        "<a href=\"https://example.com\" id=\"myid\" class=\"cls\" data-k=\"v\"\ntitle=\"tit\"><em>hi</em></a>"
    );
    let mut pre = WriterOptions::default();
    pre.identifier_prefix = "pre-".into();
    assert_eq!(
        render(
            "gfm",
            document(vec![Block::Para(vec![Inline::link(
                Attr::new("myid", vec![], vec![]),
                vec![text("hi")],
                Target::new("https://example.com", ""),
            )])]),
            pre,
        ),
        "<a href=\"https://example.com\" id=\"pre-myid\">hi</a>"
    );
    // Warnings from HTML link fallback are forwarded; markdown_strict emits twice.
    let math_link = document(vec![Block::Para(vec![Inline::link(
        Attr::new("myid", vec![], vec![]),
        vec![Inline::Math(MathType::InlineMath, "\\badcmd{".into())],
        Target::new("https://example.com", ""),
    )])]);
    let (_, gfm_logs) = render_with_logs("gfm", math_link.clone(), WriterOptions::default());
    assert_eq!(gfm_logs.len(), 1);
    let (_, strict_logs) = render_with_logs("markdown_strict", math_link, WriterOptions::default());
    assert_eq!(strict_logs.len(), 2);

    // HTML div and span tags keep `<tag first-attr` together and wrap between later attributes.
    let mut col15 = WriterOptions::default();
    col15.columns = 15;
    let div_doc = document(vec![Block::div(
        Attr::new(
            "myid",
            vec!["c1".into(), "c2".into()],
            vec![
                ("align".into(), "left".into()),
                ("foo:bar".into(), "1".into()),
            ],
        ),
        vec![para("hi")],
    )]);
    assert_eq!(
        render("gfm", div_doc.clone(), col15.clone()),
        "<div id=\"myid\"\nclass=\"c1 c2\"\ndata-align=\"left\"\nfoo:bar=\"1\">\n\nhi\n\n</div>"
    );
    assert_eq!(
        render("markdown_mmd", div_doc, col15),
        "<div id=\"myid\"\nclass=\"c1 c2\"\nmarkdown=\"1\"\ndata-align=\"left\"\nfoo:bar=\"1\">\n\nhi\n\n</div>"
    );
    let span_doc = document(vec![Block::Para(vec![
        text(&"x".repeat(50)),
        Inline::Space,
        Inline::span(
            Attr::new(
                "myid",
                vec!["c1".into(), "c2".into()],
                vec![("k".into(), "v".into())],
            ),
            vec![text("hi")],
        ),
    ])]);
    assert_eq!(
        render("gfm", span_doc, WriterOptions::default()),
        format!(
            "{} <span id=\"myid\"\nclass=\"c1 c2\" data-k=\"v\">hi</span>",
            "x".repeat(50)
        )
    );

    // YAML metadata empty maps, empty list items, and scalar quoting.
    let mut meta = Meta::default();
    meta.0
        .insert("empty_map".into(), MetaValue::MetaMap(Default::default()));
    meta.0.insert(
        "list".into(),
        MetaValue::MetaList(vec![
            MetaValue::MetaString("".into()),
            MetaValue::MetaList(vec![]),
            MetaValue::MetaMap(Default::default()),
            MetaValue::MetaString("x".into()),
        ]),
    );
    meta.0.insert(
        "lead_dash".into(),
        MetaValue::MetaInlines(vec![Inline::Space, text("-")]),
    );
    meta.0.insert(
        "lead_dash_sp".into(),
        MetaValue::MetaInlines(vec![Inline::Space, text("-"), Inline::Space]),
    );
    meta.0.insert(
        "split_true".into(),
        MetaValue::MetaInlines(vec![text("t"), text("rue")]),
    );
    meta.0.insert(
        "trail_num".into(),
        MetaValue::MetaInlines(vec![text("1.0"), Inline::Space]),
    );
    meta.0
        .insert("bare_num".into(), MetaValue::MetaInlines(vec![text("1.0")]));
    let mut standalone = WriterOptions::default();
    let tpl_src = weavon_data::default_template("markdown").unwrap_or_else(|| unreachable!());
    let tpl = weavon_templates::Template::compile("markdown", tpl_src, 64, &mut |_| Err("no"))
        .unwrap_or_else(|_| unreachable!());
    standalone.template = Some(tpl);
    let yaml_out = render(
        "markdown",
        Pandoc {
            meta,
            blocks: vec![para("b")],
        },
        standalone.clone(),
    );
    assert_eq!(
        yaml_out,
        concat!(
            "---\n",
            "empty_map: {}\n",
            "list:\n",
            "- \n",
            "- \n",
            "- \n",
            "- x\n",
            "lead_dash: \" -\"\n",
            "lead_dash_sp:  -\n",
            "split_true: true\n",
            "trail_num: 1.0\n",
            "bare_num: \"1.0\"\n",
            "---\n\nb\n"
        )
    );

    // Title blocks ignore list values for title and date.
    let mut title_meta = Meta::default();
    title_meta.0.insert(
        "title".into(),
        MetaValue::MetaList(vec![MetaValue::MetaString("T1".into())]),
    );
    title_meta.0.insert(
        "author".into(),
        MetaValue::MetaList(vec![
            MetaValue::MetaString("A1".into()),
            MetaValue::MetaString("A2".into()),
        ]),
    );
    title_meta.0.insert(
        "date".into(),
        MetaValue::MetaList(vec![MetaValue::MetaString("D1".into())]),
    );
    let title_doc = Pandoc {
        meta: title_meta,
        blocks: vec![para("b")],
    };
    assert_eq!(
        render(
            "markdown-yaml_metadata_block",
            title_doc.clone(),
            standalone.clone()
        ),
        "% \n% A1\n  A2\n% \n\nb\n"
    );
    let mut mj_meta = Meta::default();
    mj_meta
        .0
        .insert("meta-json".into(), MetaValue::MetaString("custom".into()));
    mj_meta
        .0
        .insert("a".into(), MetaValue::MetaString("1".into()));
    assert_eq!(
        render(
            "markdown",
            Pandoc {
                meta: mj_meta,
                blocks: vec![],
            },
            standalone
        ),
        "---\na: 1\nmeta-json: custom\n---\n\n"
    );
    let mut plain_s = WriterOptions::default();
    let ptpl_src = weavon_data::default_template("plain").unwrap_or_else(|| unreachable!());
    let ptpl = weavon_templates::Template::compile("plain", ptpl_src, 64, &mut |_| Err("no"))
        .unwrap_or_else(|_| unreachable!());
    plain_s.template = Some(ptpl);
    assert_eq!(render("plain", title_doc, plain_s), "A1; A2\n\n\nb\n");
}

#[test]
fn tables_lists_wrapping_notes_plain_and_markua_match_pandoc_314() {
    use weavon_ast::{Alignment, ListAttributes, ListNumberDelim, ListNumberStyle, MathType};
    use weavon_core::ReferenceLocation;

    let cell = |blocks: Vec<Block>| Cell {
        content: blocks,
        ..Cell::default()
    };
    let make_table = |aligns: Vec<Alignment>,
                      head_rows: Vec<Vec<Vec<Block>>>,
                      body_rows: Vec<Vec<Vec<Block>>>,
                      caption: Vec<Block>| {
        let col_specs = aligns
            .into_iter()
            .map(|align| ColSpec {
                align,
                width: ColWidth::ColWidthDefault,
            })
            .collect();
        let to_rows = |rows: Vec<Vec<Vec<Block>>>| {
            rows.into_iter()
                .map(|r| Row {
                    cells: r.into_iter().map(&cell).collect(),
                    ..Row::default()
                })
                .collect()
        };
        let bodies = if body_rows.is_empty() {
            Vec::new()
        } else {
            vec![TableBody {
                body: to_rows(body_rows),
                ..TableBody::default()
            }]
        };
        Block::Table(Box::new(Table {
            col_specs,
            caption: Caption {
                short: None,
                long: caption,
            },
            head: TableHead {
                rows: to_rows(head_rows),
                ..TableHead::default()
            },
            bodies,
            ..Table::default()
        }))
    };

    // Empty grid table, all-empty grid head kept, all-empty simple head/rows dropped.
    assert_eq!(
        write(
            "markdown-simple_tables-multiline_tables-pipe_tables+grid_tables",
            vec![make_table(
                vec![Alignment::AlignDefault],
                vec![],
                vec![],
                vec![Block::Plain(vec![text("cap")])],
            )]
        ),
        ": cap"
    );
    assert_eq!(
        write(
            "markdown",
            vec![make_table(
                vec![Alignment::AlignDefault, Alignment::AlignDefault],
                vec![vec![vec![], vec![]]],
                vec![vec![vec![para("a"), para("b")], vec![para("c")]]],
                vec![],
            )]
        ),
        "+---+---+\n|   |   |\n+===+===+\n| a | c |\n|   |   |\n| b |   |\n+---+---+"
    );
    assert_eq!(
        write(
            "markdown",
            vec![make_table(
                vec![Alignment::AlignDefault],
                vec![vec![vec![]]],
                vec![vec![vec![Block::Plain(vec![text("a")])]]],
                vec![],
            )]
        ),
        "  ---\n  a\n  ---"
    );
    assert_eq!(
        write(
            "markdown",
            vec![make_table(
                vec![Alignment::AlignDefault],
                vec![vec![vec![Block::Plain(vec![text("h")])]]],
                vec![vec![vec![]], vec![vec![Block::Plain(vec![text("a")])]]],
                vec![],
            )]
        ),
        "  h\n  ---\n  a"
    );

    // Tables inside list items: only headed simple tables break onto the next line.
    assert_eq!(
        write(
            "markdown",
            vec![Block::BulletList(vec![vec![make_table(
                vec![Alignment::AlignDefault],
                vec![],
                vec![vec![vec![Block::Plain(vec![text("a")])]]],
                vec![],
            )]])]
        ),
        "- ---\n    a\n    ---"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::BulletList(vec![vec![make_table(
                vec![Alignment::AlignDefault],
                vec![vec![vec![Block::Plain(vec![text("h")])]]],
                vec![vec![vec![Block::Plain(vec![text("a")])]]],
                vec![],
            )]])]
        ),
        "- \n    h\n    ---\n    a"
    );

    // Pipe tables preserve multiline cells under --wrap=preserve and keep space padding.
    let mut preserve = WriterOptions::default();
    preserve.wrap_text = WrapOption::WrapPreserve;
    assert_eq!(
        render(
            "gfm",
            document(vec![make_table(
                vec![Alignment::AlignDefault, Alignment::AlignRight],
                vec![vec![
                    vec![Block::Plain(vec![text("h1")])],
                    vec![Block::Plain(vec![text("h2")])],
                ]],
                vec![vec![
                    vec![Block::Plain(vec![text("a"), Inline::SoftBreak, text("b"),])],
                    vec![Block::Plain(vec![text("c")])],
                ]],
                vec![],
            )]),
            preserve,
        ),
        "| h1  |  h2 |\n|-----|----:|\n| a   \n b    |   c |"
    );

    // Definition lists (fallback, plain, raw block tight), nested tight lists, ordered code block.
    assert_eq!(
        write(
            "gfm",
            vec![Block::DefinitionList(vec![(
                vec![text("t"), Inline::Space],
                vec![vec![para("d")]],
            )])]
        ),
        "t  \nd"
    );
    assert_eq!(
        write(
            "plain",
            vec![Block::DefinitionList(vec![(
                vec![text("term")],
                vec![vec![para("def1")], vec![para("def2")]],
            )])]
        ),
        "term\n\n  def1\n\n  def2"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::DefinitionList(vec![(
                vec![text("t")],
                vec![vec![
                    Block::raw_block(Format::new("html"), "<i>".into()),
                    para("a"),
                ]],
            )])]
        ),
        "t\n\n: <i>\n  a"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::BulletList(vec![vec![
                Block::Plain(vec![text("a")]),
                Block::BulletList(vec![vec![Block::Plain(vec![text("b")])]]),
            ]])]
        ),
        "- a\n  - b"
    );
    assert_eq!(
        write(
            "markdown+four_space_rule",
            vec![Block::ordered_list(
                ListAttributes {
                    start: 1,
                    style: ListNumberStyle::Decimal,
                    delim: ListNumberDelim::Period,
                },
                vec![vec![Block::code_block(Attr::default(), "x".into())]],
            )]
        ),
        "1.     x"
    );

    // hard_line_breaks disables wrapping in non-plain formats and HTML fallbacks.
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    assert_eq!(
        render(
            "markdown+hard_line_breaks",
            document(vec![Block::Para(vec![
                text("alpha"),
                Inline::Space,
                text("beta"),
                Inline::Space,
                text("gamma"),
                Inline::Space,
                text("delta"),
            ])]),
            col20.clone(),
        ),
        "alpha beta gamma delta"
    );
    assert_eq!(
        render(
            "gfm+hard_line_breaks",
            document(vec![Block::Para(vec![Inline::link(
                Attr::new("id", vec!["cls".into()], vec![("k".into(), "v".into())]),
                vec![text("alpha"), Inline::Space, text("beta")],
                Target::new("https://example.com", ""),
            )])]),
            col20,
        ),
        "<a href=\"https://example.com\" id=\"id\" class=\"cls\" data-k=\"v\">alpha beta</a>"
    );

    // ReferenceLocation::EndOfSection keeps block_spacing between blocks.
    let mut refloc_sec = WriterOptions::default();
    refloc_sec.reference_location = ReferenceLocation::EndOfSection;
    assert_eq!(
        render(
            "markdown_strict",
            document(vec![
                Block::Plain(vec![text("a")]),
                Block::Plain(vec![text("b")]),
                Block::header(1, Attr::new("h", vec![], vec![]), vec![text("H")]),
                Block::Plain(vec![text("c")]),
            ]),
            refloc_sec,
        ),
        "a\n\nb\n\n# H\n\nc"
    );

    // Escaping (@ex), AuthorInText suffix spaces, plain+gutenberg math, plain extensions.
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![
                text("(@ex)"),
                Inline::Space,
                text("text"),
            ])]
        ),
        "\\(@ex\\) text"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![Inline::cite(
                vec![Citation {
                    id: "foo".into(),
                    prefix: vec![],
                    suffix: vec![Inline::Space, text("p. 1")],
                    mode: CitationMode::AuthorInText,
                    note_num: 0,
                    hash: 0,
                }],
                vec![],
            )])]
        ),
        "@foo [ p. 1]"
    );
    assert_eq!(
        write(
            "plain+gutenberg",
            vec![Block::Para(vec![Inline::Math(
                MathType::InlineMath,
                "x + y".into()
            )])]
        ),
        "x\u{2005}+\u{2005}y"
    );
    let (plain_ext_out, plain_ext_logs) = render_with_logs(
        "plain+footnotes+backtick_code_blocks+raw_attribute+literate_haskell",
        document(vec![
            Block::header(1, Attr::default(), vec![text("H")]),
            Block::code_block(Attr::new("", vec!["py".into()], vec![]), "x".into()),
            Block::raw_block(Format::new("html"), "<i>".into()),
            Block::Para(vec![text("a"), Inline::Note(vec![para("n")])]),
        ]),
        WriterOptions::default(),
    );
    assert_eq!(
        plain_ext_out,
        "H\n\n``` py\nx\n```\n\n```{=html}\n<i>\n```\na[^1]\n\n[^1]: n"
    );
    assert_eq!(plain_ext_logs.len(), 1);

    // Non-footnote note padding, reference links (empty URL, non-text reuse, fragment --toc).
    let mut tab8 = WriterOptions::default();
    tab8.tab_stop = 8;
    assert_eq!(
        render(
            "markdown_strict",
            document(vec![Block::Para(vec![
                text("a"),
                Inline::Note(vec![para("x"), para("y")]),
            ])]),
            tab8,
        ),
        "a[1]\n\n[1]   x\n\ny"
    );
    let mut reflinks = WriterOptions::default();
    reflinks.reference_links = true;
    assert_eq!(
        render(
            "markdown",
            document(vec![Block::Para(vec![Inline::link(
                Attr::default(),
                vec![text("a")],
                Target::new("", "tit"),
            )])]),
            reflinks.clone(),
        ),
        "[a]\n\n  [a]:  \"tit\""
    );
    assert_eq!(
        render(
            "markdown-shortcut_reference_links",
            document(vec![Block::Para(vec![
                Inline::link(
                    Attr::default(),
                    vec![text("a")],
                    Target::new("https://x.test", ""),
                ),
                Inline::Space,
                Inline::link(
                    Attr::default(),
                    vec![text("b")],
                    Target::new("https://x.test", ""),
                ),
            ])]),
            reflinks.clone(),
        ),
        "[a][] [b][a]\n\n  [a]: https://x.test"
    );
    let mut toc_ref = reflinks;
    toc_ref.table_of_contents = true;
    assert_eq!(
        render(
            "markdown",
            document(vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![Inline::link(
                    Attr::default(),
                    vec![text("L")],
                    Target::new("https://a.test", ""),
                )],
            )]),
            toc_ref,
        ),
        "# [L][1] {#h}\n\n  [L]: #h {#toc-h}\n  [1]: https://a.test"
    );

    // Wikilink image, plain alt==url image, Markua figure/span, alerts, div fallback & raw html.
    assert_eq!(
        write(
            "markdown+wikilinks_title_after_pipe",
            vec![Block::Para(vec![Inline::image(
                Attr::new("", vec!["wikilink".into()], vec![]),
                vec![text("cap")],
                Target::new("img.png", ""),
            )])]
        ),
        "![[img.png|cap]]"
    );
    assert_eq!(
        write(
            "plain",
            vec![Block::Para(vec![Inline::image(
                Attr::default(),
                vec![text("a.png")],
                Target::new("a.png", ""),
            )])]
        ),
        "[]"
    );
    assert_eq!(
        write(
            "markua",
            vec![Block::figure(
                Attr::default(),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![text("cap")])],
                },
                vec![para("body")],
            )]
        ),
        "body\n\ncap"
    );
    assert_eq!(
        write(
            "markua",
            vec![Block::Para(vec![
                text("a"),
                Inline::span(
                    Attr::new("", vec!["csl-block".into()], vec![]),
                    vec![text("b")],
                ),
            ])]
        ),
        "a\n`b`{class: csl-block}"
    );
    let alert_div = Block::div(
        Attr::new("", vec!["note".into()], vec![]),
        vec![
            Block::div(
                Attr::new("", vec!["title".into()], vec![]),
                vec![para("Note")],
            ),
            para("hi"),
        ],
    );
    assert_eq!(
        write("markdown_mmd+alerts", vec![alert_div.clone()]),
        "> [!NOTE]\n> hi"
    );
    assert_eq!(
        write(
            "markdown+alerts",
            vec![Block::div(Attr::new("id", vec![], vec![]), vec![alert_div])]
        ),
        "::::: {#id}\n> [!NOTE]\n> hi\n:::::"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::div(
                Attr::new("id", vec![], vec![]),
                vec![Block::raw_block(Format::new("html"), "<i>\n\n".into())],
            )]
        ),
        "::: {#id}\n<i>\n:::"
    );
    assert_eq!(
        write(
            "markdown-fenced_divs-native_divs-raw_html",
            vec![
                Block::div(
                    Attr::new("id", vec![], vec![]),
                    vec![Block::Plain(vec![text("a")])],
                ),
                Block::Plain(vec![text("b")]),
            ]
        ),
        "a\n\nb"
    );
    assert_eq!(
        write(
            "markdown-fenced_divs-native_divs+markdown_attribute+markdown_in_html_blocks",
            vec![Block::div(Attr::new("id", vec![], vec![]), vec![para("a")])]
        ),
        "<div id=\"id\">\n\na\n\n</div>"
    );
}

#[test]
fn round3_tables_escaping_plain_markua_and_refs_match_pandoc_314() {
    use weavon_ast::{Alignment, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Meta};
    use weavon_core::ReferenceLocation;

    let cell = |blocks: Vec<Block>| Cell {
        content: blocks,
        ..Cell::default()
    };
    let make_table = |attr: Attr,
                      aligns: Vec<(Alignment, Option<f64>)>,
                      head_rows: Vec<Vec<Vec<Block>>>,
                      body_rows: Vec<Vec<Vec<Block>>>,
                      foot_rows: Vec<Vec<Vec<Block>>>,
                      caption: Vec<Block>| {
        let col_specs = aligns
            .into_iter()
            .map(|(align, w)| ColSpec {
                align,
                width: w.map_or(ColWidth::ColWidthDefault, ColWidth::ColWidth),
            })
            .collect();
        let to_rows = |rows: Vec<Vec<Vec<Block>>>| {
            rows.into_iter()
                .map(|r| Row {
                    cells: r.into_iter().map(&cell).collect(),
                    ..Row::default()
                })
                .collect()
        };
        let bodies = if body_rows.is_empty() {
            Vec::new()
        } else {
            vec![TableBody {
                body: to_rows(body_rows),
                ..TableBody::default()
            }]
        };
        Block::Table(Box::new(Table {
            attr,
            col_specs,
            caption: Caption {
                short: None,
                long: caption,
            },
            head: TableHead {
                rows: to_rows(head_rows),
                ..TableHead::default()
            },
            bodies,
            foot: weavon_ast::TableFoot {
                rows: to_rows(foot_rows),
                ..weavon_ast::TableFoot::default()
            },
        }))
    };

    // Grid cell Plain+Para keeps blank line; foot-only preserves header alignment; min_offset widths.
    assert_eq!(
        write(
            "markdown",
            vec![make_table(
                Attr::default(),
                vec![
                    (Alignment::AlignDefault, None),
                    (Alignment::AlignDefault, None)
                ],
                vec![],
                vec![vec![vec![], vec![Block::Plain(vec![text("x")]), para("x")]]],
                vec![],
                vec![],
            )]
        ),
        "+---+---+\n|   | x |\n|   |   |\n|   | x |\n+---+---+"
    );
    assert_eq!(
        write(
            "markdown",
            vec![make_table(
                Attr::default(),
                vec![
                    (Alignment::AlignDefault, None),
                    (Alignment::AlignRight, None),
                    (Alignment::AlignDefault, None),
                ],
                vec![vec![vec![], vec![], vec![]]],
                vec![],
                vec![vec![vec![], vec![], vec![]]],
                vec![],
            )]
        ),
        "+---+---+---+\n|   |   |   |\n+===+==:+===+\n|   |   |   |\n+===+===+===+"
    );
    // Multiline empty row emits single blank line; nbsp & literal space preserved in simple tables.
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    assert_eq!(
        render(
            "markdown",
            document(vec![make_table(
                Attr::default(),
                vec![(Alignment::AlignDefault, Some(0.3))],
                vec![],
                vec![vec![vec![]]],
                vec![],
                vec![],
            )]),
            col20.clone(),
        ),
        "  -----\n\n  -----"
    );
    assert_eq!(
        write(
            "markdown",
            vec![make_table(
                Attr::default(),
                vec![(Alignment::AlignDefault, None)],
                vec![],
                vec![vec![vec![Block::Plain(vec![text("\u{00a0}")])]]],
                vec![],
                vec![],
            )]
        ),
        "  ---\n  \u{00a0}\n  ---"
    );
    assert_eq!(
        write(
            "plain",
            vec![make_table(
                Attr::default(),
                vec![(Alignment::AlignDefault, None)],
                vec![],
                vec![vec![vec![Block::Para(vec![Inline::code(
                    Attr::default(),
                    " ".into(),
                )])]]],
                vec![],
                vec![],
            )]
        ),
        "  ---\n   \n  ---"
    );
    // Table caption attributes wrap via attr_doc; caption trims Space/SoftBreak before LineBreak.
    assert_eq!(
        render(
            "gfm",
            document(vec![make_table(
                Attr::new(
                    "a:b",
                    vec!["discussion".into()],
                    vec![("k".into(), "".into())],
                ),
                vec![(Alignment::AlignDefault, None)],
                vec![],
                vec![],
                vec![],
                vec![Block::Plain(vec![Inline::Space])],
            )]),
            col20.clone(),
        ),
        "|     |\n|-----|\n\n{#a:b .discussion\nk=\"\"}"
    );
    assert_eq!(
        write(
            "gfm",
            vec![make_table(
                Attr::default(),
                vec![(Alignment::AlignDefault, None)],
                vec![],
                vec![],
                vec![],
                vec![
                    Block::Para(vec![
                        Inline::code(Attr::default(), "x".into()),
                        Inline::SoftBreak
                    ]),
                    Block::Para(vec![]),
                ],
            )]
        ),
        "|     |\n|-----|\n\n`x`\\"
    );
    // Pipe table collapses consecutive leading BreakingSpace.
    assert_eq!(
        write(
            "commonmark_x",
            vec![make_table(
                Attr::default(),
                vec![
                    (Alignment::AlignDefault, None),
                    (Alignment::AlignDefault, None)
                ],
                vec![],
                vec![vec![
                    vec![],
                    vec![Block::Plain(vec![
                        Inline::Space,
                        Inline::Space,
                        Inline::code(Attr::default(), " ".into()),
                    ])],
                ]],
                vec![],
                vec![],
            )]
        ),
        "|     |       |\n|-----|-------|\n|     |  ` `  |"
    );

    // Escaping: `%` at start, LineBreak inside delimited inline, empty/id emoji span, tight list.
    assert_eq!(
        write("markdown", vec![Block::Para(vec![text("%"), text("x")])]),
        "\\%x"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Plain(vec![Inline::Underline(vec![
                Inline::LineBreak,
                text("(@)"),
            ])])]
        ),
        "[\\\n(@)]{.underline}"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![Inline::Strikeout(vec![
                Inline::LineBreak,
                text("123456789."),
            ])])]
        ),
        "~~\\\n123456789.~~"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![
                Inline::span(Attr::new("", vec!["emoji".into()], vec![]), vec![]),
                Inline::Space,
                Inline::span(
                    Attr::new("id", vec!["emoji".into()], vec![]),
                    vec![text("x")]
                ),
            ])]
        ),
        "[]{.emoji} [x]{#id .emoji}"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::BulletList(vec![
                vec![],
                vec![
                    Block::BulletList(vec![]),
                    Block::header(3, Attr::default(), vec![]),
                ],
            ])]
        ),
        "- \n\n- \n\n  ### "
    );
    // List separator without raw_html emits `&nbsp;`.
    let bl = Block::BulletList(vec![vec![Block::Plain(vec![text("a")])]]);
    assert_eq!(
        write("markdown-raw_html", vec![bl.clone(), bl]),
        "- a\n\n&nbsp;\n\n- a"
    );

    // Empty GFM DisplayMath, CommonMark-raw_html RawBlock, CommonMark heading LineBreak.
    assert_eq!(
        write(
            "gfm",
            vec![Block::Para(vec![Inline::Math(
                MathType::DisplayMath,
                "".into()
            )])]
        ),
        "``` math\n```"
    );
    assert_eq!(
        write(
            "commonmark_x-raw_html",
            vec![Block::raw_block(Format::new("html"), "raw\n\n".into())]
        ),
        "raw\n&#10;"
    );
    assert_eq!(
        write(
            "commonmark_x+hard_line_breaks",
            vec![Block::header(1, Attr::default(), vec![Inline::LineBreak])]
        ),
        ""
    );
    assert_eq!(
        write(
            "commonmark_x",
            vec![Block::header(
                6,
                Attr::new("", vec![], vec![("style".into(), "color:red".into())]),
                vec![Inline::LineBreak],
            )]
        ),
        "######   {style=\"color:red\"}"
    );

    // Reference links: empty URL + attr, long label + title/attr wrapping, multiline label.
    let mut ref_col20 = col20.clone();
    ref_col20.reference_links = true;
    assert_eq!(
        render(
            "markdown_phpextra",
            document(vec![Block::Para(vec![Inline::link(
                Attr::new("", vec![], vec![("data-emoji".into(), "smile".into())]),
                vec![],
                Target::new("", ""),
            )])]),
            ref_col20.clone(),
        ),
        "[][1]\n\n  [1]:\n  {data-emoji=\"smile\"}"
    );
    assert_eq!(
        render(
            "markdown_phpextra",
            document(vec![Block::LineBlock(vec![
                vec![],
                vec![Inline::link(
                    Attr::default(),
                    vec![text("https://e.x/a b")],
                    Target::new("mailto:p@e.x", "a \"q\""),
                )],
            ])]),
            ref_col20,
        ),
        "  \n[https://e.x/a b]\n\n  [https://e.x/a b]:\n    mailto:p@e.x\n    \"a \"q\"\""
    );

    // Doc-level freeze_space_before across transparent wrappers, deflist fallback, plain extensions.
    assert_eq!(
        write(
            "plain",
            vec![
                Block::Para(vec![
                    Inline::span(Attr::default(), vec![Inline::SoftBreak]),
                    text("+"),
                    Inline::SoftBreak,
                ]),
                Block::Para(vec![
                    Inline::SoftBreak,
                    Inline::SmallCaps(vec![text("+"), Inline::SoftBreak]),
                ]),
                Block::Plain(vec![Inline::Subscript(vec![
                    Inline::Space,
                    text(">"),
                    Inline::Space,
                ])]),
            ]
        ),
        " +\n\n +\n\n_( >)"
    );
    assert_eq!(
        write(
            "plain+raw_html+citations+tex_math_single_backslash",
            vec![
                Block::Para(vec![
                    Inline::Subscript(vec![text("1")]),
                    Inline::Space,
                    Inline::Math(MathType::DisplayMath, "\\alpha".into()),
                    Inline::Space,
                    Inline::cite(
                        vec![Citation {
                            id: "doe".into(),
                            prefix: vec![],
                            suffix: vec![],
                            mode: CitationMode::SuppressAuthor,
                            note_num: 1,
                            hash: 0,
                        }],
                        vec![],
                    ),
                ]),
                Block::figure(Attr::default(), Caption::default(), vec![]),
            ]
        ),
        "<sub>1</sub> \\[\\alpha\\] [-@doe]\n\n<figure>\n\n</figure>"
    );
    assert_eq!(
        write(
            "plain+four_space_rule",
            vec![Block::ordered_list(
                ListAttributes {
                    start: 99,
                    style: ListNumberStyle::Decimal,
                    delim: ListNumberDelim::TwoParens,
                },
                vec![vec![Block::HorizontalRule]],
            )]
        ),
        format!("(99) \n\n    {}", "-".repeat(72))
    );

    // Markua Underline([Note]), Figure Plain+Plain, and alt wrapping.
    assert_eq!(
        write(
            "markua",
            vec![Block::Para(vec![Inline::Underline(vec![Inline::Note(
                vec![]
            )])])]
        ),
        "*[^2]*\n\n[^1]:\n\n[^2]:"
    );
    assert_eq!(
        write(
            "markua",
            vec![Block::figure(
                Attr::default(),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![text("|")])],
                },
                vec![Block::Plain(vec![text("|")])],
            )]
        ),
        "|\n\n|"
    );

    // YAML MetaBlocks([Plain([])]) and MMD title block double blankline.
    let mut meta_plain = Meta::default();
    meta_plain.0.insert(
        "title".into(),
        MetaValue::MetaBlocks(vec![Block::Plain(vec![])]),
    );
    let mut stand = WriterOptions::default();
    stand.template = Some(markdown_template());
    assert_eq!(
        render(
            "markdown",
            Pandoc {
                meta: meta_plain,
                blocks: vec![],
            },
            stand.clone(),
        ),
        "---\ntitle: |\n---\n\n"
    );
    let mut meta_div = Meta::default();
    meta_div.0.insert(
        "date".into(),
        MetaValue::MetaBlocks(vec![Block::div(Attr::default(), vec![])]),
    );
    assert_eq!(
        render(
            "markdown_mmd",
            Pandoc {
                meta: meta_div,
                blocks: vec![],
            },
            stand,
        ),
        "date: <div markdown=\"1\">\n  .\n  .\n  </div>\n\n"
    );
    // Metadata note with --reference-location=section flushes in fragment mode.
    let mut meta_note = Meta::default();
    meta_note.0.insert(
        "nested".into(),
        MetaValue::MetaBlocks(vec![Block::Plain(vec![Inline::Note(vec![])])]),
    );
    let mut refloc_sec = WriterOptions::default();
    refloc_sec.reference_location = ReferenceLocation::EndOfSection;
    assert_eq!(
        render(
            "markdown_strict",
            Pandoc {
                meta: meta_note,
                blocks: vec![],
            },
            refloc_sec,
        ),
        "[1]"
    );

    // Multi-Plain cells choose multiline tables; 1-column vs 2-column blank lines and wrap=preserve.
    let table_multi_plain = Block::Table(Box::new(Table {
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
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![
                    Cell {
                        content: vec![Block::Plain(vec![text("a")]), Block::Plain(vec![text("b")])],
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
        write("markdown", vec![table_multi_plain]),
        "  --- --\n  a   \n      \n  b   \n\n  --- --"
    );
    let table_1col_plain = Block::Table(Box::new(Table {
        col_specs: vec![ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }]
        .into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![Cell {
                    content: vec![Block::Plain(vec![text("a")]), Block::Plain(vec![text("b")])],
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        write("markdown", vec![table_1col_plain]),
        "  ---\n  a\n  b\n\n  ---"
    );
    let table_grid_preserve = Block::Table(Box::new(Table {
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(0.2),
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(0.2),
            },
        ]
        .into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![
                    Cell {
                        content: vec![
                            Block::Para(vec![
                                text("alpha"),
                                Inline::Space,
                                text("beta"),
                                Inline::Space,
                                text("gamma"),
                            ]),
                            para("d"),
                        ],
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
    let mut wrap_preserve = WriterOptions::default();
    wrap_preserve.wrap_text = WrapOption::WrapPreserve;
    assert_eq!(
        render(
            "markdown",
            document(vec![table_grid_preserve]),
            wrap_preserve,
        ),
        "+-------------+-------------+\n| alpha beta  |             |\n| gamma       |             |\n|             |             |\n| d           |             |\n+-------------+-------------+"
    );

    // Plain extensions (+raw_html-strikeout, +emoji, +mark, +alerts, implicit figure refs) and spanned grid min width.
    assert_eq!(
        write(
            "plain+raw_html-strikeout+emoji+mark",
            vec![Block::Para(vec![
                Inline::Strikeout(vec![text("x")]),
                Inline::Space,
                Inline::span(
                    Attr::new(
                        "",
                        vec!["emoji".into()],
                        vec![("data-emoji".into(), "smile".into())]
                    ),
                    vec![text("s")],
                ),
                Inline::Space,
                Inline::span(Attr::new("", vec!["mark".into()], vec![]), vec![text("m")]),
            ])]
        ),
        "<s>x</s> :smile: ==m=="
    );
    assert_eq!(
        write(
            "plain+alerts",
            vec![Block::div(
                Attr::new("", vec!["note".into()], vec![]),
                vec![
                    Block::div(Attr::new("", vec!["title".into()], vec![]), vec![para("T")]),
                    para("b"),
                ],
            )]
        ),
        "> [!NOTE]\n> b"
    );
    let mut ref_plain = WriterOptions::default();
    ref_plain.reference_links = true;
    assert_eq!(
        render(
            "plain",
            document(vec![Block::figure(
                Attr::default(),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![text("cap")])],
                },
                vec![Block::Plain(vec![Inline::image(
                    Attr::default(),
                    vec![text("cap")],
                    Target::new("f.png", ""),
                )])],
            )]),
            ref_plain,
        ),
        "[cap]\n\n  [cap]: f.png"
    );
    let spanned_grid = Block::Table(Box::new(Table {
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(0.1),
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(0.1),
            },
        ]
        .into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![Cell {
                    col_span: 2,
                    content: vec![Block::Plain(vec![text(&"a".repeat(30))])],
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        write("markdown", vec![spanned_grid]),
        format!(
            "+{}+\n| {}    |\n+{}+",
            "-".repeat(35),
            "a".repeat(30),
            "-".repeat(35)
        )
    );
    // CommonMark heading with LineBreak + attrs, old_dashes, and whitespace in URLs.
    assert_eq!(
        write(
            "commonmark_x",
            vec![Block::header(
                1,
                Attr::new("h1", vec![], vec![]),
                vec![text("Title"), Inline::LineBreak, text("Two")],
            )]
        ),
        "Title\\\nTwo {#h1}\n======"
    );
    assert_eq!(
        write("markdown+old_dashes", vec![para("a\u{2014}b\u{2013}c")]),
        "a--b-c"
    );
    assert_eq!(
        write("plain+smart+old_dashes", vec![para("a\u{2014}b\u{2013}c")]),
        "a--b-c"
    );
    assert_eq!(
        write(
            "markdown",
            vec![Block::Para(vec![Inline::link(
                Attr::default(),
                vec![text("x")],
                Target::new("a\tb", ""),
            )])]
        ),
        "[x](<a\tb>)"
    );
}
