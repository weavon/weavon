use super::*;

#[test]
fn wildcard_citations_in_metadata_and_body_use_a_bare_key() {
    let mut doc = document(vec![Block::Para(vec![citation("*")])]);
    doc.meta
        .0
        .insert("nocite".into(), MetaValue::MetaInlines(vec![citation("*")]));
    let mut options = WriterOptions::default();
    options.template = Some(markdown_template());
    assert_eq!(
        render("markdown", doc, options),
        "---\nnocite: \"[@*]\"\n---\n\n[@*]\n"
    );
}

#[test]
fn citation_keys_use_pandoc_brace_rules() {
    for (id, key) in [
        ("", "{}"),
        ("*foo", "*foo"),
        ("**", "{**}"),
        ("a*b", "{a*b}"),
        ("foo:bar", "foo:bar"),
        ("foo:", "{foo:}"),
        (":foo", "{:foo}"),
        ("123", "123"),
        ("_", "_"),
        ("foo://bar/_baz", "foo://bar/_baz"),
        ("a//b", "a//b"),
        ("a--b", "{a--b}"),
        ("a!b", "{a!b}"),
        ("a b", "{a b}"),
        ("a ", "a "),
        ("a{b}", "{a{b}}"),
        ("éⅣ", "éⅣ"),
        ("a\u{0345}b", "{a\u{0345}b}"),
    ] {
        assert_eq!(
            write("markdown", ast! { Para[citation(id)] }),
            format!("[@{key}]"),
            "{id:?}"
        );
    }
}

#[test]
fn figure_and_caption_use_the_div_syntax() {
    let figure = Block::figure(
        Attr::new("f", vec!["k".into()], vec![("a".into(), "b".into())]),
        Caption {
            short: None,
            long: ast! { Plain["cap"] },
        },
        ast! { Plain[Image {"im"} ["cap"] -> "i.png"] },
    );
    for (format, expected) in rows! {
        "markdown-implicit_figures-raw_html"
            => ":::: {#f .figure .k a=\"b\"}\n![cap](i.png){#im}\n\n::: caption\ncap\n:::\n::::";
        "commonmark_x-implicit_figures-raw_html"
            => ":::: {#f .figure .k a=\"b\"}\n![cap](i.png){#im}\n\n::: {.caption}\ncap\n:::\n::::";
        "markdown-raw_html-fenced_divs"
            => "<div id=\"f\" class=\"figure k\" data-a=\"b\">\n\n![cap](i.png){#im}\n\n<div class=\"caption\">\n\ncap\n\n</div>\n\n</div>";
        "markdown_mmd-raw_html" => "![cap](i.png)";
        "markdown_phpextra-raw_html" => "![cap](i.png){#im}\n\ncap";
    } {
        assert_eq!(
            write(format, ast! { (figure.clone()) Para["after"] }),
            format!("{expected}\n\nafter"),
            "{format}"
        );
    }
    let bare = Block::figure(Attr::default(), Caption::default(), vec![para("body")]);
    assert_eq!(
        write("markdown-implicit_figures-raw_html", vec![bare]),
        "::: figure\nbody\n:::"
    );
}

#[test]
fn hard_line_breaks_collapse_and_need_no_marker() {
    let paragraph = Block::Para(ast! { LineBreak "a" LineBreak LineBreak "b" LineBreak });
    for format in ["markdown+hard_line_breaks", "gfm+hard_line_breaks"] {
        assert_eq!(write(format, vec![paragraph.clone()]), "a\nb", "{format}");
    }
}

#[test]
fn simple_table_width_includes_final_spaces() {
    for (tail, dashes) in [
        (vec![], "-----"),
        (ast! { _ }, "------"),
        (ast! { _ _ }, "-------"),
        (ast! { SoftBreak }, "------"),
    ] {
        let mut inlines = vec![text("abc")];
        inlines.extend(tail);
        let cell = Cell {
            content: vec![Block::Plain(inlines)],
            ..Cell::default()
        };
        let table = Table {
            col_specs: vec![Default::default()].into(),
            bodies: vec![TableBody {
                body: vec![Row {
                    cells: vec![cell],
                    ..Row::default()
                }],
                ..TableBody::default()
            }],
            ..Table::default()
        };
        for format in ["markdown", "plain"] {
            assert_eq!(
                write(format, vec![Block::Table(Box::new(table.clone()))]),
                format!("  {dashes}\n  abc\n  {dashes}"),
                "{format}"
            );
        }
    }
}

