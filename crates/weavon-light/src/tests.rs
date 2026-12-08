use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
use weavon_core::{Context, Reader, ReaderOptions, Sources, WriterOptions, default_extensions};
use weavon_templates::Template;

use crate::{reader, writer};

fn read(name: &str, input: &str, context: &mut Context) -> weavon_core::Result<Pandoc> {
    let Some(Reader::Text(reader)) = reader(name) else {
        return Err(weavon_core::Error::UnknownReader(name.into()));
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(name);
    reader.read(&Sources::from_text(input), &options, context)
}

#[test]
fn registry_and_templates() {
    assert!(reader("vimdoc").is_none());
    assert!(reader("unknown").is_none());
    assert!(writer("unknown").is_none());
    for name in ["textile", "muse", "t2t", "haddock", "opml", "vimdoc"] {
        let writer = writer(name).expect("Missing writer.");
        assert!(writer.renders_template());
        let mut meta = Meta::default();
        meta.insert("title", MetaValue::MetaString("Title".into()));
        let doc = Pandoc {
            meta,
            blocks: vec![Block::header(
                1,
                Attr::default(),
                vec![Inline::Str("Section".into())],
            )],
        };
        let mut options = WriterOptions::default();
        options.template = Some(
            Template::compile(
                name,
                weavon_data::default_template(name).expect("Missing template."),
                128,
                &mut |_| Err(()),
            )
            .expect("Cannot compile template."),
        );
        let text = writer
            .write(&doc, &options, &mut Context::pure())
            .expect("Cannot write document.")
            .into_bytes();
        assert!(
            text.windows(b"Section".len())
                .any(|bytes| bytes == b"Section"),
            "{name}"
        );
    }
}

#[test]
fn textile_padding_limits_only_generated_cells() {
    let mut context = Context::pure();
    context.limits.max_table_cells = 0;
    assert!(read("textile", "|a|b|\n|c|d|", &mut context).is_ok());
    assert!(read("textile", "|a|b|\n|c|", &mut context).is_err());
}

#[test]
fn input_and_expansion_limits() {
    let mut context = Context::pure();
    context.limits.max_input_size = 8;
    assert!(read("muse", "an oversized document", &mut context).is_err());
    context.limits.max_input_size = 1024;
    let notes = format!("{}\n\nfn1. {}", "x[1] ".repeat(50), "note ".repeat(100));
    assert!(read("textile", &notes, &mut context).is_err());
    assert!(read("textile", "x[1]\n\nfn1. x[1]", &mut context).is_ok());
}

#[test]
fn opml_uses_reader_extensions_and_reports_invalid_xml() {
    let mut context = Context::pure();
    let doc = read("opml", r#"<opml><body><other><outline text="&lt;b&gt;label&lt;/b&gt;" _note="A *note*"/></other></body></opml>"#, &mut context).expect("Cannot read outline.");
    assert!(
        matches!(doc.blocks.as_slice(), [Block::Header(b), Block::Para(_)] if b.0 == 1 && matches!(b.2.as_slice(), [Inline::Strong(_)]))
    );
    let error = read("opml", "<opml><body>", &mut context).expect_err("Expected an XML error.");
    assert_eq!(error.exit_code(), 44);
}

fn on_small_stack(action: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(action)
        .expect("Cannot start test thread.")
        .join()
        .expect("Test thread failed.");
}

#[test]
fn readers_fit_a_two_mib_stack() {
    on_small_stack(|| {
        let mut context = Context::pure();
        let depth = context.limits.max_nesting_depth;
        let textile = (1..=depth)
            .map(|i| format!("{} item\n", "*".repeat(i)))
            .collect::<String>();
        assert!(read("textile", &textile, &mut context).is_ok());
        assert!(
            read(
                "textile",
                &format!("{textile}{} item", "*".repeat(depth + 1)),
                &mut context
            )
            .is_err()
        );
        for (name, prefix) in [("muse", " - "), ("t2t", "- ")] {
            let input = (0..depth)
                .map(|i| format!("{}{prefix}item\n", " ".repeat(i * 2)))
                .collect::<String>();
            assert!(read(name, &input, &mut context).is_ok(), "{name}");
            assert!(
                read(
                    name,
                    &format!("{input}{}{prefix}item", " ".repeat(depth * 2)),
                    &mut context
                )
                .is_err(),
                "{name}"
            );
        }
        assert!(
            read(
                "haddock",
                &format!("{}x", "/a ".repeat(10_000)),
                &mut context
            )
            .is_ok()
        );
        let nested_labels = |count: usize| {
            format!(
                "<opml><body>{}{}</body></opml>",
                "<outline text=\"x\">".repeat(count),
                "</outline>".repeat(count)
            )
        };
        assert!(read("opml", &nested_labels(depth - 2), &mut context).is_ok());
        assert!(read("opml", &nested_labels(depth - 1), &mut context).is_err());
        let markup = format!(
            "<opml><body><outline text=\"{}text{}\"/></body></opml>",
            "&lt;em&gt;".repeat(depth - 1),
            "&lt;/em&gt;".repeat(depth - 1)
        );
        assert!(read("opml", &markup, &mut context).is_ok());
    });
}

#[test]
fn readers_use_the_configured_depth() {
    on_small_stack(|| {
        let mut context = Context::pure();
        context.limits.max_nesting_depth = 160;
        let muse = |depth| {
            format!(
                "{}body{}",
                "<strong>".repeat(depth),
                "</strong>".repeat(depth)
            )
        };
        assert!(read("muse", &muse(160), &mut context).is_ok());
        assert!(read("muse", &muse(161), &mut context).is_err());
        let quotes = |depth| {
            format!(
                "{}body\n{}",
                "<quote>\n".repeat(depth),
                "</quote>\n".repeat(depth)
            )
        };
        assert!(read("muse", &quotes(160), &mut context).is_ok());
        assert!(read("muse", &quotes(161), &mut context).is_err());

        let textile = |depth: usize| {
            let mut text = String::from("Start[1]\n\n");
            for i in 1..depth {
                text.push_str(&format!("fn{i}. Note[{}]\n", i + 1));
            }
            text.push_str(&format!("fn{depth}. End."));
            text
        };
        assert!(read("textile", &textile(160), &mut context).is_ok());
        assert!(read("textile", &textile(161), &mut context).is_err());

        let quote = |depth| format!("{}Quoted", "\t".repeat(depth));
        assert!(read("t2t", &quote(160), &mut context).is_ok());
        assert!(read("t2t", &quote(161), &mut context).is_err());
    });
}

#[test]
fn unmatched_and_crossed_delimiters_make_progress() {
    on_small_stack(|| {
        for (format, input) in [
            ("textile", "*x "),
            ("muse", "<strong>x "),
            ("t2t", "[ a "),
            ("haddock", "< a "),
        ] {
            let text = format!("{}é]", input.repeat(20_000));
            assert!(
                read(format, &text, &mut Context::pure()).is_ok(),
                "{format}"
            );
        }
    });
}

#[test]
fn writers_fit_a_two_mib_stack() {
    on_small_stack(|| {
        let mut context = Context::pure();
        let mut blocks = vec![Block::Para(vec![Inline::Str("Body".into())])];
        for _ in 0..context.limits.max_nesting_depth {
            blocks = vec![Block::BlockQuote(blocks)];
        }
        let mut xs = vec![Inline::Str("Inline".into())];
        for _ in 0..context.limits.max_nesting_depth {
            xs = vec![Inline::Emph(xs)];
        }
        blocks.push(Block::Para(xs));
        let doc = Pandoc {
            meta: Meta::default(),
            blocks,
        };
        for name in ["textile", "muse", "t2t", "haddock", "opml", "vimdoc"] {
            let writer = writer(name).expect("Missing writer.");
            let options = WriterOptions::default();
            assert!(writer.write(&doc, &options, &mut context).is_ok(), "{name}");
            context.limits.max_nesting_depth -= 1;
            assert!(
                writer.write(&doc, &options, &mut context).is_err(),
                "{name}"
            );
            context.limits.max_nesting_depth += 1;
        }
    });
}

#[test]
fn definition_bodies_fit_a_two_mib_stack() {
    on_small_stack(|| {
        let mut context = Context::pure();
        let muse = |count| format!(" a{}", " :: a".repeat(count));
        let doc = read("muse", &muse(127), &mut context).expect("Cannot read definitions.");
        let mut blocks = doc.blocks.as_slice();
        for _ in 0..127 {
            let [Block::DefinitionList(items)] = blocks else {
                panic!("Expected a definition list.");
            };
            blocks = &items[0].1[0];
        }
        assert!(matches!(blocks, [Block::Para(_)]));
        let error = read("muse", &muse(130), &mut context).expect_err("Expected a depth error.");
        assert!(error.to_string().contains("nested too deeply"));

        let haddock = format!("{}x", "[a] ".repeat(127));
        let doc = read("haddock", &haddock, &mut context).expect("Cannot read definition.");
        let [Block::DefinitionList(items)] = doc.blocks.as_slice() else {
            panic!("Expected a definition list.");
        };
        assert!(matches!(items[0].1[0].as_slice(), [Block::Para(xs)] if xs.len() == 253));
    });
}

#[test]
fn textile_multiline_cells_fit_a_two_mib_stack() {
    on_small_stack(|| {
        let mut context = Context::pure();
        let depth = context.limits.max_nesting_depth;
        let table = |count| {
            let rows = (1..=count)
                .map(|level| format!("{} item", "*".repeat(level)))
                .collect::<Vec<_>>();
            format!("|{}|", rows.join("\n"))
        };
        let doc = read("textile", &table(depth - 1), &mut context).expect("Cannot read table.");
        let [Block::Table(table_block)] = doc.blocks.as_slice() else {
            panic!("Expected a table.");
        };
        assert!(matches!(
            table_block.bodies[0].body[0].cells[0].content.as_slice(),
            [Block::BulletList(_)]
        ));
        let error =
            read("textile", &table(depth), &mut context).expect_err("Expected a depth error.");
        assert!(error.to_string().contains("nested too deeply"));
    });
}

fn check_scaling(format: &str, pattern: &str, large: usize, check: impl Fn(&Pandoc, usize)) {
    use std::time::{Duration, Instant};
    let sample = |count| {
        let input = pattern.repeat(count);
        let start = Instant::now();
        let doc = read(format, &input, &mut Context::pure()).expect("Cannot read input.");
        let elapsed = start.elapsed();
        check(&doc, count);
        elapsed
    };
    let short = sample(large / 4);
    let long = sample(large);
    eprintln!(
        "{format}: {short:?} for {} repeats, {long:?} for {large} repeats.",
        large / 4
    );
    assert!(long < Duration::from_secs(1), "{format}: {long:?}");
    assert!(
        long < short * 10 + Duration::from_millis(30),
        "{format}: {short:?}, {long:?}"
    );
}

#[test]
fn t2t_autolinks_scan_at_word_starts() {
    check_scaling("t2t", "a(", 40_000, |doc, count| {
        assert!(matches!(
            doc.blocks.as_slice(),
            [Block::Para(xs)] if matches!(xs.as_slice(), [Inline::Str(text)] if text.len() == count * 2)
        ));
    });
}

#[test]
fn textile_unclosed_rows_scan_once() {
    check_scaling("textile", "|a\n", 20_000, |doc, count| {
        assert!(matches!(doc.blocks.as_slice(), [Block::Para(xs)] if xs.len() == count * 2 - 1));
    });
}

#[test]
fn writer_limits_indented_blocks_and_cells() {
    let mut context = Context::pure();
    context.limits.max_input_size = 16_384;
    let vimdoc = writer("vimdoc").expect("Missing writer.");
    let check_limit = |blocks, context: &mut Context| {
        let error = vimdoc
            .write(
                &Pandoc {
                    meta: Meta::default(),
                    blocks,
                },
                &WriterOptions::default(),
                context,
            )
            .expect_err("Expected an output limit error.");
        assert!(error.to_string().contains("output is too large"));
    };
    let quote = |block| (0..70).fold(block, |block, _| Block::BlockQuote(vec![block]));
    check_limit(
        vec![quote(Block::Para(
            (0..400)
                .flat_map(|_| [Inline::Str("x".into()), Inline::Space])
                .collect(),
        ))],
        &mut context,
    );
    check_limit(
        vec![Block::Table(Box::new(weavon_ast::Table {
            col_specs: vec![weavon_ast::ColSpec::default()],
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row {
                    cells: vec![weavon_ast::Cell {
                        content: vec![quote(Block::code_block(
                            Attr::default(),
                            "x\n".repeat(400).into(),
                        ))],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))],
        &mut context,
    );
}

#[test]
fn t2t_path_macros_use_context() {
    let mut context = Context::pure();
    context.state.input_files = vec!["src/doc.t2t".into()];
    context.state.output_file = Some("out/doc.native".into());
    let doc =
        read("t2t", "Wrote %%infile to %%outfile.", &mut context).expect("Cannot read macros.");
    assert!(matches!(
        doc.blocks.as_slice(),
        [Block::Para(xs)] if matches!(
            xs.as_slice(),
            [Inline::Str(_), Inline::Space, Inline::Str(input), Inline::Space, Inline::Str(_),
                Inline::Space, Inline::Str(output)]
                if input == "src/doc.t2t" && output == "out/doc.native."
        )
    ));
}

#[test]
fn t2t_date_macros_use_the_host_clock() -> weavon_core::Result<()> {
    let host = weavon_core::PureHost {
        environment: [("SOURCE_DATE_EPOCH".into(), "86400".into())].into(),
        ..Default::default()
    };
    let doc = read(
        "t2t",
        "%%date\n\nx %%date(%Y) y\n\n%%mtime\n\n%%mtime(%H)\n",
        &mut Context::new(Box::new(host)),
    )?;
    let date = Inline::Str("1970-01-02".into());
    assert_eq!(
        doc.blocks,
        [
            Block::Para(vec![date.clone()]),
            Block::Para(vec![
                Inline::Str("x".into()),
                Inline::Space,
                date,
                Inline::Space,
                Inline::Str("y".into())
            ]),
            Block::Para(vec![Inline::Str(Default::default())]),
            Block::Para(vec![Inline::Str(Default::default())]),
        ]
    );
    Ok(())
}

/// Regression: native mode put `title: R&D` in the OPML head as it is, which
/// is not well-formed XML. Compat mode keeps the Pandoc 3.13 output.
#[test]
fn opml_native_escapes_the_metadata_of_the_head() {
    let mut meta = Meta::default();
    meta.insert("title", MetaValue::MetaString("R&D <x>".into()));
    meta.insert("author", MetaValue::MetaString("A & B".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::header(
            1,
            Attr::default(),
            vec![Inline::Str("H".into())],
        )],
    };
    let mut options = WriterOptions::default();
    options.template = Some(
        Template::compile(
            "opml",
            weavon_data::default_template("opml").expect("Missing template."),
            128,
            &mut |_| Err(()),
        )
        .expect("Cannot compile template."),
    );
    let mut write = |native: bool| {
        options.native_features = native;
        let bytes = writer("opml")
            .expect("Missing writer.")
            .write(&doc, &options, &mut Context::pure())
            .expect("Cannot write document.")
            .into_bytes();
        String::from_utf8(bytes).expect("UTF-8")
    };
    let native = write(true);
    assert!(
        native.contains("<title>R&amp;D &lt;x&gt;</title>"),
        "{native}"
    );
    assert!(
        native.contains("<ownerName>A &amp; B</ownerName>"),
        "{native}"
    );
    weavon_archive::xml::parse(
        &native,
        &weavon_archive::xml::XmlLimits::default(),
        weavon_archive::xml::XmlOptions::default(),
    )
    .expect("well-formed XML");
    assert!(write(false).contains("<title>R&D <x></title>"));
}

#[test]
fn light_writers_match_pandoc_on_block_edge_spaces_and_breaks() {
    let run = |format: &str, blocks: Vec<Block>| {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks,
        };
        let bytes = writer(format)
            .expect("Missing writer.")
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .expect("Cannot write document.")
            .into_bytes();
        String::from_utf8(bytes).expect("UTF-8")
    };

    // OPML trims header text and escapes embedded line breaks.
    assert_eq!(
        run(
            "opml",
            vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![Inline::LineBreak, Inline::Str("x".into()), Inline::Space],
            )],
        ),
        "<outline text=\"&lt;br /&gt;&#10;x\">\n</outline>"
    );

    // Haddock keeps edge spaces and leading line breaks in headers.
    assert_eq!(
        run(
            "haddock",
            vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![Inline::Space, Inline::Str("x".into())],
            )],
        ),
        "=  x\n#h#"
    );

    // Muse escapes leading block space with <verbatim></verbatim> and keeps <br> inline on single-line blocks.
    assert_eq!(
        run(
            "muse",
            vec![Block::Para(vec![Inline::Space, Inline::Str("x".into())])],
        ),
        "<verbatim></verbatim> x"
    );
    assert_eq!(
        run(
            "muse",
            vec![Block::LineBlock(vec![
                vec![Inline::LineBreak, Inline::Str("x".into())],
                vec![Inline::Str("b".into())],
            ])],
        ),
        "> <br>x\n> b"
    );

    // T2t trims trailing spaces in list items, avoids hang indent on line breaks, and joins line blocks with \\.
    assert_eq!(
        run(
            "t2t",
            vec![Block::BulletList(vec![vec![Block::Plain(vec![
                Inline::Str("☐".into()),
                Inline::Space,
            ])]])],
        ),
        "- ☐"
    );
    assert_eq!(
        run(
            "t2t",
            vec![Block::BulletList(vec![vec![Block::Plain(vec![
                Inline::LineBreak,
                Inline::Str("x".into()),
            ])]])],
        ),
        "- \\\\\nx"
    );
    assert_eq!(
        run(
            "t2t",
            vec![Block::LineBlock(vec![
                vec![Inline::Str("a".into())],
                vec![Inline::Str("x".into()), Inline::LineBreak],
            ])],
        ),
        "a\\\\\nx\\\\\n\n"
    );

    // Textile preserves edge line breaks in paragraphs, line blocks, and blockquotes, and trims them in table cells.
    assert_eq!(
        run(
            "textile",
            vec![Block::Para(vec![
                Inline::Str("x".into()),
                Inline::LineBreak
            ])],
        ),
        "x\n\n"
    );
    assert_eq!(
        run(
            "textile",
            vec![Block::BlockQuote(vec![Block::Para(vec![
                Inline::Space,
                Inline::Str("x".into()),
            ])])],
        ),
        "bq.  x\n\n\n"
    );

    // Vimdoc counts line breaks in header tag alignment and handles multiline table cells.
    assert_eq!(
        run(
            "vimdoc",
            vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![Inline::LineBreak, Inline::Str("x".into())],
            )],
        ),
        format!("{}\n\nx{}*h*", "=".repeat(72), " ".repeat(69))
    );
    let make_table = |body_block: Block| {
        vec![Block::Table(Box::new(weavon_ast::Table {
            col_specs: vec![weavon_ast::ColSpec::default()],
            head: weavon_ast::TableHead {
                rows: vec![weavon_ast::Row {
                    cells: vec![weavon_ast::Cell {
                        content: vec![Block::Plain(vec![Inline::Str("h".into())])],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            },
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row {
                    cells: vec![weavon_ast::Cell {
                        content: vec![body_block],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))]
    };
    assert_eq!(
        run(
            "vimdoc",
            make_table(Block::Para(vec![
                Inline::LineBreak,
                Inline::Str("x".into())
            ])),
        ),
        "[TABLE]"
    );
    assert_eq!(
        run(
            "vimdoc",
            make_table(Block::Plain(vec![
                Inline::LineBreak,
                Inline::Str("x".into()),
            ])),
        ),
        "    h ~\n\n    x"
    );
}

#[test]
fn textile_code_block_at_the_end_keeps_the_pandoc_line_ends() {
    let code = |classes: Vec<weavon_ast::Text>, text: &str| {
        Block::CodeBlock(Box::new((Attr::new("", classes, vec![]), text.into())))
    };
    let render = |blocks| {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks,
        };
        let output = writer("textile")
            .expect("Missing writer.")
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .expect("Textile output");
        String::from_utf8(output.into_bytes()).expect("UTF-8 output")
    };
    assert_eq!(render(vec![code(vec![], "a\n")]), "bc. a\n\n\n");
    assert_eq!(render(vec![code(vec![], "a")]), "bc. a\n\n");
    assert_eq!(
        render(vec![code(vec!["python".into()], "a\n  b\n")]),
        "bc(python). a\n  b\n\n\n"
    );
    assert_eq!(render(vec![code(vec![], "a\n\n")]), "<pre>\na\n\n\n</pre>");
}
