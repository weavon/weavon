use weavon_ast::*;
use weavon_core::{
    Context, Error, Extension, ReaderOptions, Result, Sources, WriterOptions, default_extensions,
};

fn read(input: &str, options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    super::reader::read(&Sources::from_text(input), options, context).map_err(Into::into)
}

fn options() -> ReaderOptions {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("typst");
    options
}

#[test]
fn metadata_is_available_in_fragments() -> Result<()> {
    let doc = read(
        "#set document(title: [Example title], author: (\"A\", \"B\"))\n#bibliography(\"list.bib\")",
        &options(),
        &mut Context::pure(),
    )?;
    assert_eq!(
        doc.meta.0.get("title"),
        Some(&MetaValue::MetaInlines(vec![
            Inline::Str("Example".into()),
            Inline::Space,
            Inline::Str("title".into())
        ]))
    );
    assert!(matches!(doc.meta.0.get("author"), Some(MetaValue::MetaList(xs)) if xs.len() == 2));
    assert_eq!(
        doc.meta.0.get("bibliography"),
        Some(&MetaValue::MetaString("list.bib".into()))
    );
    Ok(())
}

#[test]
fn typst_inputs_are_visible_to_closures() -> Result<()> {
    let mut options = options();
    options.typst_inputs = vec![("name".into(), "Weavon".into())];
    let doc = read(
        "#let greeting() = sys.inputs.at(\"name\")\n#greeting()",
        &options,
        &mut Context::pure(),
    )?;
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("Weavon".into())])]
    );
    Ok(())
}

#[test]
fn deferred_code_has_no_side_effect() -> Result<()> {
    let doc = read(
        "#let template(body) = { regex(\"x\"); body }",
        &options(),
        &mut Context::pure(),
    )?;
    assert!(doc.blocks.is_empty());
    Ok(())
}

#[test]
fn unsupported_functions_return_a_positioned_error() {
    for name in ["regex", "json", "csv", "yaml", "toml", "xml"] {
        let result = read(
            &format!("First line.\n#{name}(\"x\")"),
            &options(),
            &mut Context::pure(),
        );
        assert!(
            matches!(result, Err(Error::Parse(text)) if text.starts_with("(line 2, column 2):"))
        );
    }
}

#[test]
fn reader_enforces_size_and_table_limits() {
    let mut context = Context::pure();
    context.limits.max_input_size = 3;
    assert!(matches!(
        read("abcd", &options(), &mut context),
        Err(Error::Parse(_))
    ));
    context.limits.max_input_size = 1000;
    context.limits.max_table_cells = 10;
    assert!(matches!(
        read(
            "#table(columns: 3, table.cell(rowspan: 4)[X])",
            &options(),
            &mut context
        ),
        Err(Error::Parse(_))
    ));
}

#[test]
fn cells_use_explicit_coordinates_before_automatic_placement() -> Result<()> {
    for element in ["grid", "table"] {
        let input = format!(
            "#{element}(columns: 3, [auto],              {element}.cell(x: 1, y: 0)[right],              {element}.cell(x: 0, y: 0, rowspan: 2)[left],              {element}.cell(x: 1, y: 2, colspan: 2)[wide],              {element}.cell(x: 2)[column], {element}.cell(y: 2)[row])"
        );
        let document = read(&input, &options(), &mut Context::pure())?;
        let [Block::Table(table)] = document.blocks.as_slice() else {
            panic!("{:?}", document.blocks);
        };
        let rows = &table.bodies[0].body;
        let labels = |row: &Row| {
            row.cells
                .iter()
                .map(|cell| weavon_core::shared::stringify_blocks(&cell.content).into_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(rows.len(), 3);
        assert_eq!(labels(&rows[0]), ["left", "right", "column"]);
        assert_eq!(labels(&rows[1]), ["auto", ""]);
        assert_eq!(labels(&rows[2]), ["row", "wide"]);
        assert_eq!(rows[0].cells[0].row_span, 2);
        assert_eq!(rows[2].cells[1].col_span, 2);
    }
    Ok(())
}

#[test]
fn table_sections_share_row_coordinates_and_cell_budget() -> Result<()> {
    let input = "#table(columns: 2, table.header([A], [B]),         table.cell(x: 1, y: 2)[body], table.footer(table.cell(x: 1, y: 3)[foot]))";
    let mut context = Context::pure();
    context.limits.max_table_cells = 4;
    let document = read(input, &options(), &mut context)?;
    let [Block::Table(table)] = document.blocks.as_slice() else {
        panic!("{:?}", document.blocks);
    };
    assert_eq!(table.head.rows.len(), 1);
    assert_eq!(table.bodies[0].body[0].cells, vec![Cell::default(); 2]);
    let body = &table.bodies[0].body[1].cells[1];
    assert_eq!(
        body.content,
        [Block::Plain(vec![Inline::Str("body".into())])]
    );
    assert_eq!(table.foot.rows.len(), 1);
    assert_eq!(table.foot.rows[0].cells[0], Cell::default());
    context.limits.max_table_cells = 3;
    assert!(
        matches!(read(input, &options(), &mut context), Err(Error::Parse(message)) if message.contains("cell limit"))
    );
    Ok(())
}

#[test]
fn invalid_table_cells_report_the_cell_position() {
    for (args, reason) in [
        ("x: 3", "exceed the table width"),
        ("x: 1, colspan: 2", "exceed the table width"),
        ("x: -1", "Invalid Typst cell x"),
        ("x: 0pt", "Invalid Typst cell x"),
        ("y: 1.5", "Invalid Typst cell y"),
        ("rowspan: 0", "Invalid Typst cell rowspan"),
        ("y: 20", "exceeds the cell limit"),
        ("x: 0, y: 0", "position is occupied"),
    ] {
        let input = format!(
            "#table(columns: 2,\n  table.cell(x: 0, y: 0)[first],\n  table.cell({args})[second])"
        );
        let mut context = Context::pure();
        context.limits.max_table_cells = 10;
        let error = read(&input, &options(), &mut context)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("line 3") && error.contains(reason),
            "{error}"
        );
    }
}

#[test]
fn reader_rejects_unbounded_evaluation() {
    let math_text = format!("#let s = \"x\" * 15000000\n$ {} $", "#s ".repeat(1000));
    let math_content = "#let s = \"x\" * 7000000; #let c = [$#s$]; $#c #c$";
    let repeat_body = format!(
        "#let big = [{}]\n#for i in range(3000) [#big.body]",
        "a".repeat(100_000)
    );
    let repeat_header = format!(
        "#show heading: it => {{ for i in range(3000) [#it.body] }}\n= {}",
        "a".repeat(100_000)
    );
    for input in [
        &math_text,
        math_content,
        &repeat_body,
        &repeat_header,
        "#let f(n) = f(n + 1)\n#f(0)",
        "#while true {}",
        "#{ \"a\" * 1000000000 }",
        "#lorem(10000000)",
    ] {
        assert!(
            matches!(
                read(input, &options(), &mut Context::pure()),
                Err(Error::Parse(message)) if message.contains("evaluation limit")
            ),
            "{:.60}",
            input
        );
    }
    assert!(read_text("#let s = [$x$]; $#s #s$").is_ok());
}

#[test]
fn reader_accepts_a_long_document() -> Result<()> {
    let words = "a ".repeat(520_000);
    let doc = read(&words, &options(), &mut Context::pure())?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Para(text)] if text.len() == 1_039_999));

    let words = "word ".repeat(260_000);
    let page = format!("#show: doc => [#doc]\n#show: doc => [#doc]\n{words}");
    let doc = read(&page, &options(), &mut Context::pure())?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Para(text)] if text.len() == 519_999));
    Ok(())
}

#[test]
fn reader_rejects_unbounded_evaluation_in_a_long_document() {
    let comment = "x".repeat(1_000_000);
    for input in [
        "#while true {}",
        "#let f(n) = f(n + 1)\n#f(0)",
        "#let s = \"x\"\n#for i in range(60) { s = s + s }\n#s",
        "#let c = [xxxxxxxx]\n#for i in range(60) { c = [#c#c] }\n#c",
        "#{ \"a\" * 1000000000 }",
    ] {
        let input = format!("/* {comment} */\n{input}");
        assert!(
            matches!(
                read(&input, &options(), &mut Context::pure()),
                Err(Error::Parse(message)) if message.contains("evaluation limit")
            ),
            "{:.80}",
            input.get(comment.len()..).unwrap_or_default()
        );
    }
}

