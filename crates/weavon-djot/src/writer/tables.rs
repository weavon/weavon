use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Alignment, Block, Cell, Inline, Row, Table};
use weavon_layout as layout;

use crate::size_error;

use super::out::{Held, widest_line};
use super::{Render, other_bullet};

impl<'a> Render<'a> {
    pub(super) fn table(&mut self, table: &'a Table, depth: usize) -> Result<()> {
        self.depth(depth)?;
        let head = table.head.rows.len();
        let rows = table
            .head
            .rows
            .iter()
            .chain(
                table
                    .bodies
                    .iter()
                    .flat_map(|body| body.head.iter().chain(&body.body)),
            )
            .chain(&table.foot.rows)
            .collect::<Vec<_>>();
        let columns = table.col_specs.len();
        self.table_cells = self
            .table_cells
            .checked_sub(rows.len().max(1).saturating_mul(columns))
            .ok_or_else(size_error)?;
        // Pandoc drops the header rows of a table without columns.
        let (rows, head) = if columns == 0 {
            (rows.get(head..).unwrap_or_default(), 0)
        } else {
            (rows.as_slice(), head)
        };
        let rows = rectangular_rows(rows, columns);
        if rows
            .iter()
            .flatten()
            .flatten()
            .any(|cell| complex_cell(cell))
        {
            return self.list_table(&rows, head, depth + 1);
        }
        let result = self.pipe_table(table, rows, columns, head, depth);
        self.bullet = '-';
        result
    }

    fn pipe_table(
        &mut self,
        table: &'a Table,
        rows: Vec<Vec<Option<&'a Cell>>>,
        columns: usize,
        head: usize,
        depth: usize,
    ) -> Result<()> {
        let aligns = (0..columns)
            .map(|index| {
                table
                    .col_specs
                    .get(index)
                    .map_or(Alignment::AlignDefault, |spec| spec.align)
            })
            .collect::<Vec<_>>();
        let mut widths = vec![0; columns];
        let mut rendered = Vec::new();
        for row in rows {
            rendered.push(self.row(row, &mut widths, depth + 1)?);
        }
        if rendered.is_empty() {
            if self.block_attr(&table.attr) {
                self.out.put(Held::Cr);
            }
            self.out.text("|--|");
            return self.caption(table, true, depth);
        }
        // Pandoc writes the separator after the first header row. Without a
        // header, only the alignment of the first column decides.
        let head = head.min(1);
        let separator = head > 0
            || aligns
                .first()
                .is_some_and(|align| *align != Alignment::AlignDefault);
        let min_row = widths.iter().fold(2usize, |total, &width| {
            total.saturating_add(width.saturating_add(3))
        });
        let rows = rendered.len().saturating_add(usize::from(separator));
        if min_row.saturating_mul(rows) > self.budget {
            return Err(size_error());
        }
        if self.block_attr(&table.attr) {
            self.out.put(Held::Cr);
        }
        let mut line = String::new();
        let mut first = true;
        let mut below = |render: &mut Self| {
            if !std::mem::take(&mut first) {
                render.out.put(Held::Cr);
            }
        };
        for index in 0..=rendered.len() {
            if separator && index == head {
                below(self);
                line.push('|');
                for (width, align) in widths.iter().zip(&aligns) {
                    let left = matches!(align, Alignment::AlignLeft | Alignment::AlignCenter);
                    let right = matches!(align, Alignment::AlignRight | Alignment::AlignCenter);
                    let colons = usize::from(left) + usize::from(right);
                    let dashes = if colons > 0 {
                        width + 2 - colons
                    } else {
                        *width
                    };
                    line.push_str(if left { ":" } else { "" });
                    line.extend(std::iter::repeat_n('-', dashes));
                    line.push_str(if right { ":|" } else { "|" });
                }
                self.out.text(&line);
                line.clear();
            }
            let Some(row) = rendered.get(index) else {
                break;
            };
            let mut cells = row.iter().map(|cell| cell.split('\n')).collect::<Vec<_>>();
            let height = row.iter().map(|cell| cell.split('\n').count()).max();
            for _ in 0..height.unwrap_or(1) {
                below(self);
                line.push_str(if columns == 0 { "|  |" } else { "|" });
                for ((cell, width), alignment) in cells.iter_mut().zip(&widths).zip(&aligns) {
                    let value = cell.next().unwrap_or_default();
                    let pad = width.saturating_sub(layout::literal(value).offset());
                    let left = match alignment {
                        Alignment::AlignRight => pad,
                        Alignment::AlignCenter => pad / 2,
                        _ => 0,
                    };
                    line.extend(std::iter::repeat_n(' ', left + 1));
                    line.push_str(value);
                    line.extend(std::iter::repeat_n(' ', pad - left + 1));
                    line.push('|');
                }
                self.out.text(&line);
                line.clear();
            }
        }
        self.caption(table, false, depth)
    }

