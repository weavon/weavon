//! Depth and time limits of the writer.
#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::time::{Duration, Instant};

use weavon_ast::{
    Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, Inline, ListAttributes, Pandoc,
    QuoteType, Row, Table, TableBody, Target,
};
use weavon_core::{CancelToken, Context, Error, FormatSpec, WriterOptions};

const FORMATS: &[&str] = &[
    "markdown",
    "gfm",
    "commonmark",
    "plain",
    "markdown_strict",
    "markua",
];

fn write(doc: &Pandoc, format: &str, context: &mut Context) -> weavon_core::Result<()> {
    let spec = FormatSpec::parse(format);
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions().unwrap();
    options.reference_links = true;
    let writer = weavon_markdown_writer::writer(&spec.name).unwrap();
    writer.write(doc, &options, context).map(|_| ())
}

fn cell(blocks: Vec<Block>) -> Cell {
    Cell {
        attr: Attr::default(),
        align: weavon_ast::Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: blocks,
    }
}

fn table(blocks: Vec<Block>) -> Block {
    Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default()],
        head: Default::default(),
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![cell(blocks)],
            }],
        }],
        foot: Default::default(),
    }))
}

/// Each kind of inline container, as a function that wraps its content.
type InlineKind = (&'static str, fn(Vec<Inline>) -> Inline);
type BlockKind = (&'static str, fn(Vec<Block>) -> Block);

fn inline_kinds() -> Vec<InlineKind> {
    vec![
        ("emph", Inline::Emph),
        ("strong", Inline::Strong),
        ("strikeout", Inline::Strikeout),
        ("superscript", Inline::Superscript),
        ("subscript", Inline::Subscript),
        ("smallcaps", Inline::SmallCaps),
        ("underline", Inline::Underline),
        ("quoted", |c| Inline::Quoted(QuoteType::DoubleQuote, c)),
        ("span", |c| Inline::span(Attr::new("i", vec![], vec![]), c)),
        ("link", |c| {
            Inline::link(Attr::default(), c, Target::new("u", ""))
        }),
        ("image", |c| {
            Inline::image(Attr::default(), c, Target::new("u", ""))
        }),
        ("note", |c| Inline::Note(vec![Block::Para(c)])),
        ("cite", |c| {
            Inline::cite(
                vec![Citation {
                    id: "k".into(),
                    prefix: Vec::new(),
                    suffix: Vec::new(),
                    mode: CitationMode::NormalCitation,
                    note_num: 0,
                    hash: 0,
                }],
                c,
            )
        }),
    ]
}

/// Each kind of block container, as a function that wraps its content.
fn block_kinds() -> Vec<BlockKind> {
    vec![
        ("blockquote", Block::BlockQuote),
        ("div", |c| Block::div(Attr::new("d", vec![], vec![]), c)),
        ("bullet", |c| Block::BulletList(vec![c])),
        ("ordered", |c| {
            Block::ordered_list(ListAttributes::default(), vec![c])
        }),
        ("definition", |c| {
            Block::DefinitionList(vec![(vec![Inline::Str("t".into())], vec![c])])
        }),
        ("figure", |c| {
            Block::figure(Attr::default(), Caption::default(), c)
        }),
        ("table", table),
        ("note", |c| Block::Para(vec![Inline::Note(c)])),
    ]
}

fn nested_inlines(wrap: fn(Vec<Inline>) -> Inline, depth: usize) -> Pandoc {
    let mut inner = vec![Inline::Str("x".into())];
    for _ in 0..depth {
        inner = vec![wrap(inner)];
    }
    Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(inner)],
    }
}

fn nested_blocks(wrap: fn(Vec<Block>) -> Block, depth: usize) -> Pandoc {
    let mut inner = vec![Block::Para(vec![Inline::Str("x".into())])];
    for _ in 0..depth {
        inner = vec![wrap(inner)];
    }
    Pandoc {
        meta: Default::default(),
        blocks: inner,
    }
}