/// A long book with the constructs of a Typst template and of its body.
fn long_book() -> String {
    let mut book = String::from(
        "#let conf(title: none, body) = { set text(lang: \"en\"); heading(title); body }\n\
         #show: doc => conf(title: [The Book], doc)\n\
         #let note(body) = [*Note:* #body]\n\n",
    );
    let mut chapter = 0;
    while book.len() < 1_500_000 {
        chapter += 1;
        let words = "plain words of the chapter ".repeat(30);
        book.push_str(&format!(
            "== Chapter {chapter} <ch{chapter}>\n\n\
             {words}with _emphasis_, *strong text*, `code` and $x^2 + {chapter}$.\n\n\
             See @ch{chapter} and #link(\"https://example.org/{chapter}\")[the site].\n\n\
             - first item\n- second item\n\n+ one\n+ two\n\n\
             #note[a call in the body]\n\n\
             #table(columns: 2, [a], [b], [{chapter}], [d])\n\n\
             ```rust\nfn main() {{}}\n```\n\n"
        ));
    }
    book
}

#[test]
fn reader_accepts_a_long_book() -> Result<()> {
    let book = long_book();
    let doc = read(&book, &options(), &mut Context::pure())?;
    let count = |kind: fn(&Block) -> bool| doc.blocks.iter().filter(|block| kind(block)).count();
    let chapters = book.matches("\n== Chapter").count();
    assert_eq!(
        count(|b| matches!(b, Block::Header(b) if b.0 == 2)),
        chapters
    );
    assert_eq!(count(|b| matches!(b, Block::Table(_))), chapters);
    assert_eq!(count(|b| matches!(b, Block::CodeBlock(_))), chapters);
    assert_eq!(count(|b| matches!(b, Block::OrderedList(_))), chapters);
    Ok(())
}

#[test]
fn reader_stops_an_expansion_bomb_after_a_long_book() {
    let book = long_book();
    for bomb in [
        "#let f(n) = f(n + 1)\n#f(0)",
        "#let f(n) = [#f(n + 1)#f(n + 1)]\n#f(0)",
        "#let c = [lol]\n#for i in range(60) { c = [#c#c] }\n#c",
        "#let s = \"lol\"\n#for i in range(60) { s = s + s }\n#s",
        "#let a = (1,)\n#for i in range(60) { a = a + a }\n#a.len()",
        "#while true {}",
    ] {
        let result = read(&format!("{book}{bomb}\n"), &options(), &mut Context::pure());
        assert!(
            matches!(&result, Err(Error::Parse(message)) if message.contains("evaluation limit")),
            "{bomb}"
        );
    }
}

#[test]
fn a_long_source_permits_no_more_copies_of_arrays() {
    let comment = "x".repeat(1_000_000);
    let copies = "#let a = range(16000)\n#for i in range(1200) { a.push(i) }\n#a.len()";
    for input in [copies.to_owned(), format!("/* {comment} */\n{copies}")] {
        assert!(matches!(
            read(&input, &options(), &mut Context::pure()),
            Err(Error::Parse(message)) if message.contains("evaluation limit")
        ));
    }
}

#[test]
fn comments_permit_no_more_evaluation() {
    let comment = "x".repeat(6_000_000);
    for input in [
        "#let s = \"a\" * 60000000\n#s.len()",
        "#let a = (1,) * 3000000\n#a.len()",
        "#let a = range(100000)\n#for i in range(100) { let b = a + (i,) }",
        "#let d = (a: \"x\" * 500000)\n#let s = \"\"\n#for i in range(80) { s = d.a + str(i) }",
        "#let i = 0\n#while i < 500000 { i += 1 }",
        "#let c = [xxxxxxxx]\n#for i in range(23) { c = [#c#c] }",
    ] {
        for input in [input.to_owned(), format!("/* {comment} */\n{input}")] {
            assert!(
                matches!(
                    read(&input, &options(), &mut Context::pure()),
                    Err(Error::Parse(message)) if message.contains("evaluation limit")
                ),
                "{:.80}",
                input.get(comment.len()..).unwrap_or(&input)
            );
        }
    }
}

#[test]
fn a_long_text_permits_a_fixed_size_of_other_values() {
    let words = "word ".repeat(400_000);
    let input = format!("#let s = \"a\" * 100000000\n#s.len()\n{words}");
    assert!(matches!(
        read(&input, &options(), &mut Context::pure()),
        Err(Error::Parse(message)) if message.contains("evaluation limit")
    ));
}

#[test]
fn each_setting_counts_in_a_copy_of_the_settings() {
    let names: String = (0..100).map(|index| format!("k{index}: 1, ")).collect();
    let input = format!("#set text({names})\n#for i in range(12000) {{ set text(z: i) }}");
    assert!(matches!(
        read(&input, &options(), &mut Context::pure()),
        Err(Error::Parse(message)) if message.contains("evaluation limit")
    ));
}

#[test]
fn reader_checks_the_deadline_before_it_repeats_a_text() {
    let mut context = Context::pure();
    context.set_deadline(Some(std::time::Instant::now()));
    let result = read("#let s = \"a\" * 10000000", &options(), &mut context);
    assert!(matches!(result, Err(Error::Timeout)), "{result:?}");
}

#[test]
fn writer_stops_at_the_output_limit() -> Result<()> {
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("x".repeat(99).into())])],
        ..Pandoc::default()
    };
    let mut options = WriterOptions::default();
    for template in [None, Some("$body$")] {
        options.template = template.map(|text| {
            weavon_templates::Template::compile("body.typ", text, 8, &mut |_| Err::<String, ()>(()))
                .expect("template")
        });
        let mut context = Context::pure();
        let length = super::writer::write(&doc, &options, &mut context)?.len();
        context.limits.max_output_size = length as u64;
        assert!(super::writer::write(&doc, &options, &mut context).is_ok());
        context.limits.max_output_size -= 1;
        assert!(super::writer::write(&doc, &options, &mut context).is_err());
        context.limits.max_output_size = 10;
        let result = super::writer::write(&doc, &options, &mut context);
        assert!(matches!(
            result.map_err(Error::from),
            Err(Error::App(text)) if text == "The Typst document exceeds the output limit."
        ));
    }
    Ok(())
}

#[test]
fn reader_stops_a_loop_at_the_deadline() {
    let mut context = Context::pure();
    context.set_deadline(Some(std::time::Instant::now()));
    let result = read("#while true {}", &options(), &mut context);
    assert!(matches!(result, Err(Error::Timeout)), "{result:?}");
}

#[test]
fn reader_checks_depth_on_a_two_mib_stack() -> std::io::Result<()> {
    let thread = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut context = Context::pure();
            let emph = format!("{}x{}", "#emph[".repeat(60), "]".repeat(60));
            let function = "#let f(n) = if n == 0 { 0 } else { 1 + f(n - 1) }";
            assert!(read(&emph, &options(), &mut context).is_ok());
            for count in [30, 120] {
                assert_eq!(
                    read_text(&format!("{function}\n#f({count})"))?,
                    count.to_string()
                );
            }
            assert_eq!(read_text(&format!("#(1{})", " + 1".repeat(119)))?, "120");
            assert_eq!(
                read_text(&format!("#(1{})", " + 1".repeat(10_000)))?,
                "10001"
            );
            let functions = "#let f(x) = x\n".repeat(6000);
            assert_eq!(read_text(&format!("{functions}#f[ok]"))?, "ok");
            for input in [
                format!("{}x{}", "#emph[".repeat(10_000), "]".repeat(10_000)),
                format!("#{}x{}", "(".repeat(10_000), ")".repeat(10_000)),
                format!("{}x{}", "/*".repeat(10_000), "*/".repeat(10_000)),
                format!("$ {}x{} $", "(".repeat(10_000), ")".repeat(10_000)),
                "#let x = [a]; #for i in range(10000) { x = [#strong(x)] }".into(),
                "#let x = (); #for i in range(10000) { x = (x,) }".into(),
                format!("#sym{}", ".x".repeat(10_000)),
                format!("{function}\n#f(200)"),
                "#let f(n) = f(n + 1)\n#f(0)".into(),
            ] {
                assert!(matches!(
                    read(&input, &options(), &mut context),
                    Err(Error::Parse(_))
                ));
            }
            Ok::<(), Error>(())
        })?;
    assert!(matches!(thread.join(), Ok(Ok(()))));
    Ok(())
}

