use std::io;

use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::shared::stringify;
use weavon_core::{
    Context, Error, Host, LogMessage, PureHost, Reader, ReaderOptions, Result, Source, Sources,
    Writer, WriterOptions, default_extensions,
};
use weavon_templates::Template;

use crate::{reader, writer};

fn read(input: &str, context: &mut Context) -> Result<Pandoc> {
    read_sources(&Sources::from_text(input), context)
}

fn read_sources(sources: &Sources, context: &mut Context) -> Result<Pandoc> {
    let Some(Reader::Text(reader)) = reader("org") else {
        return Err(weavon_core::Error::App("Missing Org reader.".into()));
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("org");
    reader.read(sources, &options, context)
}

fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<String> {
    let Some(Writer::Text(writer)) = writer("org") else {
        return Err(weavon_core::Error::App("Missing Org writer.".into()));
    };
    assert!(writer.renders_template());
    writer
        .write(doc, options, context)
        .map(weavon_ast::Text::into_string)
}

#[test]
fn headings_tables_and_figures() -> Result<()> {
    let input = "#+TITLE: Example\n* TODO Heading :tag:\n:PROPERTIES:\n:CUSTOM_ID: chosen\n:END:\n\n#+caption: Picture\n[[file:p.png]]\n\n| a | b |\n|---+---|\n| 1 | 2 |";
    let doc = read(input, &mut Context::pure())?;
    assert_eq!(doc.blocks.len(), 3);
    assert!(
        matches!(&doc.blocks[0], Block::Header(b) if b.0 == 1 && b.1.id == "chosen" && stringify(&b.2) == "TODO Heading tag")
    );
    assert!(matches!(&doc.blocks[1], Block::Figure(b) if b.1.long.len() == 1));
    assert!(
        matches!(&doc.blocks[2], Block::Table(table) if table.head.rows.len() == 1 && table.bodies[0].body[0].cells.len() == 2)
    );
    assert!(doc.meta.get("title").is_some());
    Ok(())
}

#[test]
fn macro_cycles_and_growth_are_bounded() -> Result<()> {
    let mut context = Context::pure();
    let doc = read(
        "#+macro: a {{{b}}}\n#+macro: b {{{a}}}\n{{{a}}}",
        &mut context,
    )?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Para(text)] if stringify(text) == "{{{b}}}"));
    let input = "#+macro: double $1$1\n{{{double(123456789)}}}";
    context.limits.max_input_size = input.len() as u64 + 10;
    assert!(read(input, &mut context).is_err());
    Ok(())
}

#[test]
fn include_expansion_uses_a_budget_based_on_source_size() -> Result<()> {
    let mut host = PureHost::default();
    host.files.insert("chapter.org".into(), vec![b'x'; 2 << 20]);
    let mut context = Context::new(Box::new(host));
    let doc = read("#+include: \"chapter.org\"\n\nAfter", &mut context)?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Para(text)] if stringify(text) == "After"));
    Ok(())
}

#[test]
fn include_cycles_use_the_host_and_stop() -> Result<()> {
    let mut host = PureHost::default();
    host.files.insert(
        "dir/b.org".into(),
        b"second\n\n#+include: \"./a.org\"".to_vec(),
    );
    host.files.insert(
        "dir/a.org".into(),
        b"first\n\n#+include: \"b.org\"".to_vec(),
    );
    let mut context = Context::new(Box::new(host));
    let source = Sources(vec![Source {
        name: "dir/a.org".into(),
        text: "first\n\n#+include: \"b.org\"".into(),
    }]);
    let doc = read_sources(&source, &mut context)?;
    assert_eq!(
        doc.blocks,
        vec![
            Block::Para(vec![Inline::Str("first".into())]),
            Block::Para(vec![Inline::Str("second".into())])
        ]
    );
    Ok(())
}

#[test]
fn input_and_table_limits_apply_across_the_document() {
    let mut context = Context::pure();
    context.limits.max_input_size = 4;
    assert!(read("words", &mut context).is_err());
    context.limits.max_input_size = 1024;
    context.limits.max_table_cells = 7;
    assert!(read("| a | b |\n\n| c | d |", &mut context).is_err());
}

