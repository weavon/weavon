//! Checks the tables of the man and ms writers. The expected layouts are those of Pandoc 3.15.

use weavon_ast::{
    Attr, Block, Cell, ColSpec, Inline, Pandoc, Row, Table, TableBody, TableFoot, TableHead,
};
use weavon_core::{CompatMode, Context, WriterOptions};

use super::render;

/// The row span, the column span and the text of a cell.
type Spec = (i64, i64, &'static str);

fn text(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn rows(specs: &[&[Spec]]) -> Vec<Row> {
    let cell = |&(row_span, col_span, content): &Spec| Cell {
        row_span,
        col_span,
        content: if content.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(vec![text(content)])]
        },
        ..Cell::default()
    };
    specs
        .iter()
        .map(|cells| Row {
            cells: cells.iter().map(cell).collect(),
            ..Row::default()
        })
        .collect()
}

fn table(columns: usize, head: Vec<Row>, body: Vec<Row>, foot: Vec<Row>) -> Pandoc {
    Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            col_specs: vec![ColSpec::default(); columns],
            head: TableHead {
                rows: head,
                ..TableHead::default()
            },
            bodies: vec![TableBody {
                body,
                ..TableBody::default()
            }],
            foot: TableFoot {
                rows: foot,
                ..TableFoot::default()
            },
            ..Table::default()
        }))],
        ..Pandoc::default()
    }
}

/// Renders a table and returns the formats and the data. `~` is a cell with no text.
fn layout(format: &str, doc: &Pandoc, mut context: Context) -> String {
    let out = render(format, doc, &WriterOptions::default(), &mut context).unwrap();
    let (_, table) = out.split_once(";\n").unwrap();
    let (table, _) = table.split_once("\n.TE").unwrap();
    table
        .replace("T{\nT}", "~")
        .replace("T{\n", "")
        .replace("\nT}", "")
}

#[test]
fn roff_table_spans_stop_at_the_edges_of_the_table() {
    type Rows<'a> = &'a [&'a [Spec]];
    type Case<'a> = (
        usize,
        Rows<'a>,
        Rows<'a>,
        Rows<'a>,
        &'a str,
        Option<&'a str>,
    );
    let cases: [Case<'_>; 9] = [
        (
            2,
            &[],
            &[&[(1, 5, "a")], &[(1, 1, "b"), (1, 1, "c")]],
            &[],
            "l s\nl l.\na\nb@c",
            None,
        ),
        (
            1,
            &[],
            &[&[(1000, 1, "a")], &[(1, 1, "b")], &[(1, 1, "c")]],
            &[],
            "l\n^.\na",
            Some("l l\n^ l.\na@~\n@b\n@c"),
        ),
        (
            2,
            &[&[(9, 1, "h"), (1, 1, "i")]],
            &[&[(9, 1, "a"), (1, 1, "b")], &[(1, 1, "c"), (1, 1, "d")]],
            &[&[(1, 1, "e"), (1, 1, "f")]],
            "lb lb\nl l\n^ l\nl l.\nh@i\n_\na@b\n@c\ne@f",
            Some("lb lb lb\nl l l\n^ l l\nl l l.\nh@i@~\n_\na@b@~\n@c@d\ne@f@~"),
        ),
        (
            3,
            &[],
            &[
                &[(1, 1, "a"), (2, 1, "b"), (1, 1, "c")],
                &[(1, 3, "d"), (1, 1, "e"), (1, 1, "f")],
            ],
            &[],
            "l l l\nl ^ l.\na@b@c\nd@@e",
            Some("l l l l\nl ^ l l.\na@b@c@~\nd@@e@f"),
        ),
        (
            2,
            &[],
            &[&[(9, 9, "a")], &[(1, 1, "b")], &[(1, 1, "c"), (1, 1, "d")]],
            &[],
            "l s\n^ s.\na",
            Some("l s l l\n^ s l l.\na@~@~\n@b@~\n@c@d"),
        ),
        (
            3,
            &[],
            &[&[(1, 1, "a")], &[(1, 2, "b")]],
            &[],
            "l l l\nl s l.\na@~@~\nb@~",
            None,
        ),
        (
            2,
            &[],
            &[&[(0, 0, "a"), (-3, -3, "b")]],
            &[],
            "l l.\na@b",
            None,
        ),
        (
            2,
            &[&[(1, 1, ""), (1, 9, "x")]],
            &[&[(1, 1, "a")]],
            &[],
            "lb lb\nl l.\n~@x\n_\na@~",
            None,
        ),
        (0, &[], &[&[]], &[], ".", None),
    ];
    for (columns, head, body, foot, pandoc, native) in cases {
        let doc = table(columns, rows(head), rows(body), rows(foot));
        for (mode, expected) in [
            (CompatMode::Pandoc3_14, pandoc),
            (CompatMode::Native, native.unwrap_or(pandoc)),
        ] {
            let context = || Context::pure().with_compat(mode);
            assert_eq!(layout("man", &doc, context()), expected, "{body:?}");
            assert_eq!(
                layout("ms", &doc, context()),
                expected.replace('@', "\t"),
                "{body:?}"
            );
        }
    }
}