#[test]
fn writer_checks_depth_on_a_two_mib_stack() -> std::io::Result<()> {
    let thread = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut context = Context::pure();
            let mut block = Block::Para(vec![Inline::Str("x".into())]);
            for _ in 0..10_000 {
                block = Block::BlockQuote(vec![block]);
            }
            let mut doc = Pandoc {
                meta: Meta::default(),
                blocks: vec![block],
            };
            let result = super::writer::write(&doc, &WriterOptions::default(), &mut context);
            // Drop one level at a time so that the test exercises the writer stack.
            while let Some(Block::BlockQuote(child)) = doc.blocks.pop() {
                doc.blocks = child;
            }
            assert!(matches!(result.map_err(Error::from), Err(Error::App(_))));
            let mut inline = Inline::Str("x".into());
            for _ in 0..10_000 {
                inline = Inline::Emph(vec![inline]);
            }
            doc.blocks = vec![Block::Para(vec![inline])];
            let result = super::writer::write(&doc, &WriterOptions::default(), &mut context);
            if let Some(Block::Para(mut xs)) = doc.blocks.pop() {
                while let Some(Inline::Emph(child)) = xs.pop() {
                    xs = child;
                }
            }
            assert!(matches!(result.map_err(Error::from), Err(Error::App(_))));
        })?;
    assert!(thread.join().is_ok());
    Ok(())
}

#[test]
fn writer_uses_typst_math_and_highlight_options() -> Result<()> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![
            Block::Para(vec![Inline::Math(
                MathType::InlineMath,
                "\\frac{a}{b}".into(),
            )]),
            Block::code_block(
                Attr::new("", vec!["rust".into()], vec![]),
                "let x = 2;".into(),
            ),
        ],
    };
    let mut options = WriterOptions::default();
    let render =
        |options: &WriterOptions| super::writer::write(&doc, options, &mut Context::pure());
    assert_eq!(render(&options)?, "$a / b$\n\n```rust\nlet x = 2;\n```\n");
    options.highlight_method = weavon_core::HighlightMethod::None;
    assert_eq!(render(&options)?, "$a / b$\n\n```\nlet x = 2;\n```\n");
    options.highlight_method = weavon_core::HighlightMethod::Style("pygments".into());
    assert_eq!(
        render(&options)?,
        "$a / b$\n\n#Skylighting(([#KeywordTok(\"let\");#NormalTok(\" x \");#OperatorTok(\"=\");#NormalTok(\" \");#DecValTok(\"2\");#OperatorTok(\";\");],));\n"
    );
    Ok(())
}

#[test]
fn writer_preserves_fragment_line_endings() -> Result<()> {
    let paragraph = || Block::Para(vec![Inline::Str("x".into())]);
    for (blocks, expected) in [
        (vec![], ""),
        (vec![paragraph()], "x\n"),
        (vec![Block::Plain(vec![Inline::Str("x".into())])], "x"),
        (
            vec![Block::raw_block(Format::new("typst"), "x".into())],
            "x",
        ),
        (
            vec![Block::div(
                Attr::new("id", vec![], vec![]),
                vec![paragraph()],
            )],
            "#block[\nx\n\n] <id>",
        ),
        (
            vec![
                Block::header(
                    1,
                    Attr::new("id", vec![], vec![]),
                    vec![Inline::Str("x".into())],
                ),
                Block::raw_block(Format::new("html"), "ignored".into()),
            ],
            "= x\n<id>",
        ),
    ] {
        let doc = Pandoc {
            blocks,
            ..Pandoc::default()
        };
        let output = super::writer::write(&doc, &WriterOptions::default(), &mut Context::pure())?;
        assert_eq!(output, expected);
    }
    Ok(())
}

fn read_text(input: &str) -> Result<String> {
    let doc = read(input, &options(), &mut Context::pure())?;
    Ok((weavon_core::shared::stringify_blocks(&doc.blocks)).into_string())
}

#[test]
fn reader_accepts_long_loops_over_items_and_many_files() -> Result<()> {
    use std::fmt::Write as _;

    let input = "#let xs = range(1000)\n#let s = \"abcdefghij\" * 100\n\
        #for i in xs { if xs.at(i) + xs.len() + s.len() == 2999 { [done] } }";
    assert_eq!(read_text(input)?, "done");

    let mut input = String::new();
    let mut files = weavon_core::PureHost::default().files;
    for i in 0..600 {
        let _ = write!(input, "#include \"{i}.typ\"");
        files.insert(format!("{i}.typ").into(), format!("{i}.").into_bytes());
    }
    let mut context = Context::new(Box::new(weavon_core::PureHost {
        files,
        ..weavon_core::PureHost::default()
    }));
    let doc = read(&input, &options(), &mut context)?;
    let text = weavon_core::shared::stringify_blocks(&doc.blocks).into_string();
    assert!(text.starts_with("0.1.2.") && text.ends_with("598.599."));
    Ok(())
}

#[test]
fn reader_closures_use_the_bindings_at_definition() -> Result<()> {
    use std::fmt::Write as _;

    let mut input = String::from("#let a = [old]\n");
    for i in 0..64 {
        let _ = writeln!(input, "#let f{i}(x) = a + x");
    }
    input.push_str("#let a = [new]\n#f63[value]");
    assert_eq!(read_text(&input)?, "oldvalue");
    Ok(())
}

#[test]
fn reader_reuses_large_bindings_and_settings_in_nested_scopes() -> Result<()> {
    use std::fmt::Write as _;

    let mut input = String::new();
    for i in 0..3000 {
        let _ = writeln!(input, "#let a{i} = 1");
    }
    input.push_str("#set text(");
    for i in 0..2500 {
        let _ = write!(input, "k{i}: 1,");
    }
    input.push_str(")\n#let f(x) = { [#x] }\n#for i in range(2000) { f(\"a\") }");
    assert_eq!(read_text(&input)?, "a".repeat(2000));
    Ok(())
}

#[test]
fn reader_limits_text_conversions_and_show_scans() {
    let content = "x".repeat(100_000);
    for expr in [
        "big == [x]",
        "big != [x]",
        "big in (x: 1)",
        "str(big)",
        "repr(big)",
    ] {
        let input = format!("#let big = [{content}]; #for i in range(5000) {{ {expr}; none }}");
        assert!(
            matches!(read_text(&input), Err(Error::Parse(message))
            if message.contains("evaluation limit")),
            "{expr}"
        );
    }

    use std::fmt::Write as _;
    let mut input = String::new();
    for i in 0..150 {
        let _ = writeln!(input, "#show \"selector{i}\": x => x");
    }
    input.push_str(&"word ".repeat(8000));
    assert!(matches!(read_text(&input), Err(Error::Parse(message))
        if message.contains("evaluation limit")));
}

#[test]
fn reader_propagates_loop_control_and_return() -> Result<()> {
    for (input, expected) in [
        (
            "#let i = 0\n#while true { i += 1; if i > 3 { break } }\n#i",
            "4",
        ),
        (
            "#for i in range(4) { [x]; if i == 1 { break }; [y] }",
            "xyx",
        ),
        (
            "#for i in range(3) { [x]; if i == 1 { continue }; [y] }",
            "xyxxy",
        ),
        (
            "#let f(x) = { if x { return [yes] }; [no] }\n#f(true)",
            "yes",
        ),
        (
            "#let f() = { [x]; if true { [y]; return }; [z] }\n#f()",
            "xy",
        ),
        (
            "#let f() = { for i in range(4) { if i == 2 { return i } }; 0 }\n#f()",
            "2",
        ),
        ("#let f() = [before #return [value]; after]\n#f()", "value"),
    ] {
        assert_eq!(read_text(input)?, expected, "{input}");
    }
    Ok(())
}