#[test]
fn nested_content_stays_within_a_two_mib_stack() -> std::thread::Result<()> {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut context = Context::pure();
            let mut options = WriterOptions::default();
            options.extensions = default_extensions("org");
            for depth in [12, 24, 44, 400] {
                let names = (0..depth).map(|i| format!("quote{i}")).collect::<Vec<_>>();
                let mut input = String::new();
                for name in &names {
                    input.push_str(&format!("#+begin_{name}\n"));
                }
                input.push_str("base^{x}\n");
                for name in names.iter().rev() {
                    input.push_str(&format!("#+end_{name}\n"));
                }
                assert_eq!(read(&input, &mut context).is_ok(), depth + 2 < 48);

                let mut input = String::from("See [fn:n0].\n\n");
                for i in 0..depth {
                    input.push_str(&format!("[fn:n{i}] Note [fn:n{}].\n", i + 1));
                }
                assert_eq!(read(&input, &mut context).is_ok(), depth * 2 + 1 < 48);

                let mut inline = Inline::Str("text".into());
                for i in 0..depth {
                    inline = if i % 2 == 0 {
                        Inline::Strong(vec![inline])
                    } else {
                        Inline::Note(vec![Block::Para(vec![inline])])
                    };
                }
                let doc = Pandoc {
                    blocks: vec![Block::Plain(vec![inline])],
                    ..Pandoc::default()
                };
                assert_eq!(
                    write(&doc, &options, &mut context).is_ok(),
                    depth + depth / 2 + 1 < 48
                );

                let input = format!("{}x{}", "^{".repeat(depth), "}".repeat(depth));
                let input = format!("base{input}");
                assert_eq!(read(&input, &mut context).is_ok(), depth < 48);

                let mut blocks = vec![Block::Plain(vec![Inline::Str("text".into())])];
                for _ in 0..depth {
                    blocks = vec![Block::div(Attr::default(), blocks)];
                }
                let doc = Pandoc {
                    blocks,
                    ..Pandoc::default()
                };
                assert_eq!(write(&doc, &options, &mut context).is_ok(), depth < 48);
            }
        })
        .map_err(|err| Box::new(err) as Box<dyn std::any::Any + Send>)?
        .join()
}

#[test]
fn standalone_template_and_notes() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut context = Context::pure();
    let doc = read(
        "#+TITLE: Example\n\nBody[fn:a].\n\n[fn:a] Note.",
        &mut context,
    )?;
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("org");
    let template = weavon_data::default_template("org")
        .ok_or_else(|| io::Error::other("Missing Org template."))?;
    options.template = Some(Template::compile(
        "default.org",
        template,
        32,
        &mut |path| Err(io::Error::other(format!("Missing partial {path}."))),
    )?);
    let result = write(&doc, &options, &mut context)?;
    assert_eq!(result, "#+title: Example\n\nBody[fn:1].\n\n[fn:1] Note.\n");
    Ok(())
}

#[test]
fn export_options_apply_in_source_order() -> Result<()> {
    let input = r#"a_b \alpha

#+options: ^:nil e:nil tex:nil
a_b \alpha \textbf{hidden}

#+options: ^:t tex:verbatim
a_b \textbf{shown}
"#;
    let doc = read(input, &mut Context::pure())?;
    assert!(
        matches!(&doc.blocks[0], Block::Para(text) if matches!(text.as_slice(), [
        Inline::Str(base), Inline::Subscript(_), Inline::Space, Inline::Str(alpha),
    ] if base == "a" && alpha == "α"))
    );
    assert!(matches!(&doc.blocks[1], Block::Para(text) if stringify(text) == r"a_b \alpha"));
    assert!(
        matches!(&doc.blocks[2], Block::Para(text) if matches!(text.as_slice(), [
        Inline::Str(base), Inline::Subscript(_), Inline::Space, Inline::Str(command),
    ] if base == "a" && command == r"\textbf{shown}"))
    );
    Ok(())
}

#[test]
fn inline_footnote_labels_can_follow_references() -> Result<()> {
    let doc = read(
        "Before [fn:x] [fn:x: *bold* and ~code~] [fn:x].",
        &mut Context::pure(),
    )?;
    let [Block::Para(text)] = doc.blocks.as_slice() else {
        return Err(weavon_core::Error::App("Expected one paragraph.".into()));
    };
    let notes = text
        .iter()
        .filter_map(|inline| match inline {
            Inline::Note(note) => Some(note),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 3);
    assert_eq!(notes[0], notes[1]);
    assert_eq!(notes[1], notes[2]);
    assert!(matches!(notes[0].as_slice(), [Block::Para(text)] if
        matches!(text.first(), Some(Inline::Strong(_)))
        && matches!(text.last(), Some(Inline::Str(code)) if code == "~code~")));
    Ok(())
}

#[test]
fn include_byte_limit_applies_before_line_slicing() -> Result<()> {
    let mut host = PureHost::default();
    host.files
        .insert("one".into(), b"line one\nline two\nline three\n".to_vec());
    let mut context = Context::new(Box::new(host));
    let input = "#+include: \"one\" src text :lines \"2-3\"";
    let doc = read(input, &mut context)?;
    assert!(matches!(doc.blocks.as_slice(), [Block::CodeBlock(b)] if
        b.0.classes == ["text"] && b.1 == "line two\n"));
    context.limits.max_input_size = input.len() as u64 + 10;
    assert!(read(input, &mut context)?.blocks.is_empty());
    Ok(())
}

#[test]
fn writer_limits_multiline_table_projection() -> Result<()> {
    use weavon_ast::{Cell, ColSpec, Row, Table, TableBody};

    let lines = vec![
        Block::Para(vec![Inline::Str("First.".into())]),
        Block::Para(vec![Inline::Str("Second.".into())]),
    ];
    let table = Table {
        col_specs: vec![ColSpec::default()],
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![Cell {
                    content: lines,
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    };
    let doc = Pandoc {
        blocks: vec![Block::Table(Box::new(table))],
        ..Pandoc::default()
    };
    let mut context = Context::pure();
    context.limits.max_table_cells = 3;
    assert!(write(&doc, &WriterOptions::default(), &mut context).is_err());
    Ok(())
}

#[test]
fn link_expansion_charges_encoded_bytes_before_allocation() -> Result<()> {
    let input = "#+link: a https://x/%h%h\n[[a:é][A]] [[a:é][B]]";
    let mut context = Context::pure();
    let destination = "https://x/%C3%A9%h";
    context.limits.max_input_size = (input.len() + destination.len() * 2) as u64;
    let doc = read(input, &mut context)?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Para(text)] if
        matches!(text.as_slice(), [Inline::Link(a), Inline::Space, Inline::Link(b)]
        if a.2.url == destination && b.2.url == destination)));
    context.limits.max_input_size -= 1;
    assert!(matches!(read(input, &mut context), Err(Error::Parse(_))));
    Ok(())
}