#[test]
fn ascii_entities_apply_to_text() {
    let paragraph = Block::Para(ast! {
        Code "é"
        _
        "©™®∀…εΩℝ→· æé—“😀中｡⃗¨Åˇ≪≫"
        _
        Link["é"] -> "http://x/é"
        _
        Span {"", "title" = "é"} ["x"]
    });
    let mut opts = WriterOptions::default();
    opts.prefer_ascii = true;
    opts.wrap_text = WrapOption::WrapNone;
    assert_eq!(
        render("markdown-smart", document(vec![paragraph]), opts),
        concat!(
            "`é` &COPY;&TRADE;&REG;&ForAll;&mldr;&epsi;&ohm;&Ropf;&rarr;",
            "&middot;&nbsp;&aelig;&eacute;&mdash;&ldquo;&#128512;&#20013;&#65377;&#8407;",
            "&die;&angst;&caron;&ll;&gg; [&eacute;](http://x/é) [x]{title=\"é\"}"
        )
    );
}

#[test]
fn underline_and_small_caps_follow_the_span_extensions() {
    let paragraph = Block::Para(ast! { Underline["u"] _ SmallCaps["Sc"] });
    for (format, expected) in rows! {
        "markdown" => "[u]{.underline} [Sc]{.smallcaps}";
        "markdown-bracketed_spans-raw_html"
            => "<span class=\"underline\">u</span> <span class=\"smallcaps\">Sc</span>";
        "markdown-bracketed_spans-native_spans" => "<u>u</u> <span class=\"smallcaps\">Sc</span>";
        "markdown-bracketed_spans-native_spans-raw_html" => "*u* SC";
        "markdown-native_spans-raw_html" => "[u]{.underline} SC";
        "plain" => "u SC";
    } {
        assert_eq!(write(format, vec![paragraph.clone()]), expected, "{format}");
    }
    let paragraph = ast! { Para["a" Underline[_ "u" _] "b"] };
    assert_eq!(write("markdown", paragraph.clone()), "a [u]{.underline} b");
    assert_eq!(
        write("markdown-bracketed_spans", paragraph),
        "a<span class=\"underline\"> u </span>b"
    );
}

#[test]
fn mark_spans_use_delimiters_and_text_escapes_them() {
    let span = |id| Inline::span(Attr::new(id, vec!["mark".into()], Vec::new()), ast! { "m" });
    assert_rows! { write("markdown+mark"):
        ast! { Para[span("") _ "==marked=="] Para[span("i")]
            Para["a" Span {"" "mark"} [_ "m" _] "b"] }
            => "==m== \\==marked\\==\n\n[m]{#i .mark}\n\na== m ==b";
    }
}

#[test]
fn a_note_label_precedes_a_list_on_its_own_line() {
    let paragraphs = ast! {
        Para["x" Note[BulletList[[Plain["i"]] [Plain["j"]]]]]
        Para["y" Note[Para["text"]]]
    };
    for format in [
        "plain",
        "commonmark",
        "markdown-footnotes",
        "markdown_strict",
    ] {
        assert_eq!(
            write(format, paragraphs.clone()),
            "x[1]\n\ny[2]\n\n[1]\n- i\n- j\n\n[2] text",
            "{format}"
        );
    }
}

#[test]
fn raw_blocks_keep_final_blank_lines() {
    for format in ["markdown", "markdown_strict"] {
        let blocks = ast! { Para["z"] RawBlock "html" "<i>\n\n" };
        assert_eq!(write(format, blocks.clone()), "z\n\n<i>\n\n", "{format}");
        let mut blocks = blocks;
        blocks.push(Block::raw_block(Format::new("tex"), "<drop>".into()));
        assert_eq!(
            write(format, blocks),
            if format == "markdown" {
                "z\n\n<i>\n\n\n<drop>"
            } else {
                "z\n\n<i>\n\n"
            }
        );
    }
}