#[test]
fn reader_iterates_strings_and_dictionaries() -> Result<()> {
    assert_eq!(read_text("#for c in \"aé😀\" [#c,]")?, "a,é,😀,");
    assert_eq!(
        read_text("#let d = (z: 1, a: 2)\n#for (k, v) in (..d, b: 3) [#k=#v,]")?,
        "z=1,a=2,b=3,"
    );
    Ok(())
}

#[test]
fn reader_links_to_labels_after_crlf_headings() -> Result<()> {
    let doc = read("= H\r\n<x>\r\nsee @x", &options(), &mut Context::pure())?;
    assert!(matches!(doc.blocks.first(), Some(Block::Header(b)) if b.1.id == "x"));
    assert!(matches!(doc.blocks.last(), Some(Block::Para(xs))
        if matches!(xs.last(), Some(Inline::Link(b))
            if b.0.has_class("ref")
                && b.1 == [Inline::Str("[x]".into())]
                && b.2.url == "#x")));
    Ok(())
}

#[test]
fn reader_reports_named_and_end_of_input_parse_errors() {
    use weavon_core::Source;

    for (input, location) in [
        ("a\n#let x = )", "(line 2, column 10)"),
        ("a\n#let x = (", "(line 4, column 1)"),
        ("aé\n#(1 +\n", "(line 4, column 1)"),
        ("#emph[x", "(line 3, column 1)"),
    ] {
        let sources = Sources(vec![Source {
            name: "e.typ".into(),
            text: input.into(),
        }]);
        let result = super::reader::read(&sources, &options(), &mut Context::pure());
        assert!(
            matches!(result.map_err(Error::from), Err(Error::Parse(message))
            if message.starts_with(&format!("\"e.typ\" {location}:"))),
            "{input}"
        );
    }
}

#[test]
fn reader_handles_radix_integers_and_reports_division_by_zero() -> Result<()> {
    assert_eq!(read_text("#(0x1F + 0o17 + 0b101)")?, "51");
    assert_eq!(read_text("#(0xF-1)")?, "14");
    assert_eq!(read_text("#(1.0/0)")?, "Infinity");
    assert!(matches!(read_text("#(1/0)"), Err(Error::Parse(message))
        if message == "(line 1, column 2):\nCan't / VInteger 1 and VInteger 0"));
    Ok(())
}

#[test]
fn reader_reports_incomplete_equations_and_disallowed_paths() {
    assert!(matches!(read_text("$1/$"), Err(Error::Parse(message))
        if message.contains("equation is incomplete")));
    for path in ["/x.typ", "../x.typ", "sub/../x.typ", "@local/x:1.0.0"] {
        for input in [
            format!("#include \"{path}\""),
            format!("#import \"{path}\""),
            format!("#import \"{path}\": *"),
            format!("#import \"{path}\": a, b as c"),
            format!("#import \"{path}\" as x"),
            format!("#{{ import \"{path}\": a }}"),
            format!("#read(\"{path}\")"),
        ] {
            assert!(
                matches!(read_text(&input), Err(Error::Parse(message))
                if message.contains("outside the permitted scope")),
                "{input}"
            );
        }
    }
}

#[test]
fn table_limits_count_only_generated_cells() -> Result<()> {
    let mut context = Context::pure();
    context.limits.max_table_cells = 0;
    let input = format!("#table(columns: 3, {})", "[a],".repeat(70_000 * 3));
    let doc = read(&input, &options(), &mut context)?;
    assert!(matches!(doc.blocks.as_slice(), [Block::Table(table)]
        if table.bodies.first().is_some_and(|body| body.body.len() == 70_000)));
    let output = super::writer::write(&doc, &WriterOptions::default(), &mut context)?;
    assert_eq!(output.matches("[a],").count(), 210_000);
    assert!(read("#table()", &options(), &mut context).is_ok());
    assert!(read("#table(columns: 2, [a])", &options(), &mut context).is_err());
    context.limits.max_table_cells = 1;
    assert!(read("#table(columns: 2, [a])", &options(), &mut context).is_ok());
    assert!(
        read(
            "#table(columns: 2, table.cell(colspan: 2)[a])",
            &options(),
            &mut context
        )
        .is_ok()
    );
    assert!(
        read(
            "#table(columns: 2, table.cell(colspan: 2, rowspan: 2)[a])",
            &options(),
            &mut context
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn reader_uses_the_configured_nesting_limit() -> Result<()> {
    let input = format!("{}x{}", "#emph[".repeat(160), "]".repeat(160));
    let mut context = Context::pure();
    assert!(read(&input, &options(), &mut context).is_err());
    context.limits.max_nesting_depth = 256;
    let doc = read(&input, &options(), &mut context)?;
    assert_eq!(weavon_core::shared::stringify_blocks(&doc.blocks), "x");
    Ok(())
}

#[test]
fn writer_uses_the_configured_nesting_limit() -> Result<()> {
    let mut inline = Inline::Str("x".into());
    for _ in 0..200 {
        inline = Inline::Emph(vec![inline]);
    }
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![inline])],
        ..Pandoc::default()
    };
    let mut context = Context::pure();
    let opts = WriterOptions::default();
    assert!(matches!(
        super::writer::write(&doc, &opts, &mut context).map_err(Error::from),
        Err(Error::App(_))
    ));
    context.limits.max_nesting_depth = 256;
    let output = super::writer::write(&doc, &opts, &mut context)?;
    assert_eq!(
        output.trim(),
        format!("{}x{}", "#emph[".repeat(200), "]".repeat(200))
    );
    Ok(())
}

#[test]
fn writer_escapes_markup_after_line_breaks() -> Result<()> {
    use weavon_core::WrapOption;

    for marker in ["+", "-", "=", "/", "12.", ";"] {
        for (separator, wrap, columns) in [
            (Inline::SoftBreak, WrapOption::WrapPreserve, 72),
            (Inline::Space, WrapOption::WrapAuto, 3),
        ] {
            let doc = Pandoc {
                blocks: vec![Block::Para(vec![
                    Inline::Str("aaa".into()),
                    separator,
                    Inline::Str(marker.into()),
                    Inline::Space,
                    Inline::Str("b".into()),
                ])],
                ..Pandoc::default()
            };
            let mut opts = WriterOptions::default();
            opts.wrap_text = wrap;
            opts.columns = columns;
            let output = super::writer::write(&doc, &opts, &mut Context::pure())?;
            assert!(output.contains(&format!("\n\\{marker}")), "{output}");
        }
    }
    Ok(())
}