#[test]
fn oversized_includes_exhaust_the_budget_and_skip_repeated_reads() -> Result<()> {
    use std::sync::{Arc, Mutex};

    struct CountingHost(Arc<Mutex<Vec<String>>>);

    impl Host for CountingHost {
        fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
            self.0.lock().unwrap().push(path.into());
            match path {
                "dir/one" => Err(io::ErrorKind::NotFound.into()),
                "one" if max_bytes == 10 => Err(io::ErrorKind::FileTooLarge.into()),
                "other" => Err(io::Error::other("Host read failure.")),
                _ => Err(io::ErrorKind::NotFound.into()),
            }
        }
    }

    let reads = Arc::new(Mutex::new(Vec::new()));
    let mut context = Context::new(Box::new(CountingHost(reads.clone())));
    context.state.resource_path = vec!["./dir/.".into(), "dir".into()];
    let input = "#+include: \"one\" src text\n#+include: \"one\" src text";
    context.limits.max_input_size = input.len() as u64 + 10;
    assert!(read(input, &mut context)?.blocks.is_empty());
    assert_eq!(*reads.lock().unwrap(), ["dir/one", "one"]);
    assert!(context.log().is_empty());

    assert!(matches!(
        read("#+include: \"other\" src text", &mut context),
        Err(Error::App(message)) if message.contains("Host read failure.")
    ));
    Ok(())
}

#[test]
fn invalid_and_missing_includes_warn_and_keep_literal_blocks() -> Result<()> {
    use weavon_ast::Format;

    let mut host = PureHost::default();
    host.files
        .insert("invalid".into(), vec![b'a', 0xff, b'b', b'\n']);
    let mut context = Context::new(Box::new(host));
    let doc = read(
        "#+include: \"absent\" src sh\n#+include: \"invalid\" example\n#+include: \"invalid\" export html\n#+include: \"invalid\"",
        &mut context,
    )?;
    assert_eq!(
        doc.blocks,
        [
            Block::code_block(
                Attr::new("", vec!["sh".into()], vec![]),
                weavon_ast::Text::default()
            ),
            Block::code_block(Attr::default(), weavon_ast::Text::default()),
            Block::raw_block(Format::new("html"), weavon_ast::Text::default()),
        ]
    );
    assert_eq!(context.log().len(), 4);
    assert!(
        context
            .log()
            .iter()
            .all(|message| matches!(message, LogMessage::CouldNotLoadIncludeFile(_, _)))
    );
    Ok(())
}

#[test]
fn padded_table_output_has_a_cumulative_byte_limit() -> Result<()> {
    let mut context = Context::pure();
    let doc = read("| wide |\n| x |\n| x |", &mut context)?;
    let options = WriterOptions::default();
    const TABLE: &str = "| wide |\n| x    |\n| x    |";
    context.limits.max_input_size = (TABLE.len() + 1) as u64;
    assert_eq!(write(&doc, &options, &mut context)?, TABLE);
    context.limits.max_input_size -= 1;
    assert!(matches!(
        write(&doc, &options, &mut context),
        Err(Error::Parse(_))
    ));

    let mut twice = doc.clone();
    twice.blocks.extend(doc.blocks);
    context.limits.max_input_size = (TABLE.len() + 1) as u64;
    assert!(matches!(
        write(&twice, &options, &mut context),
        Err(Error::Parse(_))
    ));
    let mut context = Context::pure();
    let narrow_and_wide = format!("| {} |\n{}", "x".repeat(100_000), "| y |\n".repeat(1_000));
    let large = read(&narrow_and_wide, &mut context)?;
    assert!(matches!(
        write(&large, &options, &mut context),
        Err(Error::Parse(_))
    ));
    Ok(())
}

#[test]
fn ragged_table_charges_only_retained_cells() -> Result<()> {
    let mut context = Context::pure();
    context.limits.max_table_cells = 3;
    let input = format!("| <r> |\n| a |\n| b {}|", "|discarded".repeat(10_000));
    let doc = read(&input, &mut context)?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Table(table)] if
        table.col_specs.len() == 1 && table.bodies[0].body.len() == 2
        && table.bodies[0].body.iter().all(|row| row.cells.len() == 1)));
    context.limits.max_table_cells -= 1;
    assert!(matches!(read(&input, &mut context), Err(Error::Parse(_))));
    Ok(())
}

