//! Regression tests for AsciiDoc table writer parity with Pandoc 3.14.

mod support;

use support::check;
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Pandoc, Row, Table,
    TableBody, TableFoot, TableHead,
};
use weavon_core::WrapOption;

fn plain_cell(align: Alignment, row_span: i64, col_span: i64, words: &[&str]) -> Cell {
    let mut inlines = Vec::new();
    for (idx, word) in words.iter().enumerate() {
        if idx > 0 {
            inlines.push(Inline::Space);
        }
        inlines.push(Inline::Str((*word).into()));
    }
    Cell {
        attr: Attr::default(),
        align,
        row_span,
        col_span,
        content: if inlines.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(inlines)]
        },
    }
}

fn row(cells: Vec<Cell>) -> Row {
    Row {
        attr: Attr::default(),
        cells,
    }
}

fn col_specs(aligns: &[Alignment]) -> Vec<ColSpec> {
    aligns
        .iter()
        .map(|&align| ColSpec {
            align,
            width: ColWidth::ColWidthDefault,
        })
        .collect()
}

fn doc_with_table(aligns: &[Alignment], head: Vec<Row>, body: Vec<Row>, foot: Vec<Row>) -> Pandoc {
    Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: col_specs(aligns).into(),
            head: TableHead {
                attr: Attr::default(),
                rows: head,
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body,
            }],
            foot: TableFoot {
                attr: Attr::default(),
                rows: foot,
            },
        }))],
        ..Pandoc::default()
    }
}

#[test]
fn short_rows_do_not_pad_trailing_empty_cells() {
    let doc = doc_with_table(
        &[
            Alignment::AlignLeft,
            Alignment::AlignCenter,
            Alignment::AlignRight,
        ],
        vec![row(vec![plain_cell(
            Alignment::AlignDefault,
            1,
            1,
            &["H1"],
        )])],
        vec![
            row(vec![
                plain_cell(Alignment::AlignDefault, 1, 1, &["a"]),
                plain_cell(Alignment::AlignDefault, 1, 1, &["b"]),
                plain_cell(Alignment::AlignDefault, 1, 1, &["c"]),
            ]),
            row(vec![plain_cell(Alignment::AlignDefault, 1, 1, &["d"])]),
            row(Vec::new()),
        ],
        vec![row(vec![
            plain_cell(Alignment::AlignDefault, 1, 1, &["F1"]),
            plain_cell(Alignment::AlignDefault, 1, 1, &["F2"]),
        ])],
    );
    check(
        &doc,
        WrapOption::WrapNone,
        "[cols=\"<,^,>\",options=\"header,footer\",]\n|===\n|H1\n|a |b |c\n|d\n| | |\n|F1 |F2\n|===\n",
    );
}

#[test]
fn table_cells_wrap_under_wrap_auto() {
    let doc = doc_with_table(
        &[Alignment::AlignLeft, Alignment::AlignCenter],
        Vec::new(),
        vec![row(vec![
            plain_cell(
                Alignment::AlignLeft,
                1,
                1,
                &[
                    "This", "is", "a", "fairly", "long", "table", "cell", "that", "might", "wrap.",
                ],
            ),
            plain_cell(
                Alignment::AlignCenter,
                1,
                1,
                &[
                    "Another", "long", "centered", "cell", "with", "many", "words.",
                ],
            ),
        ])],
        Vec::new(),
    );
    check(
        &doc,
        WrapOption::WrapAuto,
        "[cols=\"<,^\",]\n|===\n<|This is a fairly\nlong table cell that\nmight wrap.\n^|Another long\ncentered cell with\nmany words.\n|===\n",
    );
    let wrapped_rows = support::from_html(
        "<table><tr><td><b>Head1</b><br></td><td><b>Head2</b><br></td></tr>\
         <tr><td>a<br></td><td>b</td></tr></table>",
    );
    check(
        &wrapped_rows,
        WrapOption::WrapAuto,
        "[width=\"100%\",cols=\"50%,50%\",]\n|===\n|*Head1* +\n|*Head2* +\n\n|a + |b\n|===\n",
    );
}

#[test]
fn table_starting_a_list_item_uses_blank_and_continuation() {
    let bullet =
        support::from_html("<ul><li><table><tr><td align=\"right\">L</td></tr></table></li></ul>");
    check(
        &bullet,
        WrapOption::WrapNone,
        "* {blank}\n+\n[cols=\">\",]\n|===\n>|L\n|===\n",
    );
    let ordered =
        support::from_html("<ol><li><table><tr><td>L</td></tr></table><p>after</p></li></ol>");
    check(
        &ordered,
        WrapOption::WrapNone,
        ". {blank}\n+\n[cols=\"\",]\n|===\n|L\n|===\n+\nafter\n",
    );
}

#[test]
fn non_image_figure_does_not_emit_caption_or_anchor() {
    let table_fig = support::from_html(
        "<figure id=\"f1\"><table><tr><td align=\"left\">X</td>\
         <td align=\"center\">Y</td></tr></table><figcaption>Cap</figcaption></figure>",
    );
    check(
        &table_fig,
        WrapOption::WrapNone,
        "[cols=\"<,^\",]\n|===\n<|X ^|Y\n|===\n",
    );
    let img_fig = support::from_html(
        "<figure id=\"f1\"><img src=\"a.png\" alt=\"alt\"><figcaption>Cap</figcaption></figure>",
    );
    check(
        &img_fig,
        WrapOption::WrapNone,
        ".Cap\n[#f1]\nimage::a.png[alt]\n",
    );
}

#[test]
fn row_spans_exceeding_row_count_are_not_clamped() {
    let huge = doc_with_table(
        &[Alignment::AlignCenter, Alignment::AlignRight],
        Vec::new(),
        vec![row(vec![plain_cell(
            Alignment::AlignCenter,
            99999,
            99999,
            &["huge"],
        )])],
        Vec::new(),
    );
    check(
        &huge,
        WrapOption::WrapNone,
        "[cols=\"^,>\",]\n|===\n99999.99999+^|huge\n|===\n",
    );
    let head_split = doc_with_table(
        &[Alignment::AlignDefault; 4],
        vec![
            row(vec![
                plain_cell(Alignment::AlignDefault, 3, 1, &["H1"]),
                plain_cell(Alignment::AlignDefault, 1, 1, &["H2"]),
                plain_cell(Alignment::AlignDefault, 2, 1, &["H3"]),
                plain_cell(Alignment::AlignDefault, 1, 1, &["H4"]),
            ]),
            row(vec![plain_cell(Alignment::AlignDefault, 1, 1, &["R2C1"])]),
            row(vec![plain_cell(Alignment::AlignDefault, 1, 1, &["R3C1"])]),
        ],
        Vec::new(),
        Vec::new(),
    );
    check(
        &head_split,
        WrapOption::WrapNone,
        "[cols=\",,,\",options=\"header\",]\n|===\n|H1 |H2 |H3 |H4\n.2+| |R2C1 |\n|R3C1\n|===\n",
    );
}
