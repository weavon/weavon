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
        ],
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
    assert!(matches!(result, Err(Error::App(text)) if text.contains("output limit")));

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
