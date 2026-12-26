use weavon_ast::{Attr, Block, Format, Inline, Pandoc, Target};
use weavon_core::{Context, Reader, ReaderOptions, Sources, WriterOptions, default_extensions};
use weavon_templates::{Template, Val};

fn read(format: &str, text: &str, context: &mut Context) -> weavon_core::Result<Pandoc> {
    let Some(Reader::Text(reader)) = super::reader(format) else {
        panic!("missing wiki reader");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    reader.read(&Sources::from_text(text), &options, context)
}

#[test]
fn mediawiki_keeps_unique_heading_ids_before_replacing_hyphens() {
    let doc = read(
        "mediawiki",
        "== A B ==\n== A-B ==\n== A_B ==\n== A B ==\n",
        &mut Context::pure(),
    )
    .unwrap();
    let ids: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|block| {
            if let Block::Header(b) = block {
                let (_, attr, _) = &**b;
                Some(attr.id.as_str())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(ids, ["a_b", "a_b_1", "a_b", "a_b_2"]);
}

#[test]
fn named_mediawiki_references_report_an_unexpected_closer() {
    for (input, line, column) in [
        ("<ref name=\"part/chapter\">note</ref>", 1, 36),
        ("* first<ref>note\n</ref> rest", 2, 7),
    ] {
        let error = read("mediawiki", input, &mut Context::pure()).unwrap_err();
        assert_eq!(error.exit_code(), 64);
        assert!(
            error
                .to_string()
                .contains(&format!("line {line}, column {column}")),
            "{error}"
        );
        assert!(
            error
                .to_string()
                .contains("unexpected (TagClose \"ref\",\"</ref>\")")
        );
    }
}

#[test]
fn mediawiki_note_definition_passes_over_a_closing_tag_on_its_line() {
    let input = "A<ref>{{topic}}: one</ref> ignored\n\nTwo<ref>nested</ref> three</ref> End";
    let doc = read("mediawiki", input, &mut Context::pure()).unwrap();
    let [Block::Para(items)] = doc.blocks.as_slice() else {
        panic!("expected one paragraph");
    };
    let [
        Inline::Str(start),
        Inline::Note(note),
        Inline::Space,
        Inline::Str(end),
    ] = items.as_slice()
    else {
        panic!("expected a note between two words");
    };
    assert_eq!((start.as_str(), end.as_str()), ("A", "End"));
    assert!(matches!(
        note.as_slice(),
        [Block::RawBlock(..), Block::DefinitionList(_), Block::Para(items)]
            if items == &[
                Inline::Str("Two".into()),
                Inline::Note(vec![Block::Plain(vec![Inline::Str("nested".into())])]),
                Inline::Space,
                Inline::Str("three".into())
            ]
    ));
    let input = "A<ref>{{topic}}: one</ref> ignored";
    assert!(read("mediawiki", input, &mut Context::pure()).is_err());
}

#[test]
fn mediawiki_cell_markers_split_code_and_comments() {
    let input = concat!(
        "{|\n|<syntaxhighlight lang=\"txt\">code\n",
        "!text <abbr>T</abbr>\n</syntaxhighlight>\n",
        "<!--\n|-\n|<pre>visible</pre>\n -->\n|}"
    );
    let doc = read("mediawiki", input, &mut Context::pure()).unwrap();
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected a table");
    };
    let rows = &table.bodies[0].body;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].cells[0].content.is_empty());
    assert!(matches!(
        rows[0].cells[1].content.as_slice(),
        [Block::Para(items), Block::RawBlock(b), Block::Para(_)]
            if (&b.1) == "</syntaxhighlight>"
                && matches!(&items[2], Inline::RawInline(b) if (&b.1) == "<abbr>")
    ));
    assert!(matches!(
        rows[1].cells[0].content.first(),
        Some(Block::CodeBlock(b)) if (&b.1) == "visible"
    ));
}

#[test]
fn mediawiki_bare_links_encode_internal_pipes() {
    let doc = read(
        "mediawiki",
        "File:image.png|caption http://example.org|[[Next]]",
        &mut Context::pure(),
    )
    .unwrap();
    assert!(matches!(
        doc.blocks.as_slice(),
        [Block::Para(items)] if matches!(items.as_slice(),
            [Inline::Link(first), Inline::Space, Inline::Link(second), Inline::Str(pipe), Inline::Link(..)]
                if first.2.url == "File:image.png%7Ccaption" && second.2.url == "http://example.org" && pipe == "|")
    ));
}

#[test]
fn mediawiki_nested_table_and_span_limits_share_one_budget() {
    let input = "{|\n! Head\n|-\n|\n{|\n! Nested\n|-\n| Value\n|}\n|}\n";
    let doc = read("mediawiki", input, &mut Context::pure()).unwrap();
    let [Block::Table(outer)] = doc.blocks.as_slice() else {
        panic!("expected a table")
    };
    assert!(matches!(
        outer.head.rows[0].cells[0].content.as_slice(),
        [Block::Para(_)]
    ));
    assert!(matches!(
        outer.bodies[0].body[0].cells[0].content.as_slice(),
        [Block::Table(_)]
    ));
    let mut context = Context::pure();
    context.limits.max_table_cells = 0;
    assert!(read("mediawiki", input, &mut context).is_ok());
    let input = "{|\n| rowspan=999999999999999 colspan=99999999999999 | x\n|}\n";
    assert!(read("mediawiki", input, &mut context).is_err());
}