#[test]
fn writer_spaces_dividers_and_raw_typst_like_pandoc() -> Result<()> {
    let plain = |text: &str| Block::Plain(vec![Inline::Str(text.into())]);
    let para = |text: &str| Block::Para(vec![Inline::Str(text.into())]);
    let raw = || Block::RawBlock(Box::new((Format("typst".into()), "#r".into())));
    let header = || {
        Block::Header(Box::new((
            1,
            Attr::default(),
            vec![Inline::Str("h".into())],
        )))
    };
    let cases = [
        (vec![Block::HorizontalRule], "#divider()\n"),
        (vec![plain("a"), Block::HorizontalRule], "a\n\n#divider()\n"),
        (vec![header(), Block::HorizontalRule], "= h\n\n#divider()\n"),
        (
            vec![Block::BlockQuote(vec![Block::HorizontalRule])],
            "#quote(block: true)[\n\n#divider()\n]\n",
        ),
        (
            vec![Block::BulletList(vec![vec![Block::HorizontalRule]])],
            "- \n\n  #divider()\n",
        ),
        (
            vec![Block::Para(vec![Inline::Note(vec![Block::HorizontalRule])])],
            "#footnote[\n\n#divider()]\n",
        ),
        (vec![raw(), para("z")], "#r\nz\n"),
        (vec![raw(), raw()], "#r\n#r"),
        (vec![para("a"), raw(), para("z")], "a\n\n#r\nz\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_blocks(blocks)?, expected);
    }
    Ok(())
}

#[test]
fn writer_indents_figure_bodies_like_pandoc() -> Result<()> {
    let str = |text: &str| Inline::Str(text.into());
    let para = |text: &str| Block::Para(vec![str(text)]);
    let raw = |text: &str| Block::RawBlock(Box::new((Format("typst".into()), text.into())));
    let figure = |blocks| {
        Block::Figure(Box::new((
            Attr::new("f", vec![], vec![]),
            Caption {
                long: vec![Block::Plain(vec![str("c")])],
                ..Caption::default()
            },
            blocks,
        )))
    };
    let tail = ",\n  caption: [\n    c\n  ]\n)\n<f>";
    let cases = [
        (vec![para("x")], "#figure([x\n\n  ]"),
        (vec![para("a"), para("x")], "#figure([a\n\n  x\n\n  ]"),
        (
            vec![Block::BulletList(vec![
                vec![Block::Plain(vec![str("a")])],
                vec![Block::Plain(vec![str("b")])],
            ])],
            "#figure([- a\n  - b\n\n  ]",
        ),
        (
            vec![Block::Header(Box::new((
                2,
                Attr::default(),
                vec![str("h")],
            )))],
            "#figure([== h\n  ]",
        ),
        (vec![raw("#r\n#s")], "#figure([#r\n  #s]"),
        (vec![Block::Plain(vec![str("x")])], "#figure([x]"),
        (vec![Block::Para(vec![])], "#figure([\n\n  ]"),
        (
            vec![Block::Para(vec![]), para("x")],
            "#figure([\n\n  x\n\n  ]",
        ),
        (
            vec![Block::Para(vec![]), Block::Plain(vec![str("x")])],
            "#figure([\n\n  x]",
        ),
        (vec![para("x"), Block::Para(vec![])], "#figure([x\n\n  ]"),
    ];
    for (blocks, head) in cases {
        let expected = format!("{head}{tail}");
        assert_eq!(write_blocks(vec![figure(blocks)])?, expected);
    }
    Ok(())
}

#[test]
fn writer_closes_a_div_after_a_divider_quote_line_block_or_figure_like_pandoc() -> Result<()> {
    let para = |text: &str| Block::Para(vec![Inline::Str(text.into())]);
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let figure = Block::Figure(Box::new((
        Attr::new("g", vec![], vec![]),
        Caption::default(),
        vec![Block::Plain(vec![Inline::Str("x".into())])],
    )));
    let cases = [
        (
            vec![div(vec![Block::HorizontalRule]), para("z")],
            "#block[\n\n#divider()\n\n]\nz\n",
        ),
        (
            vec![div(vec![para("a"), Block::HorizontalRule]), para("z")],
            "#block[\na\n\n#divider()\n\n]\nz\n",
        ),
        (
            vec![div(vec![Block::BlockQuote(vec![para("q")])]), para("z")],
            "#block[\n#quote(block: true)[\nq\n]\n\n]\nz\n",
        ),
        (
            vec![
                div(vec![Block::LineBlock(vec![
                    vec![Inline::Str("l".into())],
                    vec![Inline::Str("m".into())],
                ])]),
                para("z"),
            ],
            "#block[\nl \\ m\n\n]\nz\n",
        ),
        (
            vec![div(vec![figure]), para("z")],
            "#block[\n#figure([x],\n  caption: [\n  ]\n)\n<g>\n\n]\nz\n",
        ),
        (
            vec![div(vec![para("a")]), para("z")],
            "#block[\na\n\n]\nz\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_blocks(blocks)?, expected);
    }
    Ok(())
}

#[test]
fn writer_closes_an_empty_quote_on_the_next_line_like_pandoc() -> Result<()> {
    let quote = Block::BlockQuote;
    let cases = [
        (vec![quote(vec![])], "#quote(block: true)[\n]\n"),
        (
            vec![quote(vec![Block::Para(vec![])])],
            "#quote(block: true)[\n]\n",
        ),
        (
            vec![quote(vec![quote(vec![])])],
            "#quote(block: true)[\n#quote(block: true)[\n]\n]\n",
        ),
        (
            vec![Block::BulletList(vec![vec![quote(vec![])]])],
            "- #quote(block: true)[\n  ]\n",
        ),
        (
            vec![quote(vec![Block::Para(vec![Inline::Str("q".into())])])],
            "#quote(block: true)[\nq\n]\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_blocks(blocks)?, expected);
    }
    Ok(())
}

fn write_blocks(blocks: Vec<Block>) -> Result<String> {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("typst");
    super::writer::write(&doc, &options, &mut Context::pure()).map_err(Into::into)
}

#[test]
fn writer_keeps_the_break_after_the_last_block_of_a_cell() -> Result<()> {
    let text = |text: &str| vec![Inline::Str(text.into())];
    let cases = [
        (vec![Block::Plain(text("x"))], "[x],"),
        (vec![Block::Para(text("y"))], "[y\n\n    ],"),
        (
            vec![
                Block::Plain(text("x")),
                Block::BulletList(vec![vec![Block::Plain(text("a"))]]),
            ],
            "[x\n    - a\n\n    ],",
        ),
        (
            vec![Block::Header(Box::new((2, Attr::default(), text("h"))))],
            "[== h\n    ],",
        ),
        (
            vec![Block::header(2, Attr::new("a", vec![], vec![]), text("h"))],
            "[== h\n    <a>],",
        ),
        (
            vec![Block::RawBlock(Box::new((
                Format("typst".into()),
                "#r".into(),
            )))],
            "[#r],",
        ),
    ];
    for (content, expected) in cases {
        let table = Table {
            col_specs: vec![ColSpec::default()],
            bodies: vec![TableBody {
                body: vec![Row {
                    cells: vec![Cell {
                        content,
                        ..Cell::default()
                    }],
                    ..Row::default()
                }],
                ..TableBody::default()
            }],
            ..Table::default()
        };
        let out = write_blocks(vec![Block::Table(Box::new(table))])?;
        assert!(
            out.contains(&format!("\n    {expected}\n")),
            "{expected:?} in {out:?}"
        );
    }
    Ok(())
}

fn write_equation(id: &str) -> Result<String> {
    write_blocks(vec![Block::Para(vec![Inline::Math(
        MathType::DisplayMath,
        format!("\\begin{{equation}}\n\\label{{{id}}} z = 4\n\\end{{equation}}").into(),
    )])])
}

#[test]
fn typst_smart_controls_repeated_dots_and_question_marks_after_dashes() -> Result<()> {
    let document = Pandoc {
        blocks: vec![Block::Para(vec![
            Inline::Str("-?".into()),
            Inline::Space,
            Inline::Str("....".into()),
            Inline::Space,
            Inline::Str("x..y?".into()),
            Inline::Space,
            Inline::Str(".txt".into()),
        ])],
        ..Pandoc::default()
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("typst");
    let output = super::writer::write(&document, &options, &mut Context::pure())?;
    assert_eq!(output.trim_end(), r"\-\? \.\.\.\. x.\.y? \.txt");
    options.extensions.disable(Extension::Smart);
    let output = super::writer::write(&document, &options, &mut Context::pure())?;
    assert_eq!(output.trim_end(), r"\-? \.... x..y? \.txt");
    Ok(())
}

#[test]
fn display_equation_writes_an_anchor() -> Result<()> {
    assert_eq!(write_equation("eq:sum")?, "$ z = 4 $<eq:sum>\n");
    Ok(())
}

#[test]
fn display_equation_writes_a_label_call_for_spaces() -> Result<()> {
    assert_eq!(
        write_equation("eq:two terms")?,
        "$ z = 4 $#label(\"eq:two terms\")\n"
    );
    Ok(())
}

#[test]
fn div_typst_label_replaces_the_identifier() -> Result<()> {
    let attr = Attr::new(
        "unused",
        vec![],
        vec![("typst-label".into(), "summary".into())],
    );
    let body = Block::Para(vec![Inline::Str("Summary".into())]);
    assert_eq!(
        write_blocks(vec![Block::div(attr, vec![body])])?,
        "#block[\nSummary\n\n] <summary>"
    );
    Ok(())
}

#[test]
fn writer_unwraps_a_div_that_starts_with_a_heading_like_pandoc() -> Result<()> {
    let text = |text: &str| vec![Inline::Str(text.into())];
    let h = |id: &str, level| Block::header(level, Attr::new(id, vec![], vec![]), text("h"));
    let div = |id: &str, blocks| Block::div(Attr::new(id, vec![], vec![]), blocks);
    let z = || Block::Para(text("z"));
    let cases = [
        (vec![div("", vec![h("", 2)]), z()], "== h\nz"),
        (vec![div("a", vec![h("", 2)]), z()], "== h\n<a>\nz"),
        (
            vec![div("a", vec![h("", 2), Block::Para(text("p"))]), z()],
            "== h\n<a>\np\n\nz",
        ),
        (
            vec![div("", vec![div("", vec![h("", 3)])]), z()],
            "#block[\n=== h\n]\nz",
        ),
        (
            vec![div("", vec![h("", 2), Block::Para(vec![])]), z()],
            "== h\n\nz",
        ),
        (
            vec![div("a", vec![h("b", 2)]), z()],
            "#block[\n== h\n<b>\n] <a>\nz",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_blocks(blocks)?.trim_end(), expected);
    }
    Ok(())
}

#[test]
fn heading_typst_label_replaces_the_identifier() -> Result<()> {
    let attr = Attr::new(
        "section",
        vec![],
        vec![("typst-label".into(), "details".into())],
    );
    let heading = Block::header(1, attr, vec![Inline::Str("Details".into())]);
    assert_eq!(write_blocks(vec![heading])?, "= Details\n<details>");
    Ok(())
}

#[test]
fn parentheses_are_escaped_at_an_adjacent_inline_boundary() -> Result<()> {
    let output = write_blocks(vec![Block::Para(vec![
        Inline::Emph(vec![Inline::Str("search".into())]),
        Inline::Str("(8)".into()),
        Inline::Space,
        Inline::Str("(plain)".into()),
    ])])?;
    assert_eq!(output, "#emph[search]\\(8) (plain)\n");
    Ok(())
}

#[test]
fn empty_bibliography_entry_has_one_blank_line() -> Result<()> {
    let entry = Block::div(
        Attr::new("ref-patent", vec!["csl-entry".into()], Vec::new()),
        vec![Block::Para(Vec::new())],
    );
    assert_eq!(write_blocks(vec![entry])?, "#block[\n\n] <ref-patent>");
    Ok(())
}

#[test]
fn period_is_escaped_at_the_start_of_a_text_run() -> Result<()> {
    let link = Inline::link(
        Attr::default(),
        vec![Inline::Str("Library".into())],
        Target::new("https://example.org", ""),
    );
    assert_eq!(
        write_blocks(vec![Block::Para(vec![link, Inline::Str(".Method".into())])])?,
        "#link(\"https://example.org\")[Library]\\.Method\n"
    );
    Ok(())
}

#[test]
fn punctuation_is_escaped_only_at_the_matching_positions() -> Result<()> {
    let output = write_blocks(vec![Block::Para(vec![
        Inline::Str("-?".into()),
        Inline::Space,
        Inline::Str("....".into()),
        Inline::Space,
        Inline::Str("x..y?".into()),
        Inline::Space,
        Inline::Str("x-y.".into()),
    ])])?;
    assert_eq!(output, "\\-\\? \\.\\.\\.\\. x.\\.y? x-y.\n");
    Ok(())
}

#[test]
fn fragment_link_decodes_a_label_before_rendering() -> Result<()> {
    let link = Inline::link(
        Attr::default(),
        vec![Inline::Str("Anchor".into())],
        Target::new("#a%20caf%C3%A9+%zz", ""),
    );
    assert_eq!(
        write_blocks(vec![Block::Para(vec![link, Inline::Str(".".into())])])?,
        "#link(label(\"a café+%zz\"))[Anchor].\n"
    );
    Ok(())
}

#[test]
fn table_figure_kind_applies_to_the_wrapper() -> Result<()> {
    let table = Table {
        attr: Attr::new(
            "",
            vec![],
            vec![
                ("typst:figure:kind".into(), "grid".into()),
                ("typst:figure:placement".into(), "top".into()),
                ("typst:fill".into(), "blue".into()),
            ],
        ),
        caption: Caption {
            short: None,
            long: vec![Block::Plain(vec![Inline::Str("Summary".into())])],
        },
        col_specs: vec![ColSpec::default()],
        ..Table::default()
    };
    let output = write_blocks(vec![Block::Table(Box::new(table))])?;
    assert!(output.contains("    fill: blue,"));
    assert!(output.contains("  , caption: [Summary]\n  , kind: grid\n"));
    assert!(!output.contains("figure:kind:"));
    assert!(!output.contains("placement:"));
    Ok(())
}

#[test]
fn image_paths_use_the_directory_of_each_source() -> Result<()> {
    let mut context = Context::new(Box::new(weavon_core::PureHost {
        files: [(
            "section/content.typ".into(),
            b"#image(\"inner.png\")".to_vec(),
        )]
        .into(),
        ..weavon_core::PureHost::default()
    }));
    let doc = read(
        "#include \"section/content.typ\"\n\n#image(\"outer.png\")",
        &options(),
        &mut context,
    )?;
    let mut paths = Vec::new();
    weavon_ast::walk::query_inlines(&doc, |inline| {
        if let Inline::Image(b) = inline {
            let (_, _, target) = &**b;
            paths.push(target.url.clone());
        }
    });
    assert_eq!(paths, ["section/inner.png", "outer.png"]);
    Ok(())
}

#[test]
fn rotate_wraps_figures_and_inline_content() -> Result<()> {
    let doc = read(
        "#rotate(-45deg, figure([Diagram], caption: [A caption.]))\n\n#rotate(1rad)[Text]",
        &options(),
        &mut Context::pure(),
    )?;
    assert!(
        matches!(doc.blocks.as_slice(), [Block::Div(b), Block::Para(inlines)]
        if b.0.has_class("rotate") && b.0.get("angle") == Some("-45.0")
            && matches!(b.1.as_slice(), [Block::Figure(f)] if !f.1.long.is_empty())
            && matches!(inlines.as_slice(), [Inline::Span(s)]
                if s.0.has_class("rotate") && s.0.get("angle") == Some("57.29577951308232")))
    );
    Ok(())
}

#[test]
fn rotate_without_a_body_keeps_an_empty_span() -> Result<()> {
    let doc = read(
        "#rotate(45deg)\n\n#rotate(angle: 45deg)\n\n#rotate(45deg, [])",
        &options(),
        &mut Context::pure(),
    )?;
    let attr = Attr::new(
        "",
        vec!["rotate".into()],
        vec![("angle".into(), "45.0".into())],
    );
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::span(attr, vec![])]); 3]
    );
    Ok(())
}

