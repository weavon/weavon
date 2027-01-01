use weavon_ast::{Attr, Block, Inline, MathType, Meta, MetaValue, Pandoc};
use weavon_core::shared::stringify_blocks;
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
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(long < Duration::from_secs(1), "{format}: {long:?}");
        assert!(
            long < short * 10 + Duration::from_millis(30),
            "{format}: {short:?}, {long:?}"
        );
    }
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
            col_specs: vec![weavon_ast::ColSpec::default()].into(),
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
fn deterministic_t2t_date_uses_the_context() {
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(1_700_000_000));
    let doc = read("t2t", "%%date\n", &mut context).unwrap();
    assert_eq!(
        doc.blocks,
        [Block::Para(vec![Inline::Str("2023-11-14".into())])]
    );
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

#[test]
fn opml_escapes_metadata_rendered_as_markdown() {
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
    for native in [true, false] {
        let rendered = write(native);
        assert!(
            rendered.contains(r"<title>R&amp;D \&lt;x\&gt;</title>"),
            "{rendered}"
        );
        assert!(
            rendered.contains("<ownerName>A &amp; B</ownerName>"),
            "{rendered}"
        );
        weavon_archive::xml::parse(
            &rendered,
            &weavon_archive::xml::XmlLimits::default(),
            weavon_archive::xml::XmlOptions::default(),
        )
        .expect("well-formed XML");
    }

    let mut meta = Meta::default();
    meta.insert(
        "title",
        MetaValue::MetaInlines(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("&".into()),
            Inline::Space,
            Inline::raw_inline(weavon_ast::Format::new("html"), "<b>".into()),
            Inline::Space,
            Inline::Quoted(
                weavon_ast::QuoteType::DoubleQuote,
                vec![Inline::Str("c".into())],
            ),
        ]),
    );
    meta.insert(
        "author",
        MetaValue::MetaList(vec![MetaValue::MetaInlines(vec![
            Inline::Str("x".into()),
            Inline::Space,
            Inline::Str("<".into()),
            Inline::Space,
            Inline::Str("y".into()),
            Inline::Space,
            Inline::Str("&".into()),
            Inline::Space,
            Inline::Str("z".into()),
        ])]),
    );
    meta.insert("date", MetaValue::MetaString("d & e".into()));
    let custom = Pandoc {
        meta,
        blocks: vec![Block::header(
            1,
            Attr::default(),
            vec![Inline::Str("h".into())],
        )],
    };
    let mut options = WriterOptions::default();
    options.template = Some(
        Template::compile(
            "t.opml",
            "$title$|$for(author)$$author$|$endfor$$date$\n$body$\n",
            128,
            &mut |_| Err(()),
        )
        .expect("Cannot compile template."),
    );
    let rendered = String::from_utf8(
        writer("opml")
            .expect("Missing writer.")
            .write(&custom, &options, &mut Context::pure())
            .expect("Cannot write document.")
            .into_bytes(),
    )
    .expect("UTF-8");
    assert_eq!(
        rendered,
        "a &amp; `&lt;b&gt;`{=html} &quot;c&quot;|x \\&lt; y &amp; z|\n<outline text=\"h\">\n</outline>\n"
    );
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
        "=  x\n#h#\n"
    );

    // Muse escapes leading block space with <verbatim></verbatim> and keeps <br> inline on single-line blocks.
    assert_eq!(
        run(
            "muse",
            vec![Block::Para(vec![Inline::Space, Inline::Str("x".into())])],
        ),
        "<verbatim></verbatim> x\n"
    );
    assert_eq!(
        run(
            "muse",
            vec![Block::LineBlock(vec![
                vec![Inline::LineBreak, Inline::Str("x".into())],
                vec![Inline::Str("b".into())],
            ])],
        ),
        "> <br>x\n> b\n"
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
        "- ☐\n"
    );
    assert_eq!(
        run(
            "t2t",
            vec![Block::BulletList(vec![vec![Block::Plain(vec![
                Inline::LineBreak,
                Inline::Str("x".into()),
            ])]])],
        ),
        "- \\\\\nx\n"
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
        format!("{}\n\nx{}*h*\n", "=".repeat(72), " ".repeat(69))
    );
    let make_table = |body_block: Block| {
        vec![Block::Table(Box::new(weavon_ast::Table {
            col_specs: vec![weavon_ast::ColSpec::default()].into(),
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
        "[TABLE]\n"
    );
    assert_eq!(
        run(
            "vimdoc",
            make_table(Block::Plain(vec![
                Inline::LineBreak,
                Inline::Str("x".into()),
            ])),
        ),
        "    h ~\n\n    x\n"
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
    assert_eq!(
        render(vec![code(vec![], "a\n\n")]),
        "<pre>\na\n\n\n</pre>\n"
    );
}

fn muse_native(input: &str) -> String {
    let mut context = Context::pure();
    match read("muse", input, &mut context) {
        Ok(doc) => format!("{:?} {:?}", doc.meta, doc.blocks),
        Err(error) => error.to_string(),
    }
}

fn muse_expected(meta: &[(&str, Vec<Inline>)], blocks: Vec<Block>) -> String {
    let mut map = Meta::default();
    for (key, value) in meta {
        map.insert(*key, MetaValue::MetaInlines(value.clone()));
    }
    format!("{map:?} {blocks:?}")
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

/// Each case is from `pandoc -f muse -t native -s` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn muse_directives_match_pandoc() {
    let body = |text: &str| vec![Block::Para(vec![s(text)])];
    let cases = [
        (
            "# Hi\ntext\n",
            muse_expected(&[("", vec![s("Hi"), Inline::SoftBreak, s("text")])], vec![]),
        ),
        (
            "# \nBody\n",
            muse_expected(&[("", vec![s("Body")])], vec![]),
        ),
        (
            "#title A\nB\n\nBody\n",
            muse_expected(
                &[("title", vec![s("A"), Inline::SoftBreak, s("B")])],
                body("Body"),
            ),
        ),
        (
            "#title A\n#author B\nC\n\nBody\n",
            muse_expected(
                &[
                    ("title", vec![s("A")]),
                    ("author", vec![s("B"), Inline::SoftBreak, s("C")]),
                ],
                body("Body"),
            ),
        ),
        (
            "#title A\n; c\n\nB\n",
            muse_expected(
                &[(
                    "title",
                    vec![s("A"), Inline::SoftBreak, s(";"), Inline::Space, s("c")],
                )],
                body("B"),
            ),
        ),
        (
            "#title  x  \n  y  \n\nB\n",
            muse_expected(
                &[("title", vec![s("x"), Inline::SoftBreak, s("y")])],
                body("B"),
            ),
        ),
        (
            "#title A\n\n\n#author B\n\nC\n",
            muse_expected(
                &[("title", vec![s("A")]), ("author", vec![s("B")])],
                body("C"),
            ),
        ),
        (
            "#title A\n#title B\n\nC\n",
            muse_expected(&[("title", vec![s("B")])], body("C")),
        ),
        (
            "#ti-tle a\n\nB\n",
            muse_expected(&[("ti-tle", vec![s("a")])], body("B")),
        ),
        (
            "#é a\n\nB\n",
            muse_expected(&[("é", vec![s("a")])], body("B")),
        ),
        (
            "\n#title A\n\nB\n",
            muse_expected(
                &[],
                vec![
                    Block::Para(vec![
                        Inline::span(Attr::new("title", vec![], vec![]), vec![]),
                        s("A"),
                    ]),
                    Block::Para(vec![s("B")]),
                ],
            ),
        ),
        (
            "#\n\nBody\n",
            "Error at (line 1, column 2):\nunexpected '\\n'\n#\n ^".to_owned(),
        ),
        (
            "#title\n\nBody\n",
            "Error at (line 1, column 7):\nunexpected '\\n'\n#title\n      ^".to_owned(),
        ),
        (
            "#title   \n\nB\n",
            "Error at (line 1, column 10):\nunexpected ()\n#title   \n         ^".to_owned(),
        ),
        (
            "#title \n#author B\n\nC\n",
            "Error at (line 1, column 8):\nunexpected ()\n#title \n       ^".to_owned(),
        ),
        (
            "#title A\n\n#1x b\n\nC\n",
            "Error at (line 3, column 2):\nunexpected '1'\n#1x b\n ^".to_owned(),
        ),
        (
            "#t_x a\n\nB\n",
            "Error at (line 1, column 3):\nunexpected '_'\n#t_x a\n  ^".to_owned(),
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(muse_native(input), expected, "{input:?}");
    }
}

#[test]
fn a_muse_directive_error_names_the_file_and_its_line() {
    let Some(Reader::Text(reader)) = reader("muse") else {
        panic!("the muse reader exists");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("muse");
    let source = |name: &str, text: &str| weavon_core::Source {
        name: name.into(),
        text: text.into(),
    };
    let sources = Sources(vec![
        source("a.muse", "#title A\n"),
        source("b.muse", "#\n\nB\n"),
    ]);
    let error = reader
        .read(&sources, &options, &mut Context::pure())
        .expect_err("the second file has a bad directive");
    assert_eq!(
        error.to_string(),
        "Error at \"b.muse\" (line 1, column 2):\nunexpected '\\n'\n#\n ^"
    );
}

fn muse_rows(input: &str) -> Vec<(char, Vec<String>)> {
    let mut context = Context::pure();
    let doc = read("muse", input, &mut context).expect("Cannot read Muse.");
    let mut rows = Vec::new();
    for block in &doc.blocks {
        let Block::Table(table) = block else {
            rows.push(('P', vec![]));
            continue;
        };
        let mut push = |kind, row: &weavon_ast::Row| {
            let cells = row
                .cells
                .iter()
                .map(|c| stringify_blocks(&c.content).to_string());
            rows.push((kind, cells.collect()));
        };
        table.head.rows.iter().for_each(|row| push('H', row));
        for body in &table.bodies {
            body.body.iter().for_each(|row| push('B', row));
        }
        table.foot.rows.iter().for_each(|row| push('F', row));
    }
    rows
}

/// Each case is from `pandoc -f muse -t json` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. A cell separator is
/// white space, one to three bars, then white space or the line end.
#[test]
fn muse_table_rows_match_pandoc() {
    let cases: [(&str, char, &[&str]); 16] = [
        ("| a | b |\n", 'B', &["| a", "b", ""]),
        (" | a | b |\n", 'B', &["", "a", "b", ""]),
        ("   | a | b\n", 'B', &["", "a", "b"]),
        (" | #a | b |\n", 'B', &["", "#a", "b", ""]),
        ("a | b\n", 'B', &["a", "b"]),
        ("a  |  b\n", 'B', &["a", "b"]),
        ("a |b\n", 'P', &[]),
        ("a| b\n", 'P', &[]),
        ("a || b\n", 'H', &["a", "b"]),
        (" || a || b ||\n", 'H', &["", "a", "b", ""]),
        ("a | b ||\n", 'H', &["a | b", ""]),
        ("a | b || c\n", 'H', &["a | b", "c"]),
        (" |a | b\n", 'B', &["|a", "b"]),
        ("a |\n", 'B', &["a", ""]),
        ("| a\n", 'P', &[]),
        (" | a\n", 'B', &["", "a"]),
    ];
    for (input, kind, cells) in cases {
        let expected: Vec<String> = cells.iter().map(|c| c.to_string()).collect();
        assert_eq!(muse_rows(input), vec![(kind, expected)], "{input:?}");
    }
}

/// Each case is from `pandoc -f muse -t json` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. A separator inside
/// closed inline markup does not end a cell, and a line whose only separators
/// are inside closed markup is not a table row.
#[test]
fn muse_separators_inside_closed_markup_stay_in_the_cell() {
    let row = |cells: &[&str]| vec![('B', cells.iter().map(|c| c.to_string()).collect())];
    for input in [
        "x | <verbatim>a | b</verbatim>\n",
        "x | =a | b=\n",
        "x | <code>a | b</code>\n",
        "x | *a | b*\n",
        "x | <em>a | b</em>\n",
        "x | **a | b**\n",
        "x | <literal>a | b</literal>\n",
        "x | <class name=\"c\">a | b</class>\n",
        "x | [[u][a | b]]\n",
    ] {
        let rows = muse_rows(input);
        assert_eq!(rows.len(), 1, "{input:?}");
        assert_eq!(rows[0].1.len(), 2, "{input:?}: {rows:?}");
    }
    assert_eq!(muse_rows("x | [[a | b]]\n"), row(&["x", "a | b"]));
    assert_eq!(
        muse_rows("x | <em>a | <strong>b | c</strong></em>\n"),
        row(&["x", "a | b | c"])
    );
    assert_eq!(muse_rows("a *b | c* d | e\n"), row(&["a b | c d", "e"]));
    assert_eq!(muse_rows("x | *a | b* | c\n"), row(&["x", "a | b", "c"]));
    assert_eq!(muse_rows("x | *a | b\n"), row(&["x", "*a", "b"]));
    assert_eq!(muse_rows("x *a | b*\n"), vec![('P', vec![])]);
    assert_eq!(muse_rows("para\nx =a | b= c\n"), vec![('P', vec![])]);
}

/// Each case is from `pandoc -f muse -t json` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Each header row goes
/// to the table head, wherever it is in the table.
#[test]
fn muse_header_rows_go_to_the_head() {
    let row = |kind, cells: &[&str]| (kind, cells.iter().map(|c| c.to_string()).collect());
    assert_eq!(
        muse_rows("a | b\nc || d\ne ||| f\n"),
        vec![
            row('H', &["c", "d"]),
            row('B', &["a", "b"]),
            row('B', &["e", "f"])
        ]
    );
    assert_eq!(
        muse_rows("| a | b |\n|| c || d ||\n"),
        vec![row('H', &["|| c", "d", ""]), row('B', &["| a", "b", ""])]
    );
}

/// Each case is from `pandoc -f muse -t native` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. An anchor starts at
/// the first column of a source line.
#[test]
fn muse_anchors_start_at_the_first_column() {
    let para = |xs: Vec<Inline>| Block::Para(xs);
    let words = || vec![s("#a"), Inline::Space, s("b")];
    let anchor = || {
        vec![
            Inline::Span(Box::new((Attr::new("a", vec![], vec![]), vec![]))),
            s("b"),
        ]
    };
    let x = || para(vec![s("x")]);
    let cases = [
        ("x\n\n#a b\n", vec![x(), para(anchor())]),
        ("x\n\n #a b\n", vec![x(), para(words())]),
        (
            "x\n\n  #a b\n",
            vec![x(), Block::BlockQuote(vec![para(words())])],
        ),
        (
            "x\n\n  y\n  #a b\n",
            vec![
                x(),
                Block::BlockQuote(vec![para(
                    [vec![s("y"), Inline::SoftBreak], words()].concat(),
                )]),
            ],
        ),
        (
            "x\n\n<quote>\n#a b\n</quote>\n",
            vec![x(), Block::BlockQuote(vec![para(anchor())])],
        ),
        (
            "* #a b\n",
            vec![Block::header(1, Attr::new("a-b", vec![], vec![]), words())],
        ),
        (
            "* H\n#a b\n",
            vec![Block::header(
                1,
                Attr::new("h-b", vec![], vec![]),
                [vec![s("H"), Inline::SoftBreak], anchor()].concat(),
            )],
        ),
        (
            "** H\n  #a b\n",
            vec![Block::header(
                2,
                Attr::new("h-a-b", vec![], vec![]),
                [vec![s("H"), Inline::SoftBreak], words()].concat(),
            )],
        ),
    ];
    for (input, blocks) in cases {
        assert_eq!(muse_native(input), muse_expected(&[], blocks), "{input:?}");
    }
}

/// Each case is from `pandoc -f muse -t native` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. A space or a tab
/// follows the number of a note definition.
#[test]
fn muse_note_definitions_need_a_space_or_tab() {
    let para = |xs: Vec<Inline>| Block::Para(xs);
    let note = || para(vec![s("x"), Inline::Note(vec![para(vec![s("note")])])]);
    let image = Inline::image(
        Attr::default(),
        vec![s("West"), Inline::Space, s("gate")],
        weavon_ast::Target::new("gate.png", ""),
    );
    let cases = [
        ("[[gate.png][West gate]]\n", vec![para(vec![image])]),
        ("x[1]\n\n[1] note\n", vec![note()]),
        ("x[1]\n\n[1]\tnote\n", vec![note()]),
        (
            "x[1]\n\n[1]\u{3000}note\n",
            vec![para(vec![s("x[1]")]), para(vec![s("[1]\u{3000}note")])],
        ),
        (
            "x[1]\n\n[1]\u{a0}note\n",
            vec![para(vec![s("x[1]")]), para(vec![s("[1]\u{a0}note")])],
        ),
    ];
    for (input, blocks) in cases {
        assert_eq!(muse_native(input), muse_expected(&[], blocks), "{input:?}");
    }
}

/// Each case is from `pandoc -f muse -t native` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Muse white space is
/// a space or a tab, so U+3000 is text.
#[test]
fn muse_white_space_is_a_space_or_a_tab() {
    let para = |xs: Vec<Inline>| Block::Para(xs);
    let wide = |text: &str| s(&format!("\u{3000}{text}"));
    let cases = [
        ("\u{3000}y\n", vec![para(vec![wide("y")])]),
        ("a\u{3000}b\n", vec![para(vec![s("a\u{3000}b")])]),
        ("*\u{3000}a*\n", vec![para(vec![s("*\u{3000}a*")])]),
        (
            "*a\u{3000}*\n",
            vec![para(vec![Inline::Emph(vec![s("a\u{3000}")])])],
        ),
        (
            "* \u{3000}H\n",
            vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![wide("H")],
            )],
        ),
        (
            " - a\n \u{3000}b\n",
            vec![Block::BulletList(vec![vec![para(vec![
                s("a"),
                Inline::SoftBreak,
                wide("b"),
            ])]])],
        ),
        (
            " - \u{3000}a\n",
            vec![Block::BulletList(vec![vec![para(vec![wide("a")])]])],
        ),
        (
            " term :: \u{3000}def\n",
            vec![Block::DefinitionList(vec![(
                vec![s("term")],
                vec![vec![para(vec![wide("def")])]],
            )])],
        ),
    ];
    for (input, blocks) in cases {
        assert_eq!(muse_native(input), muse_expected(&[], blocks), "{input:?}");
    }
}

/// Each case is from `pandoc -f muse -t native -s` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn muse_directive_values_keep_wide_spaces() {
    let b = || vec![Block::Para(vec![s("b")])];
    let cases = [
        ("#title \u{3000}x\n\nb\n", vec![s("\u{3000}x")], b()),
        ("#title x\u{3000}\n\nb\n", vec![s("x\u{3000}")], b()),
        (
            "#title x\n \u{3000}y\n\nb\n",
            vec![s("x"), Inline::SoftBreak, s("\u{3000}y")],
            b(),
        ),
        (
            "#title x\n\u{3000}\nb\n",
            vec![
                s("x"),
                Inline::SoftBreak,
                s("\u{3000}"),
                Inline::SoftBreak,
                s("b"),
            ],
            vec![],
        ),
    ];
    for (input, title, blocks) in cases {
        assert_eq!(
            muse_native(input),
            muse_expected(&[("title", title)], blocks),
            "{input:?}"
        );
    }
}

#[test]
fn textile_escapes_double_quotes_in_text_and_math() {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![
            Inline::Math(MathType::InlineMath, "a-b+\"'—…".into()),
            Inline::Str("a-b+\"'—…".into()),
        ])],
    };
    let output = writer("textile")
        .expect("Missing writer.")
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .expect("Textile output");
    assert_eq!(
        String::from_utf8(output.into_bytes()).expect("UTF-8 output"),
        "<span class=\"math\">a-b+&quot;'—…</span>a&#45;b&#43;&quot;' -- ...\n"
    );
}