#[test]
fn table_cell_limits_charge_generated_cells() {
    for (format, head, body) in [
        ("mediawiki", "{|\n! H !! J\n|-\n", "| a || b\n|}\n"),
        ("dokuwiki", "^ H ^ J ^\n", "| a | b |\n"),
        ("jira", "||H||J||\n", "|a|b|\n"),
        ("creole", "|=H|=J|\n", "|a|b|\n"),
    ] {
        let mut context = Context::pure();
        context.limits.max_table_cells = 0;
        let mut doc = read(format, &format!("{head}{body}"), &mut context).unwrap();
        if let Some(writer) = super::writer(format) {
            let options = WriterOptions::default();
            assert!(writer.write(&doc, &options, &mut context).is_ok());
            let Block::Table(table) = &mut doc.blocks[0] else {
                panic!("expected a table")
            };
            table.bodies[0].body[0].cells[0].col_span = 2;
            assert!(writer.write(&doc, &options, &mut context).is_err());
        }
    }
    let mut context = Context::pure();
    context.limits.max_table_cells = 0;
    for (format, input) in [
        ("mediawiki", "{|\n! H !! J\n|-\n| a\n|}\n"),
        ("dokuwiki", "^ H ^ J ^\n| a |\n"),
        ("jira", "||H||J||\n|a|\n"),
        ("creole", "|=H|=J|\n|a|\n"),
    ] {
        assert!(read(format, input, &mut context).is_err());
    }
    assert!(read("creole", "|a|\n", &mut context).is_err());
    let mut doc = read("mediawiki", "{|\n| x\n|}\n", &mut Context::pure()).unwrap();
    let Block::Table(table) = &mut doc.blocks[0] else {
        panic!("expected a table")
    };
    table.bodies[0].body[0].cells[0].col_span = i64::MAX;
    assert!(
        super::writer("mediawiki")
            .unwrap()
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .is_err()
    );
}

#[test]
fn limits_use_bytes_and_include_nested_inline_and_block_content() {
    let mut context = Context::pure();
    context.limits.max_input_size = 5;
    assert!(read("creole", "ééé", &mut context).is_err());
    let mut context = Context::pure();
    context.limits.max_nesting_depth = 2;
    assert!(read("mediawiki", "* text<ref><sup>x</sup></ref>", &mut context).is_err());
    let template = format!("{}<!-- c -->{}", "{{a|".repeat(200), "}}".repeat(200));
    let doc = read("mediawiki", &template, &mut context).unwrap();
    assert!(matches!(doc.blocks.as_slice(), [Block::RawBlock(_)]));
    assert!(
        read(
            "jira",
            "{quote}\n{panel:title=x}\n{color:red}y{color}\n{panel}\n{quote}",
            &mut context
        )
        .is_err()
    );
}

#[test]
fn writer_templates_render_the_body_and_includes() {
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("hello".into())])],
        ..Default::default()
    };
    for (name, expected) in [
        ("mediawiki", "BEFORE\n\n__TOC__\n\nhello\n\nAFTER\n"),
        ("dokuwiki", "BEFORE\n\n__TOC__\n\nhello\n\nAFTER\n"),
        ("jira", "BEFORE\n\nhello\n\nAFTER\n"),
    ] {
        let mut opts = WriterOptions::default();
        opts.table_of_contents = true;
        opts.variables
            .insert("include-before", Val::List(vec![Val::text("BEFORE")]));
        opts.variables
            .insert("include-after", Val::List(vec![Val::text("AFTER")]));
        opts.template = Some(
            Template::compile(
                name,
                weavon_data::default_template(name).unwrap(),
                128,
                &mut |_: &str| -> Result<String, ()> { Err(()) },
            )
            .unwrap(),
        );
        let writer = super::writer(name).unwrap();
        assert!(writer.renders_template());
        let bytes = writer
            .write(&doc, &opts, &mut Context::pure())
            .unwrap()
            .into_bytes();
        assert_eq!(bytes, expected.as_bytes());
    }
    assert!(super::writer("creole").is_none());
}

#[test]
fn jira_writes_div_anchors_before_the_content() {
    let paragraph = || Block::Para(vec![Inline::Str("Text".into())]);
    let div = |id, children| Block::div(Attr::new(id, vec![], vec![]), children);
    let code = || Block::code_block(Attr::default(), "Code".into());
    let panel = Block::div(
        Attr::new("panel", vec![], vec![("color".into(), "red".into())]),
        vec![paragraph()],
    );
    let code_panel = Block::div(
        Attr::new("code", vec!["panel".into()], vec![]),
        vec![code()],
    );
    for (block, expected) in [
        (div("empty", vec![]), "{anchor:empty}\n\n"),
        (div("para", vec![paragraph()]), "{anchor:para}Text\n\n"),
        (
            div("outer", vec![div("inner", vec![paragraph()])]),
            "{anchor:outer}{anchor:inner}Text\n\n",
        ),
        (
            div("outer", vec![div("", vec![code()])]),
            "{anchor:outer}\n\n{noformat}\nCode{noformat}\n",
        ),
        (panel, "{panel:color=red}\n{anchor:panel}Text\n{panel}\n"),
        (
            code_panel,
            "{panel}\n{anchor:code}\n\n{noformat}\nCode{noformat}{panel}\n",
        ),
        (
            div(
                "raw",
                vec![Block::raw_block(Format("jira".into()), "Raw\n".into())],
            ),
            "{anchor:raw}Raw\n\n\n",
        ),
    ] {
        let doc = Pandoc {
            blocks: vec![block, paragraph()],
            ..Pandoc::default()
        };
        let actual = super::writer("jira")
            .unwrap()
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .unwrap()
            .into_bytes();
        assert_eq!(actual, format!("{expected}Text\n").as_bytes());
    }
}

#[test]
fn jira_writes_code_and_note_boundaries() {
    let document = Pandoc {
        blocks: vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Note(vec![Block::Para(vec![Inline::Str("b".into())])]),
            Inline::Str("c".into()),
            Inline::Note(vec![Block::Plain(vec![Inline::Str("d".into())])]),
        ])],
        ..Default::default()
    };
    let writer = super::writer("jira").unwrap();
    let output = writer
        .write(&document, &WriterOptions::default(), &mut Context::pure())
        .unwrap();
    assert_eq!(
        output.into_bytes(),
        b"a[1]c[2]\n\n\n\\[1] b\n\n\n\\[2] d\n\n"
    );

    let document = read(
        "jira",
        "{code:python|title=Example}\nx\n{code}\n",
        &mut Context::pure(),
    )
    .unwrap();
    let output = writer
        .write(&document, &WriterOptions::default(), &mut Context::pure())
        .unwrap();
    assert_eq!(output.into_bytes(), b"{code:python}\nx\n\n{code}");
}