#[test]
fn roff_table_drops_cells_after_the_last_column_only_in_compat_mode() {
    let extra: &[Spec] = &[(1, 1, "a"), (1, 1, "b")];
    let doc = table(1, Vec::new(), rows(&[extra]), Vec::new());
    assert_eq!(layout("man", &doc, Context::pure()), "l.\na");
    let native = || Context::pure().with_compat(CompatMode::Native);
    assert_eq!(layout("man", &doc, native()), "l l.\na@b");

    let head: &[Spec] = &[(1, 1, ""), (1, 1, "x")];
    let doc = table(1, rows(&[head]), rows(&[&[(1, 1, "a")]]), Vec::new());
    assert_eq!(layout("man", &doc, Context::pure()), "l.\na");
    assert_eq!(layout("man", &doc, native()), "lb lb\nl l.\n~@x\n_\na@~");
}

#[test]
fn roff_table_keeps_every_cell_in_native_mode() {
    let native = || Context::pure().with_compat(CompatMode::Native);
    let cases: [(usize, &[&[Spec]], &str); 9] = [
        (1, &[&[(1, 1, "a"), (1, 1, "b")]], "l l.\na@b"),
        (2, &[&[(1, 2, "a"), (1, 1, "b")]], "l s l.\na@b"),
        (
            2,
            &[&[(2, 1, "a"), (1, 1, "b")], &[(1, 1, "c"), (1, 1, "d")]],
            "l l l\n^ l l.\na@b@~\n@c@d",
        ),
        (
            2,
            &[
                &[(1000, 190_000, "a"), (1, 1, "b")],
                &[(1, 1, "c")],
                &[(1, 1, "d")],
            ],
            "l s l\n^ s l.\na@b\n@c\n@d",
        ),
        (
            2,
            &[
                &[(1, 190_000, "a"), (1, 1, "b")],
                &[(1, 190_000, "c"), (1, 1, "d")],
            ],
            "l s l.\na@b\nc@d",
        ),
        (
            1,
            &[&[(9, 1, "a")], &[(9, 1, "b")], &[(9, 1, "c")]],
            "l l\n^ l.\na@~\n@b\n@c",
        ),
        (
            1,
            &[
                &[(1, 1, "a"), (2, 1, "b"), (1, 1, "c")],
                &[(1, 1, "d")],
                &[(1, 1, "e"), (1, 9, "f")],
            ],
            "l l l\nl ^ l\nl l s.\na@b@c\nd@@~\ne@f",
        ),
        (
            3,
            &[
                &[(2, 9, "a")],
                &[(1, 9, "b"), (1, 1, "c")],
                &[(1, 1, "d"), (1, 1, "e")],
            ],
            "l s s l l\n^ s s l l\nl l l l l.\na@~@~\n@b@c\nd@e@~@~@~",
        ),
        (
            0,
            &[&[(1, 5, "a")], &[(1, 1, "b"), (1, 1, "c")]],
            "l s\nl l.\na\nb@c",
        ),
    ];
    for (columns, body, expected) in cases {
        let doc = table(columns, Vec::new(), rows(body), Vec::new());
        assert_eq!(layout("man", &doc, native()), expected, "{body:?}");
        assert_eq!(
            layout("ms", &doc, native()),
            expected.replace('@', "\t"),
            "{body:?}"
        );
    }

    let head: &[Spec] = &[(1, 2, "h"), (1, 1, "i")];
    let doc = table(
        2,
        rows(&[head]),
        rows(&[&[(1, 1, "a"), (1, 1, "b")]]),
        rows(&[head]),
    );
    assert_eq!(
        layout("man", &doc, native()),
        "lb s lb\nl l l\nl s l.\nh@i\n_\na@b@~\nh@i"
    );
    assert_eq!(
        layout("man", &doc, Context::pure()),
        "lb s\nl l\nl s.\nh\n_\na@b\nh"
    );
}

