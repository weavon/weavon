//! The head rows and the column alignment of a table. Each expected value
//! is the output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{Alignment, Block};
use weavon_core::{CompatMode, Context, ReaderOptions};

use crate::reader_tests::{Parts, docx};

const GRID: &str = r#"<w:tblGrid><w:gridCol w:w="1000"/></w:tblGrid>"#;

fn look(first_row: &str) -> String {
    format!(r#"<w:tblPr><w:tblLook w:firstRow="{first_row}"/></w:tblPr>"#)
}

/// A one-column row. `header` adds `w:tblHeader`, and `jc` sets the
/// alignment of its paragraph.
fn row(text: &str, header: bool, jc: &str) -> String {
    let header = if header {
        "<w:trPr><w:tblHeader/></w:trPr>"
    } else {
        ""
    };
    let jc = if jc.is_empty() {
        String::new()
    } else {
        format!(r#"<w:pPr><w:jc w:val="{jc}"/></w:pPr>"#)
    };
    format!("<w:tr>{header}<w:tc><w:p>{jc}<w:r><w:t>{text}</w:t></w:r></w:p></w:tc></w:tr>")
}

fn table(body: &str, mode: CompatMode) -> Box<weavon_ast::Table> {
    let mut context = Context::pure().with_compat(mode);
    let blocks = crate::oracle_dump::read_docx(
        &docx(body, &Parts::default()),
        &ReaderOptions::default(),
        &mut context,
    )
    .unwrap()
    .blocks;
    match blocks.into_iter().next() {
        Some(Block::Table(table)) => table,
        other => panic!("{other:?}"),
    }
}

/// The first cell text of each head row and of each body row.
fn rows(table: &weavon_ast::Table) -> (String, String) {
    let first = |rows: &[weavon_ast::Row]| {
        rows.iter()
            .map(|row| weavon_core::shared::stringify_blocks(&row.cells[0].content).into_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let body: Vec<_> = table.bodies.iter().flat_map(|b| b.body.clone()).collect();
    (first(&table.head.rows), first(&body))
}

#[test]
fn the_first_row_of_the_look_is_a_header_row_next_to_marked_rows() {
    let rows_of = |look: &str, mode| {
        let body = [
            row("1", false, ""),
            row("2", false, ""),
            row("3", true, ""),
            row("4", true, ""),
            row("5", false, ""),
        ]
        .concat();
        rows(&table(&format!("<w:tbl>{look}{GRID}{body}</w:tbl>"), mode))
    };
    let compat = CompatMode::Pandoc3_14;
    assert_eq!(rows_of(&look("1"), compat), ("1 3 4".into(), "2 5".into()));
    assert_eq!(rows_of("", compat), ("1 2 3 4".into(), "5".into()));

    let one = |first_row: &str, mode| {
        let body = [row("1", false, ""), row("2", false, "")].concat();
        rows(&table(
            &format!("<w:tbl>{}{GRID}{body}</w:tbl>", look(first_row)),
            mode,
        ))
    };
    assert_eq!(one("true", compat), (String::new(), "1 2".into()));
    assert_eq!(one("true", CompatMode::Native), ("1".into(), "2".into()));
}

#[test]
fn the_first_paragraph_of_a_cell_gives_the_alignment() {
    let cell = r#"<w:tc><w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p><w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p></w:tc>"#;
    let body = format!(r#"<w:tbl>{GRID}<w:tr>{cell}</w:tr></w:tbl>"#);
    let centered = table(&body, CompatMode::Pandoc3_14);
    assert_eq!(centered.col_specs[0].align, Alignment::AlignCenter);
    assert_eq!(
        centered.bodies[0].body[0].cells[0].align,
        Alignment::AlignCenter
    );

    let head_only = [row("a", true, "center"), row("b", true, "right")].concat();
    let head = table(
        &format!("<w:tbl>{GRID}{head_only}</w:tbl>"),
        CompatMode::Pandoc3_14,
    );
    assert_eq!(head.col_specs[0].align, Alignment::AlignCenter);
}
