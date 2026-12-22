use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Alignment, ColWidth, Row, Table};
use weavon_layout::{Doc, literal};

use crate::escape::charge_cells;

use super::{Breaks, Format, Renderer};

const MAX_WIDTH_IN_LINES: f64 = 1e6;

impl Renderer<'_> {
    pub(super) fn write_table(&mut self, table: &Table) -> Result<Doc> {
        self.table = true;
        let ms = self.format == Format::Ms;
        let widths = table
            .col_specs
            .iter()
            .map(|col| match col.width {
                ColWidth::ColWidth(width) if width.is_finite() && width > 0.0 => {
                    width.min(MAX_WIDTH_IN_LINES) * 70.0
                }
                _ => 0.0,
            })
            .collect::<Vec<_>>();
        let fixed = widths.iter().any(|width| *width > 0.0);
        let mut columns = String::new();
        for (col, width) in table.col_specs.iter().zip(&widths) {
            if !columns.is_empty() {
                columns.push(' ');
            }
            columns.push(match col.align {
                Alignment::AlignCenter => 'c',
                Alignment::AlignRight => 'r',
                _ => 'l',
            });
            if fixed && (*width > 0.0 || !ms) {
                columns.push_str(&format!("w({width:.1}n)"));
            }
        }
        columns.push('.');
        let caption = self.flattened(&table.caption.long)?;
        let mut out = literal(".PP").above(self.text(&caption, Breaks::Lines)?);
        if ms {
            out = out.above(literal(".na"));
            if fixed {
                out = out.above(literal(".nr LLold \\n[LL]"));
            }
        }
        out = out
            .above(literal(if ms {
                ".TS\ndelim(@@) tab(\t);"
            } else {
                ".TS\ntab(@);"
            }))
            .above(literal(columns));
        let bodies = table
            .bodies
            .iter()
            .flat_map(|body| [&body.head, &body.body]);
        let mut occupancy = vec![0; widths.len()];
        for (part, rows) in std::iter::once(&table.head.rows)
            .chain(bodies)
            .chain([&table.foot.rows])
            .enumerate()
        {
            occupancy.fill(0);
            for (index, row) in rows.iter().enumerate() {
                let heading = part == 0 && index == 0;
                let limits = ms && fixed && !heading;
                let bytes_left = self.cell_bytes_left;
                let cells = self.row(row, &widths, limits, &mut occupancy, index)?;
                if !heading {
                    out = out.above(cells);
                } else if row
                    .cells
                    .iter()
                    .take(widths.len())
                    .any(|cell| !cell.content.is_empty())
                {
                    out = out.above(cells).above(literal("_"));
                } else {
                    self.cell_bytes_left = bytes_left;
                }
            }
        }
        out = out.above(literal(".TE"));
        if ms {
            if fixed {
                out = out.above(literal(".nr LL \\n[LLold]"));
            }
            out = out.above(literal(".ad"));
        }
        Ok(out)
    }

    fn charge_cell(&mut self) -> Result<()> {
        self.ctx.check_deadline()?;
        let left = self.cell_bytes_left.checked_sub("T{\nT}\n".len());
        self.cell_bytes_left = left.ok_or_else(super::too_long)?;
        Ok(())
    }

    fn row(
        &mut self,
        row: &Row,
        widths: &[f64],
        fixed: bool,
        occupancy: &mut [usize],
        row_index: usize,
    ) -> Result<Doc> {
        charge_cells(
            widths.len().saturating_sub(row.cells.len()),
            &mut self.cells,
        )?;
        if widths.is_empty() {
            self.charge_cell()?;
            return Ok(literal("T{\nT}"));
        }
        let mut cells = row.cells.iter();
        let mut out = Doc::default();
        for (index, width) in widths.iter().enumerate() {
            self.charge_cell()?;
            if index > 0 {
                out += literal(if self.format == Format::Ms { "\t" } else { "@" });
            }
            let mut cell_doc = literal("T{");
            if fixed {
                cell_doc = cell_doc.above(literal(format!(".nr LL {width:.1}n")));
            }
            if occupancy.copy_at(index) <= row_index
                && let Some(cell) = cells.next()
            {
                let end = index
                    .saturating_add(cell.col_span.max(1) as usize)
                    .min(widths.len());
                occupancy
                    .get_mut(index..end)
                    .unwrap_or_default()
                    .fill(row_index.saturating_add(cell.row_span.max(1) as usize));
                cell_doc = cell_doc.above(self.block_doc(&cell.content)?);
            }
            out += cell_doc.above(literal("T}"));
        }
        Ok(out)
    }
}
