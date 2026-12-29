use weavon_table_split::{Axis, GridLine, Options, SpanBox, TableGrid, extract_tables};

pub(crate) const G17_SUMMARY: &str = include_str!("../fixtures/g17_summary.tsv");
pub(crate) const G17_NOTE: &str = include_str!("../fixtures/g17_note.tsv");
pub(crate) const H8_PERCENT_CHANGE: &str = include_str!("../fixtures/h8_percent_change.tsv");

pub(crate) fn page(fixture: &str) -> (Vec<SpanBox<'_>>, Vec<GridLine>) {
    let (mut spans, mut rules) = (Vec::new(), Vec::new());
    for line in fixture.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let number = |index: usize| fields[index].parse::<f32>().unwrap();
        match fields[0] {
            "S" => spans.push(SpanBox {
                x0: number(2),
                y0: number(3),
                x1: number(4),
                y1: number(5),
                font_size: number(6),
                text: fields[7],
            }),
            "L" => rules.push(GridLine {
                axis: if fields[2] == "H" {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                },
                at: number(3),
                from: number(4),
                to: number(5),
            }),
            other => panic!("unknown record {other}"),
        }
    }
    (spans, rules)
}

pub(crate) fn horizontal(at: f32, from: f32, to: f32) -> GridLine {
    GridLine {
        axis: Axis::Horizontal,
        at,
        from,
        to,
    }
}

pub(crate) fn vertical(at: f32, from: f32, to: f32) -> GridLine {
    GridLine {
        axis: Axis::Vertical,
        at,
        from,
        to,
    }
}

pub(crate) fn text(text: &str, x0: f32, y0: f32) -> SpanBox<'_> {
    SpanBox {
        x0,
        y0,
        x1: x0 + 5.0 * text.chars().count() as f32,
        y1: y0 + 10.0,
        font_size: 10.0,
        text,
    }
}

pub(crate) fn row(grid: &TableGrid, index: usize) -> String {
    grid.texts()[index].join(" | ").replace('\n', " ")
}

pub(crate) fn rows(grid: &TableGrid) -> Vec<String> {
    (0..grid.rows.len()).map(|index| row(grid, index)).collect()
}

pub(crate) fn is_number(word: &str) -> bool {
    word.contains(|c: char| c.is_ascii_digit())
        && word.chars().filter(|c| c.is_alphabetic()).count() <= 1
}

pub(crate) fn most_numbers_in_a_value_cell(grid: &TableGrid) -> usize {
    let cells = grid.rows[grid.header_rows..]
        .iter()
        .flat_map(|row| &row.cells);
    let values = cells.filter(|cell| cell.column > 0);
    let numbers = values.map(|cell| {
        cell.text
            .split_whitespace()
            .filter(|word| is_number(word))
            .count()
    });
    numbers.max().unwrap_or(0)
}

pub(crate) fn between<'a>(spans: &[SpanBox<'a>], top: f32, bottom: f32) -> Vec<SpanBox<'a>> {
    let middle = |span: &SpanBox<'_>| (span.y0 + span.y1) / 2.0;
    let inside = spans
        .iter()
        .filter(|span| top < middle(span) && middle(span) < bottom);
    inside.copied().collect()
}

pub(crate) fn tables(spans: &[SpanBox<'_>], rules: &[GridLine]) -> Vec<TableGrid> {
    extract_tables(spans, rules, &Options::default()).tables
}