/// Each case is from `pandoc -f muse -t native` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. A `<verbatim>`,
/// `<code>` or `<math>` tag without a close tag stops the reader at the end
/// of the input, two lines after the last line. A `<class>` tag without a
/// close tag before a blank line stops the reader at the line after that
/// blank line.
#[test]
fn an_unclosed_muse_element_is_the_parse_error_of_pandoc() {
    let end =
        |line: usize| format!("Error at (line {line}, column 1):\nunexpected end of input\n\n^");
    let class = |line: usize, text: &str| {
        format!("Error at (line {line}, column 1):\nunexpected '\\n'\n{text}\n^")
    };
    let cases = [
        ("x | a <verbatim>| b\n", end(3)),
        ("x | <code>a | b\n", end(3)),
        ("a <math>x y\n", end(3)),
        ("a <code>x", end(3)),
        ("a <verbatim>x\n\nb\n\nc\n", end(7)),
        ("a\n\nb\n\nc <code>x\n\nd\n", end(9)),
        ("* h <code>x\n\nb\n", end(5)),
        (" - a <code>x\n\nb\n", end(5)),
        ("a <code>x\n\n\n\n", end(6)),
        ("#title T <code>x\n\nb\n", end(5)),
        ("<verse>\na <code>x\n</verse>\n", end(5)),
        ("a <class>x <code>y\n", end(3)),
        ("a <class>x y\n", class(3, "")),
        ("a <class>x\nb\nc\n", class(5, "")),
        ("a <class>x\nb\n\nc\nd\n", class(4, "c")),
        ("a <class>x\nb\n\n\n\nc\n", class(4, "")),
        ("a <class>x\n\nb</class>\n", class(3, "b</class>")),
        ("a\n\nc <class>x\n\nd\n", class(5, "d")),
        ("a <class>x\n \nb\n", class(3, "b")),
        ("a <class>x\n<example>\ny\n</example>\nz\n", class(7, "")),
    ];
    for (input, expected) in cases {
        assert_eq!(muse_native(input), expected, "{input:?}");
    }
}