#[test]
fn commonmark_passes_through_only_its_raw_markdown_formats() {
    let paragraph = Block::Para(ast! {
        "x"
        RawInline "markdown_strict" "_s_"
        RawInline "markdown" "_m_"
        RawInline "gfm" "_g_"
        "x"
    });
    for (format, expected) in [
        ("markdown", "x_s__m_`_g_`{=gfm}x"),
        ("commonmark", "x_m__g_x"),
        ("gfm", "x_m__g_x"),
        ("commonmark_x", "x`_s_`{=markdown_strict}_m__g_x"),
    ] {
        assert_eq!(write(format, vec![paragraph.clone()]), expected, "{format}");
    }
}

#[test]
fn plain_smart_reverses_typographic_punctuation() {
    assert_rows! { write("plain+smart"):
        ast! { Para["“q” ‘s’ a–b — c…"] } => "\"q\" 's' a--b --- c...";
    }
}

#[test]
fn only_tex_math_dollars_escapes_text_dollars() {
    for (format, expected) in [
        ("gfm-tex_math_dollars", "$x$ a $5"),
        ("commonmark+tex_math_gfm", "$x$ a $5"),
        ("gfm-tex_math_gfm", "\\$x\\$ a \\$5"),
    ] {
        assert_eq!(write(format, vec![para("$x$ a $5")]), expected, "{format}");
    }
}

#[test]
fn four_space_rule_pads_the_bullet_marker() {
    let list = Block::BulletList(vec![vec![para("x"), para("y")]]);
    assert_eq!(
        write("markdown+four_space_rule", vec![list]),
        "-   x\n\n    y"
    );
}

#[test]
fn only_full_uris_with_known_schemes_become_autolinks() {
    for (url, label, expected) in rows! {
        "ftp://foo", "ftp://foo" => "<ftp://foo>";
        "irc://host", "irc://host" => "<irc://host>";
        "urn:isbn:1", "urn:isbn:1" => "<urn:isbn:1>";
        "HTTPS://example.org", "HTTPS://example.org" => "<HTTPS://example.org>";
        "mailto:reader@example.org", "reader@example.org" => "<reader@example.org>";
        "M-x:doom/help", "M-x:doom/help" => "[M-x:doom/help](M-x:doom/help)";
        r"Example:\", r"Example:\" => r"[Example:\\](Example:\)";
        "http:A B", "http:A B" => "[http:A B](<http:A B>)";
        "https://a/%XX", "https://a/%XX" => "[https://a/%XX](https://a/%XX)";
        "https://a:port", "https://a:port" => "[https://a:port](https://a:port)";
    } {
        let link = Inline::link(Attr::default(), vec![text(label)], Target::new(url, ""));
        assert_eq!(write("markdown", ast! { Para[link] }), expected, "{url}");
    }
}

#[test]
fn citations_remove_only_the_final_top_level_refs_div() {
    let refs = Block::div(Attr::new("refs", vec![], vec![]), vec![para("refs")]);
    let inner = Block::div(Attr::new("parent", vec![], vec![]), vec![refs.clone()]);
    assert_eq!(write("markdown", vec![para("body"), refs.clone()]), "body");
    assert!(write("markdown", vec![refs.clone(), para("body")]).contains("#refs"));
    assert!(write("markdown", vec![inner]).contains("#refs"));
    assert!(write("markdown-citations", vec![refs]).contains("#refs"));
}

#[test]
fn images_omit_a_plain_label_equal_to_the_full_url() {
    let image =
        |url, label| Block::Para(ast! { Image {"", "width" = "30"} [text(label)] -> (url, "tip") });
    assert_eq!(
        write(
            "markdown",
            vec![
                image("folder/a.jpg", "folder/a.jpg"),
                image("folder/a.jpg", "a.jpg")
            ]
        ),
        "![](folder/a.jpg \"tip\"){width=\"30\"}\n\n![a.jpg](folder/a.jpg \"tip\"){width=\"30\"}"
    );
}