/// Runs a check on a thread with a 2 MB stack (8 MB on unoptimized Windows
/// MSVC debug builds where stack frames are larger).
fn on_small_stack(check: impl FnOnce() + Send + 'static) {
    let stack_size = if cfg!(all(windows, debug_assertions)) {
        8 << 20
    } else {
        2 << 20
    };
    std::thread::Builder::new()
        .stack_size(stack_size)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn deep_documents_give_the_depth_error_on_a_small_stack() {
    on_small_stack(|| {
        for depth in [10_000, 100_000] {
            for (name, wrap) in inline_kinds() {
                let doc = nested_inlines(wrap, depth);
                for format in FORMATS {
                    let result = write(&doc, format, &mut Context::pure());
                    // A citation in a format with citations does not write
                    // its fallback content, so the result is correct output.
                    let uses_fallback = name != "cite" || !format.starts_with("markdown");
                    assert!(result.is_err() || !uses_fallback, "{name} {depth} {format}");
                }
                // The tree type has no iterative drop, and a drop at this
                // depth needs a large stack.
                std::mem::forget(doc);
            }
            for (name, wrap) in block_kinds() {
                let doc = nested_blocks(wrap, depth);
                for format in FORMATS {
                    let result = write(&doc, format, &mut Context::pure());
                    // `markua` has no table form and no raw HTML, so a table
                    // is the placeholder `[TABLE]`, as in Pandoc.
                    let placeholder = name == "table" && *format == "markua";
                    assert!(result.is_err() || placeholder, "{name} {depth} {format}");
                }
                std::mem::forget(doc);
            }
        }
    });
}

#[test]
fn the_default_limit_is_safe_on_a_small_stack() {
    on_small_stack(|| {
        let depth = Context::pure().limits.max_nesting_depth;
        for (name, wrap) in inline_kinds() {
            let doc = nested_inlines(wrap, depth - 3);
            for format in FORMATS {
                let result = write(&doc, format, &mut Context::pure());
                assert!(
                    result.is_ok() || name == "note" || name == "table",
                    "{name} {format}"
                );
            }
        }
        for (name, wrap) in block_kinds() {
            let doc = nested_blocks(wrap, depth - 3);
            for format in FORMATS {
                let result = write(&doc, format, &mut Context::pure());
                // A note in a paragraph, and a table or a figure in HTML
                // form, count two levels for each nesting level.
                assert!(
                    result.is_ok() || matches!(name, "note" | "table" | "figure"),
                    "{name} {format}"
                );
            }
        }
    });
}

/// `[Str "x"]` inside `n` levels of emphasis.
fn emph(n: usize) -> Vec<Inline> {
    let mut inner = vec![Inline::Str("x".into())];
    for _ in 0..n {
        inner = vec![Inline::Emph(inner)];
    }
    inner
}

/// Writes a document without reference links, with an optional template
/// and table of contents.
fn write_text(
    doc: &Pandoc,
    format: &str,
    template: Option<&str>,
    toc: bool,
) -> weavon_core::Result<String> {
    let spec = FormatSpec::parse(format);
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions().unwrap();
    options.table_of_contents = toc;
    options.template = template.map(|source| {
        let mut load = |_: &str| Err("no partials");
        weavon_templates::Template::compile("t", source, 64, &mut load).unwrap()
    });
    let writer = weavon_markdown_writer::writer(&spec.name).unwrap();
    match writer.write(doc, &options, &mut Context::pure())? {
        weavon_core::Output::Text(text) => Ok(text.into_string()),
        _ => unreachable!("the writer gives text"),
    }
}

fn blocks(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks,
    }
}

#[test]
fn deep_figure_alternative_text_does_not_overflow_a_small_stack() {
    // The writer gives the HTML writer the text of the alternative text,
    // not a copy of the deep tree. Expected texts: <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for 3 levels.
    on_small_stack(|| {
        for n in [835, 10_000, 100_000] {
            let image = Inline::image(Attr::default(), emph(n), Target::new("i", ""));
            let caption = Caption {
                short: None,
                long: vec![Block::Plain(vec![Inline::Str("c".into())])],
            };
            let doc = blocks(vec![Block::figure(
                Attr::default(),
                caption,
                vec![Block::Plain(vec![image])],
            )]);
            let expected = [
                ("markdown_mmd", "<img src=\"i\" alt=\"x\" />"),
                ("markdown", "![c](i){alt=\"x\"}"),
                ("plain", "[c]"),
                (
                    "gfm",
                    "<figure>\n<img src=\"i\" alt=\"x\" />\n<figcaption>c</figcaption>\n</figure>",
                ),
            ];
            for (format, text) in expected {
                assert_eq!(
                    write_text(&doc, format, None, false).unwrap(),
                    format!("{text}\n"),
                    "{format} {n}"
                );
            }
            for format in FORMATS {
                let _ = write_text(&doc, format, None, false);
            }
            std::mem::forget(doc);
        }
    });
}