#[test]
fn emphasis_trims_the_trailing_line_break_from_expanded_content() -> Result<()> {
    let doc = read(
        "#let part = [\n  two words\n]\n*#part*\n\n#emph(part)",
        &options(),
        &mut Context::pure(),
    )?;
    let text = vec![
        Inline::SoftBreak,
        Inline::Str("two".into()),
        Inline::Space,
        Inline::Str("words".into()),
    ];
    assert_eq!(
        doc.blocks,
        vec![
            Block::Para(vec![Inline::Strong(text.clone())]),
            Block::Para(vec![Inline::Emph(text)])
        ]
    );
    let doc = read(
        "#emph[left #block[middle] right ]",
        &options(),
        &mut Context::pure(),
    )?;
    assert!(matches!(doc.blocks.first(), Some(Block::Para(inlines))
        if matches!(inlines.as_slice(), [Inline::Emph(text)]
            if matches!(text.as_slice(), [Inline::Str(left), Inline::Space] if left == "left"))));
    Ok(())
}

#[test]
fn standalone_typst_template_with_figure_where_reads_cleanly() -> Result<()> {
    let mut context = Context::pure();
    let mut writer_options = WriterOptions::default();
    writer_options.extensions = default_extensions("typst");
    writer_options.template =
        weavon_core::compile_default_template("typst", context.limits.max_nesting_depth)?;
    let source_doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![
            Block::header(
                1,
                Attr::new("intro", vec![], vec![]),
                vec![Inline::Str("Intro".into())],
            ),
            Block::Para(vec![
                Inline::Str("Hello".into()),
                Inline::Space,
                Inline::link(
                    Attr::default(),
                    vec![Inline::Str("world".into())],
                    Target::new("https://example.com", ""),
                ),
                Inline::Str(".".into()),
            ]),
        ],
    };
    let rendered = super::writer::write(&source_doc, &writer_options, &mut context)?;
    assert!(rendered.contains("#show figure.where("));
    let roundtrip = read(&rendered, &options(), &mut Context::pure())?;
    assert!(
        matches!(roundtrip.blocks.as_slice(), [Block::Header(h), Block::Para(_)] if h.0 == 1),
        "unexpected roundtrip blocks: {:?}",
        roundtrip.blocks
    );
    Ok(())
}