#[test]
fn a_period_after_nine_digits_is_escaped_at_the_start_of_a_line() {
    assert_rows! { write("markdown"):
        ast! { Para["12345678.foo"] Para["123456789.foo"] Para["1234567890.foo"]
            Para["number" _ "123456789.foo"] }
            => "12345678.foo\n\n123456789\\.foo\n\n1234567890.foo\n\nnumber 123456789.foo";
    }
}

#[test]
fn table_forms_keep_headers_with_empty_text() {
    let empty_cell = table_cell(vec![Block::Plain(vec![text("")])]);
    let table = Table {
        col_specs: vec![ColSpec::default(); 2].into(),
        head: TableHead {
            rows: vec![table_row(vec![empty_cell.clone(); 2])],
            ..TableHead::default()
        },
        bodies: vec![TableBody {
            body: vec![table_row(vec![empty_cell; 2]); 2],
            ..TableBody::default()
        }],
        ..Table::default()
    };
    let actual = write("markdown", vec![Block::Table(Box::new(table))]);
    assert_eq!(actual.lines().filter(|line| line.contains("--")).count(), 1);

    let table = Table {
        col_specs: vec![ColSpec {
            width: ColWidth::ColWidth(0.999),
            ..ColSpec::default()
        }]
        .into(),
        head: TableHead {
            rows: vec![table_row(vec![table_cell(ast! { Plain["header"] })])],
            ..TableHead::default()
        },
        ..Table::default()
    };
    let actual = write("markdown", vec![Block::Table(Box::new(table.clone()))]);
    assert!(actual.starts_with('+'));
    assert!(actual.lines().last().unwrap().contains('='));

    let actual = write(
        "markdown-grid_tables",
        vec![Block::Table(Box::new(table.clone()))],
    );
    assert!(actual.trim_start().starts_with('|'));

    let mut table = table;
    table.bodies.push(TableBody {
        body: vec![table_row(vec![table_cell(ast! { Plain["body"] })])],
        ..TableBody::default()
    });
    let actual = write("markdown", vec![Block::Table(Box::new(table))]);
    assert!(actual.trim_start().starts_with("---"), "{actual:?}");
    assert!(actual.lines().any(|line| line.trim() == "body"));
}

#[test]
fn grid_widths_share_unused_space_and_keep_indivisible_text() {
    let words = |word: &str, n| {
        let mut inlines = vec![text(word)];
        for _ in 1..n {
            inlines.extend([Inline::Space, text(word)]);
        }
        table_cell(vec![Block::Para(inlines)])
    };
    let format = "markdown-simple_tables-multiline_tables-pipe_tables";
    for (left, right, widths) in [
        (words("word", 18), words("x", 22), (34, 34)),
        (words("word", 6), words("x", 30), (31, 38)),
        (words(&"x".repeat(41), 1), words("word", 22), (43, 34)),
    ] {
        for spans in [false, true] {
            let mut left = left.clone();
            left.row_span = if spans { 2 } else { 1 };
            let mut rows = vec![table_row(vec![left, right.clone()])];
            if spans {
                rows.push(table_row(vec![table_cell(vec![para("second")])]));
            }
            let table = Table {
                col_specs: vec![ColSpec::default(); 2].into(),
                bodies: vec![TableBody {
                    body: rows,
                    ..TableBody::default()
                }],
                ..Table::default()
            };
            let actual = write(format, vec![Block::Table(Box::new(table))]);
            let expected = format!("+{}+{}+", "-".repeat(widths.0), "-".repeat(widths.1));
            assert_eq!(actual.lines().next(), Some(expected.as_str()));
            if spans {
                assert!(actual.contains(&format!(
                    "|{}+{}+",
                    " ".repeat(widths.0),
                    "-".repeat(widths.1)
                )));
            }
        }
    }
}

#[test]
fn definition_terms_keep_trailing_space_and_empty_definitions_are_loose() {
    let block = Block::DefinitionList(vec![
        (ast! { Span[Code "m"] _ }, vec![vec![]]),
        (ast! { "+" Code {"" "variable"} "number" }, vec![vec![]]),
    ]);
    assert_eq!(
        write("markdown", vec![block]),
        "`m` \n\n: \n\n\\+`number`{.variable}\n\n: "
    );
}