#[test]
fn a_deep_citation_in_a_heading_does_not_overflow_the_table_of_contents() {
    // `pandoc -f native -t markdown --toc --template=t` with `$toc$\n$body$`.
    on_small_stack(|| {
        for n in [838, 10_000, 100_000] {
            let citation = Citation {
                id: "r".into(),
                prefix: Vec::new(),
                suffix: Vec::new(),
                mode: CitationMode::NormalCitation,
                note_num: 0,
                hash: 0,
            };
            let doc = blocks(vec![Block::header(
                1,
                Attr::new("h", vec![], vec![]),
                vec![Inline::cite(vec![citation], emph(n))],
            )]);
            let text = write_text(&doc, "markdown", Some("$toc$\n$body$\n"), true);
            assert_eq!(
                text.unwrap(),
                "- [[@r]](#h){#toc-h}\n\n# [@r] {#h}\n",
                "{n}"
            );
            std::mem::forget(doc);
        }
    });
}

#[test]
fn rising_heading_levels_give_the_depth_error_in_the_table_of_contents() {
    on_small_stack(|| {
        for count in [4_678_i64, 100_000] {
            let rising = blocks(
                (0..count)
                    .map(|i| {
                        Block::header(i - count, Attr::default(), vec![Inline::Str("x".into())])
                    })
                    .collect(),
            );
            let result = write_text(&rising, "markdown", Some("$toc$\n$body$\n"), true);
            let error = result.unwrap_err().to_string();
            assert!(error.contains("nested too deeply"), "{count}: {error}");
            std::mem::forget(rising);
        }
        // Headings of one level make a flat list.
        let flat = blocks(
            (0..4_678)
                .map(|_| Block::header(1, Attr::default(), vec![Inline::Str("x".into())]))
                .collect(),
        );
        assert!(write_text(&flat, "markdown", Some("$toc$\n$body$\n"), true).is_ok());
    });
}

/// The inputs that repeat one construct `n` times.
fn repeated(kind: &str, n: usize) -> Pandoc {
    let s = |t: &str| Inline::Str(t.into());
    let para = |inlines: Vec<Inline>| Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(inlines)],
    };
    match kind {
        "ampersands" => para(vec![s(&"&".repeat(n))]),
        "specials" => para(vec![s(&"*_`[]<>$^~|'\"-.@#\\".repeat(n / 16 + 1))]),
        "words" => para((0..n).flat_map(|_| [s("w"), Inline::Space]).collect()),
        "links" => para(
            (0..n)
                .map(|i| {
                    Inline::link(
                        Attr::default(),
                        vec![s(&format!("l{i}"))],
                        Target::new(format!("u{i}"), ""),
                    )
                })
                .collect(),
        ),
        "notes" => para(
            (0..n)
                .map(|_| Inline::Note(vec![Block::Para(vec![s("n")])]))
                .collect(),
        ),
        "emph" => para((0..n).map(|_| Inline::Emph(vec![s("e")])).collect()),
        "attributes" => para(
            (0..n)
                .map(|i| {
                    Inline::span(
                        Attr::new(
                            format!("i{i}"),
                            vec!["c".into()],
                            vec![("k".into(), "v".into())],
                        ),
                        vec![s("x")],
                    )
                })
                .collect(),
        ),
        "lists" => Pandoc {
            meta: Default::default(),
            blocks: (0..n)
                .map(|_| Block::BulletList(vec![vec![Block::Plain(vec![s("i")])]]))
                .collect(),
        },
        "items" => Pandoc {
            meta: Default::default(),
            blocks: vec![Block::ordered_list(
                ListAttributes::default(),
                (0..n).map(|_| vec![Block::Plain(vec![s("i")])]).collect(),
            )],
        },
        "headings" => Pandoc {
            meta: Default::default(),
            blocks: (0..n)
                .map(|i| {
                    Block::header(
                        i64::try_from(i % 6 + 1).unwrap(),
                        Attr::new(format!("h{i}"), vec![], vec![]),
                        vec![s("h")],
                    )
                })
                .collect(),
        },
        "table rows" => {
            let Block::Table(mut t) = table(vec![Block::Plain(vec![s("c")])]) else {
                unreachable!()
            };
            let row = t.bodies[0].body[0].clone();
            t.bodies[0].body = vec![row; n];
            Pandoc {
                meta: Default::default(),
                blocks: vec![Block::Table(t)],
            }
        }
        "divs" => nested_blocks(|c| Block::div(Attr::default(), c), n),
        "quotes" => nested_blocks(Block::BlockQuote, n),
        "nested emph" => nested_inlines(Inline::Emph, n),
        "nested superscript" => nested_inlines(Inline::Superscript, n),
        _ => unreachable!(),
    }
}