#[test]
fn show_figure_where_does_not_rewrite_prose_word_figure() -> Result<()> {
    let source = concat!(
        "#show figure.where(kind: image): [REPLACED]\n",
        "#show \"Typst\": [*Typst*]\n\n",
        "See the figure in Typst prose.\n",
    );
    let doc = read(source, &options(), &mut Context::pure())?;
    let text = weavon_core::shared::stringify_blocks(&doc.blocks);
    assert!(
        text.contains("See the figure in Typst prose."),
        "prose word `figure` was corrupted: {doc:?}"
    );
    assert!(!text.contains("REPLACED"), "{doc:?}");
    let [Block::Para(inlines)] = doc.blocks.as_slice() else {
        panic!("expected paragraph, got {:?}", doc.blocks);
    };
    assert!(
        inlines
            .iter()
            .any(|i| matches!(i, Inline::Strong(s) if weavon_core::shared::stringify(s).as_str() == "Typst")),
        "text show rule should still apply: {inlines:?}"
    );
    Ok(())
}

#[test]
fn link_to_non_ascii_label_preserves_fragment_target() -> Result<()> {
    for (label_id, display) in [
        ("한국어-제목", "section"),
        ("中文标题", "章节"),
        ("日本語の見出し", "節"),
        ("العربية-عنوان", "قسم"),
    ] {
        let source = format!("#link(label(\"{label_id}\"))[{display}]");
        let doc = read(&source, &options(), &mut Context::pure())?;
        let expected_url = format!("#{label_id}");
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![Inline::link(
                Attr::default(),
                vec![Inline::Str(display.into())],
                Target::new(expected_url.clone(), ""),
            )])],
            "failed for label {label_id}"
        );

        let bare_source = format!("#link(label(\"{label_id}\"))");
        let bare_doc = read(&bare_source, &options(), &mut Context::pure())?;
        assert_eq!(
            bare_doc.blocks,
            vec![Block::Para(vec![Inline::link(
                Attr::default(),
                vec![Inline::Str(expected_url.clone().into())],
                Target::new(expected_url, ""),
            )])],
            "failed for bare link label {label_id}"
        );
    }
    Ok(())
}

#[test]
fn writer_propagates_dir_rtl_in_native_mode_and_preserves_compat_mode() -> Result<()> {
    let mut meta = Meta::default();
    meta.0
        .insert("title".into(), MetaValue::MetaString("العربية".into()));
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ar".into()));
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![
            Block::div(
                Attr::new(
                    "",
                    vec![],
                    vec![("dir".into(), "rtl".into()), ("lang".into(), "ar".into())],
                ),
                vec![Block::Para(vec![Inline::Str("فقرة عربية.".into())])],
            ),
            Block::Para(vec![Inline::span(
                Attr::new(
                    "",
                    vec![],
                    vec![("dir".into(), "rtl".into()), ("lang".into(), "ar".into())],
                ),
                vec![Inline::Str("نص".into())],
            )]),
        ],
    };

    let mut native_ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
    let mut native_opts = WriterOptions::default();
    native_opts.extensions = default_extensions("typst");
    native_opts.native_features = true;
    native_opts.template =
        weavon_core::compile_default_template("typst", native_ctx.limits.max_nesting_depth)?;
    let native_out = super::writer::write(&doc, &native_opts, &mut native_ctx)?;
    assert!(native_out.contains("#set text(dir: rtl)"), "{native_out}");
    assert!(
        native_out.contains("#set text(lang: \"ar\", dir: rtl);"),
        "{native_out}"
    );
    assert!(
        native_out.contains("#text(lang: \"ar\", dir: rtl)[نص]"),
        "{native_out}"
    );

    let mut compat_ctx = Context::pure().with_compat(weavon_core::CompatMode::Pandoc3_14);
    let mut compat_opts = WriterOptions::default();
    compat_opts.extensions = default_extensions("typst");
    compat_opts.template =
        weavon_core::compile_default_template("typst", compat_ctx.limits.max_nesting_depth)?;
    let compat_out = super::writer::write(&doc, &compat_opts, &mut compat_ctx)?;
    assert!(!compat_out.contains("dir: rtl"), "{compat_out}");

    // Native fragment mode (no template) also emits document-level dir at top.
    let mut frag_opts = WriterOptions::default();
    frag_opts.extensions = default_extensions("typst");
    frag_opts.native_features = true;
    let frag_doc = Pandoc {
        meta: doc.meta.clone(),
        blocks: vec![Block::Para(vec![Inline::Str("مرحبا".into())])],
    };
    let frag_out = super::writer::write(
        &frag_doc,
        &frag_opts,
        &mut Context::pure().with_compat(weavon_core::CompatMode::Native),
    )?;
    assert!(
        frag_out.starts_with("#set text(dir: rtl)\n"),
        "native fragment must emit top-level dir rule: {frag_out}"
    );
    assert!(frag_out.contains("مرحبا"), "{frag_out}");

    // Compat fragment mode does not emit #set text(dir: ...).
    let mut compat_frag_opts = WriterOptions::default();
    compat_frag_opts.extensions = default_extensions("typst");
    let compat_frag = super::writer::write(
        &frag_doc,
        &compat_frag_opts,
        &mut Context::pure().with_compat(weavon_core::CompatMode::Pandoc3_14),
    )?;
    assert!(!compat_frag.contains("dir: rtl"), "{compat_frag}");
    Ok(())
}

#[test]
fn typst_symbol_default_direction_modifiers() -> Result<()> {
    for (input, expected) in [
        ("#sym.arrow.long", "⟶"),
        ("#sym.arrow.double.long", "⟹"),
        ("#sym.arrow.bar", "↦"),
        ("#sym.arrow.hook", "↪"),
        ("#sym.triangle.filled", "▲"),
    ] {
        let doc = read(input, &options(), &mut Context::pure())?;
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![Inline::Str(expected.into())])],
            "{input}"
        );
    }
    Ok(())
}

#[test]
fn typst_merges_adjacent_inline_wrappers() -> Result<()> {
    let parse = |input: &str| read(input, &options(), &mut Context::pure()).map(|doc| doc.blocks);

    assert_eq!(
        parse("#strong[a]#strong[b]")?,
        vec![Block::Para(vec![Inline::Strong(vec![
            Inline::Str("a".into()),
            Inline::Str("b".into()),
        ])])]
    );
    assert_eq!(
        parse("#emph[a]#emph[b]")?,
        vec![Block::Para(vec![Inline::Emph(vec![
            Inline::Str("a".into()),
            Inline::Str("b".into()),
        ])])]
    );
    assert_eq!(
        parse("#underline[a]#underline[b]")?,
        vec![Block::Para(vec![Inline::Underline(vec![
            Inline::Str("a".into()),
            Inline::Str("b".into()),
        ])])]
    );
    assert_eq!(
        parse("#strike[a]#strike[b]")?,
        vec![Block::Para(vec![Inline::Strikeout(vec![
            Inline::Str("a".into()),
            Inline::Str("b".into()),
        ])])]
    );
    assert_eq!(
        parse("#sub[a]#sub[b]")?,
        vec![Block::Para(vec![Inline::Subscript(vec![
            Inline::Str("a".into()),
            Inline::Str("b".into()),
        ])])]
    );
    assert_eq!(
        parse("#super[a]#super[b]")?,
        vec![Block::Para(vec![Inline::Superscript(vec![
            Inline::Str("a".into()),
            Inline::Str("b".into()),
        ])])]
    );
    assert_eq!(
        parse("#smallcaps[a]#smallcaps[b]")?,
        vec![Block::Para(vec![
            Inline::SmallCaps(vec![Inline::Str("a".into())]),
            Inline::SmallCaps(vec![Inline::Str("b".into())]),
        ])]
    );
    assert_eq!(
        parse("#strong[a ]#strong[b]")?,
        vec![Block::Para(vec![Inline::Strong(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("b".into()),
        ])])]
    );
    Ok(())
}