#[test]
fn escaped_markers_allow_wrapping() {
    assert_rows! { write("markdown"): ast! { Para[_ "*" _ "x"] } => r"\* x"; }
    for (marker, escaped) in [("*", r"\*"), (">", r"\>")] {
        let mut options = WriterOptions::default();
        options.columns = 14;
        let blocks = ast! { Para["abcdefghijkl" _ text(marker) _ "tail" _ "words"] };
        assert_eq!(
            render("markdown", document(blocks), options),
            format!("abcdefghijkl\n{escaped} tail words")
        );
    }
}

#[test]
fn list_wrapping_keeps_an_ordered_marker_with_the_previous_word() {
    let blocks = ast! {
        BulletList[[Plain["xxxxxxxxxxxxxxxxxxx" _ "(28)" _ "end"]]]
        Para["C." _ "Author"]
    };
    let mut options = WriterOptions::default();
    options.columns = 20;
    assert_eq!(
        render("markdown", document(blocks), options),
        "- xxxxxxxxxxxxxxxxxxx (28)\n  end\n\nC. Author"
    );
}

#[test]
fn image_and_figure_labels_keep_the_first_marker_and_repeat_the_note() {
    let image = |alt| Inline::image(Attr::default(), alt, Target::new("a.jpg", ""));
    let blocks = ast! {
        Para[Note[Para["before"]] _ image(ast! { "label" Note[Para["image"]] })]
        (Block::figure(Attr::default(), Caption { long: ast! {
            Para["caption" Note[Para["figure"]]]
        }, ..Caption::default() }, ast! { Plain[image(vec![])] }))
        Para[Note[Para["after"]]]
    };
    assert_eq!(
        write("markdown", blocks),
        concat!(
            "[^1] ![label[^2]](a.jpg)\n\n![caption[^4]](a.jpg)\n\n[^6]\n\n",
            "[^1]: before\n\n[^2]: image\n\n[^3]: image\n\n[^4]: figure\n\n[^5]: figure\n\n[^6]: after"
        )
    );
}

#[test]
fn image_label_note_repeats_have_depth_and_document_limits() {
    let image = |content| Inline::image(Attr::default(), content, Target::new("a.jpg", ""));
    let image_note = |body| image(vec![Inline::Note(vec![body])]);
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> doubles the notes at each level of labels inside labels
    // (16 for 4 levels). The writer repeats a label up to 3 levels deep.
    for levels in [4, 40] {
        let labels = (0..levels).fold(ast! { Note[Para["deep note"]] }, |inner, _| {
            vec![image(inner)]
        });
        let actual = write("markdown", vec![Block::Para(labels)]);
        assert_eq!(actual.matches(": deep note").count(), 8, "{levels} levels");
    }

    // A note is written after its label, so a label in a note is not inside
    // the outer label: 5 levels give the 32 copies of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    let nested = |levels| {
        (0..levels).fold(para("nested note"), |body, _| {
            Block::Para(vec![image_note(body)])
        })
    };
    let actual = write("markdown", vec![nested(5)]);
    assert_eq!(actual.matches(": nested note").count(), 32);
    // After 64 repeats in a document a label no longer repeats its notes.
    let actual = write("markdown", vec![nested(12)]);
    assert_eq!(actual.matches(": nested note").count(), 65);

    let labels = vec![Block::Para(vec![image_note(para("separate note"))]); 70];
    let actual = write("markdown", labels);
    assert_eq!(actual.matches(": separate note").count(), 70 + 64);
}

