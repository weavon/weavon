use super::*;

#[test]
fn preserved_soft_break_escapes_heading_openers_like_pandoc_314() {
    let para_heading = ast! { Para["intro" SoftBreak "# Heading"] };
    let mut preserve = WriterOptions::default();
    preserve.wrap_text = WrapOption::WrapPreserve;
    assert_rows! { render:
        "markdown-blank_before_header", document(para_heading.clone()), preserve.clone()
            => "intro\n\\# Heading";
        "markdown", document(para_heading.clone()), preserve.clone() => "intro\n\\# Heading";
        "markdown", document(para_heading.clone()), WriterOptions::default() => "intro \\# Heading";
        "markdown", document(ast! { Para["intro" SoftBreak "#Heading"] }), preserve.clone()
            => "intro\n#Heading";
        "markdown-space_in_atx_header", document(ast! { Para["intro" SoftBreak "#Heading"] }),
            preserve.clone()
            => "intro\n\\#Heading";
        "markdown", document(ast! { Para["intro" SoftBreak "-" _ "item"] }), preserve
            => "intro\n- item";
    }
}

#[test]
fn markua_writer_matches_pandoc_314_rules() {
    // Aside and blurb divs (blurb takes precedence over aside).
    assert_rows! { write("markua"):
        ast! { Div {"i" "aside"} [Para["a"] Para["b"]] Div {"" "aside" "blurb"} [Para["c"]] }
            => "A> a\nA>\nA> b\n\nB> c";
        // Double-dash escaping and line-start ordered marker dropping.
        ast! { Para["a--b --- //"] Para["1." _ "kept"] } => "a~-~-b ~-~-- ~/~/\n\nkept";
        // Spans, inline code attributes, and quoted title/alt/caption keys.
        ast! { Para[Span {"s1" "c"} ["sp"] _ Code {"c1" "py", "title" = "ti"} "x"]
            CodeBlock {"" "py", "caption" = "cap"} "code" }
            => "`sp`{id: s1, class: c} `x`{id: c1, class: py, title: \"ti\"}\n\n{class: py, caption: \"cap\"}\n```\ncode\n```";
        // Display math uses 3 backticks; inline math before digits needs no HTML comment.
        ast! { Para[Math InlineMath "x" "5" Math DisplayMath "```\na\n```"] }
            => "`x`$5\n\n{format: latex}\n```\n```\na\n```\n```";
    }
    // Setext headers, empty setext header, and TOC bullets.
    let mut setext = WriterOptions::default();
    setext.setext_headers = true;
    assert_rows! { render("markua"):
        document(ast! { Header 1 {"h1"} ["Hi"] Header 1 {"h2"} [] }), setext
            => "Hi{id: h1}\n==\n\n{id: h2}";
    }
    // Image reference links and figure with blurb class.
    let mut reflinks = WriterOptions::default();
    reflinks.reference_links = true;
    assert_rows! {
        render("markua", document(ast! { Plain[Image[] -> "f.png"] }), reflinks)
            => "![](f.png)\n\n  [1]: f.png";
        write("markua", vec![Block::figure(Attr::new("", vec!["blurb".into()], vec![]),
            Caption { short: None, long: ast! { Plain["cap"] }, }, ast! { Para["body"] })])
            => "B> body\nB>\nB> cap";
    }
}