/// Runs one text writer of `weavon-native` or this crate.
fn run_writer(name: &str, doc: &Pandoc, options: &WriterOptions) -> Result<String> {
    let writer = if name == "native" {
        weavon_native::writer(name)
    } else {
        writer(name)
    };
    let Some(Writer::Text(writer)) = writer else {
        return Err(Error::App(format!("Missing writer {name}.").into()));
    };
    writer
        .write(doc, options, &mut Context::pure())
        .map(weavon_ast::Text::into_string)
}

#[test]
fn reader_matches_the_oracle_cases() -> Result<()> {
    let mut failures = Vec::new();
    for (name, input, expected) in crate::oracle_cases::READER {
        let Some(Reader::Text(reader)) = reader("org") else {
            return Err(Error::App("Missing Org reader.".into()));
        };
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions("org");
        options.columns = 72;
        let doc = reader.read(&Sources::from_text(*input), &options, &mut Context::pure())?;
        let native = run_writer("native", &doc, &WriterOptions::default())?;
        // The command line adds the final line break.
        if native.trim_end() != expected.trim_end() {
            failures.push(format!(
                "{name}\n--- expected\n{expected}--- actual\n{native}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn writer_matches_the_oracle_cases() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut failures = Vec::new();
    for (name, format, args, input, expected) in crate::oracle_cases::WRITER {
        let Some(Reader::Text(native)) = weavon_native::reader("native") else {
            return Err(io::Error::other("Missing native reader.").into());
        };
        let doc = native.read(
            &Sources::from_text(*input),
            &ReaderOptions::default(),
            &mut Context::pure(),
        )?;
        let mut options = WriterOptions::default();
        options.extensions = weavon_core::FormatSpec::parse(format).extensions()?;
        for arg in *args {
            if let Some(columns) = arg.strip_prefix("--columns=") {
                options.columns = columns.parse()?;
            } else if *arg == "-s" {
                let template = weavon_data::default_template("org")
                    .ok_or_else(|| io::Error::other("Missing Org template."))?;
                options.template = Some(Template::compile(
                    "default.org",
                    template,
                    32,
                    &mut |path| Err(io::Error::other(format!("Missing partial {path}."))),
                )?);
            }
        }
        let org = run_writer("org", &doc, &options)?;
        if org.trim_end() != expected.trim_end() {
            failures.push(format!("{name}\n--- expected\n{expected}--- actual\n{org}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn abstract_block_goes_to_the_metadata() -> Result<()> {
    let doc = read(
        "#+begin_abstract\nShort /summary/.\n#+end_abstract\n\n#+BEGIN_ABSTRACT\nKept.\n#+END_ABSTRACT",
        &mut Context::pure(),
    )?;
    assert!(matches!(
        doc.meta.get("abstract"),
        Some(weavon_ast::MetaValue::MetaBlocks(blocks)) if matches!(blocks.as_slice(), [Block::Para(_)])
    ));
    assert!(matches!(doc.blocks.as_slice(), [Block::Div(b)] if b.0.classes == ["ABSTRACT"]));
    Ok(())
}

#[test]
fn grid_tables_and_list_blocks_respect_the_limits() {
    let row = "+---+---+\n| a | b |\n";
    let mut context = Context::pure();
    // The column count is charged once more for the border line.
    context.limits.max_table_cells = 8;
    assert!(read(&format!("{}+---+---+\n", row.repeat(3)), &mut context).is_ok());
    assert!(read(&format!("{}+---+---+\n", row.repeat(4)), &mut context).is_err());
    let mut context = Context::pure();
    context.limits.max_nesting_depth = 8;
    let nested = (0..12)
        .map(|level| format!("{}- item\n", "  ".repeat(level)))
        .collect::<String>();
    assert!(read(&nested, &mut context).is_err());
}

#[test]
fn paragraphs_stop_at_grid_borders() -> Result<()> {
    let doc = read(
        "text\n+---+---+\n| a | b |\n+---+---+\n",
        &mut Context::pure(),
    )?;
    assert!(matches!(
        doc.blocks.as_slice(),
        [Block::Para(text), Block::Table(table)]
            if stringify(text) == "text" && table.col_specs.len() == 2
    ));
    let doc = read("text\n+-+x\n", &mut Context::pure())?;
    assert!(matches!(
        doc.blocks.as_slice(),
        [Block::Para(_), Block::Para(_)]
    ));
    let doc = read("text\n+=+\n", &mut Context::pure())?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Para(_)]));
    Ok(())
}

#[test]
fn grid_cells_keep_text_after_a_leading_no_break_space() -> Result<()> {
    let doc = read("+---+\n|\u{a0}a |\n+---+\n", &mut Context::pure())?;
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("Expected a table: {doc:?}");
    };
    let [Block::Plain(text)] = table.bodies[0].body[0].cells[0].content.as_slice() else {
        panic!("Expected one plain cell: {table:?}");
    };
    assert_eq!(stringify(text), "a");
    Ok(())
}

#[test]
fn locator_labels_use_a_normal_space() -> Result<()> {
    let cite = |suffix: Vec<Inline>| {
        Inline::cite(
            vec![weavon_ast::Citation {
                id: "k".into(),
                prefix: Vec::new(),
                suffix,
                mode: weavon_ast::CitationMode::NormalCitation,
                note_num: 0,
                hash: 0,
            }],
            Vec::new(),
        )
    };
    let doc = Pandoc {
        meta: weavon_ast::Meta::default(),
        blocks: vec![Block::Para(vec![
            cite(vec![Inline::Str("p.\u{a0}12".into())]),
            Inline::Space,
            cite(vec![
                Inline::Str(",".into()),
                Inline::Space,
                Inline::Str("p.\u{a0}12".into()),
            ]),
            Inline::Space,
            cite(vec![Inline::Space, Inline::Str("p.\u{a0}12".into())]),
            Inline::Space,
            cite(vec![Inline::Str("a\u{a0}b".into())]),
        ])],
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("org");
    assert_eq!(
        write(&doc, &options, &mut Context::pure())?,
        "[cite:@k p. 12] [cite:@k p. 12] [cite:@k p. 12] [cite:@k , a\u{a0}b]"
    );
    Ok(())
}

#[test]
fn table_caption_footnote_numbers_before_table_cell_footnotes() -> Result<()> {
    use weavon_ast::{
        Alignment, Attr, Caption, Cell, ColSpec, ColWidth, Row, Table, TableBody, TableFoot,
        TableHead,
    };

    let note = |text: &str| Inline::Note(vec![Block::Para(vec![Inline::Str(text.into())])]);
    let cell = |inlines| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(inlines)],
    };
    let table = Table {
        attr: Attr::default(),
        caption: Caption {
            short: None,
            long: vec![Block::Plain(vec![
                Inline::Str("Table".into()),
                Inline::Space,
                Inline::Str("caption".into()),
                note("cap note"),
            ])],
        },
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
        ],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![
                    cell(vec![Inline::Str("A".into())]),
                    cell(vec![Inline::Str("B".into())]),
                ],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![
                    cell(vec![Inline::Str("cell".into()), note("cell note")]),
                    cell(vec![Inline::Str("x".into())]),
                ],
            }],
        }],
        foot: TableFoot::default(),
    };
    let doc = Pandoc {
        meta: weavon_ast::Meta::default(),
        blocks: vec![Block::Table(Box::new(table))],
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("org");
    let output = write(&doc, &options, &mut Context::pure())?;
    assert_eq!(
        output,
        concat!(
            "| A          | B |\n",
            "|------------+---|\n",
            "| cell[fn:2] | x |\n",
            "#+caption: Table caption[fn:1]\n\n",
            "[fn:1] cap note\n\n",
            "[fn:2] cell note",
        )
    );
    Ok(())
}