#[test]
fn quoted_yaml_wraps_at_the_requested_width() {
    let mut doc = document(vec![]);
    let value = MetaValue::MetaInlines(
        ast! {
            "Survey:"
            _
            Quoted DoubleQuote["quoted"]
            _
            r"C:\Tools"
            _
            Span {"" "nocase"} ["CamelCase"]
            _
            "a\u{a0}b"
        }
        .into_iter()
        .chain(
            "and several more words that wrap in the reference"
                .split(' ')
                .flat_map(|word| [Inline::Space, text(word)]),
        )
        .collect(),
    );
    doc.meta.0.insert(
        "multiline".into(),
        MetaValue::MetaInlines(ast! { "one" LineBreak "two" }),
    );
    doc.meta.0.insert(
        "references".into(),
        MetaValue::MetaList(vec![MetaValue::MetaMap(
            [
                ("id".into(), MetaValue::MetaString("x".into())),
                ("title".into(), value),
            ]
            .into_iter()
            .collect(),
        )]),
    );
    let prefix = "---\nmultiline: |\n  one\\\n  two\nreferences:\n- id: x\n";
    let title = r#"  title: "Survey: \"quoted\" C:\\\\Tools"#;
    for (columns, wrap, tail) in rows! {
        72, WrapOption::WrapAuto
            => " [CamelCase]{.nocase} a\u{a0}b and\n    several more words that wrap in the reference";
        45, WrapOption::WrapAuto
            => "\n    [CamelCase]{.nocase} a\u{a0}b and several more\n    words that wrap in the reference";
        45, WrapOption::WrapNone
            => " [CamelCase]{.nocase} a\u{a0}b and several more words that wrap in the reference";
    } {
        let mut options = WriterOptions::default();
        options.columns = columns;
        options.wrap_text = wrap;
        options.template = Some(markdown_template());
        assert_eq!(
            render("markdown", doc.clone(), options),
            format!("{prefix}{title}{tail}\"\n---\n\n"),
            "{columns}, {wrap:?}"
        );
    }
}

