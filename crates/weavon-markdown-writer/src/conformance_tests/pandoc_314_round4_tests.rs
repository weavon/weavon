use super::*;

#[test]
fn round4_tables_inlines_raw_refs_and_escapes_match_pandoc_314() {
    use weavon_ast::Meta;
    use weavon_core::ReferenceLocation;

    // 1. freeze_space_before inside delimited inlines, headings, and multi-word code tokens.
    assert_rows! { write:
        "markdown", ast! { BulletList[[Para[Strikeout[_ "2)" _]]]] } => "- ~~ 2)~~";
        "markdown", ast! { Para[Emph[SoftBreak "1." _]] } => "* 1.*";
        "plain", ast! { Plain[SoftBreak Code "> ~" _] } => " > ~";
        "plain", ast! { Header 4 [Subscript[_ ">" _]] } => "_( >)";
        "markua", ast! { Para[Underline[SoftBreak "*" SoftBreak]] } => "* **";
    }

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
    let rel_span = table! {
        [AlignDefault, AlignDefault 0.5, AlignDefault],
            body: vec![row![cell!(AlignDefault 1 2, vec![]), cell!(vec![])]]
    };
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
    let underline_lb_table =
        table! { [AlignDefault], body: vec![row![cell!(ast!(Para[Underline[LineBreak]]))]] };
    assert_rows! { write:
        "gfm", vec![underline_lb_table]
            => "<table>\n<tbody>\n<tr>\n<td><p><u><br />\n</u></p></td>\n</tr>\n</tbody>\n</table>";
        "commonmark", ast! { Header 3 [Note[Figure[Para[LineBreak]]]] }
            => "### [1]\n\n[1]\n<figure>\n<p> </p>\n</figure>";
    }

    // 4. Pipe table unpadded consecutive spaces, separate separator threshold, and 0-column tables.
    let mut col2 = WriterOptions::default();
    col2.columns = 2;
    let sp2_table = table! { [AlignDefault], body: vec![row![cell!(ast!(Plain["a" _ _ "b"]))]] };
    assert_eq!(
        render("gfm", document(vec![sp2_table]), col2),
        "|  |\n|----|\n| a  b |"
    );
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    let rel_pipe = table! {
        [AlignDefault 0.5], body: vec![row![cell!(ast!(Plain[text(&"x".repeat(19))]))]]
    };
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
            long: ast! { Plain["cap"] },
        },
        ..Table::default()
    }));
    assert_rows! { write:
        "markdown", vec![zero_col.clone()] => "  : cap";
        "gfm", vec![zero_col] => "||\n||\n\ncap";
        // 5. Task list breaks & Div spacing, LineBlock line 0 escape, caption trailing space, bang+Span.
        "markdown", ast! { BulletList[[Plain["\u{2610}" _ LineBreak "+"]]] } => "- [ ] \\\n  \\+";
        "markdown", ast! { BulletList[[Plain["\u{2610}"] Div[]]] } => "- [ ]\n\n  ::: {}\n  :::";
        "gfm", ast! { LineBlock[["+"] []] } => "\\+\\";
        "gfm", ast! { table!([AlignDefault], caption: ast!(Para[LineBreak] Para[])) }
            => "|     |\n|-----|\n\n\\\n\\";
        "markdown", ast! { Para["!!" Span[]] } => "!\\!";
        "plain", ast! { Para["!" Link["a"] -> "u"] } => "\\!a";
        // 6. Emoji span with non-Str child, empty indented CodeBlock, Figure dedup & list spacing.
        "markdown", ast! { Plain[Span {"" "emoji"} [_]] } => "[ ]{.emoji}";
        "commonmark", ast! { BulletList[[CodeBlock "" Plain["x"]]] } => "- \n\n  x";
        "commonmark_x-raw_html", ast! { Figure {"" "figure"} [] } => "::: {.figure}\n:::";
        "plain", ast! { BulletList[[Figure[Plain[]] Plain["x"]]] } => "- \n  x";
        // 7. SmallCaps/Gutenberg math, RawBlock empty & markdown trimming, OrderedList start=0.
        "plain", ast! { Plain[SmallCaps[Math InlineMath "\\frac{1}{2}"]] } => "$\\frac{1}{2}$";
        "plain+gutenberg", ast! { Header 1 [Math DisplayMath "a\nb"] } => "\n\n_a__b_";
        "markdown_strict", ast! { RawBlock "markdown" "<i>\n\n" } => "<i>";
        "markdown", ast! { RawBlock "html" "</p>" CodeBlock "\ncode" } => "</p>\n\n\n    code";
        "markdown", ast! { Para["p"] RawBlock "markdown" "\n" Para["a"] } => "p\n\n\na";
        "markdown_strict", ast! { BlockQuote[RawBlock "html" "" Para["x"]] } => "> \n> x";
        "plain", ast! { RawBlock "plain" "" CodeBlock "x = 1" } => "\n    x = 1";
        "markdown_strict+fancy_lists", ast! { OrderedList (0 UpperAlpha TwoParens) [[]] } => "(A) ";
    }

    // 8. Reference links: whitespace label, EndOfSection inside Note, plain+link_attributes.
    let mut ref_sec = WriterOptions::default();
    ref_sec.reference_links = true;
    ref_sec.reference_location = ReferenceLocation::EndOfSection;
    assert_rows! { render("markdown_mmd+definition_lists"):
        document(ast! { Para[Link[] -> "page" Note[Header 6 []]] }), ref_sec
            => "[][1][^1]\n\n[^1]:\n\n      [1]: page\n\n    ###### ";
    }
    let mut ref_opts = WriterOptions::default();
    ref_opts.reference_links = true;
    assert_rows! { render:
        "commonmark+wikilinks_title_after_pipe-raw_html",
            document(ast! { Para[Image {"" "wikilink"}
            [SoftBreak] -> ("http://e.x/i.png", "ti")] }), ref_opts.clone()
            => "![[http://e.x/i.png| ]]\n\n  [1]: http://e.x/i.png \"ti\"";
        "plain+link_attributes", document(ast! { Para[Link {"id" "c"} ["a"] -> "u"] }), ref_opts
            => "a\n\n  [a]: u {#id .c}";
    }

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
    assert_rows! { render("markdown-yaml_metadata_block"):
        Pandoc { meta: meta_bad_auth, blocks: vec![], }, stand_md => "% \n% \n% \n\n";
    }
    assert_rows! { write:
        "markdown", vec![para("@{foo}")] => "\\@{foo}";
        "markdown", ast! { Para["@." _ "x"] Para["(@_a)" _ "x"] Para["(@a--b)" _ "x"] }
            => "@\\. x\n\n\\(@_a\\) x\n\n(@a\\--b) x";
        "plain+four_space_rule", ast! { DefinitionList[["term"] ([Plain["def"]])] }
            => "term\n    def";
    }
    let mut col15 = WriterOptions::default();
    col15.columns = 15;
    assert_rows! {
        render("plain", document(ast! { Para["aaaaaaaaaa" _ "word" _ Code "1" "." _ "x"] }), col15)
            => "aaaaaaaaaa word\n1. x";
        // 10. Round 5 fixes: plain code marker, Figure wikilink, commonmark wikilink ref label,
        // Markua unwrapped ref label, list separator + newline CodeBlock, TOC base level,
        // plain+markdown_attribute HTML raw block, plain+fenced_divs figure, grid explicit <= 3 cols.
        write("plain", ast! { Para[SoftBreak Code "1. ]" _] }) => "1. ]";
        write("markdown+wikilinks_title_before_pipe",
            ast! { Figure[Plain[Image {"" "wikilink"} [] -> ("f.png", "ti")]] })
            => "![[|f.png]]";
    }
    let mut ref_opts2 = WriterOptions::default();
    ref_opts2.reference_links = true;
    assert_rows! { render("commonmark+wikilinks_title_after_pipe-raw_html"):
        document(ast! { Para[Image {"" "wikilink"} [LineBreak] -> ("http://e.x/i.png", "ti")] }),
            ref_opts2.clone()
            => "![[http://e.x/i.png| ]]\n\n  [\\\n  ]: http://e.x/i.png \"ti\"";
    }
    let long_alt = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore";
    assert_rows! { render("markua"):
        document(ast! { Plain[Image[_ text(long_alt)] -> "f.png"] }), ref_opts2
            => format!("{{alt: \"\n{long_alt}\"}}\n![](f.png)\n\n  [{long_alt}]:\n    f.png");
    }
    assert_rows! { write:
        "markdown", ast! { OrderedList[] CodeBlock "\n" } => "<!-- -->\n\n";
        "plain+markdown_attribute", ast! { RawBlock "html" "<!-- c -->" } => "<!-- c -->";
        "plain+fenced_divs", ast! { Figure[] } => "::: figure\n:::";
    }
    let mut col20 = WriterOptions::default();
    col20.columns = 20;
    assert_rows! { render("markdown-multiline_tables"):
        document(ast! { table!([AlignDefault 0.15],
            body: vec![row![cell!(AlignCenter 1 1, ast!(Plain[_ SoftBreak]))]]) }), col20
            => "+----+\n|    |\n+----+";
    }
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
    assert_rows! {
        render("markdown", document(ast! { Header 2 [] }), toc_opts)
            => "- [1]{.toc-section-number}\n\n## \n";
        write("gfm", ast! { Para["123456789." "x"] }) => "123456789.x";
        write("gfm", ast! { DefinitionList[[Emph[SoftBreak "A." SoftBreak]] ([])] }) => "* A.*  ";
    }
    let mut setext_preserve = WriterOptions::default();
    setext_preserve.wrap_text = weavon_core::WrapOption::WrapPreserve;
    setext_preserve.setext_headers = true;
    assert_rows! {
        render("gfm", document(ast! { Header 1 [SoftBreak] }), setext_preserve) => "";
        // 11. Seed 101 rare cases: HTML link in heading, meta notes under EndOfBlock,
        // Figure fallback in list, MMD title block key order & blank lines, pipe cell WrapPreserve.
        write("markdown_strict", ast! { Header 1 [Link {"" "email"} [LineBreak] -> "#frag"] })
            => "# <a href=\"#frag\" class=\"email\"> </a>";
    }
    let mut meta_note = Meta::default();
    meta_note
        .0
        .insert("flag".into(), MetaValue::MetaInlines(ast! { Note[] }));
    meta_note
        .0
        .insert("title".into(), MetaValue::MetaBlocks(vec![]));
    let mut refloc_block = WriterOptions::default();
    refloc_block.reference_location = ReferenceLocation::EndOfBlock;
    assert_rows! {
        render("markdown_strict", Pandoc { meta: meta_note, blocks: vec![], }, refloc_block)
            => "[1]";
        write("markdown_mmd-raw_html", ast! { BulletList[[Figure[Plain[]] Para["x"]]] })
            => "- \n  x";
    }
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
        MetaValue::MetaBlocks(ast! { Div[Plain[]] }),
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
    assert_rows! { render("markdown_phpextra"):
        document(ast! { table!([AlignRight], head: vec![row![cell!(AlignCenter 1 1,
            ast!(Plain[SoftBreak "x"]))]]) }), wrap_pres
            => "|   x |\n|----:|";
    }

    // 12. Pipe table alignment padding with leading space/SoftBreak under wrap=preserve.
    let mut wrap_pres2 = WriterOptions::default();
    wrap_pres2.wrap_text = weavon_core::WrapOption::WrapPreserve;
    assert_rows! {
        write("gfm", ast! { table!([AlignDefault], body: vec![row![cell!(ast!(Plain[_ "<"]))]]) })
            => "|     |\n|-----|\n|  \\< |";
        render("gfm", document(ast! { table!([AlignLeft],
            head: vec![row![cell!(ast!(Plain[SoftBreak "x"]))]]) }), wrap_pres2)
            => "|     \n x    |\n|:----|";
    }

    // 13. Literate Haskell ATX heading warning preserves literal spaces in Str.
    {
        let writer = crate::writer("markdown").unwrap();
        let mut opts = WriterOptions::default();
        opts.extensions = FormatSpec::parse("markdown+literate_haskell")
            .extensions()
            .unwrap();
        let mut ctx = Context::pure();
        let Output::Text(lhs_out) = writer
            .write(&document(ast! { Header 1 [" "] }), &opts, &mut ctx)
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
    assert_rows! { write:
        "markdown", ast! { table!([AlignDefault 0.15, AlignDefault, AlignDefault],
            body: vec![row![cell!(AlignRight 1 2, vec![]), cell!(vec![])],
            row![cell!(AlignLeft 1 1, vec![]), cell!(AlignLeft 1 1, ast!(Para["&copy;" _])),
            cell!(vec![])]]) }
            => "+---------+---------+---+\n|                   |   |\n+---------+---------+---+\n|         | \\&copy; |   |\n+---------+---------+---+";
        // 15. Grid table cell keeps trailing blank lines from RawBlock.
        "markdown", ast! { table!([AlignDefault, AlignDefault],
            head: vec![row![cell!(ast!(RawBlock "latex" "raw\n\n")), cell!(vec![])]]) }
            => "+-----+---+\n| raw |   |\n|     |   |\n+=====+===+";
        // 16. Figure image with existing alt attribute avoids duplicate alt; empty alt="" is replaced.
        "markdown", ast! { Figure[Plain[Image {"", "alt" = "altx"} ["x"] -> ("f.png", "fig:t")]] }
            => "![](f.png \"t\"){alt=\"altx\"}";
        "markdown-link_attributes", ast! { Figure[Plain[Image {"", "alt" = ""}
            ["x"] -> ("f.png", "fig:t")]] }
            => "<img src=\"f.png\" title=\"t\" alt=\"x\" />";
        // 17. Non-implicit Figure fallback delegates to div (blank line when empty, Plain-before-caption spacing).
        "gfm-raw_html", ast! { BulletList[[Figure[] Para["x"]]] } => "- \n\n  x";
        "plain+native_divs", ast! { DefinitionList[[]
            ([(Block::figure(Attr::default(), Caption { short: None, long: ast! { Plain[] }, },
            ast! { Plain["x"] }))])] }
            => "  <div class=\"figure\">\n\n  x\n  <div class=\"caption\">\n\n  </div>\n\n  </div>";
    }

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
    assert_rows! {
        render("markua", document(ast! { Header 3 [] OrderedList (10 DefaultStyle OneParen)
            [[Header 1 []]] }), toc_opts)
            => "* `0.0.1`{class: toc-section-number}\n\n### \n\n10) \n    # \n";
        // 19. Fenced div with empty class name omits trailing space; unwrapped sourceCode div still increments fence depth.
        write("markdown", ast! { Div {"" ""} [] }) => ":::\n:::";
        write("markdown", ast! { Div[Div {"" "sourceCode"}
            [CodeBlock {"" "sourceCode"} "print(1)"]] })
            => ":::: {}\n``` sourceCode\nprint(1)\n```\n::::";
    }

    // 20. AuthorInText citation suffix breaks after semicolon before following citations.
    let mut narrow_cite = WriterOptions::default();
    narrow_cite.columns = 15;
    assert_rows! { render("markdown"):
        document(ast! { Para["word" _ (Inline::cite(
            vec![weavon_ast::Citation { id: "alpha_key".into(), prefix: vec![],
            suffix: ast! { "p." _ "1" }, mode: weavon_ast::CitationMode::AuthorInText, note_num: 1,
            hash: 0, }, weavon_ast::Citation { id: "beta_key".into(), prefix: vec![],
            suffix: vec![], mode: weavon_ast::CitationMode::SuppressAuthor, note_num: 1, hash: 0,
            }], vec![]))] }), narrow_cite
            => "word @alpha_key\n[p. 1;\n-@beta_key]";
    }

    // 21. HTML <img> fallback inside a reference link keeps the HTML tag as the reference label.
    let mut ref_opts = WriterOptions::default();
    ref_opts.reference_links = true;
    assert_rows! {
        render("commonmark", document(ast! { Plain[Link[Image {"a:b"}
            [] -> ("i.png", "a \"q\"")] -> "a b.html"] }), ref_opts)
            => "[<img src=\"i.png\" title=\"a &quot;q&quot;\" id=\"a:b\" />]\n\n  [<img src=\"i.png\" title=\"a &quot;q&quot;\" id=\"a:b\" />]: <a b.html>";
        // 22. Underline falling back to emphasis cancels directly nested Emph, matching Pandoc.
        write("markua", ast! { Para[Underline[Emph["a"]]] }) => "a";
        write("markua", ast! { LineBlock[[] [Underline[Emph[]]]] }) => "";
    }

    // 23. Pandoc title block keeps author lines unwrapped (preserving trailing spaces).
    let mut meta_author_sp = Meta::default();
    meta_author_sp
        .0
        .insert("author".into(), MetaValue::MetaInlines(ast! { _ }));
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
        MetaValue::MetaBlocks(ast! { DefinitionList[[] ([Plain[]] [])] HorizontalRule }),
    );
    assert_rows! { render("markdown_mmd"):
        Pandoc { meta: meta_mmd_dl, blocks: vec![], }, stand_pandoc
            => "DOI: \n  .\n  : \n  : \n  .\n  .\n  .\n  ------------------------------------------------------------------------\n\n";
    }
    assert_rows! { write:
        // 25. Line-start `%` is only escaped when both pandoc_title_block and all_symbols_escapable are on.
        "markdown-all_symbols_escapable", ast! { Para["%"] } => "%";
        "markdown", vec![para("%")] => "\\%";
        // 26. Figure div fallback moves class `figure` to the front and deduplicates it.
        "markdown-raw_html", ast! { Figure {"" "note" "figure"} [] } => "::: {.figure .note}\n:::";
        // 27. HTML <img> fallback uppercases alt text inside Gutenberg H1 and SmallCaps.
        "plain+raw_html+gutenberg", ast! { Header 1 [Image {"", "start" = "3"}
            ["x"] -> ("a b.jpg", "fig:cap")] }
            => "\n\n<img src=\"a b.jpg\" title=\"fig:cap\" start=\"3\" alt=\"X\" />";
    }

    // 28. Plain titleblock collapses leading Space on author while YAML literal block wraps leading SoftBreak before >=72-char word.
    let long80 = "a".repeat(80);
    let mut meta_plain_author = Meta::default();
    meta_plain_author.0.insert(
        "author".into(),
        MetaValue::MetaInlines(ast! { _ text(&long80) }),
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
        MetaValue::MetaBlocks(ast! { Plain[SoftBreak text(&long80)] }),
    );
    let mut stand_yaml = WriterOptions::default();
    stand_yaml.template = Some(plain_tpl);
    assert_rows! { render("markdown"):
        Pandoc { meta: meta_yaml_sb, blocks: vec![], }, stand_yaml
            => format!("---\nb: |\n\n  {long80}\n---\n\n");
    }
    assert_rows! { write:
        // 29. Empty default column in a relative-width grid table gets width 0 when no room remains.
        "markdown", ast! { table!([AlignDefault 0.3, AlignDefault],
            body: vec![row![cell!(AlignCenter 1 1, ast!(HorizontalRule)),
            cell!(AlignLeft 1 1, vec![])]]) }
            => "+--------------------------------------------------------------------------+--+\n| ------------------------------------------------------------------------ |  |\n+--------------------------------------------------------------------------+--+";
        // 30. Bare task list marker without a trailing Space emits no extra space (grid width 5, not 6).
        "markdown", ast! { table!([AlignDefault, AlignDefault],
            head: vec![row![cell!(AlignLeft 1 1, ast!(BulletList[[Para["\u{2713}"]]])),
            cell!(AlignLeft 1 1, vec![])]]) }
            => "+-------+---+\n| - [x] |   |\n+=======+===+";
        // 31. Plain LineBlock emits a blankline for any line whose rendered inlines are empty (e.g. [Str("")]).
        "plain", ast! { DefinitionList[[] ([] [LineBlock[[""] ["x"]]])] } => "  \n\n  \n\n  x";
        // 32. Figure implicit-figure attributes check `link_attributes` specifically, not `attributes`.
        "commonmark_x+implicit_figures", ast! { Figure {"sec-2"} [Plain[Image[] -> "f.png"]] }
            => "<figure id=\"sec-2\">\n<img src=\"f.png\" />\n</figure>";
    }

    // 33. Nested links inside links and images force numbered reference labels, and collapsed outer links disable shortcut refs inside.
    {
        let mut opts = WriterOptions::default();
        opts.reference_links = true;
        let nested_in_image = document(ast! {
            Para[Image[Link["x"] -> "http://e.x/x"] -> "http://e.x/i.png"]
        });
        assert_eq!(
            render("markdown_phpextra", nested_in_image, opts.clone()),
            "![[x]][1]\n\n  [x]: http://e.x/x\n  [1]: http://e.x/i.png"
        );
        let collapsed_nested = document(ast! {
            Para[Link[Link["x"] -> "http://a"] -> "http://b" "["]
        });
        assert_eq!(
            render("markdown_mmd", collapsed_nested, opts),
            "[[x][]][1]\\[\n\n  [x]: http://a\n  [1]: http://b"
        );
    }

    // 34. Reference collision normalizes outer whitespace, while numeric label reservation checks exact integer text.
    {
        let mut opts = WriterOptions::default();
        opts.reference_links = true;
        let doc_collide = document(ast! {
            Para[Link["x "] -> "http://a" _ Link["x"] -> "http://b"]
        });
        assert_eq!(
            render("markdown", doc_collide, opts.clone()),
            "[x ][] [x][1]\n\n  [x ]: http://a\n  [1]: http://b"
        );
        let doc_num = document(ast! { Para[Link["1 "] -> "http://a" _ Link[] -> "http://b"] });
        assert_eq!(
            render("markdown", doc_num, opts),
            "[1 ][] [][1]\n\n  [1 ]: http://a\n  [1]: http://b"
        );
    }

    // 35. Multi-paragraph caption trims one leading Space/SoftBreak after the inter-block LineBreak.
    assert_rows! { write("gfm"):
        ast! { BulletList[[table!([AlignDefault], caption: ast!(Para[]
            Para[SoftBreak "A." SoftBreak]))]] }
            => "- |     |\n  |-----|\n\n  \\\n  A.";
    }

    // 36. Grid tables evaluate head -> foot -> body and pad width-0 columns for non-empty cell Docs.
    {
        let mut opts = WriterOptions::default();
        opts.reference_links = true;
        let tbl = table! {
            [AlignDefault], head: vec![row![cell!(ast!(Plain[Link[] -> "http://head"]))]],
                body: vec![row![cell!(ast!(Plain[Link[] -> "http://body"]))]],
                foot: vec![row![cell!(ast!(Plain[Link[] -> "http://foot"]))]]
        };
        assert_eq!(
            render("markdown", document(vec![tbl]), opts),
            "+-------+\n| [][1] |\n+=======+\n| [][3] |\n+=======+\n| [][2] |\n+=======+\n\n  [1]: http://head\n  [2]: http://foot\n  [3]: http://body"
        );
    }
    {
        let mut opts = WriterOptions::default();
        opts.columns = 20;
        let tbl = table! {
            [AlignDefault 0.9, AlignDefault], body: vec![row![cell!(ast!(Para["x"])),
                cell!(ast!(Para[]))], row![cell!(ast!(Para["y"])), cell!(vec![])]]
        };
        assert_eq!(
            render("markdown", document(vec![tbl]), opts),
            "+-----------------+--+\n| x               |   |\n+-----------------+--+\n| y               |  |\n+-----------------+--+"
        );
    }

    // 37. Spanned pipe fallback checks simplicity on the flattened grid, not the raw grid.
    {
        let tbl = table! {
            [AlignDefault, AlignDefault], head: vec![row![cell!(vec![]), cell!(vec![])],
                row![cell!(vec![]), cell!(ast!(BlockQuote[]))]],
                body: vec![row![cell!(AlignDefault 1 2, vec![])]]
        };
        assert_eq!(write("markua", vec![tbl]), "[TABLE]");
    }

    // 38. EndOfSection flushes nested inner notes safely at EOF and suppresses inner flushes while flushing before a section header.
    {
        let mut opts = WriterOptions::default();
        opts.reference_location = ReferenceLocation::EndOfSection;
        opts.reference_links = true;
        let before_h2 = document(ast! {
            Para[Link["lnk"] -> "http://lnk" Note[Header 4 ["H4"]]]
            Header 2 ["H2"]
        });
        assert_eq!(
            render("markdown", before_h2, opts.clone()),
            "[lnk][^1]\n\n[^1]:\n    #### H4\n\n  [lnk]: http://lnk\n\n## H2"
        );
        let eof_nested = document(ast! { Para[Note[Para[Note[]]] Note[Header 2 []]] });
        assert_eq!(
            render("commonmark_x", eof_nested, opts),
            "[^1][^2]\n\n[^1]: [^3]\n\n[^2]:\n\n    [^3]:\n\n    ## "
        );
    }

    // 39. BirdTrack uses `prefixed("> ", ...)` so nested contexts (e.g. DefinitionList) align properly.
    assert_rows! { write("markdown+lhs"):
        ast! { DefinitionList[[] ([CodeBlock {"" "haskell" "literate"} "x = 1\ny = 2\n"])] }
            => ": x = 1\n  > y = 2";
    }

    // 40. GitHub alerts separate the `[!KIND]` header from `prefixed("> ", rest_doc)`.
    {
        let mut opts = WriterOptions::default();
        opts.columns = 40;
        let doc = document(ast! {
            Div {"" "warning"} [Div {"" "title"} [] Para[_
                "beta river alpha stone verylongwordhere 2."]]
        });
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
            weavon_ast::MetaValue::MetaInlines(ast! { "x" LineBreak }),
        );
        let doc = Pandoc {
            meta,
            blocks: ast! { Para["body"] },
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
            weavon_ast::MetaValue::MetaBlocks(ast! { RawBlock "latex" "raw\n\n" }),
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
    assert_rows! { write:
        "plain", ast! { Figure[RawBlock "plain" "<!-- c -->"] BulletList[[]] } => "<!-- c -->\n- ";
        // 44. Wikilink text respects `self.upper` inside SmallCaps.
        "commonmark_x-raw_html-bracketed_spans+wikilinks_title_after_pipe",
            ast! { Para[SmallCaps[Link {"" "wikilink"} ["https://e.x/a b"] -> "mailto:p@e.x"]] }
            => "[[mailto:p@e.x|HTTPS://E.X/A B]]";
    }

    // 45. MMD metadata table appends trailing blankline so HorizontalRule gets 3 dot lines.
    {
        let mut opts = WriterOptions::default();
        opts.template = Some(markdown_template());
        let mut meta = weavon_ast::Meta::default();
        meta.0.insert(
            "author".into(),
            weavon_ast::MetaValue::MetaBlocks(ast! {
                table!([AlignDefault, AlignDefault])
                HorizontalRule
            }),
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
            weavon_ast::MetaValue::MetaInlines(ast! { Note[Para["n"]] }),
        );
        let doc = Pandoc {
            meta: meta.clone(),
            blocks: ast! { Header 1 {"h"} ["H"] },
        };
        assert_eq!(render("markdown", doc.clone(), opts.clone()), "# H");
        opts.template = Some(markdown_template());
        assert_eq!(
            render("markdown", doc, opts.clone()),
            "---\nk: \"[^1]\"\n---\n\n- [H](#h){#toc-h}\n\n[^1]: n\n\n# H\n"
        );
        let doc_no_hdr = Pandoc {
            meta,
            blocks: ast! { Para["p"] },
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
        let doc = document(ast! { Para[Image[Note[]] -> ""] });
        assert_eq!(
            render("markua", doc, opts),
            "{alt: \"[^2]\"}\n![]()\n\n[^1]:\n\n[^2]:\n\n  [[^1]]:"
        );
    }
}