const KINDS: &[&str] = &[
    "ampersands",
    "specials",
    "words",
    "links",
    "notes",
    "emph",
    "attributes",
    "lists",
    "items",
    "headings",
    "table rows",
    "divs",
    "quotes",
    "nested emph",
    "nested superscript",
];

/// Returns the shortest time of three runs of the writer on the input.
fn best_time(doc: &Pandoc, format: &str) -> Duration {
    let mut context = Context::pure();
    context.limits.max_nesting_depth = 1_000_000;
    (0..3)
        .map(|_| {
            let start = Instant::now();
            let _ = write(doc, format, &mut context);
            start.elapsed()
        })
        .min()
        .unwrap_or_default()
}

fn time_ratios(small: usize, print: bool) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for kind in KINDS {
        // Nested inputs do not grow the stack of the renderer, but the
        // writer recurses once for each level.
        let (small, large) = if kind.starts_with("nested") || *kind == "divs" || *kind == "quotes" {
            (small / 10, small * 4 / 10)
        } else {
            (small, small * 4)
        };
        let small_doc = repeated(kind, small);
        let large_doc = repeated(kind, large);
        for format in ["markdown", "gfm"] {
            let a = best_time(&small_doc, format);
            let b = best_time(&large_doc, format);
            let ratio = b.as_secs_f64() / a.as_secs_f64().max(1e-6);
            if print {
                println!(
                    "{kind:20} {format:9} n={small:6}: {a:>10.2?}  n={large:6}: {b:>10.2?}  ratio {ratio:5.1}"
                );
            }
            out.push((format!("{kind} {format}"), ratio));
        }
        std::mem::forget(small_doc);
        std::mem::forget(large_doc);
    }
    out
}

fn on_large_stack(check: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
}

/// The measurement for the report: 12,500 and 50,000 repetitions.
#[test]
#[ignore = "a speed measurement, 96 s in a debug build"]
fn measure_time_at_50000_repetitions() {
    on_large_stack(|| {
        time_ratios(12_500, true);
    });
}

/// A table with `columns` columns and `rows` body rows. A row has one cell
/// that spans `span` columns.
fn wide_table(columns: usize, rows: usize, span: usize) -> Pandoc {
    let spec = ColSpec {
        align: weavon_ast::Alignment::AlignLeft,
        width: weavon_ast::ColWidth::ColWidthDefault,
    };
    let Block::Table(mut t) = table(vec![Block::Plain(vec![Inline::Str("c".into())])]) else {
        unreachable!()
    };
    t.col_specs = vec![spec; columns];
    t.bodies[0].body[0].cells[0].col_span = i64::try_from(span).unwrap();
    let row = t.bodies[0].body[0].clone();
    t.bodies[0].body = vec![row; rows];
    blocks(vec![Block::Table(t)])
}

#[test]
fn a_table_over_the_cell_limit_gives_an_error() {
    for format in FORMATS {
        let mut context = Context::pure();
        context.limits.max_table_cells = 12;
        assert!(
            write(&wide_table(4, 3, 1), format, &mut context).is_ok(),
            "{format}"
        );
        let error = write(&wide_table(4, 4, 1), format, &mut context).unwrap_err();
        assert!(
            error.to_string().contains("more cells"),
            "{format}: {error}"
        );
        // The default limit stops a grid of 2,001 x 100 positions before
        // the writer makes it.
        let large = wide_table(2_001, 100, 1);
        assert!(
            write(&large, format, &mut Context::pure()).is_err(),
            "{format}"
        );
    }
}

#[test]
fn a_cancel_or_a_past_deadline_stops_the_writer() {
    let doc = blocks(vec![Block::Para(vec![Inline::Str("text".into())])]);
    for format in FORMATS {
        let mut context = Context::pure();
        let token = CancelToken::new();
        token.cancel();
        context.set_cancel_token(Some(token));
        let result = write(&doc, format, &mut context);
        assert!(matches!(result, Err(Error::Cancelled)), "{format}");
        let mut context = Context::pure();
        context.set_deadline(Some(Instant::now()));
        let result = write(&doc, format, &mut context);
        assert!(matches!(result, Err(Error::Timeout)), "{format}");
    }
}