#[test]
fn delimited_edge_peeling_headings_code_blocks_and_notes_match_pandoc_314() {
    // Line breaks and multi-spaces peeled outside delimiters.
    assert_rows! { write:
        "markdown", ast! { Para["p" Strong["a" LineBreak] "q"] } => "p**a\\**\nq";
        "markdown", ast! { Para["p" Superscript[LineBreak] "q"] } => "p^\\^\nq";
        "markdown", ast! { DefinitionList[[Strong[_ SoftBreak]] ([])] } => "  ****\n\n: ";
        // Heading spaces, LineBreak hoisting, level 0, and mmd_header_identifiers.
        "markdown", ast! { Header 1 [Emph[_]] Header 3 [Underline[LineBreak]] Header 0 ["hi"] }
            => "#  **\n\n###  []{.underline}\n\n hi";
        "markdown+mmd_header_identifiers", ast! { Header 5 {"", "alt" = "x"} []
            Header 5 {"myid" "c"} ["hi"] }
            => "#####  []\n\n##### hi [myid]";
    }
    let mut pre = WriterOptions::default();
    pre.identifier_prefix = "p-".into();
    assert_rows! {
        render("markdown_mmd", document(ast! { Header 1 {"myid"} ["Hi"] }), pre) => "# Hi [myid]";
        write("commonmark", ast! { Header 1 [Strong[LineBreak]] }) => "**\\**\n=====";
        // Fenced code block preserves newlines; indented code block trims empty/trailing newlines.
        write("markdown", ast! { CodeBlock {"" "py"} "\n" CodeBlock "\n\n" }) => "``` py\n\n```";
    }
    // Note marker padding and continuation indent follow tab_stop.
    let mut tab8 = WriterOptions::default();
    tab8.tab_stop = 8;
    assert_rows! { render("markdown"):
        document(ast! { Para["a" Note[Para["x"] Para["y"]]] }), tab8
            => "a[^1]\n\n[^1]:   x\n\n        y";
    }
    // Subscript under --ascii skips Unicode subscript mapping as Pandoc does.
    let mut ascii = WriterOptions::default();
    ascii.prefer_ascii = true;
    assert_rows! { render("plain"): document(ast! { Para[Subscript["2"]] }), ascii => "²"; }
}