/// An element whose close tag is in another file is named by the last file,
/// as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn an_unclosed_muse_element_names_the_last_file() {
    let Some(Reader::Text(reader)) = reader("muse") else {
        panic!("the muse reader exists");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("muse");
    let source = |name: &str, text: &str| weavon_core::Source {
        name: name.into(),
        text: text.into(),
    };
    let sources = Sources(vec![
        source("two.muse", "c <code>x\n\nd\n"),
        source("six.muse", "a\nb\nc\nd\ne\nf\n"),
    ]);
    let error = reader
        .read(&sources, &options, &mut Context::pure())
        .expect_err("the code element has no close tag");
    assert_eq!(
        error.to_string(),
        "Error at \"six.muse\" (line 8, column 1):\nunexpected end of input\n\n^"
    );
}

/// Native mode keeps an element without a close tag as text.
#[test]
fn native_mode_keeps_an_unclosed_muse_element_as_text() {
    for input in ["x | <code>a | b\n", "a <class>x y\n", "a <math>x\n\nb\n"] {
        let mut context = Context::pure().with_compat(weavon_core::CompatMode::Native);
        let doc = read("muse", input, &mut context).expect("native mode reads the text");
        let tag = input
            .split_once('<')
            .map_or("", |(_, rest)| rest)
            .split('>')
            .next()
            .unwrap_or("");
        assert!(
            format!("{:?}", doc.blocks).contains(&format!("<{tag}>")),
            "{input:?}"
        );
    }
}