#[test]
fn footnote_ends_after_begin_end_block_followed_by_blank_line() -> Result<()> {
    for (begin, body, end) in [
        ("#+BEGIN_EXAMPLE", "ex", "#+END_EXAMPLE"),
        ("#+BEGIN_SRC python", "x = 1", "#+END_SRC"),
        ("#+BEGIN_QUOTE", "q", "#+END_QUOTE"),
        ("#+BEGIN_CENTER", "c", "#+END_CENTER"),
    ] {
        let input =
            format!("Text [fn:1]\n\n[fn:1] footnote\n\n{begin}\n{body}\n{end}\n\nafter para\n");
        let doc = read(&input, &mut Context::pure())?;
        assert_eq!(doc.blocks.len(), 2, "for {begin}: {:?}", doc.blocks);
        assert!(
            matches!(&doc.blocks[1], Block::Para(inlines) if stringify(inlines) == "after para"),
            "after para should stay outside footnote for {begin}: {:?}",
            doc.blocks
        );
        let Block::Para(first) = &doc.blocks[0] else {
            return Err(weavon_core::Error::App("Expected first paragraph.".into()));
        };
        let Some(Inline::Note(note_blocks)) = first.last() else {
            return Err(weavon_core::Error::App("Expected note inline.".into()));
        };
        assert_eq!(note_blocks.len(), 2, "for {begin}: {note_blocks:?}");
    }

    // Without a blank line after #+END_EXAMPLE, following text stays in the footnote.
    let tight =
        "Text [fn:1]\n\n[fn:1] footnote\n\n#+BEGIN_EXAMPLE\nex\n#+END_EXAMPLE\nstill note\n";
    let doc = read(tight, &mut Context::pure())?;
    assert_eq!(doc.blocks.len(), 1, "{:?}", doc.blocks);

    // Multi-paragraph footnotes still span a single blank line and stop at two blank lines.
    let multi = "Text [fn:1]\n\n[fn:1] p1\n\np2\n\n\nafter para\n";
    let doc = read(multi, &mut Context::pure())?;
    assert_eq!(doc.blocks.len(), 2, "{:?}", doc.blocks);
    assert!(matches!(&doc.blocks[1], Block::Para(inlines) if stringify(inlines) == "after para"));
    Ok(())
}

