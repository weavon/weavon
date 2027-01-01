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
        col_specs: vec![column, column].into(),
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
fn a_nested_grid_stays_in_its_cell_under_a_spanning_header() {
    let input = "\
.. table:: SpanCap

   +-----------------------+-------------------------+-------------------------+
   | TallMark              | WideMark                                          |
   |                       +-------------------------+-------------------------+
   |                       | LeftMark                | +------------+          |
   |                       |                         | | NestedMark |          |
   |                       |                         | +------------+          |
   +-----------------------+-------------------------+-------------------------+
";
    let mut options = weavon_core::ReaderOptions::default();
    options.columns = 72;
    let doc = crate::reader::read(
        &weavon_core::Sources::from_text(input),
        &options,
        &mut weavon_core::Context::pure(),
    )
    .unwrap();
    let [Block::Table(outer)] = doc.blocks.as_slice() else {
        panic!("expected a table, got {:?}", doc.blocks);
    };
    assert_eq!(
        outer.caption.long,
        [Block::Plain(vec![Inline::Str("SpanCap".into())])]
    );
    let rows = &outer.bodies[0].body;
    assert_eq!(rows[0].cells[0].row_span, 2);
    assert_eq!(rows[0].cells[1].col_span, 2);
    assert_eq!(outer.col_specs[0].width, ColWidth::ColWidth(24.0 / 77.0));
    let [Block::Table(inner)] = rows[1].cells[1].content.as_slice() else {
        panic!("expected a nested table");
    };
    assert_eq!(inner.bodies[0].body, [row(vec![cell(&["NestedMark"])])]);
}

#[test]
fn a_combining_mark_after_a_plus_does_not_move_a_partial_rule() {
    let input = "+--------+--------+\n\
                 | a      | b      |\n\
                 | +\u{301}x     +--------+\n\
                 | c      | d      |\n\
                 +--------+--------+\n";
    let doc = super::read(input, &mut weavon_core::Context::pure()).unwrap();
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected one table");
    };
    let rows = &table.bodies[0].body;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].cells[0].row_span, 2);
    assert_eq!(rows[0].cells[1], cell(&["b"]));
    assert_eq!(rows[1], row(vec![cell(&["d"])]));
}

#[test]
fn a_rule_that_stops_short_of_the_column_stays_in_the_spanning_cell() {
    let input = "+------+----------+\n\
                 | a    | b        |\n\
                 | +\u{301}+--+           |\n\
                 | c    | d        |\n\
                 +------+----------+\n";
    let doc = super::read(input, &mut weavon_core::Context::pure()).unwrap();
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected one table");
    };
    assert_eq!(table.col_specs.len(), 2);
    let rows = &table.bodies[0].body;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cells[0].col_span, 2);
}

#[test]
fn partial_rules_after_the_last_border_do_not_add_columns() {
    for tail in ["", "| row      |\n"] {
        let input = format!("+----------+\n| Hello    |\n+----------+\n{tail}|    +-----+\nend\n");
        let doc = super::read(&input, &mut weavon_core::Context::pure()).unwrap();
        let [Block::Table(table), Block::Para(end)] = doc.blocks.as_slice() else {
            panic!("unexpected blocks {:?}", doc.blocks);
        };
        assert_eq!(table.col_specs.len(), 1);
        assert_eq!(table.bodies[0].body, [row(vec![cell(&["Hello"])])]);
        assert_eq!(end, &[Inline::Str("end".into())]);
    }
}

#[test]
fn a_nested_grid_touching_a_column_keeps_the_outer_rows() {
    let input = "+-------+---------------+\n\
                 | A     | B             |\n\
                 +-------+---------------+\n\
                 | +-----+               |\n\
                 | | In  |               |\n\
                 | +-----+               |\n\
                 +-------+---------------+\n";
    let doc = super::read(input, &mut weavon_core::Context::pure()).unwrap();
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("unexpected blocks {:?}", doc.blocks);
    };
    assert_eq!(table.col_specs.len(), 2);
    let rows = &table.bodies[0].body;
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0], row(vec![cell(&["A"]), cell(&["B"])]));
    assert_eq!(rows[1].cells[0].row_span, 3);
    assert_eq!(rows[1].cells[1].row_span, 3);

    let indented = input
        .replace("+-----+", "  +---+")
        .replace("| In  |", "  | x |");
    let doc = super::read(&indented, &mut weavon_core::Context::pure()).unwrap();
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected one table");
    };
    assert!(matches!(
        table.bodies[0].body[1].cells[0].content.as_slice(),
        [Block::BlockQuote(_)]
    ));
}

#[test]
fn an_interrupted_column_does_not_split_a_spanning_cell_at_an_inner_grid() {
    let input = "+-------+---------------+\n\
                 | A     | B             |\n\
                 +-------+---------------+\n\
                 | Hi                    |\n\
                 | +-----+               |\n\
                 | | In  |               |\n\
                 | +-----+               |\n\
                 +-------+---------------+\n";
    let doc = super::read(input, &mut weavon_core::Context::pure()).unwrap();
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("expected one table");
    };
    let rows = &table.bodies[0].body;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].cells[0].col_span, 2);
    assert_eq!(rows[1].cells[0].row_span, 1);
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
            col_specs: vec![ColSpec::default(); 2].into(),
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