#[test]
#[ignore = "requires local Pandoc reference fixtures"]
fn wave8_fixture_replay() {
    let root = std::path::PathBuf::from(std::env::var_os("WEAVON_W8_REPLAY").unwrap());
    let writer = crate::writer("markdown").unwrap();
    let mut failures = Vec::new();
    for (list, total, standalone) in [("corpus-ids", 35, false), ("bib-ids", 32, true)] {
        let ids = std::fs::read_to_string(root.join(list)).unwrap();
        assert_eq!(ids.lines().count(), total);
        let mut passed = 0;
        for id in ids.lines() {
            let doc = weavon_ast::json::from_json(
                &std::fs::read_to_string(root.join(format!("{id}.json"))).unwrap(),
            )
            .unwrap();
            let mut options = WriterOptions::default();
            options.extensions = FormatSpec::parse("markdown").extensions().unwrap();
            if standalone {
                options.template = Some(markdown_template());
            }
            let mut context = Context::pure();
            let Output::Text(mut actual) = writer.write(&doc, &options, &mut context).unwrap()
            else {
                unreachable!("the Markdown writer gives text")
            };
            if !standalone && !actual.ends_with('\n') {
                actual.push('\n');
            }
            let expected = std::fs::read_to_string(root.join(format!("{id}.md"))).unwrap();
            if expected == actual && context.log().is_empty() {
                passed += 1;
            } else {
                failures.push(id.to_owned());
            }
        }
        println!("{list}: {passed}/{total}");
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn autolinks_follow_case_conversion_and_the_markua_link_form() {
    // `pandoc -f native -t FORMAT [--reference-links]`.
    let markua = concat!(
        "[https:~/~/example.test/a](https://example.test/a){class: uri}\n",
        "[https:~/~/example.test/a b](https://example.test/a%20b){class: uri}\n",
        "[mailto:x@y.z](mailto:x@y.z) [x@y.z](mailto:x@y.z){class: email}\n\n",
        "**[https:~/~/example.test/a](https://example.test/a){class: uri}**\n",
        "[HTTPS:~/~/EXAMPLE.TEST/B](https://example.test/b){class: uri}\n",
        "**[HTTPS:~/~/EX.TEST/](HTTPS://EX.TEST/){class: uri}**",
    );
    let plain_first = "https://example.test/a https://example.test/a%20b mailto:x@y.z x@y.z\n\n";
    for (format, reference_links, expected) in rows! {
        "markua", false => markua.to_owned();
        "markua", true
            => format!("{markua}\n\n  [mailto:x@y.z]: mailto:x@y.z\n  [HTTPS:~/~/EXAMPLE.TEST/B]: https://example.test/b");
        "plain+gutenberg", false
            => format!("{plain_first}HTTPS://EXAMPLE.TEST/A HTTPS://EXAMPLE.TEST/B HTTPS://EX.TEST/");
        "plain+gutenberg", true
            => format!("{plain_first}HTTPS://EXAMPLE.TEST/A HTTPS://EXAMPLE.TEST/B HTTPS://EX.TEST/\n\n  [mailto:x@y.z]: mailto:x@y.z\n  [HTTPS://EXAMPLE.TEST/A]: https://example.test/a\n  [HTTPS://EXAMPLE.TEST/B]: https://example.test/b");
        "plain", true
            => format!("{plain_first}https://example.test/a HTTPS://EXAMPLE.TEST/B HTTPS://EX.TEST/\n\n  [mailto:x@y.z]: mailto:x@y.z\n  [HTTPS://EXAMPLE.TEST/B]: https://example.test/b");
    } {
        let mut options = WriterOptions::default();
        options.reference_links = reference_links;
        let actual = render(format, document(autolinks()), options);
        assert_eq!(actual, expected, "{format} {reference_links}");
    }
}

#[test]
fn markua_links_keep_the_inline_form_with_attributes() {
    // `pandoc -f native -t markua --reference-links`.
    let blocks = ast! {
        Para[Link {"i" "c" "d", "k" = "v"} ["t1"] -> ("https://u.test/", "ti") _
            Link["t2"] -> "u v"]
    };
    let mut options = WriterOptions::default();
    options.reference_links = true;
    assert_eq!(
        render("markua", document(blocks), options),
        concat!(
            "[t1](https://u.test/){id: i, class: c, class: d, title: \"ti\", k: v}\n[t2](u v)\n\n",
            "  [t1]: https://u.test/ \"ti\"\n  [t2]: <u v>"
        )
    );
}

#[test]
fn markua_scripts_use_their_delimiters() {
    // `pandoc -f native -t markua`.
    let blocks = ast! {
        Para["x" Superscript["1" _ "2"] _ "y" Subscript["1" _ "2"] _ Superscript[Emph["e"] _ "f"] _
            Subscript["c~d"] _ Superscript[_ "p" _] _ Superscript[Superscript["n"]] _
            Superscript["3" SoftBreak "4"] _ "a//b"]
    };
    assert_eq!(
        write("markua", blocks),
        "x^1 2^ y~1 2~ ^*e* f^ ~c~d~ ^p^ ^^n^^ ^3 4^ a~/~/b"
    );
}

#[test]
fn citation_display_spans_start_on_separate_lines() {
    let span = |class: &str, value: &str| {
        Inline::span(Attr::new("", vec![class.into()], vec![]), vec![text(value)])
    };
    let blocks = ast! {
        Para[span("csl-block", "Author") span("csl-left-margin", "Year")
            span("csl-right-inline", "Title")]
    };
    assert_eq!(
        write("markdown-citations", blocks),
        "[Author]{.csl-block}\n[Year]{.csl-left-margin}[Title]{.csl-right-inline}"
    );
}

#[test]
fn plain_empty_note_paragraph_keeps_separator() {
    let blocks = ast! { Para["a" Note[Para[]]] };
    assert_eq!(write("plain", blocks), "a[1]\n\n[1] ");
}

#[test]
fn literate_code_and_quotes_use_distinct_prefixes() {
    let output = write(
        "markdown+lhs",
        ast! { CodeBlock {"" "literate" "haskell"} "a\n\nb\n\n" BlockQuote[Para["quote"]] },
    );
    assert_eq!(output.trim_end_matches('\n'), "> a\n>\n> b\n\n > quote");
}

#[test]
fn plain_and_markua_end_a_nonempty_division_with_a_blank_line() {
    for format in ["plain", "markua"] {
        let output = write(format, ast! { Div[Plain["A"]] Div[] Para["B"] });
        assert_eq!(output.trim_end_matches('\n'), "A\n\nB");
    }
}

#[test]
fn markua_renders_block_attributes_and_inline_markup() {
    let blocks = ast! {
        Header 1 {"h"} ["H"]
        HorizontalRule
        BulletList[[Plain["A"]]]
        BulletList[[Plain["B"]]]
        OrderedList (4 LowerRoman TwoParens) [[Plain["C"] Para["D"]]]
        DefinitionList[["Term"] ([Plain["E"] Para["F"]])]
        CodeBlock {"" "rust"} "x"
        Para[Strikeout["G"] LineBreak "a*b [c] _ # ` <x> //"]
        Para[Math InlineMath " y " Math DisplayMath "z" Image["alt"] -> ("pic", "title") _ "H"
            Note[Para["note"] CodeBlock "q"]]
    };
    assert_eq!(
        write("markua", blocks).trim_end_matches('\n'),
        concat!(
            "{id: h}\n# H\n\n* * *\n\n* A\n\n* B\n\niv) C\n    D\n\n",
            "Term\n: E\n  F\n\n{class: rust}\n```\nx\n```\n\n",
            "~~G~~\na*b [c] _ # ` <x> ~/~/\n\n` y `$\n\n{format: latex}\n```\nz\n```\n\n",
            "{alt: \"alt\", title: \"title\"}\n![](pic)\nH[^1]\n\n[^1]: note\n\n    ```\n    q\n    ```",
        )
    );
}

#[test]
fn fragments_keep_block_line_endings_and_leave_references_unpadded() {
    let writer = crate::writer("markdown").unwrap();
    let mut options = WriterOptions::default();
    options.extensions = FormatSpec::parse("markdown").extensions().unwrap();
    options.reference_links = true;
    for (block, expected) in rows! {
        para("word") => "word\n";
        Block::Para(ast! { Link["name"] -> "u" }) => "[name]\n\n  [name]: u";
    } {
        let output = writer
            .write(&document(vec![block]), &options, &mut Context::pure())
            .unwrap();
        assert!(
            matches!(output, Output::Text(text) if text == expected),
            "{expected:?}"
        );
    }
}

#[test]
fn the_markdown_github_writer_does_not_report_alias_selection() {
    let writer = crate::writer("markdown_github").unwrap();
    let mut context = Context::pure();
    writer
        .write(
            &document(ast! { Para["word"] }),
            &WriterOptions::default(),
            &mut context,
        )
        .unwrap();
    assert!(context.log().is_empty());
}

#[test]
fn discarded_nodes_are_logged_in_document_order() {
    use weavon_core::LogMessage;
    let table = Block::Table(Box::default());
    let inline = Inline::raw_inline(Format::new("latex"), "x".into());
    let blocks = ast! { Para[inline] table RawBlock "html" "y" };
    let writer = crate::writer("plain").unwrap();
    let mut context = Context::pure();
    writer
        .write(&document(blocks), &WriterOptions::default(), &mut context)
        .unwrap();
    assert!(matches!(context.log(), [
        LogMessage::InlineNotRendered(inline),
        LogMessage::BlockNotRendered(table),
        LogMessage::BlockNotRendered(block),
    ] if inline == r#"RawInline (Format "latex") "x""#
        && table.starts_with("Table ")
        && block == r#"RawBlock (Format "html") "y""#));
}

#[test]
fn a_wide_markua_pipe_table_uses_fixed_separator_widths() {
    let col_specs = [0.6, 0.4]
        .map(|width| ColSpec {
            width: ColWidth::ColWidth(width),
            ..ColSpec::default()
        })
        .to_vec();
    let cells = ["first wide", "second wide"]
        .map(|word| Cell {
            content: ast! { Plain[text(word)] },
            ..Cell::default()
        })
        .to_vec();
    let blocks = ast! { table!(col_specs, head: vec![Row { cells, ..Row::default() }]) };
    let mut options = WriterOptions::default();
    options.columns = 12;
    assert_eq!(
        render("markua", document(blocks), options),
        "| first wide | second wide |\n|----|----|"
    );
}