/// Each case is from `pandoc -f muse -t native` of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. A region needs a close
/// tag with the same indent, a region without one is text, and a heading is
/// a heading only outside regions and lists.
#[test]
fn muse_regions_match_pandoc() {
    let para = |words: &[&str]| {
        let mut xs = Vec::new();
        for (index, word) in words.iter().enumerate() {
            if index > 0 {
                xs.push(Inline::SoftBreak);
            }
            xs.extend(words_of(word));
        }
        Block::Para(xs)
    };
    let attr = |id: &str, classes: &[&str], pairs: &[(&str, &str)]| {
        Attr::new(
            id,
            classes.iter().map(|c| (*c).into()).collect(),
            pairs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        )
    };
    let cases = [
        (
            "<div id=\"x\">\npara\n</div>\n",
            vec![Block::div(attr("x", &[], &[]), vec![para(&["para"])])],
        ),
        (
            "<div id=\"x\" class=\"c d\" foo=\"z\">\npara\n</div>\n",
            vec![Block::div(
                attr("x", &["c", "d"], &[("foo", "z")]),
                vec![para(&["para"])],
            )],
        ),
        (
            "<div id=\"a\" id=\"b\" class=\"c\" class=\"d\">\nx\n</div>\n",
            vec![Block::div(attr("a", &["c"], &[]), vec![para(&["x"])])],
        ),
        (
            "<div  id=\"x\">\np\n</div>\n",
            vec![Block::div(attr("x", &[], &[]), vec![para(&["p"])])],
        ),
        (
            "<div id=\"x\" >\np\n</div>\n",
            vec![para(&["<div id=\"x\" >", "p", "</div>"])],
        ),
        ("<div>\npara\n", vec![para(&["<div>", "para"])]),
        ("<div>\nx\n </div>\n", vec![para(&["<div>", "x", "</div>"])]),
        (
            " <div>\nx\n </div>\n",
            vec![Block::div(attr("", &[], &[]), vec![para(&["x"])])],
        ),
        (
            "<div>\n</div>\n",
            vec![Block::div(attr("", &[], &[]), vec![])],
        ),
        (
            "<div>\n<div id=\"i\">\nx\n</div>\n",
            vec![
                para(&["<div>"]),
                Block::div(attr("i", &[], &[]), vec![para(&["x"])]),
            ],
        ),
        (
            "<div>\n<quote>\nx\n</div>\n",
            vec![Block::div(
                attr("", &[], &[]),
                vec![para(&["<quote>", "x"])],
            )],
        ),
        (
            "<div>\n<quote>\nx\n</div>\n</quote>\n",
            vec![
                para(&["<div>"]),
                Block::BlockQuote(vec![para(&["x", "</div>"])]),
            ],
        ),
        (
            "<div>\n* h\n</div>\n",
            vec![Block::div(attr("", &[], &[]), vec![para(&["* h"])])],
        ),
        (
            "<quote>\na\n* h\n</quote>\n",
            vec![Block::BlockQuote(vec![para(&["a", "* h"])])],
        ),
        ("<quote>\nx\n", vec![para(&["<quote>", "x"])]),
        ("<center>\n* h\n</center>\n", vec![para(&["* h"])]),
        ("<center>\n  para\n</center>\n", vec![para(&["para"])]),
        (
            "  <div>\n    para\n  </div>\n",
            vec![Block::div(attr("", &[], &[]), vec![para(&["para"])])],
        ),
        (
            "<div>\n[1] note\n</div>\n",
            vec![Block::div(attr("", &[], &[]), vec![para(&["[1] note"])])],
        ),
        (
            " - * h\n",
            vec![Block::BulletList(vec![vec![para(&["* h"])]])],
        ),
        (
            "<div>\n<example>\n</div>\n</example>\n</div>\n",
            vec![Block::div(
                attr("", &[], &[]),
                vec![Block::code_block(Attr::default(), "</div>".into())],
            )],
        ),
    ];
    for (input, blocks) in cases {
        assert_eq!(muse_native(input), muse_expected(&[], blocks), "{input:?}");
    }
}

