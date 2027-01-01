use weavon_ast::{ColSpec, Row, Table, TableBody};
use weavon_core::CancelToken;

use super::*;

type Wrap = fn(Inline) -> Inline;

fn string(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Meta::default(),
        blocks,
    }
}

fn render(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<Text> {
    crate::writer::write(doc, options, context).map_err(Into::into)
}

fn body_template() -> WriterOptions {
    let mut options = WriterOptions::default();
    options.template =
        Some(
            weavon_templates::Template::compile("body.rst", "$body$", 8, &mut |_| {
                Err::<String, ()>(())
            })
            .expect("template"),
        );
    options
}

fn table(columns: usize, width: ColWidth, rows: Vec<Row>) -> Block {
    Block::Table(Box::new(Table {
        col_specs: vec![
            ColSpec {
                width,
                ..ColSpec::default()
            };
            columns
        ]
        .into(),
        bodies: vec![TableBody {
            body: rows,
            ..TableBody::default()
        }],
        ..Table::default()
    }))
}

fn row(cells: Vec<Block>) -> Row {
    let cells = cells.into_iter().map(|block| weavon_ast::Cell {
        content: vec![block],
        ..weavon_ast::Cell::default()
    });
    Row {
        cells: cells.collect(),
        ..Row::default()
    }
}

fn attribute(value: &str) -> Attr {
    let mut attr = Attr::default();
    attr.attributes.push(("k".into(), value.into()));
    attr
}

fn fails_at_output_limit(result: weavon_core::Result<Text>) -> bool {
    matches!(result, Err(Error::App(text)) if text.contains("output limit"))
}

fn on_small_stack(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(2 << 20);
    let thread = thread.spawn(test).expect("test thread");
    thread.join().expect("bounded writer stack");
}

fn links_with_text_between(count: usize) -> Vec<Inline> {
    let link = || Inline::link(Attr::default(), vec![string("x")], Target::new("u", ""));
    (0..count).flat_map(|_| [link(), string("a")]).collect()
}

#[test]
fn nested_markup_applies_the_depth_limit_on_a_small_stack() {
    let cases: [(&str, Wrap); 6] = [
        ("emphasis", |inline| Inline::Emph(vec![inline])),
        ("span", |inline| Inline::span(Attr::default(), vec![inline])),
        ("span with an attribute", |inline| {
            Inline::span(attribute("v"), vec![inline])
        }),
        ("quote", |inline| {
            Inline::Quoted(weavon_ast::QuoteType::DoubleQuote, vec![inline])
        }),
        ("link", |inline| {
            Inline::link(Attr::default(), vec![inline], Target::new("u", ""))
        }),
        ("note", |inline| {
            Inline::Note(vec![Block::Para(vec![inline])])
        }),
    ];
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            for (name, wrap) in cases {
                let inline = (0..8_000).fold(string("a"), |inline, _| wrap(inline));
                let doc = doc(vec![Block::Para(vec![inline])]);
                for options in [WriterOptions::default(), body_template()] {
                    let result = render(&doc, &options, &mut Context::pure());
                    assert!(
                        matches!(&result, Err(Error::Parse(text)) if text.contains("too deeply")),
                        "{name}"
                    );
                }
                weavon_ast::drop_deep(doc);
            }
        })
        .expect("test thread")
        .join()
        .expect("bounded writer stack");
}

#[test]
fn a_divided_link_repeats_its_address_up_to_a_limit() {
    let link = |url: &str, count| {
        let link = Inline::link(
            Attr::default(),
            links_with_text_between(count),
            Target::new(url, ""),
        );
        doc(vec![Block::Para(vec![link])])
    };
    let options = WriterOptions::default();
    assert_eq!(
        render(&link("long", 2), &options, &mut Context::pure()).expect("RST output"),
        "`x <u>`__\\ `\\ a\\  <long>`__\\ `x <u>`__\\ `\\ a <long>`__\n"
    );
    let result = render(
        &link(&"v".repeat(100_000), 4_000),
        &options,
        &mut Context::pure(),
    );
    assert!(matches!(result, Err(Error::App(text)) if text.contains("too much markup")));

    let url = "v".repeat(17 << 20);
    let image = Inline::image(
        Attr::default(),
        links_with_text_between(1),
        Target::new(&*url, ""),
    );
    let text = write(vec![Block::Para(vec![image])], &options);
    assert_eq!(text.matches(&url).count(), 1);
}

#[test]
fn the_writer_stops_at_the_deadline_the_cancel_and_the_output_limit() {
    let doc = doc(vec![para("a"); 600]);
    for options in [WriterOptions::default(), body_template()] {
        let mut context = Context::pure();
        context.set_deadline(Some(std::time::Instant::now()));
        assert!(matches!(
            render(&doc, &options, &mut context),
            Err(Error::Timeout)
        ));

        let mut context = Context::pure();
        let token = CancelToken::default();
        token.cancel();
        context.set_cancel_token(Some(token));
        assert!(matches!(
            render(&doc, &options, &mut context),
            Err(Error::Cancelled)
        ));

        let mut context = Context::pure();
        let length = render(&doc, &options, &mut context)
            .expect("RST output")
            .len();
        context.limits.max_output_size = length as u64;
        assert!(render(&doc, &options, &mut context).is_ok());
        context.limits.max_output_size = 1_024;
        assert!(matches!(
            render(&doc, &options, &mut context),
            Err(Error::App(text)) if text.contains("output limit")
        ));
    }
}