#[test]
fn jira_escapes_text_and_code_with_the_same_boundaries() {
    let text = "(word a(b abc( a] a]. a]? .(b /(b x(x) a(x)b x:( :D";
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![
            Inline::Str(text.into()),
            Inline::Space,
            Inline::code(Attr::default(), "]".into()),
            Inline::Space,
            Inline::code(Attr::default(), "(x)[a]".into()),
        ])],
        ..Pandoc::default()
    };
    let output = super::writer("jira")
        .unwrap()
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .unwrap();
    assert_eq!(
        output.into_bytes(),
        b"\\(word a(b abc\\( a\\] a]. a\\]? .(b /(b x\\(x) a(x)b x\\:( \\:D {{\\]}} {{\\(x)[a\\]}}\n"
    );
}

#[test]
fn fragment_preserves_the_final_block_terminator() {
    let paragraph = || Block::Para(vec![Inline::Str("x".into())]);
    let code = || Block::code_block(Attr::default(), "x".into());
    let cases = [
        ("jira", vec![paragraph()], "x\n"),
        (
            "jira",
            vec![Block::div(Attr::new("id", vec![], vec![]), vec![code()])],
            "{anchor:id}\n\n{noformat}\nx{noformat}",
        ),
        (
            "jira",
            vec![Block::div(
                Attr::new("", vec!["panel".into()], vec![]),
                vec![paragraph()],
            )],
            "{panel}\nx\n{panel}",
        ),
        (
            "jira",
            vec![Block::raw_block(Format::new("jira"), "x\n\n".into())],
            "x\n\n\n",
        ),
        ("mediawiki", vec![code()], "<pre>x</pre>"),
        (
            "mediawiki",
            vec![Block::Para(vec![Inline::Note(vec![paragraph()])])],
            "<ref>x</ref>\n\n<references />",
        ),
        (
            "zimwiki",
            vec![Block::DefinitionList(vec![(
                vec![Inline::Str("term".into())],
                vec![vec![Block::Plain(vec![Inline::Str("x".into())])]],
            )])],
            "* **term** x",
        ),
        ("zimwiki", vec![paragraph()], "x\n"),
        ("zimwiki", vec![], ""),
        (
            "zimwiki",
            vec![Block::raw_block(Format::new("zimwiki"), "x\n\n".into())],
            "x\n\n",
        ),
    ];
    for (format, blocks, expected) in cases {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        let output = super::writer(format)
            .unwrap()
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .unwrap();
        assert_eq!(output.into_bytes(), expected.as_bytes(), "{format}");
    }
}

#[test]
fn deep_inputs_and_asts_fit_a_two_mib_stack() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut context = Context::pure();
            let tables = format!("{}x\n{}", "{|\n|\n".repeat(160), "|}\n".repeat(160));
            let quotes = format!("{} x", ">".repeat(160));
            let lists = format!("{} x", "*".repeat(160));
            let macros = format!(
                "{}x\n{}",
                "{panel:title=x}\n".repeat(160),
                "{panel}\n".repeat(160)
            );
            assert!(read("mediawiki", &tables, &mut context).is_err());
            assert!(read("dokuwiki", &quotes, &mut context).is_err());
            assert!(read("mediawiki", &lists, &mut context).is_err());
            assert!(read("jira", &macros, &mut context).is_err());
            let mut block = Block::BlockQuote(vec![]);
            for _ in 0..160 {
                block = Block::BlockQuote(vec![block]);
            }
            let doc = Pandoc {
                blocks: vec![block],
                ..Default::default()
            };
            for format in ["dokuwiki", "jira"] {
                assert!(
                    super::writer(format)
                        .unwrap()
                        .write(&doc, &WriterOptions::default(), &mut context)
                        .is_err()
                );
            }
            for depth in [1, 128] {
                let table = format!("{}x\n{}", "{|\n|\n".repeat(depth), "|}\n".repeat(depth));
                let document = read("mediawiki", &table, &mut context).unwrap();
                assert!(
                    super::writer("mediawiki")
                        .unwrap()
                        .write(&document, &WriterOptions::default(), &mut context)
                        .is_ok()
                );
                let quote = format!("{} x", ">".repeat(depth));
                assert!(read("dokuwiki", &quote, &mut context).is_ok());
                let panels = format!(
                    "{}x\n{}",
                    "{panel:title=x}\n".repeat(depth - 1),
                    "{panel}\n".repeat(depth - 1)
                );
                assert!(read("jira", &panels, &mut context).is_ok());
                let notes = format!("{}x{}", "<ref>".repeat(depth), "</ref>".repeat(depth));
                assert!(read("mediawiki", &notes, &mut context).is_ok());
                let superscripts = format!("{}x{}", "<sup>".repeat(depth), "</sup>".repeat(depth));
                assert!(read("mediawiki", &superscripts, &mut context).is_ok());
                let links = format!("{}x{}", "[[a|".repeat(depth), "]]".repeat(depth));
                assert!(read("dokuwiki", &links, &mut context).is_ok());
                assert!(read("mediawiki", &links, &mut context).is_ok());

                let html_list = format!(
                    "{}x{}",
                    "<ul><li>".repeat(depth),
                    "</li></ul>".repeat(depth)
                );
                let document = read("mediawiki", &html_list, &mut context).unwrap();
                let mut blocks = document.blocks.as_slice();
                for _ in 0..depth {
                    let [Block::BulletList(items)] = blocks else {
                        panic!("expected a bullet list");
                    };
                    blocks = &items[0];
                }
                assert_eq!(blocks, [Block::Plain(vec![Inline::Str("x".into())])]);

                let notes = format!("{}x{}", "((".repeat(depth), "))".repeat(depth));
                let document = read("dokuwiki", &notes, &mut context).unwrap();
                let mut blocks = document.blocks.as_slice();
                for _ in 0..depth {
                    let [Block::Para(items) | Block::Plain(items)] = blocks else {
                        panic!("expected note content");
                    };
                    let [Inline::Note(nested)] = items.as_slice() else {
                        panic!("expected a note");
                    };
                    blocks = nested;
                }
                assert!(matches!(blocks, [Block::Para(items) | Block::Plain(items)]
                    if items == &[Inline::Str("x".into())]));
                let mixed = format!(
                    "{{|\n| <ref>{}x</ref>\n|}}",
                    "*".repeat(depth.saturating_sub(2).max(1))
                );
                assert!(read("mediawiki", &mixed, &mut context).is_ok());
            }
            for (format, text) in [("creole", "**//x//**"), ("jira", "{*}{_}x{_}{*}")] {
                let document = read(format, text, &mut context).unwrap();
                assert!(matches!(
                    document.blocks.as_slice(),
                    [Block::Para(items)]
                        if matches!(items.as_slice(), [Inline::Strong(items)]
                            if matches!(items.as_slice(), [Inline::Emph(_)]))
                ));
                if let Some(writer) = super::writer(format) {
                    let mut item = Inline::Str("x".into());
                    for _ in 0..128 {
                        item = Inline::Emph(vec![item]);
                    }
                    let document = Pandoc {
                        blocks: vec![Block::Para(vec![item])],
                        ..Default::default()
                    };
                    assert!(
                        writer
                            .write(&document, &WriterOptions::default(), &mut context)
                            .is_ok()
                    );
                }
            }
            context.limits.max_nesting_depth = 160;
            assert!(read("mediawiki", &lists, &mut context).is_ok());
            assert!(read("dokuwiki", &quotes, &mut context).is_ok());
            assert!(
                super::writer("dokuwiki")
                    .unwrap()
                    .write(&doc, &WriterOptions::default(), &mut context)
                    .is_err()
            );
            context.limits.max_nesting_depth = 161;
            assert!(
                super::writer("dokuwiki")
                    .unwrap()
                    .write(&doc, &WriterOptions::default(), &mut context)
                    .is_ok()
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn mediawiki_thumbnail_duplication_respects_the_output_limit() {
    let mut block = Block::Plain(vec![Inline::Str("x".into())]);
    for _ in 0..40 {
        block = Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Note(vec![block])],
            Target::new("a.png", "fig:"),
        )]);
    }
    let doc = Pandoc {
        blocks: vec![block],
        ..Default::default()
    };
    let mut context = Context::pure();
    context.limits.max_input_size = 4096;
    let error = super::writer("mediawiki")
        .unwrap()
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap_err();
    assert!(error.to_string().contains("output size limit"));
}

