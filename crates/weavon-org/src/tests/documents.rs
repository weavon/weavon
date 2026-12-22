use super::*;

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
fn writer_matches_the_lua_output_of_the_oracle() -> Result<()> {
    let Some(Reader::Text(native)) = weavon_native::reader("native") else {
        return Err(Error::App("Missing native reader.".into()));
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("org");
    let mut failures = Vec::new();
    for (group, cases) in crate::oracle_cases::WRITER_LUA {
        for (input, expected) in *cases {
            let sources = Sources::from_text(*input);
            let doc = native.read(&sources, &ReaderOptions::default(), &mut Context::pure())?;
            let org = run_writer("org", &doc, &options)?;
            if org != *expected {
                failures.push(format!("{group} {input}\n--- {expected:?}\n+++ {org:?}"));
            }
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
            } else if *arg == "--wrap=preserve" {
                options.wrap_text = weavon_core::WrapOption::WrapPreserve;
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
        "[cite:@k p. 12] [cite:@k p. 12] [cite:@k p. 12] [cite:@k , a\u{a0}b]\n"
    );
    Ok(())
}

#[test]
fn an_export_option_without_a_colon_is_reported_as_unknown() -> Result<()> {
    let mut context = Context::pure();
    read("#+options: x toc:nil z\n", &mut context)?;
    let messages: Vec<String> = context
        .log()
        .iter()
        .map(|message| message.text().to_string())
        .collect();
    assert_eq!(
        messages,
        [
            "Ignoring unknown Org export option: x",
            "Ignoring unknown Org export option: z"
        ]
    );
    Ok(())
}
