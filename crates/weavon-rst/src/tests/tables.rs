//! The Pandoc oracle gave each expected text.

use weavon_ast::{Block, Cell, ColSpec, ColWidth, Inline, Row, Table, TableBody, TableHead};
use weavon_core::{WrapOption, WriterOptions};

use super::write;

fn cell(words: &[&str]) -> Cell {
    let mut inlines = Vec::new();
    for word in words {
        if !inlines.is_empty() {
            inlines.push(Inline::Space);
        }
        inlines.push(Inline::Str((*word).into()));
    }
    Cell {
        content: vec![Block::Plain(inlines)],
        ..Default::default()
    }
}

fn row(cells: Vec<Cell>) -> Row {
    Row {
        cells,
        ..Default::default()
    }
}

fn table() -> Vec<Block> {
    let column = ColSpec {
        width: ColWidth::ColWidth(0.25),
        ..Default::default()
    };
    vec![Block::Table(Box::new(Table {
        col_specs: vec![column, column],
        head: TableHead {
            rows: vec![row(vec![cell(&["a"]), cell(&["b"])])],
            ..Default::default()
        },
        bodies: vec![TableBody {
            body: vec![row(vec![
                cell(&["one", "two", "three", "four", "five"]),
                cell(&["x"]),
            ])],
            ..Default::default()
        }],
        ..Default::default()
    }))]
}

#[test]
fn a_column_without_wrapping_is_as_wide_as_its_widest_line() {
    let cases = [
        (
            WrapOption::WrapAuto,
            "+-----------------+-----------------+\n\
             | a               | b               |\n\
             +=================+=================+\n\
             | one two three   | x               |\n\
             | four five       |                 |\n\
             +-----------------+-----------------+\n",
        ),
        (
            WrapOption::WrapNone,
            "+-------------------------+-----------------+\n\
             | a                       | b               |\n\
             +=========================+=================+\n\
             | one two three four five | x               |\n\
             +-------------------------+-----------------+\n",
        ),
        (
            WrapOption::WrapPreserve,
            "+-----------------+-----------------+\n\
             | a               | b               |\n\
             +=================+=================+\n\
             | one two three   | x               |\n\
             | four five       |                 |\n\
             +-----------------+-----------------+\n",
        ),
    ];
    for (wrap_text, expected) in cases {
        let mut options = WriterOptions::default();
        options.wrap_text = wrap_text;
        assert_eq!(write(table(), &options), expected, "{wrap_text:?}");
    }
}

#[test]
fn nested_wide_tables_repeat_a_bounded_number_of_notes() {
    for cells in [1, 3] {
        assert_eq!(notes_of_nested_tables(12, cells), 2 + 4 + 8 + 16 * 9);
    }
}

fn notes_of_nested_tables(levels: usize, cells: usize) -> usize {
    let mut blocks = vec![Block::Plain(vec![Inline::Str("x".into())])];
    for _ in 0..levels {
        let text = vec![Inline::Note(blocks), Inline::Str("w".repeat(80).into())];
        let content = vec![Block::Para(text)];
        let mut row_cells = vec![Cell::default(); cells];
        row_cells[0].content = content;
        blocks = vec![Block::Table(Box::new(Table {
            col_specs: vec![ColSpec::default(); 2],
            bodies: vec![TableBody {
                body: vec![row(row_cells)],
                ..Default::default()
            }],
            ..Default::default()
        }))];
    }
    write(blocks, &WriterOptions::default())
        .lines()
        .filter(|line| line.starts_with(".. ["))
        .count()
}