#[test]
fn roff_table_size_does_not_grow_with_a_declared_span() {
    let row: &[Spec] = &[(1, 190_000, "a")];
    let doc = table(2, Vec::new(), rows(&[row; 50]), Vec::new());
    for format in ["man", "ms"] {
        for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
            let context = Context::pure().with_compat(mode);
            let expected = vec!["a"; 50].join("\n");
            assert_eq!(layout(format, &doc, context), format!("l s.\n{expected}"));
        }
    }
}

#[test]
fn roff_table_header_cells_keep_the_bold_font() {
    let code = || Inline::code(Attr::default(), "c".into());
    let cells: [(Vec<Inline>, &str, &str); 6] = [
        (
            vec![text("a"), Inline::Space, code(), Inline::Space, text("b")],
            "a \\f[CB]c\\f[B] b",
            "a \\f[CR]c\\f[R] b",
        ),
        (
            vec![Inline::Emph(vec![text("e")])],
            "\\f[BI]e\\f[B]",
            "\\f[I]e\\f[R]",
        ),
        (
            vec![Inline::Strong(vec![text("s")])],
            "\\f[B]s\\f[B]",
            "\\f[B]s\\f[R]",
        ),
        (
            vec![Inline::Emph(vec![code()])],
            "\\f[BI]\\f[CBI]c\\f[BI]\\f[B]",
            "\\f[I]\\f[CI]c\\f[I]\\f[R]",
        ),
        (
            vec![Inline::Strong(vec![Inline::Emph(vec![text("x")])])],
            "\\f[B]\\f[BI]x\\f[B]\\f[B]",
            "\\f[B]\\f[BI]x\\f[B]\\f[R]",
        ),
        (vec![text("t")], "t", "t"),
    ];
    for (content, bold, roman) in cells {
        let row = || Row {
            cells: vec![Cell {
                content: vec![Block::Plain(content.clone())],
                ..Cell::default()
            }],
            ..Row::default()
        };
        let mut doc = table(1, vec![row()], vec![row()], vec![row()]);
        doc.blocks
            .push(Block::Para(vec![Inline::Emph(vec![text("after")])]));
        for format in ["man", "ms"] {
            assert_eq!(
                layout(format, &doc, Context::pure()),
                format!("lb\nl.\n{bold}\n_\n{roman}\n{roman}")
            );
            let out = render(
                format,
                &doc,
                &WriterOptions::default(),
                &mut Context::pure(),
            );
            assert!(out.unwrap().trim_end().ends_with("\\f[I]after\\f[R]"));
        }
    }
}