#[test]
fn a_grid_table_stops_at_the_output_limit() {
    let words = row(vec![para(&"w".repeat(2_000)); 50]);
    let mut rows = vec![Row::default(); 200];
    rows[0] = words;
    let doc = doc(vec![table(50, ColWidth::ColWidthDefault, rows)]);
    let mut context = Context::pure();
    context.limits.max_output_size = 1_024;
    assert!(matches!(
        render(&doc, &WriterOptions::default(), &mut context),
        Err(Error::App(text)) if text.contains("output limit")
    ));

    let wide = table(20_000, ColWidth::ColWidth(1e6), vec![Row::default()]);
    assert!(matches!(
        render(&self::doc(vec![wide]), &WriterOptions::default(), &mut Context::pure()),
        Err(Error::App(text)) if text.contains("output limit")
    ));
}

#[test]
fn list_table_widths_are_finite_numbers() {
    let mut options = WriterOptions::default();
    options.list_tables = true;
    for width in [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::MAX,
        1e9,
        -5.0,
    ] {
        let mut block = table(2, ColWidth::ColWidth(width), vec![Row::default()]);
        if let Block::Table(table) = &mut block {
            table.col_specs[1].width = ColWidth::ColWidth(0.5);
        }
        let text = write(vec![block], &options);
        let widths = text
            .lines()
            .find_map(|line| line.trim().strip_prefix(":widths: "));
        let (first, last) = widths
            .and_then(|line| line.split_once(' '))
            .expect("widths");
        assert!(first.parse::<u32>().is_ok(), "{width}: {first}");
        assert_eq!(last, "36");
    }
}

#[test]
fn many_labels_keep_their_first_definition() {
    const LABELS: usize = 5_000;
    let mut options = WriterOptions::default();
    options.reference_links = true;
    let mut inlines = Vec::new();
    for url in ["one", "two"] {
        for index in 0..LABELS {
            let label = vec![string(&format!("l{index}"))];
            let target = Target::new(url, "");
            inlines.push(Inline::link(Attr::default(), label.clone(), target.clone()));
            inlines.push(Inline::Space);
            inlines.push(Inline::image(Attr::default(), label, target));
            inlines.push(Inline::Space);
        }
    }
    let text = write(vec![Block::Para(inlines)], &options);
    let count = |start: &str, end: &str| {
        let lines = text.lines();
        let lines = lines.filter(|line| line.starts_with(start) && line.ends_with(end));
        lines.count()
    };
    assert_eq!(count(".. _l", ": one"), LABELS);
    assert_eq!(count(".. _", ": two"), 0);
    assert_eq!(count(".. |l", "| image:: one"), LABELS);
    assert_eq!(count(".. |image", "| image:: two"), LABELS);
    assert_eq!(text.matches(" <two>`__").count(), LABELS);
}

#[test]
fn divided_markup_has_a_limit_on_its_copies() {
    let link = |inner, url: &str| Inline::link(Attr::default(), inner, Target::new(url, ""));
    let in_markup = |inlines: Vec<Inline>, layers| {
        let inlines = (0..layers).fold(inlines, |inner, _| {
            vec![Inline::Emph(vec![Inline::Strong(inner)])]
        });
        doc(vec![Block::Para(inlines)])
    };
    let options = WriterOptions::default();
    for (links, layers) in [(17, 10), (15, 20)] {
        let inner = vec![link(vec![string("x")], "a"), link(vec![string("y")], "b")];
        let inlines = (0..links).fold(inner, |inner, index| {
            vec![link(inner, &format!("u{index}"))]
        });
        let doc = in_markup(inlines, layers);
        let result = render(&doc, &options, &mut Context::pure());
        assert!(
            matches!(result, Err(Error::App(text)) if text.contains("too much markup")),
            "{links} {layers}"
        );
    }

    let links = vec![link(vec![string("x")], "u"); 4_000];
    let mut context = Context::pure();
    context.limits.max_output_size = 1_024;
    let result = render(&in_markup(links, 30), &options, &mut context);
    assert!(matches!(result, Err(Error::App(text)) if text.contains("too much markup")));

    let links = vec![link(vec![string("x")], "u"); 50_000];
    let text = render(&in_markup(links, 1), &options, &mut Context::pure()).expect("RST output");
    assert_eq!(text.matches("`x <u>`__").count(), 50_000);

    let pair = || [Inline::Strong(vec![string("a")]), string("b")];
    let text = (0..300_000).flat_map(|_| pair()).collect();
    let text = render(&in_markup(text, 0), &options, &mut Context::pure()).expect("RST output");
    assert_eq!(text.matches("**a**\\ b").count(), 300_000);
}