fn words_of(text: &str) -> Vec<Inline> {
    let mut xs = Vec::new();
    for (index, word) in text.split(' ').enumerate() {
        if index > 0 {
            xs.push(Inline::Space);
        }
        xs.push(Inline::Str(word.into()));
    }
    xs
}

#[test]
fn muse_writer_chooses_emphasis_tags_like_pandoc() {
    let s = |text: &str| Inline::Str(text.into());
    let em = |xs| Inline::Emph(xs);
    let strong = |xs| Inline::Strong(xs);
    let cases = [
        (vec![em(vec![s("a"), Inline::Space])], "<em>a </em>\n"),
        (vec![em(vec![Inline::Space, s("a")])], "<em> a</em>\n"),
        (vec![em(vec![s("a\t")])], "<em>a\t</em>\n"),
        (
            vec![em(vec![s("a"), Inline::Space, s("")])],
            "<em>a </em>\n",
        ),
        (vec![em(vec![])], "<em></em>\n"),
        (vec![strong(vec![s(" a")])], "<strong> a</strong>\n"),
        (vec![strong(vec![s("")])], "<strong></strong>\n"),
        (vec![s("1"), strong(vec![s("a")])], "1<strong>a</strong>\n"),
        (
            vec![s("x"), strong(vec![s("a")]), s("y")],
            "x<strong>a</strong>y\n",
        ),
        (
            vec![strong(vec![s("a")]), s("#x")],
            "<strong>a</strong><verbatim>#x</verbatim>\n",
        ),
        (vec![strong(vec![s("a")]), strong(vec![s("b")])], "**ab**\n"),
        (
            vec![strong(vec![s("a")]), strong(vec![s("b"), Inline::Space])],
            "<strong>ab </strong>\n",
        ),
        (
            vec![em(vec![s("a")]), strong(vec![s("b")])],
            "*a*<strong>b</strong>\n",
        ),
        (
            vec![strong(vec![s("a")]), em(vec![s("b")]), strong(vec![s("c")])],
            "**a**<em>b</em>**c**\n",
        ),
        (
            vec![s("c"), em(vec![s("a")]), strong(vec![s("b")])],
            "c<em>a</em>**b**\n",
        ),
        (
            vec![em(vec![strong(vec![s("a"), Inline::Space])])],
            "*<strong>a </strong>*\n",
        ),
        (
            vec![strong(vec![em(vec![s("a")]), Inline::Space])],
            "<strong>*a* </strong>\n",
        ),
        (
            vec![s("x"), Inline::Space, strong(vec![s("a")])],
            "x **a**\n",
        ),
        (
            vec![strong(vec![s("a")]), Inline::Space, strong(vec![s("b")])],
            "**a** **b**\n",
        ),
        (vec![em(vec![em(vec![s("a")])])], "**a**\n"),
    ];
    for (inlines, expected) in cases {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(inlines)],
        };
        let output = writer("muse")
            .expect("Missing writer.")
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .expect("Muse output");
        assert_eq!(
            String::from_utf8(output.into_bytes()).expect("UTF-8 output"),
            expected
        );
    }
    let header = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::header(
            1,
            Attr::default(),
            vec![strong(vec![s("a")]), strong(vec![s("b")])],
        )],
    };
    let output = writer("muse")
        .expect("Missing writer.")
        .write(&header, &WriterOptions::default(), &mut Context::pure())
        .expect("Muse output");
    assert_eq!(
        String::from_utf8(output.into_bytes()).expect("UTF-8 output"),
        "* **ab**\n"
    );
}