    fn caption(&mut self, table: &'a Table, chomp: bool, depth: usize) -> Result<()> {
        if table.caption.long.is_empty() {
            return Ok(());
        }
        self.out.put(Held::Blank);
        self.out.text("^ ");
        self.out.put(Held::Nest(2));
        let scope = self.out.open(&[]);
        self.blocks(&table.caption.long, depth + 1)?;
        if chomp {
            self.out.chomp(&scope);
        }
        self.out.close(&scope, true);
        self.out.put(Held::Close);
        Ok(())
    }

    fn list_table(
        &mut self,
        rows: &[Vec<Option<&'a Cell>>],
        head: usize,
        depth: usize,
    ) -> Result<()> {
        // The table is written as a bullet list of rows, each a bullet list
        // of cells, so the markers follow the same alternation as nested
        // bullet lists. Without a header row the first item holds an empty
        // list of cells, which still switches the marker.
        let outer = weavon_data::concat2(&self.bullet.to_string(), " ");
        let saved = self.enter();
        self.out.text("{.table}");
        self.out.put(Held::Cr);
        if head == 0 {
            self.out.text(&outer);
            self.bullet = other_bullet(self.bullet);
        }
        for (index, row) in rows.iter().enumerate() {
            if head == 0 || index > 0 {
                self.out.put(Held::Blank);
            }
            self.out.text(&outer);
            self.out.put(Held::Nest(2));
            let bullet = self.bullet;
            for (index, cell) in row.iter().enumerate() {
                if index > 0 {
                    self.out.put(Held::Blank);
                }
                let blocks = cell.map_or(&[][..], |cell| cell.content.as_slice());
                let gap = if blocks.is_empty() { "" } else { " " };
                self.out
                    .text(&weavon_data::concat2(&bullet.to_string(), gap));
                self.out.put(Held::Nest(2));
                self.blocks(blocks, depth)?;
                self.out.put(Held::Close);
            }
            self.out.put(Held::Close);
            self.bullet = other_bullet(self.bullet);
        }
        self.leave(saved);
        self.bullet = other_bullet(self.bullet);
        Ok(())
    }

    fn row(
        &mut self,
        row: Vec<Option<&'a Cell>>,
        widths: &mut [usize],
        depth: usize,
    ) -> Result<Vec<String>> {
        let mut rendered = Vec::with_capacity(row.len());
        for (cell, column) in row.into_iter().zip(widths) {
            let recording = self.out.begin_tape();
            if let Some([Block::Plain(nodes) | Block::Para(nodes)]) =
                cell.map(|cell| cell.content.as_slice())
            {
                self.inlines(nodes, depth)?;
            }
            let tape = self.out.end_tape(recording);
            *column = (*column).max(widest_line(&tape));
            let text = tape.render_limited_with_stop(None, self.budget, None);
            rendered.push(text.ok_or_else(size_error)?);
            self.out.recycle(tape);
        }
        Ok(rendered)
    }
}

fn complex_cell(cell: &Cell) -> bool {
    match cell.content.as_slice() {
        [] => false,
        [Block::Plain(nodes) | Block::Para(nodes)] => {
            let mut found = false;
            weavon_ast::walk::query_inlines(nodes, |node| {
                found |= matches!(node, Inline::LineBreak);
            });
            found
        }
        _ => true,
    }
}

fn rectangular_rows<'a>(rows: &[&'a Row], columns: usize) -> Vec<Vec<Option<&'a Cell>>> {
    let mut occupied_until = vec![0; columns];
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let mut cells = vec![None; columns];
            let mut column = 0;
            for cell in &row.cells {
                while column < columns && occupied_until.copy_at(column) > index {
                    column += 1;
                }
                if column == columns {
                    break;
                }
                let width = usize::try_from(cell.col_span.max(1)).unwrap_or(usize::MAX);
                let next = column.saturating_add(width).min(columns);
                let height = usize::try_from(cell.row_span.max(1)).unwrap_or(usize::MAX);
                *cells.at_mut(column) = Some(cell);
                occupied_until
                    .get_mut(column..next)
                    .unwrap_or_default()
                    .fill(index.saturating_add(height));
                column = next;
            }
            cells
        })
        .collect()
}