#[test]
fn each_writer_respects_the_output_limit() {
    let doc = read("mediawiki", "''a'' b\n\nc", &mut Context::pure()).unwrap();
    for format in ["mediawiki", "dokuwiki", "jira", "xwiki", "zimwiki"] {
        let mut context = Context::pure();
        let mut write = |limit| {
            context.limits.max_output_size = limit;
            let writer = super::writer(format).unwrap();
            let output = writer.write(&doc, &WriterOptions::default(), &mut context);
            output.map(weavon_core::Output::into_bytes)
        };
        let text = write(1_000).unwrap();
        assert_eq!(write(text.len() as u64).unwrap(), text, "{format}");
        let error = write(text.len() as u64 - 1).unwrap_err();
        assert!(error.to_string().contains("output size limit"), "{format}");
    }
}

#[test]
fn dokuwiki_table_padding_respects_the_output_limit() {
    let doc = read(
        "dokuwiki",
        &format!("| {} |\n{}", "x".repeat(80), "| y |\n".repeat(4)),
        &mut Context::pure(),
    )
    .unwrap();
    let mut context = Context::pure();
    context.limits.max_input_size = 150;
    let error = super::writer("dokuwiki")
        .unwrap()
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap_err();
    assert!(error.to_string().contains("output size limit"));
}

#[test]
fn mediawiki_image_options_preserve_captions_and_fall_back_to_links() {
    for field in ["thumb x", "leftover", "frame |Cap"] {
        let doc = read(
            "mediawiki",
            &format!("x [[File:a.png|{field}]]"),
            &mut Context::pure(),
        )
        .unwrap();
        assert!(matches!(
            doc.blocks.as_slice(),
            [Block::Para(items)] if matches!(
                items.last(), Some(Inline::Link(b))
                    if b.0.has_class("wikilink") && b.2.title == field
            )
        ));
    }
    let doc = read(
        "mediawiki",
        "x [[File:a.png| thumb|Cap ]]",
        &mut Context::pure(),
    )
    .unwrap();
    assert!(matches!(
        doc.blocks.as_slice(),
        [Block::Para(items)] if matches!(
            items.last(), Some(Inline::Image(b))
                if b.1.first() == Some(&Inline::Space)
                    && b.1.last() == Some(&Inline::Space)
                    && b.2.title == " thumb|Cap "
        )
    ));
}

#[test]
fn mediawiki_links_can_extend_over_line_breaks() {
    let doc = read(
        "mediawiki",
        "[https://example.org a\nb]\n\n[[a\n\nb]]\n\n[[x|a\n\nb]]",
        &mut Context::pure(),
    )
    .unwrap();
    let [
        Block::Para(external),
        Block::Para(wiki),
        Block::Para(first),
        Block::Para(last),
    ] = doc.blocks.as_slice()
    else {
        panic!("expected four paragraphs");
    };
    assert!(matches!(external.as_slice(), [Inline::Link(b)]
        if b.1.contains(&Inline::SoftBreak)));
    assert!(matches!(wiki.as_slice(), [Inline::Link(b)]
        if b.2.url == "a_b"));
    assert_eq!(first, &[Inline::Str("[[x|a".into())]);
    assert_eq!(last, &[Inline::Str("b]]".into())]);
}

