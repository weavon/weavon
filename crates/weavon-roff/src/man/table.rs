use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Alignment, Block, Cell, ColSpec, ColWidth, Row, Table, TableBody, TableHead};

use super::{Cursor, Font, Parser, Stop, styled};
use crate::escape::{charge_cells, depth};

#[derive(Clone, Copy, PartialEq, Eq)]
enum TblCol {
    Align(Alignment),
    HSpan,
    VSpan,
    Rule,
}

struct RawRow {
    cells: Vec<Vec<Block>>,
    layout: Vec<TblCol>,
}

enum TblItem {
    Row(RawRow),
    Rule,
}

fn parse_format_line(text: &str) -> Vec<TblCol> {
    let mut cols = Vec::new();
    let mut parens = 0usize;
    for ch in text.trim_end().chars() {
        match ch {
            '(' => parens += 1,
            ')' => parens = parens.saturating_sub(1),
            _ if parens > 0 => {}
            'l' => cols.push(TblCol::Align(Alignment::AlignLeft)),
            'c' => cols.push(TblCol::Align(Alignment::AlignCenter)),
            'r' | 'n' => cols.push(TblCol::Align(Alignment::AlignRight)),
            'a' => cols.push(TblCol::Align(Alignment::AlignDefault)),
            's' => cols.push(TblCol::HSpan),
            '^' => cols.push(TblCol::VSpan),
            '_' | '=' | '-' => cols.push(TblCol::Rule),
            _ => {}
        }
    }
    cols
}

fn parse_format_section(cursor: &mut Cursor<'_>) -> Vec<Vec<TblCol>> {
    let mut section = Vec::new();
    while let Some(line) = cursor.peek() {
        if line.request(true).0 == "TE" {
            break;
        }
        cursor.next();
        let trimmed = line.text.trim_end();
        let parsed = parse_format_line(trimmed);
        if !parsed.is_empty() {
            section.push(parsed);
        }
        if trimmed.ends_with('.') {
            break;
        }
    }
    section
}

fn record_aligns(aligns: &mut Vec<Option<Alignment>>, section: &[Vec<TblCol>]) {
    for row in section {
        if row.len() > aligns.len() {
            aligns.resize(row.len(), None);
        }
        for (i, col) in row.iter().enumerate() {
            if let TblCol::Align(align) = *col
                && aligns[i].is_none()
            {
                aligns[i] = Some(align);
            }
        }
    }
}

fn build_section(
    raw_rows: Vec<RawRow>,
    cols: usize,
    remaining_cells: &mut usize,
) -> Result<Vec<Row>> {
    let mut built: Vec<Row> = Vec::with_capacity(raw_rows.len());
    let mut owners: Vec<Option<(usize, usize)>> = vec![None; cols];
    for raw in raw_rows {
        charge_cells(cols.saturating_sub(raw.cells.len()), remaining_cells)?;
        let row_idx = built.len();
        let mut cells: Vec<Cell> = Vec::new();
        let mut new_owners: Vec<Option<(usize, usize)>> = vec![None; cols];
        let mut incremented: Vec<(usize, usize)> = Vec::new();
        let mut covered = 0usize;
        let mut raw_cells = raw.cells;
        for c in 0..cols {
            let spec = raw
                .layout
                .get(c)
                .copied()
                .unwrap_or(TblCol::Align(Alignment::AlignDefault));
            match spec {
                TblCol::HSpan => {
                    if let Some(last) = cells.last_mut() {
                        last.col_span += 1;
                        new_owners[c] = Some((row_idx, cells.len() - 1));
                        covered += 1;
                    } else {
                        let content = raw_cells.get_mut(c).map(std::mem::take).unwrap_or_default();
                        let cell_idx = cells.len();
                        cells.push(Cell {
                            content,
                            ..Cell::default()
                        });
                        new_owners[c] = Some((row_idx, cell_idx));
                        covered += 1;
                    }
                }
                TblCol::VSpan => {
                    if let Some((or, oc)) = owners[c] {
                        if !incremented.contains(&(or, oc)) {
                            built[or].cells[oc].row_span += 1;
                            incremented.push((or, oc));
                        }
                        new_owners[c] = Some((or, oc));
                        covered += 1;
                    }
                }
                TblCol::Align(_) | TblCol::Rule => {
                    let content = raw_cells.get_mut(c).map(std::mem::take).unwrap_or_default();
                    let cell_idx = cells.len();
                    cells.push(Cell {
                        content,
                        ..Cell::default()
                    });
                    new_owners[c] = Some((row_idx, cell_idx));
                    covered += 1;
                }
            }
        }
        while covered < cols {
            cells.push(Cell::default());
            covered += 1;
        }
        owners = new_owners;
        built.push(Row {
            cells,
            ..Row::default()
        });
    }
    Ok(built)
}