#[test]
fn table_line_after_a_nested_list_starts_a_paragraph() -> Result<()> {
    // Describes the blocks of the first item after its nested list. Whether
    // a paragraph is `Para` or `Plain` depends on list tightness, so both
    // read as `text`.
    fn after_nested(blocks: &[Block]) -> Vec<String> {
        let items = match blocks {
            [Block::BulletList(items), ..] => items,
            [Block::OrderedList(list), ..] => &list.1,
            [Block::BlockQuote(blocks)] => return after_nested(blocks),
            _ => return vec![format!("{blocks:?}")],
        };
        let item = items.first().map_or(&[][..], Vec::as_slice);
        let start = item
            .iter()
            .position(|block| {
                matches!(
                    block,
                    Block::BulletList(_) | Block::OrderedList(_) | Block::DefinitionList(_)
                )
            })
            .map_or(item.len(), |index| index + 1);
        item[start..]
            .iter()
            .map(|block| match block {
                Block::Para(text) | Block::Plain(text) => format!("text {}", stringify(text)),
                Block::Table(table) => format!("table {}", table.attr.id),
                Block::RawBlock(raw) => format!("raw {}", raw.1),
                Block::BulletList(_) => "list".into(),
                other => format!("{other:?}"),
            })
            .collect()
    }
    for (input, expected) in [
        ("- a\n  - b\n  | t |\n- d", &["text | t |"][..]),
        ("- a\n  - b\n\n  | t |\n- d", &["text | t |"]),
        (
            "- a\n  - b\n  | t |\n  | u |\n- d",
            &["text | t |", "table "],
        ),
        ("- a\n  - b\n  | t |\n  c\n- d", &["text | t | c"]),
        ("- a\n  - b\n  |t\n- d", &["text |t"]),
        ("- a\n  - b\n    - c\n  | t |\n- d", &["text | t |"]),
        ("1. a\n   - b\n   | t |\n2. d", &["text | t |"]),
        ("- a\n  1. b\n  | t |\n- d", &["text | t |"]),
        ("- a\n  - b :: c\n  | t |\n- d", &["text | t |"]),
        (
            "- a\n  - b\n  | t |\n  - c\n  | u |\n- d",
            &["text | t |", "list", "text | u |"],
        ),
        (
            "- a\n  - b\n  #+name: x\n  | t |\n- d",
            &["raw #+name: x", "table "],
        ),
        (
            "- a\n  - b\n  #+name: x\n  #+name: y\n  | t |\n- d",
            &["raw #+name: x", "table y"],
        ),
        (
            "- a\n  - b\n  #+name: x\n  c\n- d",
            &["raw #+name: x", "text c"],
        ),
        (
            "#+begin_quote\n- a\n  - b\n  | t |\n#+end_quote",
            &["text | t |"],
        ),
        // A paragraph, a fixed-width line or a rule in between, or a nested
        // list that is not in a bullet or ordered list item, keeps the table.
        ("- a\n  - b\n  c\n\n  | t |\n- d", &["text c", "table "]),
        (
            "- a\n  - b\n  : y\n  | t |\n- d",
            &[
                "CodeBlock((Attr { id: \"\", classes: [], attributes: [] }, \"y\\n\"))",
                "table ",
            ],
        ),
        (
            "- a\n  - b\n  -----\n  | t |\n- d",
            &["HorizontalRule", "table "],
        ),
    ] {
        let doc = read(input, &mut Context::pure())?;
        assert_eq!(after_nested(&doc.blocks), expected, "{input:?}");
    }
    let doc = read("- a :: x\n  - b\n  | t |\n- d", &mut Context::pure())?;
    assert!(
        matches!(
            doc.blocks.first(),
            Some(Block::DefinitionList(items))
                if matches!(items[0].1[0].as_slice(), [_, Block::BulletList(_), Block::Table(_)])
        ),
        "{:?}",
        doc.blocks
    );
    Ok(())
}

#[test]
fn footnote_referenced_in_list_keeps_table_after_definition_nested_list() -> Result<()> {
    for (input, expected_id) in [
        ("- a[fn:1]\n\n[fn:1] - k :: v\n\n  - b\n  | t |\n", ""),
        (
            "- a[fn:1]\n\n[fn:1] - k :: v\n\n  - b\n  #+name: x\n  | t |\n",
            "x",
        ),
    ] {
        let doc = read(input, &mut Context::pure())?;
        let Some(Block::BulletList(items)) = doc.blocks.first() else {
            return Err(Error::App(
                format!("Expected bullet list for {input:?}").into(),
            ));
        };
        let Some(Block::Plain(inlines) | Block::Para(inlines)) = items[0].first() else {
            return Err(Error::App(
                format!("Expected text in item for {input:?}").into(),
            ));
        };
        let Some(Inline::Note(note)) = inlines
            .iter()
            .find(|inline| matches!(inline, Inline::Note(_)))
        else {
            return Err(Error::App(
                format!("Expected footnote for {input:?}").into(),
            ));
        };
        assert!(
            matches!(
                note.as_slice(),
                [Block::DefinitionList(defs)]
                    if matches!(
                        defs[0].1[0].as_slice(),
                        [_, Block::BulletList(_), Block::Table(table)]
                            if table.attr.id == expected_id
                    )
            ),
            "{input:?}: {note:?}"
        );
    }
    Ok(())
}