#[test]
fn mediawiki_table_splits_same_line_regions_and_keeps_attribute_continuations() {
    let doc = read(
        "mediawiki",
        "{|\n! <nowiki>a!!b</nowiki>\n|-\n| {{x|a||b}}\n| rowspan=2 more\n|}",
        &mut Context::pure(),
    )
    .unwrap();
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected a table");
    };
    assert_eq!(table.head.rows[0].cells.len(), 2);
    let [left, right] = table.bodies[0].body[0].cells.as_slice() else {
        panic!("expected two cells");
    };
    assert_eq!(
        left.content,
        [Block::raw_block(
            Format("mediawiki".into()),
            "{{x|a||b}}".into()
        )]
    );
    assert!(matches!(right.content.as_slice(), [Block::Para(items)]
        if items.first() == Some(&Inline::Str("rowspan=2".into()))));
}

#[test]
fn jira_code_macros_end_at_the_first_literal_closer() {
    let doc = read(
        "jira",
        "{code:python}\n{code:java}\n{color:red}[x]{color}\n{code}\n\n{noformat}\n{noformat:x}\n{noformat}",
        &mut Context::pure(),
    )
    .unwrap();
    let [
        Block::CodeBlock(code_block),
        Block::CodeBlock(literal_block),
    ] = doc.blocks.as_slice()
    else {
        panic!("expected two code blocks");
    };
    let (code_attr, code) = &**code_block;
    let (literal_attr, literal) = &**literal_block;
    assert!(code_attr.has_class("python"));
    assert_eq!(code, "{code:java}\n{color:red}[x]{color}\n");
    assert!(literal_attr.is_empty());
    assert_eq!(literal, "{noformat:x}\n");
}

#[test]
fn mediawiki_example_list_and_dropped_raw_inline_spacing_match_pandoc() {
    use weavon_ast::{Format, ListAttributes, ListNumberDelim, ListNumberStyle};

    let doc = Pandoc {
        blocks: vec![
            Block::ordered_list(
                ListAttributes {
                    start: 1,
                    style: ListNumberStyle::Example,
                    delim: ListNumberDelim::TwoParens,
                },
                vec![vec![Block::Plain(vec![Inline::Str("ex".into())])]],
            ),
            Block::Para(vec![
                Inline::Str("Before".into()),
                Inline::Space,
                Inline::raw_inline(Format::new("latex"), "\\foo{x}".into()),
                Inline::Space,
                Inline::Str("after.".into()),
            ]),
            Block::Para(vec![
                Inline::raw_inline(Format::new("latex"), "\\foo{x}".into()),
                Inline::Space,
                Inline::Str("Start.".into()),
            ]),
            Block::Para(vec![
                Inline::Str("left".into()),
                Inline::Space,
                Inline::raw_inline(Format::new("latex"), "DROP".into()),
            ]),
        ],
        ..Pandoc::default()
    };
    let out = crate::writer::write(
        crate::Wiki::Media,
        &doc,
        &WriterOptions::default(),
        &mut Context::pure(),
    )
    .expect("mediawiki output");
    assert_eq!(
        out,
        "<ol style=\"list-style-type: example;\">\n<li>ex</li></ol>\n\nBefore after.\n\nStart.\n\nleft\n"
    );
}