#[test]
fn the_border_of_a_headless_grid_table_is_linear_in_the_columns() {
    // One cell spans all columns, so the top border has no inner `+`.
    let text = write_text(&wide_table(3, 1, 3), "markdown", None, false).unwrap();
    assert!(text.starts_with("+:-"), "{text}");
    assert!(!text.lines().next().unwrap().contains("-+-"), "{text}");
    let time = |columns: usize| {
        let doc = wide_table(columns, 1, columns);
        (0..3)
            .map(|_| {
                let start = Instant::now();
                write_text(&doc, "markdown", None, false).unwrap();
                start.elapsed().as_secs_f64()
            })
            .fold(f64::INFINITY, f64::min)
    };
    // Eight times the columns take about eight times the work. A count of
    // the edges for each column would take about 64 times.
    let ratio = time(20_000) / time(2_500).max(1e-6);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(ratio < 24.0, "ratio {ratio:.1}");
    }
}

/// Writes `doc` with an output limit in one of the dialects of this crate.
fn write_within(
    doc: &Pandoc,
    format: &str,
    options: &WriterOptions,
    limit: u64,
) -> weavon_core::Result<String> {
    let mut context = Context::pure();
    context.limits.max_output_size = limit;
    let text = match format {
        "llm" => weavon_markdown_writer::write_llm_markdown(doc, options, &mut context),
        "ssg" => weavon_markdown_writer::write_ssg_markdown(
            doc,
            weavon_markdown_writer::SsgDialect::DocusaurusMdx,
            options,
            &mut context,
        ),
        "round trip" => {
            weavon_markdown_writer::write_round_trip_markdown(doc, options, &mut context)
        }
        format => {
            let writer = weavon_markdown_writer::writer(format).unwrap();
            match writer.write(doc, options, &mut context)? {
                weavon_core::Output::Text(text) => Ok(text),
                _ => unreachable!("the writer gives text"),
            }
        }
    };
    text.map(|text| text.into_string())
}

#[test]
fn each_writer_accepts_an_output_at_the_limit_and_refuses_a_larger_one() {
    let word = |text: String| Inline::Str(text.into());
    let paragraph = (0..12_000)
        .flat_map(|i| [word(format!("w{i}")), Inline::Space])
        .collect();
    let notes_and_references = (0..100)
        .flat_map(|i| {
            [
                Inline::link(
                    Attr::default(),
                    vec![word(format!("l{i}"))],
                    Target::new(format!("u{i}"), ""),
                ),
                Inline::Note(vec![Block::Para(vec![word("n".into())])]),
            ]
        })
        .collect();
    let quotes = nested_blocks(Block::BlockQuote, 60).blocks;
    let documents = [
        ("words", vec![Block::Para(paragraph)]),
        ("rules", vec![Block::HorizontalRule; 10]),
        ("references", vec![Block::Para(notes_and_references)]),
        ("grid", vec![table(vec![Block::HorizontalRule; 20])]),
        ("quotes", quotes),
        (
            "nested emphasis",
            nested_inlines(|c| Inline::Emph(vec![Inline::Space, Inline::Strong(c)]), 50).blocks,
        ),
    ];
    let formats = FORMATS.iter().copied().chain(["llm", "ssg", "round trip"]);
    for format in formats {
        let mut options = WriterOptions::default();
        let name = if FORMATS.contains(&format) {
            format
        } else {
            "markdown"
        };
        options.extensions = FormatSpec::parse(name).extensions().unwrap();
        options.reference_links = true;
        for template in [None, Some("$body$\n")] {
            options.template = template.map(|source| {
                let mut load = |_: &str| Err("no partials");
                weavon_templates::Template::compile("t", source, 64, &mut load).unwrap()
            });
            for (name, content) in &documents {
                let doc = blocks(content.clone());
                let text = write_within(&doc, format, &options, u64::MAX).unwrap();
                let case = format!("{format} {name} {template:?}");
                let size = u64::try_from(text.len()).unwrap();
                if size > 256 {
                    let at_limit = write_within(&doc, format, &options, size);
                    assert!(at_limit.is_ok_and(|same| same == text), "{case}");
                }
                for limit in [size - 1, 256.min(size - 1)] {
                    let error = write_within(&doc, format, &options, limit).unwrap_err();
                    assert!(
                        error.to_string().contains("output limit"),
                        "{case}: {error}"
                    );
                }
            }
        }
    }
}