#[test]
fn list_stays_tight_when_content_follows_a_nested_list() -> Result<()> {
    for (input, loose) in [
        ("- a\n  - b\n  c\n- d", false),
        ("- a\n  1. x\n  c\n- d", false),
        ("- a\n  - x :: y\n  c\n- d", false),
        ("- a\n  - b\n  c\nText", false),
        ("- \n  : x\n  c\n- d", false),
        ("- \n  : x\n\n  c\n- d", false),
        ("- \n  -----\n\n- d", false),
        ("- a\n  - b\n\n  -----\n- d", false),
        ("- a\n  # x\n- d\n- e", true),
        ("- a\n  -----\n- d", true),
        ("- a\n  : x\n\n  c\n- d", true),
        ("- a\n  #+begin_src\n  x\n  #+end_src\n  c\n- d", true),
        (
            "- a\n  - b\n  c\n  #+begin_src\n  x\n  #+end_src\n- d",
            true,
        ),
        ("- a\n  - b\n  c\n\n  e\n- d", true),
        ("- a\n  - b\n  c\n- d\n\n- e", true),
        ("- a\n  - b\n\n  c\n\n- d", true),
    ] {
        let doc = read(input, &mut Context::pure())?;
        let Some(Block::BulletList(items)) = doc.blocks.first() else {
            return Err(Error::App(format!("Expected a list for {input:?}.").into()));
        };
        let paragraphs = items
            .iter()
            .flatten()
            .filter(|block| matches!(block, Block::Para(_) | Block::Plain(_)))
            .collect::<Vec<_>>();
        assert!(!paragraphs.is_empty(), "{input:?}");
        assert!(
            paragraphs
                .iter()
                .all(|block| matches!(block, Block::Para(_)) == loose),
            "{input:?}: {:?}",
            doc.blocks
        );
    }
    Ok(())
}

#[test]
fn two_blank_lines_split_into_tight_lists() -> Result<()> {
    for (input, ordered, expected_lists, first_loose) in [
        ("- a\n\n- b", false, 1, true),
        ("- a\n\n\n- b", false, 2, false),
        ("- a\n- b\n\n\n- c", false, 2, false),
        ("1. a\n\n2. b", true, 1, true),
        ("1. a\n\n\n2. b", true, 2, false),
        ("1. a\n2. b\n\n\n3. c", true, 2, false),
    ] {
        let doc = read(input, &mut Context::pure())?;
        assert_eq!(
            doc.blocks.len(),
            expected_lists,
            "{input:?}: {:?}",
            doc.blocks
        );
        let items = match doc.blocks.first() {
            Some(Block::BulletList(items)) if !ordered => items,
            Some(Block::OrderedList(list)) if ordered => &list.1,
            other => {
                return Err(Error::App(
                    format!("Unexpected list for {input:?}: {other:?}").into(),
                ));
            }
        };
        let paragraphs = items
            .iter()
            .flatten()
            .filter(|block| matches!(block, Block::Para(_) | Block::Plain(_)))
            .collect::<Vec<_>>();
        assert!(!paragraphs.is_empty(), "{input:?}");
        assert!(
            paragraphs
                .iter()
                .all(|block| matches!(block, Block::Para(_)) == first_loose),
            "{input:?}: {:?}",
            doc.blocks
        );
    }
    Ok(())
}

#[test]
fn list_tightness_with_exported_results_and_silent_blocks() -> Result<()> {
    for (input, loose) in [
        (
            "- \n  #+begin_src python :exports results\n  1\n  #+end_src\n  #+results:\n  res\n\n- b",
            true,
        ),
        (
            "- \n  #+begin_src python :exports both\n  1\n  #+end_src\n  #+results:\n  res\n\n- b",
            true,
        ),
        (
            "- \n  #+begin_src python :exports results\n  1\n  #+end_src\n  #+results:\n  res\n- b",
            false,
        ),
        (
            "- a\n  #+begin_src python :exports none\n  x\n  #+end_src",
            false,
        ),
        (
            "- a\n  #+begin_src python :exports none\n  x\n  #+end_src\nText",
            false,
        ),
        (
            "- a\n  #+begin_src python :exports none\n  x\n  #+end_src\n- b",
            true,
        ),
        ("- a\n  #+begin_comment\n  x\n  #+end_comment", false),
        ("- a\n  #+begin_comment\n  x\n  #+end_comment\n- b", true),
    ] {
        let doc = read(input, &mut Context::pure())?;
        let Some(Block::BulletList(items)) = doc.blocks.first() else {
            return Err(Error::App(format!("Expected a list for {input:?}.").into()));
        };
        let paragraphs = items
            .iter()
            .flatten()
            .filter(|block| matches!(block, Block::Para(_) | Block::Plain(_)))
            .collect::<Vec<_>>();
        assert!(!paragraphs.is_empty(), "{input:?}");
        assert!(
            paragraphs
                .iter()
                .all(|block| matches!(block, Block::Para(_)) == loose),
            "{input:?}: {:?}",
            doc.blocks
        );
    }
    Ok(())
}

