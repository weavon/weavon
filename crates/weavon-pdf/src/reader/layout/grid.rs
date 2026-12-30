use super::{PositionedBlock, TextRun};
use weavon_ast::{Block, Cell, ColSpec, Inline, Row, SortCold as _, Table, TableBody};
use weavon_table_split::{Piece, TableGrid};

pub(super) fn residual(
    runs: &mut Vec<&TextRun>,
    tables: &[TableGrid],
    mut rest: Vec<Piece>,
) -> Vec<TextRun> {
    let mut consumed = vec![false; runs.len()];
    for piece in tables
        .iter()
        .flat_map(|g| &g.rows)
        .flat_map(|r| &r.cells)
        .flat_map(|c| &c.pieces)
    {
        consumed[piece.span] = true;
    }
    rest.retain(|piece| consumed[piece.span]);
    rest.sort_cold_by_key(|piece| (piece.span, piece.start));
    let mut fragments = Vec::with_capacity(rest.len());
    for pieces in rest.chunk_by(|a, b| a.span == b.span) {
        let run = runs[pieces[0].span];
        let step = (run.end_x - run.x) / run.text.chars().count().max(1) as f64;
        let mut offset = 0;
        let mut cursor = run.x;
        for piece in pieces {
            let text = &run.text[piece.start..piece.end];
            let x = cursor + step * run.text[offset..piece.start].chars().count() as f64;
            let end_x = x + step * text.chars().count() as f64;
            fragments.push(TextRun {
                text: text.to_owned(),
                x,
                end_x,
                ..*run
            });
            cursor = end_x;
            offset = piece.end;
        }
    }
    let mut flags = consumed.into_iter();
    runs.retain(|_| flags.next() == Some(false));
    fragments
}

pub(super) fn anchor(grid: &TableGrid, top: f64) -> TextRun {
    TextRun {
        text: "\u{fffc}".into(),
        x: grid.x.lo.into(),
        end_x: grid.x.hi.into(),
        y: top - f64::from(grid.y.lo),
        font_size: grid.em.into(),
        bold: false,
        italic: false,
        monospace: false,
        mcid: None,
        is_artifact: false,
        rtl_ordered: false,
    }
}

pub(super) fn positioned(grid: TableGrid, top: f64, rtl: bool) -> PositionedBlock {
    let n = grid.columns.len();
    let mut rows = Vec::with_capacity(grid.rows.len());
    for row in grid.rows {
        let mut cells = Vec::with_capacity(n);
        let mut next = 0;
        for cell in row.cells {
            cells.extend((next..cell.column).map(|_| Cell::default()));
            next = cell.column + cell.col_span;
            let mut text = Vec::new();
            for word in cell.text.split_whitespace() {
                if !text.is_empty() {
                    text.push(Inline::Space);
                }
                text.push(Inline::Str(word.into()));
            }
            cells.push(Cell {
                content: vec![Block::Plain(text)],
                col_span: cell.col_span as i64,
                ..Cell::default()
            });
        }
        cells.extend((next..n).map(|_| Cell::default()));
        if rtl {
            cells.reverse();
        }
        rows.push(Row {
            cells,
            ..Row::default()
        });
    }
    let body = rows.split_off(grid.header_rows);
    let mut table = Table {
        col_specs: vec![ColSpec::default(); n],
        bodies: vec![TableBody {
            body,
            ..TableBody::default()
        }],
        ..Table::default()
    };
    table.head.rows = rows;
    PositionedBlock {
        block: Block::Table(Box::new(table)),
        bbox: [
            grid.x.lo.into(),
            top - f64::from(grid.y.hi),
            grid.x.hi.into(),
            top - f64::from(grid.y.lo),
        ],
    }
}