#[test]
fn nested_tables_apply_the_depth_limit_on_a_small_stack() {
    fn tables(depth: usize) -> Block {
        (0..depth).fold(para("a"), |block, _| {
            table(1, ColWidth::ColWidthDefault, vec![row(vec![block])])
        })
    }
    fn in_metadata(lists: usize, block: Block) -> Pandoc {
        let mut doc = doc(Vec::new());
        let value = (0..lists).fold(MetaValue::MetaBlocks(vec![block]), |value, _| {
            MetaValue::MetaList(vec![value])
        });
        doc.meta.insert("m", value);
        doc
    }
    on_small_stack(|| {
        let mut list_tables = WriterOptions::default();
        list_tables.list_tables = true;
        let too_deep = |doc: Pandoc, options: &WriterOptions, case: &str| {
            let result = render(&doc, options, &mut Context::pure());
            assert!(
                matches!(&result, Err(Error::Parse(text)) if text.contains("too deeply")),
                "{case}"
            );
            weavon_ast::drop_deep(doc);
        };
        for options in [WriterOptions::default(), body_template(), list_tables] {
            for depth in [126, 200, 5_000] {
                too_deep(doc(vec![tables(depth)]), &options, "table");
            }
            let deep = doc(vec![tables(60)]);
            assert!(render(&deep, &options, &mut Context::pure()).is_ok());
        }
        too_deep(in_metadata(120, tables(120)), &body_template(), "metadata");
        too_deep(in_metadata(120, tables(8)), &body_template(), "metadata");
        let deep = in_metadata(60, tables(30));
        assert!(render(&deep, &body_template(), &mut Context::pure()).is_ok());
    });
}

#[test]
fn a_table_without_columns_applies_the_cell_and_output_limits() {
    let rows = |count| {
        let rows = vec![Row::default(); count];
        doc(vec![table(0, ColWidth::ColWidthDefault, rows)])
    };
    let options = WriterOptions::default();
    let result = render(&rows(1_000_000), &options, &mut Context::pure());
    assert!(matches!(result, Err(Error::Parse(text)) if text.contains("cell limit")));

    let mut context = Context::pure();
    context.limits.max_output_size = 500;
    let text = render(&rows(100), &options, &mut context).expect("RST output");
    assert_eq!(text, "|  |\n".repeat(100));
    assert!(fails_at_output_limit(render(
        &rows(101),
        &options,
        &mut context
    )));
}

#[test]
fn a_table_can_use_the_whole_output_limit() {
    let lines = Block::LineBlock(vec![vec![string("é")]; 3]);
    let rows = vec![
        row(vec![lines, para("b")]),
        row(vec![para("漢字"), para("d")]),
    ];
    for width in [0.5, 0.0] {
        let doc = doc(vec![table(2, ColWidth::ColWidth(width), rows.clone())]);
        let options = WriterOptions::default();
        let mut context = Context::pure();
        let text = render(&doc, &options, &mut context).expect("RST output");
        context.limits.max_output_size = text.len() as u64;
        assert_eq!(
            render(&doc, &options, &mut context).expect("RST output"),
            text
        );
        context.limits.max_output_size -= 1;
        assert!(fails_at_output_limit(render(&doc, &options, &mut context)));
    }
}

#[test]
fn a_tall_cell_stops_at_a_cancel() {
    struct CancelOnRaw(CancelToken);
    impl weavon_core::Host for CancelOnRaw {
        fn show_log_message(&mut self, message: &weavon_core::LogMessage) {
            if matches!(message, weavon_core::LogMessage::InlineNotRendered(_)) {
                self.0.cancel();
            }
        }
    }

    let mut lines = vec![vec![string("a")]; 40_000];
    lines[1].push(Inline::raw_inline(
        weavon_ast::Format::new("html"),
        "<br>".into(),
    ));
    let mut cells = vec![para("b"); 100];
    cells.push(Block::LineBlock(lines));
    let doc = doc(vec![table(
        101,
        ColWidth::ColWidthDefault,
        vec![row(cells)],
    )]);
    let options = WriterOptions::default();
    let start = std::time::Instant::now();
    render(&doc, &options, &mut Context::pure()).expect("RST output");
    let whole = start.elapsed();

    let token = CancelToken::default();
    let mut context = Context::new(Box::new(CancelOnRaw(token.clone())));
    context.state.verbosity = weavon_core::Verbosity::Info;
    context.set_cancel_token(Some(token));
    let start = std::time::Instant::now();
    assert!(matches!(
        render(&doc, &options, &mut context),
        Err(Error::Cancelled)
    ));
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < whole * 3 / 4);
    }
}

#[test]
fn a_body_for_a_template_stops_at_the_output_limit() {
    let doc = doc(vec![para(&"w".repeat(2_000))]);
    let mut context = Context::pure();
    context.limits.max_output_size = 3_000;
    assert!(render(&doc, &body_template(), &mut context).is_ok());
    context.limits.max_output_size = 1_024;
    assert!(matches!(
        render(&doc, &body_template(), &mut context),
        Err(Error::App(text)) if text.contains("document exceeds the output limit")
    ));
}