#[test]
fn org_table_with_empty_header_row_omits_header_and_rule() -> weavon_core::Result<()> {
    use weavon_ast::{
        Alignment, Attr, Caption, Cell, ColSpec, ColWidth, Meta, Row, Table, TableBody, TableFoot,
        TableHead,
    };

    let empty_cell = || Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: Vec::new(),
    };
    let text_cell = |t: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(t.into())])],
    };
    let table = Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
        ],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![empty_cell(), empty_cell()],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![text_cell("1"), text_cell("2")],
            }],
        }],
        foot: TableFoot::default(),
    };
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Table(Box::new(table))],
    };
    let out = crate::writer::write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    assert_eq!(out, "| 1 | 2 |");
    Ok(())
}

#[test]
fn writer_emits_case_insensitive_special_div_blocks() -> Result<()> {
    use weavon_ast::{Attr, Meta};
    for (class, expected) in [
        ("NOTE", "#+begin_NOTE\nd\n#+end_NOTE"),
        ("Note", "#+begin_Note\nd\n#+end_Note"),
        ("TIP", "#+begin_TIP\nd\n#+end_TIP"),
        ("IMPORTANT", "#+begin_IMPORTANT\nd\n#+end_IMPORTANT"),
        ("CAUTION", "#+begin_CAUTION\nd\n#+end_CAUTION"),
        ("WARNING", "#+begin_WARNING\nd\n#+end_WARNING"),
        ("Center", "#+begin_Center\nd\n#+end_Center"),
        ("Quote", "#+begin_Quote\nd\n#+end_Quote"),
        ("CUSTOM", "d"),
    ] {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::div(
                Attr::new("", vec![class.into()], vec![]),
                vec![Block::Para(vec![Inline::Str("d".into())])],
            )],
        };
        let out = crate::writer::write(&doc, &WriterOptions::default(), &mut Context::pure())?;
        assert_eq!(out, expected, "{class}");
    }
    Ok(())
}

#[test]
fn checkbox_parses_without_trailing_space() -> Result<()> {
    for (input, mark, text) in [
        ("- [ ]a", "\u{2610}", "a"),
        ("- [X]b", "\u{2612}", "b"),
        ("- [-]c", "\u{2610}", "c"),
        ("1. [ ]a", "\u{2610}", "a"),
    ] {
        let doc = read(input, &mut Context::pure())?;
        let items = match doc.blocks.first() {
            Some(Block::BulletList(items)) => items,
            Some(Block::OrderedList(list)) => &list.1,
            other => {
                return Err(Error::App(
                    format!("Expected list for {input:?}, got {other:?}").into(),
                ));
            }
        };
        assert!(
            matches!(
                items[0].first(),
                Some(Block::Plain(inlines) | Block::Para(inlines))
                    if matches!(
                        inlines.as_slice(),
                        [Inline::Str(m), Inline::Space, Inline::Str(t)]
                            if m.as_str() == mark && t.as_str() == text
                    )
            ),
            "{input:?}: {:?}",
            doc.blocks
        );
    }
    Ok(())
}

#[test]
fn results_marker_requires_no_leading_indent() -> Result<()> {
    let unindented = read(
        "#+begin_src python :exports results\n1\n#+end_src\n#+RESULTS:\n: 1\n",
        &mut Context::pure(),
    )?;
    assert!(
        matches!(unindented.blocks.as_slice(), [Block::CodeBlock(..)]),
        "{:?}",
        unindented.blocks
    );

    let indented = read(
        "  #+begin_src python :exports results\n  1\n  #+end_src\n  #+RESULTS:\n  : 1\n",
        &mut Context::pure(),
    )?;
    assert!(
        matches!(
            indented.blocks.as_slice(),
            [Block::RawBlock(raw), Block::CodeBlock(..)] if raw.1 == "#+RESULTS:"
        ),
        "{:?}",
        indented.blocks
    );

    let in_list = read(
        "- \n  #+begin_src python :exports results\n  1\n  #+end_src\n  #+RESULTS:\n  res\n",
        &mut Context::pure(),
    )?;
    assert!(
        matches!(
            in_list.blocks.as_slice(),
            [Block::BulletList(items)]
                if matches!(
                    items[0].as_slice(),
                    [Block::RawBlock(raw), Block::Plain(_) | Block::Para(_)] if raw.1 == "#+RESULTS:"
                )
        ),
        "{:?}",
        in_list.blocks
    );
    Ok(())
}