#[test]
fn wiki_writers_match_pandoc_on_block_edge_spaces_and_breaks() {
    use weavon_ast::{
        Alignment, Caption, Cell, ColSpec, ColWidth, ListAttributes, ListNumberDelim,
        ListNumberStyle, Row, Table, TableBody, TableFoot, TableHead,
    };

    let render = |format: &str, blocks: Vec<Block>| -> String {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        let bytes = super::writer(format)
            .expect("wiki writer")
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .expect("write wiki")
            .into_bytes();
        let mut text = String::from_utf8(bytes).expect("utf-8");
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text
    };
    let s = |v: &str| Inline::Str(v.into());
    let simple_table = |cap: Vec<Block>, head: Vec<Block>, body: Vec<Block>| {
        Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption {
                short: None,
                long: cap,
            },
            col_specs: vec![ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            }],
            head: TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        attr: Attr::default(),
                        align: Alignment::AlignDefault,
                        row_span: 1,
                        col_span: 1,
                        content: head,
                    }],
                }],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: vec![],
                body: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        attr: Attr::default(),
                        align: Alignment::AlignDefault,
                        row_span: 1,
                        col_span: 1,
                        content: body,
                    }],
                }],
            }],
            foot: TableFoot::default(),
        }))
    };

    let checkbox = vec![Block::BulletList(vec![vec![Block::Plain(vec![
        s("\u{2610}"),
        Inline::Space,
    ])]])];
    assert_eq!(render("mediawiki", checkbox.clone()), "* \u{2610}\n");
    assert_eq!(render("xwiki", checkbox), "*. \u{2610}\n");

    // MediaWiki: edge spaces across block types and LineBreak boundaries.
    assert_eq!(
        render(
            "mediawiki",
            vec![Block::BulletList(vec![vec![Block::Plain(vec![
                Inline::Space,
                s("x"),
                Inline::SoftBreak,
            ])]])]
        ),
        "* x\n"
    );
    assert_eq!(
        render(
            "mediawiki",
            vec![Block::ordered_list(
                ListAttributes {
                    start: 1,
                    style: ListNumberStyle::Decimal,
                    delim: ListNumberDelim::Period,
                },
                vec![vec![Block::Plain(vec![
                    Inline::Space,
                    s("x"),
                    Inline::Space
                ])]],
            )]
        ),
        "# x\n"
    );
    assert_eq!(
        render(
            "mediawiki",
            vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![s("x"), Inline::LineBreak],
            )]
        ),
        "<span id=\"h\"></span>\n= x<br />\n=\n"
    );
    assert_eq!(
        render(
            "mediawiki",
            vec![simple_table(
                vec![Block::Plain(vec![Inline::Space, s("c"), Inline::Space])],
                vec![Block::Plain(vec![Inline::Space, s("h"), Inline::Space])],
                vec![Block::Para(vec![Inline::Space, s("b"), Inline::Space])],
            )]
        ),
        "{| class=\"wikitable\"\n|+  c\n|-\n! h\n|-\n| b\n|}\n"
    );
    assert_eq!(
        render(
            "mediawiki",
            vec![Block::DefinitionList(vec![(
                vec![Inline::Space, s("t"), Inline::LineBreak],
                vec![vec![Block::Plain(vec![
                    Inline::Space,
                    s("d"),
                    Inline::Space
                ])]],
            )])]
        ),
        "; t<br />\n:  d\n"
    );
    assert_eq!(
        render(
            "mediawiki",
            vec![Block::LineBlock(vec![
                vec![Inline::Space, s("a"), Inline::Space],
                vec![Inline::Space, s("b"), Inline::Space],
            ])]
        ),
        "a <br />\nb\n"
    );
    assert_eq!(
        render(
            "mediawiki",
            vec![Block::BlockQuote(vec![Block::Para(vec![
                Inline::Space,
                s("x"),
                Inline::Space,
            ])])]
        ),
        "<blockquote> x\n</blockquote>\n"
    );
    assert_eq!(
        render("mediawiki", vec![Block::Para(vec![Inline::Space, s("*x")])]),
        "<nowiki></nowiki> *x\n"
    );

    // XWiki: trims list items, keeps spaces on table cells, wraps Para cells.
    assert_eq!(
        render(
            "xwiki",
            vec![simple_table(
                vec![],
                vec![Block::Plain(vec![Inline::Space, s("h")])],
                vec![Block::Para(vec![s("b"), Inline::Space])],
            )]
        ),
        "|= h\n|(((b \n)))\n"
    );

    // ZimWiki: keeps table cell spaces and body Para/LineBreak layout.
    assert_eq!(
        render(
            "zimwiki",
            vec![simple_table(
                vec![],
                vec![Block::Plain(vec![Inline::Space, s("h")])],
                vec![Block::Para(vec![Inline::LineBreak, s("x")])],
            )]
        ),
        "| h  |\n|----|\n|\\nx\n|\n"
    );

    // DokuWiki: preserves end LineBreak and table cell spaces.
    assert_eq!(
        render(
            "dokuwiki",
            vec![Block::Para(vec![s("x"), Inline::LineBreak])]
        ),
        "x\\\\\n\n"
    );
    assert_eq!(
        render(
            "dokuwiki",
            vec![simple_table(
                vec![Block::Plain(vec![s("c"), Inline::Space])],
                vec![Block::Plain(vec![Inline::Space, s("h")])],
                vec![Block::Para(vec![s("x"), Inline::LineBreak])],
            )]
        ),
        "c \n^ h  ^\n|x\\\\ |\n"
    );

    // Jira: preserves end LineBreak and uses {quote} for multiline blockquotes.
    assert_eq!(
        render("jira", vec![Block::Plain(vec![s("x"), Inline::LineBreak])]),
        "x\n\n"
    );
    assert_eq!(
        render(
            "jira",
            vec![Block::BlockQuote(vec![Block::Para(vec![
                Inline::LineBreak,
                s("x"),
            ])])]
        ),
        "{quote}\n\nx\n{quote}\n"
    );
}

fn render_dokuwiki_from_mediawiki(text: &str) -> Vec<u8> {
    let doc = read("mediawiki", text, &mut Context::pure()).expect("read mediawiki");
    super::writer("dokuwiki")
        .expect("dokuwiki writer")
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .expect("write dokuwiki")
        .into_bytes()
}

#[test]
fn dokuwiki_table_cell_gives_two_breaks_between_blocks() {
    let render = render_dokuwiki_from_mediawiki;
    assert_eq!(render("{|\n|\na\n\nb\n|}\n"), b"|a\\\\ \\\\ b|\n");
    assert_eq!(
        render("{|\n|\na\n\nb\n\nc\n|}\n"),
        b"|a\\\\ \\\\ b\\\\ \\\\ c|\n"
    );
}

#[test]
fn dokuwiki_table_cell_list_has_one_indent_level_less() {
    let render = render_dokuwiki_from_mediawiki;
    assert_eq!(render("{|\n|\n* a\n* b\n|}\n"), b"|* a\\\\ * b|\n");
    assert_eq!(render("{|\n|\n* a\n** b\n|}\n"), b"|* a\\\\   * b|\n");
}

#[test]
fn dokuwiki_code_block_after_item_text_ends_the_item() {
    let s = |v: &str| Inline::Str(v.into());
    let item = |text: &str| {
        vec![
            Block::Plain(vec![s(text)]),
            Block::CodeBlock(Box::new((Attr::default(), "x".into()))),
        ]
    };
    let doc = Pandoc {
        blocks: vec![
            Block::BulletList(vec![item("a"), vec![Block::Plain(vec![s("b")])]]),
            Block::BulletList(vec![item("c")]),
            Block::Para(vec![s("z")]),
        ],
        ..Pandoc::default()
    };
    let text = super::writer("dokuwiki")
        .expect("dokuwiki writer")
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .expect("write dokuwiki")
        .into_bytes();
    assert_eq!(
        String::from_utf8(text).expect("utf-8"),
        "  * a<code>\nx\n</code>\n\n  * b\n\n  * c<code>\nx\n</code>\n\n\nz\n"
    );
}

#[test]
fn mediawiki_code_block_keeps_each_highlight_language() {
    let names = weavon_data::cold::get(weavon_data::cold::WIKI_HIGHLIGHT_LANGUAGES);
    let writer = super::writer("mediawiki").expect("mediawiki writer");
    for name in names.lines().chain(["", "a", "no-language", "~"]) {
        let known = names.lines().any(|line| line == name);
        let attr = Attr::new("", vec![name.into()], vec![]);
        let doc = Pandoc {
            blocks: vec![Block::code_block(attr, "x".into())],
            ..Pandoc::default()
        };
        let text = writer
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .expect("write mediawiki")
            .into_bytes();
        let text = String::from_utf8(text).expect("utf-8");
        assert_eq!(
            text.starts_with("<syntaxhighlight"),
            known,
            "{name}: {text}"
        );
    }
}