#[test]
fn html_links_tag_wrapping_and_yaml_metadata_match_pandoc_314() {
    use weavon_ast::Meta;
    // HTML link fallback uses the HTML writer for inner content and forwards logs.
    let link_doc = document(ast! {
        Para[Link {"myid" "cls", "k" = "v"} [Emph["hi"]] -> ("https://example.com", "tit")]
    });
    assert_eq!(
        render("gfm", link_doc, WriterOptions::default()),
        "<a href=\"https://example.com\" id=\"myid\" class=\"cls\" data-k=\"v\"\ntitle=\"tit\"><em>hi</em></a>"
    );
    let mut pre = WriterOptions::default();
    pre.identifier_prefix = "pre-".into();
    assert_rows! { render("gfm"):
        document(ast! { Para[Link {"myid"} ["hi"] -> "https://example.com"] }), pre
            => "<a href=\"https://example.com\" id=\"pre-myid\">hi</a>";
    }
    // Warnings from HTML link fallback are forwarded; markdown_strict emits twice.
    let math_link = document(ast! {
        Para[Link {"myid"} [Math InlineMath "\\badcmd{"] -> "https://example.com"]
    });
    let (_, gfm_logs) = render_with_logs("gfm", math_link.clone(), WriterOptions::default());
    assert_eq!(gfm_logs.len(), 1);
    let (_, strict_logs) = render_with_logs("markdown_strict", math_link, WriterOptions::default());
    assert_eq!(strict_logs.len(), 2);

    // HTML div and span tags keep `<tag first-attr` together and wrap between later attributes.
    let mut col15 = WriterOptions::default();
    col15.columns = 15;
    let div_doc = document(ast! {
        Div {"myid" "c1" "c2", "align" = "left", "foo:bar" = "1"} [Para["hi"]]
    });
    assert_rows! { render:
        "gfm", div_doc.clone(), col15.clone()
            => "<div id=\"myid\"\nclass=\"c1 c2\"\ndata-align=\"left\"\nfoo:bar=\"1\">\n\nhi\n\n</div>";
        "markdown_mmd", div_doc, col15
            => "<div id=\"myid\"\nclass=\"c1 c2\"\nmarkdown=\"1\"\ndata-align=\"left\"\nfoo:bar=\"1\">\n\nhi\n\n</div>";
    }
    let span_doc = document(ast! {
        Para[text(&"x".repeat(50)) _ Span {"myid" "c1" "c2", "k" = "v"} ["hi"]]
    });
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
    meta.0
        .insert("lead_dash".into(), MetaValue::MetaInlines(ast! { _ "-" }));
    meta.0.insert(
        "lead_dash_sp".into(),
        MetaValue::MetaInlines(ast! { _ "-" _ }),
    );
    meta.0.insert(
        "split_true".into(),
        MetaValue::MetaInlines(ast! { "t" "rue" }),
    );
    meta.0
        .insert("trail_num".into(), MetaValue::MetaInlines(ast! { "1.0" _ }));
    meta.0
        .insert("bare_num".into(), MetaValue::MetaInlines(ast! { "1.0" }));
    let mut standalone = WriterOptions::default();
    let tpl_src = weavon_data::default_template("markdown").unwrap_or_else(|| unreachable!());
    let tpl = weavon_templates::Template::compile("markdown", tpl_src, 64, &mut |_| Err("no"))
        .unwrap_or_else(|_| unreachable!());
    standalone.template = Some(tpl);
    let yaml_out = render(
        "markdown",
        Pandoc {
            meta,
            blocks: ast! { Para["b"] },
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
        blocks: ast! { Para["b"] },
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
    use weavon_ast::Alignment;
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
    assert_rows! { write("markdown-simple_tables-multiline_tables-pipe_tables+grid_tables"):
        vec![make_table(vec![Alignment::AlignDefault], vec![], vec![], ast! { Plain["cap"] })]
            => ": cap";
    }
    assert_rows! { write("markdown"):
        vec![make_table(vec![Alignment::AlignDefault, Alignment::AlignDefault],
            vec![vec![vec![], vec![]]], vec![vec![ast! { Para["a"] Para["b"] },
            ast! { Para["c"] }]], vec![])]
            => "+---+---+\n|   |   |\n+===+===+\n| a | c |\n|   |   |\n| b |   |\n+---+---+";
        vec![make_table(vec![Alignment::AlignDefault], vec![vec![vec![]]],
            vec![vec![ast! { Plain["a"] }]], vec![])]
            => "  ---\n  a\n  ---";
        vec![make_table(vec![Alignment::AlignDefault], vec![vec![ast! { Plain["h"] }]],
            vec![vec![vec![]], vec![ast! { Plain["a"] }]], vec![])]
            => "  h\n  ---\n  a";
        // Tables inside list items: only headed simple tables break onto the next line.
        ast! { BulletList[[make_table(vec![Alignment::AlignDefault], vec![],
            vec![vec![ast! { Plain["a"] }]], vec![])]] }
            => "- ---\n    a\n    ---";
        ast! { BulletList[[make_table(vec![Alignment::AlignDefault],
            vec![vec![ast! { Plain["h"] }]], vec![vec![ast! { Plain["a"] }]], vec![])]] }
            => "- \n    h\n    ---\n    a";
    }

    // Pipe tables preserve multiline cells under --wrap=preserve and keep space padding.
    let mut preserve = WriterOptions::default();
    preserve.wrap_text = WrapOption::WrapPreserve;
    assert_rows! { render("gfm"):
        document(vec![make_table(vec![Alignment::AlignDefault, Alignment::AlignRight],
            vec![vec![ast! { Plain["h1"] }, ast! { Plain["h2"] }]],
            vec![vec![ast! { Plain["a" SoftBreak "b"] }, ast! { Plain["c"] }]], vec![])]), preserve
            => "| h1  |  h2 |\n|-----|----:|\n| a   \n b    |   c |";
    }
    assert_rows! { write:
        // Definition lists (fallback, plain, raw block tight), nested tight lists, ordered code block.
        "gfm", ast! { DefinitionList[["t" _] ([Para["d"]])] } => "t  \nd";
        "plain", ast! { DefinitionList[["term"] ([Para["def1"]] [Para["def2"]])] }
            => "term\n\n  def1\n\n  def2";
        "markdown", ast! { DefinitionList[["t"] ([RawBlock "html" "<i>" Para["a"]])] }
            => "t\n\n: <i>\n  a";
        "markdown", ast! { BulletList[[Plain["a"] BulletList[[Plain["b"]]]]] } => "- a\n  - b";
        "markdown+four_space_rule", ast! { OrderedList (1 Decimal Period) [[CodeBlock "x"]] }
            => "1.     x";
    }

    // hard_line_breaks disables wrapping in non-plain formats and HTML fallbacks.
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    assert_rows! { render:
        "markdown+hard_line_breaks", document(ast! { Para["alpha" _ "beta" _ "gamma" _ "delta"] }),
            col20.clone()
            => "alpha beta gamma delta";
        "gfm+hard_line_breaks", document(ast! { Para[Link {"id" "cls", "k" = "v"}
            ["alpha" _ "beta"] -> "https://example.com"] }), col20
            => "<a href=\"https://example.com\" id=\"id\" class=\"cls\" data-k=\"v\">alpha beta</a>";
    }

    // ReferenceLocation::EndOfSection keeps block_spacing between blocks.
    let mut refloc_sec = WriterOptions::default();
    refloc_sec.reference_location = ReferenceLocation::EndOfSection;
    assert_rows! { render("markdown_strict"):
        document(ast! { Plain["a"] Plain["b"] Header 1 {"h"} ["H"] Plain["c"] }), refloc_sec
            => "a\n\nb\n\n# H\n\nc";
    }
    assert_rows! { write:
        // Escaping (@ex), AuthorInText suffix spaces, plain+gutenberg math, plain extensions.
        "markdown", ast! { Para["(@ex)" _ "text"] } => "\\(@ex\\) text";
        "markdown", ast! { Para[(Inline::cite(vec![Citation { id: "foo".into(), prefix: vec![],
            suffix: ast! { _ "p. 1" }, mode: CitationMode::AuthorInText, note_num: 0, hash: 0, }],
            vec![]))] }
            => "@foo [ p. 1]";
        "plain+gutenberg", ast! { Para[Math InlineMath "x + y"] } => "x\u{2005}+\u{2005}y";
    }
    let (plain_ext_out, plain_ext_logs) = render_with_logs(
        "plain+footnotes+backtick_code_blocks+raw_attribute+literate_haskell",
        document(ast! {
            Header 1 ["H"]
            CodeBlock {"" "py"} "x"
            RawBlock "html" "<i>"
            Para["a" Note[Para["n"]]]
        }),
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
    assert_rows! { render("markdown_strict"):
        document(ast! { Para["a" Note[Para["x"] Para["y"]]] }), tab8 => "a[1]\n\n[1]   x\n\ny";
    }
    let mut reflinks = WriterOptions::default();
    reflinks.reference_links = true;
    assert_rows! { render:
        "markdown", document(ast! { Para[Link["a"] -> ("", "tit")] }), reflinks.clone()
            => "[a]\n\n  [a]:  \"tit\"";
        "markdown-shortcut_reference_links", document(ast! { Para[Link["a"] -> "https://x.test" _
            Link["b"] -> "https://x.test"] }), reflinks.clone()
            => "[a][] [b][a]\n\n  [a]: https://x.test";
    }
    let mut toc_ref = reflinks;
    toc_ref.table_of_contents = true;
    assert_rows! { render("markdown"):
        document(ast! { Header 1 {"h"} [Link["L"] -> "https://a.test"] }), toc_ref
            => "# [L][1] {#h}\n\n  [L]: #h {#toc-h}\n  [1]: https://a.test";
    }
    assert_rows! { write:
        // Wikilink image, plain alt==url image, Markua figure/span, alerts, div fallback & raw html.
        "markdown+wikilinks_title_after_pipe", ast! { Para[Image {"" "wikilink"}
            ["cap"] -> "img.png"] }
            => "![[img.png|cap]]";
        "plain", ast! { Para[Image["a.png"] -> "a.png"] } => "[]";
        "markua", vec![Block::figure(Attr::default(),
            Caption { short: None, long: ast! { Plain["cap"] }, }, ast! { Para["body"] })]
            => "body\n\ncap";
        "markua", ast! { Para["a" Span {"" "csl-block"} ["b"]] } => "a\n`b`{class: csl-block}";
    }
    let alert_div = Block::div(
        Attr::new("", vec!["note".into()], vec![]),
        ast! { Div {"" "title"} [Para["Note"]] Para["hi"] },
    );
    assert_rows! { write:
        "markdown_mmd+alerts", vec![alert_div.clone()] => "> [!NOTE]\n> hi";
        "markdown+alerts", ast! { Div {"id"} [alert_div] } => "::::: {#id}\n> [!NOTE]\n> hi\n:::::";
        "markdown", ast! { Div {"id"} [RawBlock "html" "<i>\n\n"] } => "::: {#id}\n<i>\n:::";
        "markdown-fenced_divs-native_divs-raw_html", ast! { Div {"id"} [Plain["a"]] Plain["b"] }
            => "a\n\nb";
        "markdown-fenced_divs-native_divs+markdown_attribute+markdown_in_html_blocks",
            ast! { Div {"id"} [Para["a"]] }
            => "<div id=\"id\">\n\na\n\n</div>";
    }
}

#[test]
fn round3_tables_escaping_plain_markua_and_refs_match_pandoc_314() {
    use weavon_ast::{Alignment, Meta};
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
    assert_rows! { write("markdown"):
        vec![make_table(Attr::default(), vec![(Alignment::AlignDefault, None),
            (Alignment::AlignDefault, None)], vec![],
            vec![vec![vec![], ast! { Plain["x"] Para["x"] }]], vec![], vec![])]
            => "+---+---+\n|   | x |\n|   |   |\n|   | x |\n+---+---+";
        vec![make_table(Attr::default(), vec![(Alignment::AlignDefault, None),
            (Alignment::AlignRight, None), (Alignment::AlignDefault, None)],
            vec![vec![vec![], vec![], vec![]]], vec![], vec![vec![vec![], vec![], vec![]]], vec![])]
            => "+---+---+---+\n|   |   |   |\n+===+==:+===+\n|   |   |   |\n+===+===+===+";
    }
    // Multiline empty row emits single blank line; nbsp & literal space preserved in simple tables.
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    assert_rows! { render("markdown"):
        document(vec![make_table(Attr::default(), vec![(Alignment::AlignDefault, Some(0.3))],
            vec![], vec![vec![vec![]]], vec![], vec![])]), col20.clone()
            => "  -----\n\n  -----";
    }
    assert_rows! { write:
        "markdown", vec![make_table(Attr::default(), vec![(Alignment::AlignDefault, None)], vec![],
            vec![vec![ast! { Plain["\u{00a0}"] }]], vec![], vec![])]
            => "  ---\n  \u{00a0}\n  ---";
        "plain", vec![make_table(Attr::default(), vec![(Alignment::AlignDefault, None)], vec![],
            vec![vec![ast! { Para[Code " "] }]], vec![], vec![])]
            => "  ---\n   \n  ---";
    }
    assert_rows! { render("gfm"):
        // Table caption attributes wrap via attr_doc; caption trims Space/SoftBreak before LineBreak.
        document(vec![make_table(Attr::new("a:b", vec!["discussion".into()],
            vec![("k".into(), "".into())]), vec![(Alignment::AlignDefault, None)], vec![], vec![],
            vec![], ast! { Plain[_] })]), col20.clone()
            => "|     |\n|-----|\n\n{#a:b .discussion\nk=\"\"}";
    }
    assert_rows! { write:
        "gfm", vec![make_table(Attr::default(), vec![(Alignment::AlignDefault, None)], vec![],
            vec![], vec![], ast! { Para[Code "x" SoftBreak] Para[] })]
            => "|     |\n|-----|\n\n`x`\\";
        // Pipe table collapses consecutive leading BreakingSpace.
        "commonmark_x", vec![make_table(Attr::default(),
            vec![(Alignment::AlignDefault, None), (Alignment::AlignDefault, None)], vec![],
            vec![vec![vec![], ast! { Plain[_ _ Code " "] }]], vec![], vec![])]
            => "|     |       |\n|-----|-------|\n|     |  ` `  |";
        // Escaping: `%` at start, LineBreak inside delimited inline, empty/id emoji span, tight list.
        "markdown", ast! { Para["%" "x"] } => "\\%x";
        "markdown", ast! { Plain[Underline[LineBreak "(@)"]] } => "[\\\n(@)]{.underline}";
        "markdown", ast! { Para[Strikeout[LineBreak "123456789."]] } => "~~\\\n123456789.~~";
        "markdown", ast! { Para[Span {"" "emoji"} [] _ Span {"id" "emoji"} ["x"]] }
            => "[]{.emoji} [x]{#id .emoji}";
        "markdown", ast! { BulletList[[] [BulletList[] Header 3 []]] } => "- \n\n- \n\n  ### ";
    }
    // List separator without raw_html emits `&nbsp;`.
    let bl = Block::BulletList(vec![ast! { Plain["a"] }]);
    assert_rows! { write:
        "markdown-raw_html", vec![bl.clone(), bl] => "- a\n\n&nbsp;\n\n- a";
        // Empty GFM DisplayMath, CommonMark-raw_html RawBlock, CommonMark heading LineBreak.
        "gfm", ast! { Para[Math DisplayMath ""] } => "``` math\n```";
        "commonmark_x-raw_html", ast! { RawBlock "html" "raw\n\n" } => "raw\n&#10;";
        "commonmark_x+hard_line_breaks", ast! { Header 1 [LineBreak] } => "";
        "commonmark_x", ast! { Header 6 {"", "style" = "color:red"} [LineBreak] }
            => "######   {style=\"color:red\"}";
    }

    // Reference links: empty URL + attr, long label + title/attr wrapping, multiline label.
    let mut ref_col20 = col20.clone();
    ref_col20.reference_links = true;
    assert_rows! { render("markdown_phpextra"):
        document(ast! { Para[Link {"", "data-emoji" = "smile"} [] -> ""] }), ref_col20.clone()
            => "[][1]\n\n  [1]:\n  {data-emoji=\"smile\"}";
        document(ast! { LineBlock[[] [Link["https://e.x/a b"] -> ("mailto:p@e.x", "a \"q\"")]] }),
            ref_col20
            => "  \n[https://e.x/a b]\n\n  [https://e.x/a b]:\n    mailto:p@e.x\n    \"a \"q\"\"";
    }
    assert_rows! { write:
        // Doc-level freeze_space_before across transparent wrappers, deflist fallback, plain extensions.
        "plain", ast! { Para[Span[SoftBreak] "+" SoftBreak] Para[SoftBreak SmallCaps["+" SoftBreak]]
            Plain[Subscript[_ ">" _]] }
            => " +\n\n +\n\n_( >)";
        "plain+raw_html+citations+tex_math_single_backslash",
            ast! { Para[Subscript["1"] _ Math DisplayMath "\\alpha" _
            (Inline::cite(vec![Citation { id: "doe".into(), prefix: vec![], suffix: vec![],
            mode: CitationMode::SuppressAuthor, note_num: 1, hash: 0, }], vec![]))] Figure[] }
            => "<sub>1</sub> \\[\\alpha\\] [-@doe]\n\n<figure>\n\n</figure>";
        "plain+four_space_rule", ast! { OrderedList (99 Decimal TwoParens) [[HorizontalRule]] }
            => format!("(99) \n\n    {}", "-".repeat(72));
        // Markua Underline([Note]), Figure Plain+Plain, and alt wrapping.
        "markua", ast! { Para[Underline[Note[]]] } => "*[^2]*\n\n[^1]:\n\n[^2]:";
        "markua", vec![Block::figure(Attr::default(),
            Caption { short: None, long: ast! { Plain["|"] }, }, ast! { Plain["|"] })]
            => "|\n\n|";
    }

    // YAML MetaBlocks([Plain([])]) and MMD title block double blankline.
    let mut meta_plain = Meta::default();
    meta_plain
        .0
        .insert("title".into(), MetaValue::MetaBlocks(ast! { Plain[] }));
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
    meta_div
        .0
        .insert("date".into(), MetaValue::MetaBlocks(ast! { Div[] }));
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
        MetaValue::MetaBlocks(ast! { Plain[Note[]] }),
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
    let table_multi_plain = table! {
        [AlignDefault, AlignDefault], body: vec![row![cell!(ast!(Plain["a"] Plain["b"])),
            cell!(vec![])]]
    };
    assert_eq!(
        write("markdown", vec![table_multi_plain]),
        "  --- --\n  a   \n      \n  b   \n\n  --- --"
    );
    let table_1col_plain =
        table! { [AlignDefault], body: vec![row![cell!(ast!(Plain["a"] Plain["b"]))]] };
    assert_eq!(
        write("markdown", vec![table_1col_plain]),
        "  ---\n  a\n  b\n\n  ---"
    );
    let table_grid_preserve = table! {
        [AlignDefault 0.2, AlignDefault 0.2], body: vec![row![cell!(ast!(Para["alpha" _ "beta" _
            "gamma"] Para["d"])), cell!(vec![])]]
    };
    let mut wrap_preserve = WriterOptions::default();
    wrap_preserve.wrap_text = WrapOption::WrapPreserve;
    assert_rows! {
        render("markdown", document(vec![table_grid_preserve]), wrap_preserve)
            => "+-------------+-------------+\n| alpha beta  |             |\n| gamma       |             |\n|             |             |\n| d           |             |\n+-------------+-------------+";
        // Plain extensions (+raw_html-strikeout, +emoji, +mark, +alerts, implicit figure refs) and spanned grid min width.
        write("plain+raw_html-strikeout+emoji+mark",
            ast! { Para[Strikeout["x"] _ Span {"" "emoji", "data-emoji" = "smile"} ["s"] _
            Span {"" "mark"} ["m"]] })
            => "<s>x</s> :smile: ==m==";
        write("plain+alerts", ast! { Div {"" "note"} [Div {"" "title"} [Para["T"]] Para["b"]] })
            => "> [!NOTE]\n> b";
    }
    let mut ref_plain = WriterOptions::default();
    ref_plain.reference_links = true;
    assert_rows! { render("plain"):
        document(vec![Block::figure(Attr::default(),
            Caption { short: None, long: ast! { Plain["cap"] }, },
            ast! { Plain[Image["cap"] -> "f.png"] })]), ref_plain
            => "[cap]\n\n  [cap]: f.png";
    }
    let spanned_grid = table! {
        [AlignDefault 0.1, AlignDefault 0.1], body: vec![row![cell!(AlignDefault 1 2,
            ast!(Plain[text(&"a".repeat(30))]))]]
    };
    assert_rows! { write:
        "markdown", vec![spanned_grid]
            => format!("+{}+\n| {}    |\n+{}+", "-".repeat(35), "a".repeat(30), "-".repeat(35));
        // CommonMark heading with LineBreak + attrs, old_dashes, and whitespace in URLs.
        "commonmark_x", ast! { Header 1 {"h1"} ["Title" LineBreak "Two"] }
            => "Title\\\nTwo {#h1}\n======";
        "markdown+old_dashes", ast! { Para["a\u{2014}b\u{2013}c"] } => "a--b-c";
        "plain+smart+old_dashes", ast! { Para["a\u{2014}b\u{2013}c"] } => "a--b-c";
        "markdown", ast! { Para[Link["x"] -> "a\tb"] } => "[x](<a\tb>)";
    }
}