impl Parser {
    pub(super) fn table(&mut self, cursor: &mut Cursor<'_>, level: usize) -> Result<Block> {
        depth(level, self.limit)?;
        let mut sep = '\t';
        if let Some(line) = cursor.peek()
            && line.text.trim_end().ends_with(';')
        {
            if let Some((_, tail)) = line.text.split_once("tab(") {
                sep = tail.chars().next().unwrap_or(sep);
            }
            cursor.next();
        }
        let mut formats = parse_format_section(cursor);
        let mut aligns: Vec<Option<Alignment>> = Vec::new();
        record_aligns(&mut aligns, &formats);
        let mut fmt_idx = 0usize;
        let mut items = Vec::new();
        let mut seen_te = false;
        while let Some(line) = cursor.next_row() {
            let mac = line.request(true).0;
            if mac == "TE" {
                seen_te = true;
                break;
            }
            if mac == "T&" {
                formats = parse_format_section(cursor);
                record_aligns(&mut aligns, &formats);
                fmt_idx = 0;
                continue;
            }
            let layout = formats
                .get(fmt_idx)
                .or_else(|| formats.last())
                .cloned()
                .unwrap_or_default();
            if !layout.is_empty() && layout.iter().all(|c| *c == TblCol::Rule) {
                items.push(TblItem::Rule);
                fmt_idx += 1;
                continue;
            }
            let mut text = &*line.text;
            if matches!(text.trim(), "_" | "=") {
                items.push(TblItem::Rule);
                continue;
            }
            let mut cells = Vec::new();
            if !text.is_empty() {
                loop {
                    let (value, tail) = text
                        .split_once(sep)
                        .map_or((text, None), |(a, b)| (a, Some(b)));
                    let (content, next) = if value.trim() == "T{" {
                        let start = cursor.index;
                        let mut end = start;
                        let mut next = None;
                        while let Some(line) = cursor.peek() {
                            if let Some(rest) = line.text.strip_prefix("T}") {
                                next = rest.strip_prefix(sep);
                                cursor.next();
                                break;
                            }
                            if line.request(true).0 == "TE" {
                                break;
                            }
                            cursor.next();
                            end = cursor.index;
                        }
                        let mut sub = Cursor::new(cursor.lines.get(start..end).unwrap_or_default());
                        let mut content = self.blocks(&mut sub, Stop::Document, level)?;
                        if let [Block::Para(text)] = content.as_mut_slice()
                            && !cursor.lines.at(start..end).iter().any(|line| {
                                weavon_ast::is_name!(line.request(true).0, "PP" | "P" | "LP")
                            })
                        {
                            content = vec![Block::Plain(std::mem::take(text))];
                        }
                        (content, next)
                    } else {
                        let text = styled(value, Font::Roman);
                        (
                            if text.is_empty() {
                                Vec::new()
                            } else {
                                vec![Block::Plain(text)]
                            },
                            tail,
                        )
                    };
                    cells.push(content);
                    if let Some(next) = next {
                        text = next;
                    } else {
                        break;
                    }
                }
            }
            items.push(TblItem::Row(RawRow { cells, layout }));
            fmt_idx += 1;
        }
        if !seen_te
            && self.trailing_newline
            && items.iter().any(|item| matches!(item, TblItem::Row(_)))
        {
            let layout = formats
                .get(fmt_idx)
                .or_else(|| formats.last())
                .cloned()
                .unwrap_or_default();
            items.push(TblItem::Row(RawRow {
                cells: Vec::new(),
                layout,
            }));
        }
        if items.is_empty() {
            return Ok(Block::Table(Box::default()));
        }
        let has_head = matches!(items.as_slice(), [TblItem::Row(_), TblItem::Rule, ..]);
        let mut head_raw = Vec::new();
        let mut body_raw = Vec::new();
        for (i, item) in items.into_iter().enumerate() {
            if let TblItem::Row(row) = item {
                if has_head && i == 0 {
                    head_raw.push(row);
                } else {
                    body_raw.push(row);
                }
            }
        }
        let cols = aligns.len().max(
            head_raw
                .iter()
                .chain(&body_raw)
                .map(|r| r.cells.len().max(r.layout.len()))
                .max()
                .unwrap_or(0),
        );
        let mut columns: Vec<ColSpec> = (0..cols)
            .map(|c| ColSpec {
                align: aligns
                    .get(c)
                    .copied()
                    .flatten()
                    .unwrap_or(Alignment::AlignDefault),
                ..ColSpec::default()
            })
            .collect();
        let head_rows = build_section(head_raw, cols, &mut self.cells)?;
        let body_rows = build_section(body_raw, cols, &mut self.cells)?;
        if cols > 0
            && head_rows
                .iter()
                .chain(&body_rows)
                .flat_map(|row| &row.cells)
                .any(|cell| cell.content.len() > 1)
        {
            for column in &mut columns {
                column.width = ColWidth::ColWidth(1.0 / cols as f64);
            }
        }
        Ok(Block::Table(Box::new(Table {
            col_specs: columns.into(),
            head: TableHead {
                rows: head_rows,
                ..TableHead::default()
            },
            bodies: vec![TableBody {
                body: body_rows,
                ..TableBody::default()
            }],
            ..Table::default()
        })))
    }
}