#[test]
fn mediawiki_table_row_start_templates_match_pandoc_3_15() {
    let error_cases = [
        (
            "{|\n|-\n{{foo|x}}\n| a\n|}\n",
            "Error at (line 4, column 2):\nunexpected ' '\n| a\n ^",
        ),
        (
            "{|\n|-\n{{row|a|b}}\n|-\n| c\n|}\n",
            "Error at (line 4, column 2):\nunexpected '-'\n|-\n ^",
        ),
        (
            "{|\n|-\n{{foo|x}}\n! a\n|}\n",
            "Error at (line 4, column 1):\nunexpected '!'\n! a\n^",
        ),
        (
            "{|\n|-\n{{foo|x}} | a\n|}\n",
            "Error at (line 3, column 12):\nunexpected ' '\n{{foo|x}} | a\n           ^",
        ),
        (
            "{|\n|-\n{{foo|x}} hello\n| a\n|}\n",
            "Error at (line 3, column 11):\nunexpected 'h'\n{{foo|x}} hello\n          ^",
        ),
        (
            "{|\n|-\n  {{foo|x}}\n| a\n|}\n",
            "Error at (line 3, column 3):\nunexpected '{'\n  {{foo|x}}\n  ^",
        ),
        (
            "{|\n|-\n{{foo|x}}\n{{bar|y}}\n| a\n|}\n",
            "Error at (line 4, column 1):\nunexpected '{'\n{{bar|y}}\n^",
        ),
        (
            "{|\n|-\n{{foo\n|x}}\n| a\n|}\n",
            "Error at (line 5, column 2):\nunexpected ' '\n| a\n ^",
        ),
        (
            "{|\n|-\n<!-- c -->\n| a\n|}\n",
            "Error at (line 4, column 2):\nunexpected ' '\n| a\n ^",
        ),
        (
            "{|\n|-\nhello\n| a\n|}\n",
            "Error at (line 3, column 1):\nunexpected 'h'\nhello\n^",
        ),
    ];
    for (input, expected) in error_cases {
        let err = read("mediawiki", input, &mut Context::pure()).expect_err(input);
        assert_eq!(err.exit_code(), 64, "{input:?}");
        assert_eq!(err.to_string(), expected, "{input:?}");
    }

    assert!(
        read(
            "mediawiki",
            "{|\n|-\n{{foo|x\n| a\n|}\n",
            &mut Context::pure()
        )
        .is_err()
    );

    let single = read("mediawiki", "{|\n|-\n{{foo|x}}\n|}\n", &mut Context::pure()).unwrap();
    let Block::Table(table) = &single.blocks[0] else {
        panic!("expected table");
    };
    assert_eq!(table.bodies[0].body.len(), 1);
    assert_eq!(
        table.bodies[0].body[0].cells[0].content,
        vec![Block::raw_block(
            Format::new("mediawiki"),
            "{{foo|x}}".into()
        )]
    );

    let multi = read(
        "mediawiki",
        "{|\n|-\n{{foo|x}}{{bar|y}} || a\n| b\n|}\n",
        &mut Context::pure(),
    )
    .unwrap();
    let Block::Table(table) = &multi.blocks[0] else {
        panic!("expected table");
    };
    assert_eq!(table.bodies[0].body[0].cells.len(), 4);
    assert_eq!(
        table.bodies[0].body[0].cells[0].content,
        vec![Block::raw_block(
            Format::new("mediawiki"),
            "{{foo|x}}".into()
        )]
    );
    assert_eq!(
        table.bodies[0].body[0].cells[1].content,
        vec![Block::raw_block(
            Format::new("mediawiki"),
            "{{bar|y}}".into()
        )]
    );

    let before_row = read(
        "mediawiki",
        "{|\n{{foo|x}}\n| a\n|}\n",
        &mut Context::pure(),
    )
    .unwrap();
    let Block::Table(table) = &before_row.blocks[0] else {
        panic!("expected table");
    };
    assert_eq!(table.bodies[0].body.len(), 1);
    assert_eq!(table.bodies[0].body[0].cells.len(), 1);

    let after_cell = read(
        "mediawiki",
        "{|\n|-\n| a\n{{foo|x}}\n| b\n|}\n",
        &mut Context::pure(),
    )
    .unwrap();
    let Block::Table(table) = &after_cell.blocks[0] else {
        panic!("expected table");
    };
    assert_eq!(table.bodies[0].body[0].cells.len(), 2);
}

fn native() -> Context {
    Context::pure().with_compat(weavon_core::CompatMode::Native)
}

/// Returns the cells of each body row of the first block. A raw block gives its source.
fn body_cells(doc: &Pandoc) -> Vec<Vec<String>> {
    let Some(Block::Table(table)) = doc.blocks.first() else {
        panic!("expected a table, found {:?}", doc.blocks);
    };
    let text = |block: &Block| match block {
        Block::Plain(items) | Block::Para(items) => {
            weavon_core::shared::stringify(items).to_string()
        }
        Block::RawBlock(raw) => raw.1.to_string(),
        other => format!("{other:?}"),
    };
    table
        .bodies
        .iter()
        .flat_map(|body| &body.body)
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| cell.content.iter().map(text).collect())
                .collect()
        })
        .collect()
}

#[test]
fn mediawiki_native_mode_reads_cells_after_a_line_that_pandoc_3_15_refuses() {
    for line in [
        "<!-- first -->",
        "<!-- a -->{{small|x}}",
        "<!-- a\nb -->",
        "<!-- a\n| z\n|-\nb -->",
        "<!-- a\n|}\nb -->",
        "  <!-- a -->",
        "{{small|x}}",
        "{{small\n|x}}",
        "{{small|x}} text",
        "{{small|x}}\n{{big|y}}",
        "{{{x}}}",
        "{{#if:x}}",
        "text",
        "[[A|b]]",
        "<b>x</b>",
        "<!-- a",
        "{{small|x",
    ] {
        let text = format!("{{|\n|-\n{line}\n| 1 || 2\n| 3\n|}}\n");
        let doc = read("mediawiki", &text, &mut native()).expect(line);
        assert_eq!(body_cells(&doc), [["1", "2", "3"]], "{text:?}");
        assert_eq!(doc.blocks.len(), 1, "{text:?}");
        let error = read("mediawiki", &text, &mut Context::pure()).expect_err(line);
        assert_eq!(error.exit_code(), 64, "{text:?}");
    }
}