#[test]
fn muse_writer_skips_empty_strings_around_emphasis_like_pandoc() {
    let s = |text: &str| Inline::Str(text.into());
    let em = |xs| Inline::Emph(xs);
    let strong = |xs| Inline::Strong(xs);
    let cases = [
        (
            vec![s("x"), s(""), strong(vec![s("a")])],
            "x<strong>a</strong>\n",
        ),
        (
            vec![strong(vec![s("a")]), s(""), s("y")],
            "<strong>a</strong>y\n",
        ),
        (
            vec![em(vec![s("a")]), s(""), strong(vec![s("b")])],
            "*a*<strong>b</strong>\n",
        ),
        (vec![em(vec![s("a")]), s(""), em(vec![s("b")])], "*ab*\n"),
        (
            vec![strong(vec![s("a")]), s(""), s(""), strong(vec![s("b")])],
            "**ab**\n",
        ),
        (
            vec![
                s("x"),
                s(""),
                em(vec![s("a")]),
                s(""),
                em(vec![s("b")]),
                s(""),
                s("y"),
            ],
            "x<em>ab</em>y\n",
        ),
    ];
    for (inlines, expected) in cases {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(inlines)],
        };
        let output = writer("muse")
            .expect("Missing writer.")
            .write(&doc, &WriterOptions::default(), &mut Context::pure())
            .expect("Muse output");
        assert_eq!(
            String::from_utf8(output.into_bytes()).expect("UTF-8 output"),
            expected
        );
    }
}