#[test]
fn typst_content_blocks_preserve_leading_and_trailing_spaces() -> Result<()> {
    let parse = |input: &str| read(input, &options(), &mut Context::pure()).map(|doc| doc.blocks);

    assert_eq!(
        parse("#let a = [foo ]\n#let b = [ bar]\n#(a + b)\n\n#for i in range(3) { [#i ] }\n")?,
        vec![
            Block::Para(vec![
                Inline::Str("foo".into()),
                Inline::Space,
                Inline::Str("bar".into()),
            ]),
            Block::Para(vec![
                Inline::Str("0".into()),
                Inline::Space,
                Inline::Str("1".into()),
                Inline::Space,
                Inline::Str("2".into()),
            ]),
        ]
    );
    assert_eq!(
        parse("a#[ ]b")?,
        vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("b".into()),
        ])]
    );
    assert_eq!(
        parse("a#[ x ]b")?,
        vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("x".into()),
            Inline::Space,
            Inline::Str("b".into()),
        ])]
    );
    assert_eq!(
        parse("#emph[ foo ]")?,
        vec![Block::Para(vec![Inline::Emph(vec![
            Inline::Space,
            Inline::Str("foo".into()),
            Inline::Space,
        ])])]
    );
    assert_eq!(
        parse("#[\n  foo\n]")?,
        vec![Block::Para(vec![Inline::Str("foo".into())])]
    );
    assert_eq!(
        parse("#[ \n  foo\n]")?,
        vec![Block::Para(vec![Inline::Str("foo".into())])]
    );
    assert_eq!(
        parse("#[ = Heading]")?,
        vec![Block::header(
            1,
            Attr::default(),
            vec![Inline::Str("Heading".into())],
        )]
    );
    assert_eq!(
        parse("#[  - item\n  - item2\n]")?,
        vec![Block::BulletList(vec![
            vec![Block::Para(vec![Inline::Str("item".into())])],
            vec![Block::Para(vec![Inline::Str("item2".into())])],
        ])]
    );
    assert_eq!(
        parse("#quote[ foo ]")?,
        vec![Block::Para(vec![Inline::Quoted(
            weavon_ast::QuoteType::DoubleQuote,
            vec![Inline::Str("foo".into())],
        )])]
    );
    assert_eq!(
        parse("a#emph[ ]b")?,
        vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Emph(vec![Inline::Space]),
            Inline::Str("b".into()),
        ])]
    );
    assert_eq!(
        parse("#emph[ ]")?,
        vec![Block::Para(vec![Inline::Emph(vec![Inline::Space])])]
    );
    assert_eq!(parse("#emph[\n]")?, Vec::<Block>::new());
    assert_eq!(parse("#emph[\n ]")?, Vec::<Block>::new());
    assert_eq!(
        parse("#emph[ \n ]")?,
        vec![Block::Para(vec![Inline::Emph(vec![Inline::Space])])]
    );
    assert_eq!(
        parse("#emph[ \n]")?,
        vec![Block::Para(vec![Inline::Emph(vec![Inline::Space])])]
    );
    assert_eq!(
        parse("a#strong[ ]b")?,
        vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Strong(vec![Inline::Space]),
            Inline::Str("b".into()),
        ])]
    );
    assert_eq!(
        parse("#quote[ ]")?,
        vec![Block::Para(vec![Inline::Quoted(
            weavon_ast::QuoteType::DoubleQuote,
            vec![],
        )])]
    );
    assert_eq!(
        parse("#emph[a\n\n ]")?,
        vec![Block::Para(vec![Inline::Emph(vec![Inline::Str(
            "a".into()
        )])])]
    );
    Ok(())
}

#[test]
fn typst_math_hash_sym_resolves_symbols() -> Result<()> {
    let parse = |input: &str| read(input, &options(), &mut Context::pure()).map(|doc| doc.blocks);
    assert_eq!(
        parse("$#sym.alpha$")?,
        vec![Block::Para(vec![Inline::Math(
            weavon_ast::MathType::InlineMath,
            "\\alpha".into(),
        )])]
    );
    assert_eq!(
        parse("$#sym.pi$")?,
        vec![Block::Para(vec![Inline::Math(
            weavon_ast::MathType::InlineMath,
            "\\pi".into(),
        )])]
    );
    Ok(())
}

#[test]
fn typst_writer_matches_pandoc_on_block_edge_spaces_and_breaks() -> Result<()> {
    let render = |blocks: Vec<Block>| -> Result<String> {
        let doc = Pandoc {
            meta: weavon_ast::Meta::default(),
            blocks,
        };
        Ok(super::writer::write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure(),
        )?)
    };
    assert_eq!(
        render(vec![Block::Para(vec![
            Inline::LineBreak,
            Inline::Str("x".into()),
        ])])?,
        "\\ x\n"
    );
    assert_eq!(
        render(vec![Block::Para(vec![
            Inline::Str("x".into()),
            Inline::LineBreak,
        ])])?,
        "x \\\n"
    );
    assert_eq!(
        render(vec![Block::header(
            1,
            Attr::new("h", vec![], vec![]),
            vec![Inline::Space, Inline::Str("x".into()), Inline::Space],
        )])?,
        "=  x \n<h>"
    );
    assert_eq!(
        render(vec![Block::LineBlock(vec![
            vec![Inline::Space, Inline::Str("x".into())],
            vec![Inline::Str("b".into())],
        ])])?,
        "x \\ b\n"
    );
    assert_eq!(
        render(vec![Block::Table(Box::new(weavon_ast::Table {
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
                        content: vec![Block::Para(vec![Inline::Str("x".into()), Inline::Space])],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }))])?,
        concat!(
            "#figure(\n",
            "  align(center)[#table(\n",
            "    columns: 1,\n",
            "    align: (auto,),\n",
            "    table.header([h],),\n",
            "    table.hline(),\n",
            "    [x\n\n",
            "    ],\n",
            "  )]\n",
            "  , kind: table\n",
            "  )\n"
        )
    );
    Ok(())
}

#[test]
fn typst_writer_reports_dropped_citation_prefix_for_normal_valid_labels() -> Result<()> {
    let run = |citations: Vec<Citation>| -> Result<(String, Vec<String>)> {
        let doc = Pandoc {
            meta: weavon_ast::Meta::default(),
            blocks: vec![Block::Para(vec![Inline::cite(citations, Vec::new())])],
        };
        let mut options = WriterOptions::default();
        options.extensions = default_extensions("typst");
        let mut context = Context::pure();
        context.state.verbosity = weavon_core::Verbosity::Info;
        let out = super::writer::write(&doc, &options, &mut context)?;
        let logs = context
            .log()
            .iter()
            .map(|msg| msg.render().into_string())
            .collect();
        Ok((out, logs))
    };

    let (out, logs) = run(vec![
        Citation {
            id: "a".into(),
            prefix: vec![Inline::Str("see".into())],
            suffix: vec![
                Inline::Str(",".into()),
                Inline::Space,
                Inline::Str("p.".into()),
                Inline::Space,
                Inline::Str("3".into()),
            ],
            mode: CitationMode::NormalCitation,
            note_num: 1,
            hash: 0,
        },
        Citation {
            id: "b".into(),
            prefix: vec![],
            suffix: vec![],
            mode: CitationMode::NormalCitation,
            note_num: 2,
            hash: 0,
        },
    ])?;
    assert_eq!(out, "@a[p. 3]@b\n");
    assert_eq!(logs, vec!["[INFO] Not rendering citation prefix: see\n"]);

    for (id, mode) in [
        ("a", CitationMode::AuthorInText),
        ("a", CitationMode::SuppressAuthor),
        ("a/b", CitationMode::NormalCitation),
    ] {
        let (_, logs) = run(vec![Citation {
            id: id.into(),
            prefix: vec![Inline::Str("see".into())],
            suffix: vec![],
            mode,
            note_num: 1,
            hash: 0,
        }])?;
        assert!(logs.is_empty(), "{id:?} {mode:?}: {logs:?}");
    }
    Ok(())
}