#[test]
fn mediawiki_row_can_start_with_comments_then_templates() {
    for (rows, cells) in [
        ("|-\n<!-- a\nb -->\n", vec![vec![]]),
        ("|-\n<!-- a\n\nb -->\n", vec![vec![]]),
        ("|-\n\n<!-- a\nb -->\n\n", vec![vec![]]),
        ("|-\n<!-- a --><!-- b\nc -->\n", vec![vec![]]),
        ("|-\n<!-- a\n|-\n| y\nb -->\n", vec![vec![]]),
        ("|-\n<!-- a\n|}\nb -->\n", vec![vec![]]),
        ("|-\n<!-- a\n{|\nb -->\n", vec![vec![]]),
        ("|-\n<!-- x -->{{tpl}}\n", vec![vec!["{{tpl}}"]]),
        (
            "|-\n<!-- x\ny -->{{a}}{{b\n|c}}\n",
            vec![vec!["{{a}}", "{{b\n|c}}"]],
        ),
        ("|-\n<!-- a\nb --> || c\n| d\n", vec![vec!["c", "d"]]),
        ("|-\n<!-- a -->!! c || d\n", vec![vec!["c", "d"]]),
        ("|-\n<!-- x -->{{a}}|| b\n", vec![vec!["{{a}}", "b"]]),
        ("|- <!-- a\nb -->\n| c\n", vec![vec!["c"]]),
        ("|- <!-- a\n|}\nb -->\n| c\n", vec![vec!["c"]]),
        ("| a\n|- <!-- a\n\nb -->\n| c\n", vec![vec!["a"], vec!["c"]]),
    ] {
        let text = format!("{{|\n{rows}|}}\nafter\n");
        for mut context in [Context::pure(), native()] {
            let doc = read("mediawiki", &text, &mut context).expect(rows);
            assert_eq!(body_cells(&doc), cells, "{text:?}");
            assert_eq!(
                doc.blocks[1..],
                [Block::Para(vec![Inline::Str("after".into())])],
                "{text:?}"
            );
        }
    }
}

#[test]
fn mediawiki_comment_in_a_cell_does_not_hide_the_end_of_the_table() {
    for (row, cells) in [
        ("| text ", ["text <!--a", ""]),
        ("|text", ["text<!--a", ""]),
        ("|", ["<!--a", ""]),
        ("! text ", ["text <!--a", ""]),
        ("!text", ["text<!--a", ""]),
        ("\n| text ", ["text <!--a", ""]),
        ("| c || ", ["c", "<!--a"]),
        ("! c !! ", ["c", "<!--a"]),
        ("<!-- x -->|| text ", ["text <!--a", ""]),
        ("<!-- x\n|}\ny -->!! text ", ["text <!--a", ""]),
        ("{{t|z}}|| text ", ["{{t|z}}", "text <!--a"]),
    ] {
        let text = format!("{{|\n| 1 || 2\n|-\n{row}<!--a\n|}}\nb -->\n| y\n|}}\nafter\n");
        for mut context in [Context::pure(), native()] {
            let doc = read("mediawiki", &text, &mut context).expect(&text);
            assert_eq!(body_cells(&doc)[1..], [cells], "{text:?}");
            let [_, Block::Para(rest)] = doc.blocks.as_slice() else {
                panic!("expected one paragraph after the table for {text:?}");
            };
            assert_eq!(
                weavon_core::shared::stringify(rest),
                "b --> | y |} after",
                "{text:?}"
            );
        }
    }
}

#[test]
fn mediawiki_row_start_errors_give_the_position_of_pandoc_3_15() {
    for (row, expected) in [
        (
            "<!-- a\nb -->\n| c",
            "(line 5, column 2):\nunexpected ' '\n| c\n ^",
        ),
        (
            "<!-- a\nb --> c",
            "(line 4, column 7):\nunexpected 'c'\nb --> c\n      ^",
        ),
        (
            "<!-- a -->\n<!-- b -->",
            "(line 4, column 1):\nunexpected '<'\n<!-- b -->\n^",
        ),
        (
            "<!-- a -->{{t}}\n| c",
            "(line 4, column 2):\nunexpected ' '\n| c\n ^",
        ),
        (
            "{{t}}<!-- a -->",
            "(line 3, column 6):\nunexpected '<'\n{{t}}<!-- a -->\n     ^",
        ),
        (
            "<!-- a -->{{=x}}",
            "(line 3, column 13):\nunexpected '='\n<!-- a -->{{=x}}\n            ^",
        ),
        (
            "{{#if:x}}",
            "(line 3, column 3):\nunexpected '#'\n{{#if:x}}\n  ^",
        ),
        (
            "{{{x}}}",
            "(line 3, column 4):\nunexpected '{'\n{{{x}}}\n   ^",
        ),
        ("{|\n| c\n|}", "(line 3, column 2):\nunexpected '|'\n{|\n ^"),
        ("é", "(line 3, column 1):\nunexpected '\\233'\né\n^"),
        (
            "<!-- a",
            "(line 6, column 1):\nunexpected end of input\n\n^",
        ),
        (
            "<!-- a -->{{t",
            "(line 6, column 1):\nunexpected end of input\n\n^",
        ),
    ] {
        let text = format!("{{|\n|-\n{row}\n|}}\n");
        let error = read("mediawiki", &text, &mut Context::pure()).expect_err(row);
        assert_eq!(
            error.to_string(),
            format!("Error at {expected}"),
            "{text:?}"
        );
    }
}
