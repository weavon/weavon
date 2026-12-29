use crate::CrateResult as Result;
use weavon_ast::{Alignment, Block, Cell, ColWidth, Row, Table};

use crate::escape::charge_cells;

use super::{Breaks, Font, Format, Renderer};

const MAX_WIDTH_IN_LINES: f64 = 1e6;

#[derive(Clone)]
enum GridSlot<'a> {
    Cell { cell: &'a Cell, col_span: usize },
    Padding,
    HSpan,
    VSpan,
}

struct SectionGrid<'a> {
    is_head: bool,
    rows: Vec<Vec<GridSlot<'a>>>,
}

/// Puts each cell in the next free slot of its row.
///
/// A span stops at the last column and at the last row, so a declared span does not set the size
/// of the grid. A cell with no free slot is dropped. The second result is the largest number of
/// cells that one row drops. With `keep_cells`, a span also stops where a later cell needs the
/// slot, so no cell is dropped when `columns` is at least the number of cells in each row.
fn layout_section<'a>(
    rows: &'a [Row],
    columns: usize,
    keep_cells: bool,
    remaining_cells: &mut usize,
) -> Result<(Vec<Vec<GridSlot<'a>>>, usize)> {
    // The slots of each row that spans can take.
    let mut spare = Vec::with_capacity(rows.len());
    for row in rows {
        let padding = columns.saturating_sub(row.cells.len());
        charge_cells(padding, remaining_cells)?;
        spare.push(if keep_cells { padding } else { usize::MAX });
    }
    let mut grid = vec![vec![GridSlot::Padding; columns]; rows.len()];
    let mut dropped = 0;
    for (r, row) in rows.iter().enumerate() {
        let (Some((slots, below)), Some((spare, spare_below))) =
            (grid[r..].split_first_mut(), spare[r..].split_first_mut())
        else {
            break;
        };
        let mut start = 0;
        for (c, cell) in row.cells.iter().enumerate() {
            let taken = slots[start..]
                .iter()
                .take_while(|slot| !matches!(slot, GridSlot::Padding));
            start += taken.count();
            if start == columns {
                dropped = dropped.max(row.cells.len() - c);
                break;
            }
            let rows_below = spare_below
                .iter()
                .take(cell.row_span.max(1) as usize - 1)
                .take_while(|spare| **spare > 0)
                .count();
            let spare_below = &mut spare_below[..rows_below];
            let limit = spare.saturating_add(1).min(cell.col_span.max(1) as usize);
            let limit = spare_below.iter().fold(limit, |a, b| a.min(*b));
            let col_span = slots[start..]
                .iter()
                .take(limit)
                .take_while(|slot| matches!(slot, GridSlot::Padding))
                .count();
            *spare -= col_span - 1;
            for spare in spare_below {
                *spare -= col_span;
            }
            let end = start + col_span;
            slots[start..end].fill(GridSlot::HSpan);
            slots[start] = GridSlot::Cell { cell, col_span };
            for row in &mut below[..rows_below] {
                row[start..end].fill(GridSlot::HSpan);
                row[start] = GridSlot::VSpan;
            }
            start = end;
        }
    }
    Ok((grid, dropped))
}

/// Returns the sections of a table and the largest number of cells that one row drops.
fn layout_table<'a>(
    table: &'a Table,
    columns: usize,
    keep_cells: bool,
    remaining_cells: &mut usize,
) -> Result<(Vec<SectionGrid<'a>>, usize)> {
    let mut dropped = 0;
    let mut layout = |rows| {
        let (grid, count) = layout_section(rows, columns, keep_cells, remaining_cells)?;
        dropped = dropped.max(count);
        Result::Ok(grid)
    };
    let mut sections = Vec::new();
    let head = layout(&table.head.rows)?;
    let head_has_text = head
        .iter()
        .flatten()
        .any(|slot| matches!(slot, GridSlot::Cell { cell, .. } if !cell.content.is_empty()));
    if head_has_text {
        sections.push(SectionGrid {
            is_head: true,
            rows: head,
        });
    }
    let body_parts = table
        .bodies
        .iter()
        .flat_map(|body| [&body.head, &body.body])
        .chain([&table.foot.rows]);
    for part in body_parts {
        sections.push(SectionGrid {
            is_head: false,
            rows: layout(part)?,
        });
    }
    Ok((sections, dropped))
}

fn push_tenths(out: &mut String, width: f64, prefix: &str, suffix: &str) {
    out.push_str(prefix);
    let tenths = (width * 10.0).round_ties_even();
    let tenths = if tenths <= 0.0 { 0u64 } else { tenths as u64 };
    weavon_data::push_u64(out, tenths / 10);
    out.push('.');
    out.push(char::from(b'0' + (tenths % 10) as u8));
    out.push_str(suffix);
}

fn push_col_spec(
    spec: &mut String,
    align: Alignment,
    is_head: bool,
    width: f64,
    fixed: bool,
    ms: bool,
) {
    if !spec.is_empty() {
        spec.push(' ');
    }
    spec.push(match align {
        Alignment::AlignCenter => 'c',
        Alignment::AlignRight => 'r',
        _ => 'l',
    });
    if is_head {
        spec.push('b');
    }
    if fixed && (width > 0.0 || !ms) {
        push_tenths(spec, width, "w(", "n)");
    }
}

fn format_row(
    row: &[GridSlot<'_>],
    is_head: bool,
    table: &Table,
    widths: &[f64],
    fixed: bool,
    ms: bool,
) -> String {
    let mut spec = String::new();
    for (c, slot) in row.iter().enumerate() {
        match slot {
            GridSlot::HSpan => {
                if !spec.is_empty() {
                    spec.push(' ');
                }
                spec.push('s');
            }
            GridSlot::VSpan => {
                if !spec.is_empty() {
                    spec.push(' ');
                }
                spec.push('^');
            }
            GridSlot::Cell { .. } | GridSlot::Padding => {
                let align = table
                    .col_specs
                    .get(c)
                    .map_or(Alignment::AlignDefault, |col| col.align);
                let width = widths.get(c).copied().unwrap_or(0.0);
                push_col_spec(&mut spec, align, is_head, width, fixed, ms);
            }
        }
    }
    spec
}

impl Renderer<'_> {
    pub(super) fn write_table(&mut self, table: &Table) -> Result<()> {
        let start = self.out.mark();
        self.table = true;
        let ms = self.format == Format::Ms;
        let mut widths = table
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

        let mut columns = table.col_specs.len();
        let budget = self.cells;
        let (mut sections, dropped) = layout_table(table, columns, false, &mut self.cells)?;
        if dropped > 0 && self.ctx.compat_mode().is_native() {
            self.cells = budget;
            columns += dropped;
            (sections, _) = layout_table(table, columns, true, &mut self.cells)?;
            widths.resize(columns, 0.0);
        }

        let mut format_lines = Vec::new();
        if columns > 0 {
            for section in &sections {
                for row in &section.rows {
                    format_lines.push(format_row(row, section.is_head, table, &widths, fixed, ms));
                }
            }
            while format_lines.len() >= 2
                && format_lines[format_lines.len() - 1] == format_lines[format_lines.len() - 2]
            {
                format_lines.pop();
            }
        }
        let formats = if format_lines.is_empty() {
            let mut line = String::new();
            for (c, col) in table.col_specs.iter().enumerate() {
                let width = widths.get(c).copied().unwrap_or(0.0);
                push_col_spec(&mut line, col.align, false, width, fixed, ms);
            }
            line.push('.');
            line
        } else {
            let mut joined = format_lines.join("\n");
            joined.push('.');
            joined
        };

        let caption = self.flattened(&table.caption.long)?;
        self.put(".PP");
        below!(self, start, self.text(&caption, Breaks::Lines))?;
        if ms {
            self.line(start, ".na");
            if fixed {
                self.line(start, ".nr LLold \\n[LL]");
            }
        }
        self.line(
            start,
            if ms {
                ".TS\ndelim(@@) tab(\t);"
            } else {
                ".TS\ntab(@);"
            },
        );
        self.line(start, &formats);

        if columns > 0 {
            for section in &sections {
                let limits = ms && fixed && !section.is_head;
                let outer_font = self.heading_font;
                if section.is_head {
                    self.heading_font = Font::BOLD;
                }
                for row in &section.rows {
                    self.cr();
                    self.emit_row(row, &widths, limits)?;
                }
                self.heading_font = outer_font;
                if section.is_head {
                    self.line(start, "_");
                }
            }
        }
        self.line(start, ".TE");
        if ms {
            if fixed {
                self.line(start, ".nr LL \\n[LLold]");
            }
            self.line(start, ".ad");
        }
        Ok(())
    }

    fn charge_cell(&mut self) -> Result<()> {
        self.ctx.check_deadline()?;
        let left = self.cell_bytes_left.checked_sub("T{\nT}\n".len());
        self.cell_bytes_left = left.ok_or_else(super::too_long)?;
        Ok(())
    }

    fn emit_row(&mut self, row: &[GridSlot<'_>], widths: &[f64], fixed: bool) -> Result<()> {
        let ms = self.format == Format::Ms;
        let mut emitted = 0usize;
        for (c, slot) in row.iter().enumerate() {
            if matches!(slot, GridSlot::HSpan) {
                continue;
            }
            if emitted > 0 {
                self.put(if ms { "\t" } else { "@" });
            }
            emitted += 1;
            match slot {
                GridSlot::VSpan => {}
                GridSlot::Padding => {
                    self.charge_cell()?;
                    let start = self.out.mark();
                    self.put("T{");
                    if fixed {
                        let width = widths.get(c).copied().unwrap_or(0.0);
                        let mut ll = String::new();
                        push_tenths(&mut ll, width, ".nr LL ", "n");
                        self.line(start, &ll);
                    }
                    self.line(start, "T}");
                }
                GridSlot::Cell { cell, col_span } => {
                    self.charge_cell()?;
                    let start = self.out.mark();
                    self.put("T{");
                    if fixed {
                        let end = c.saturating_add(*col_span).min(widths.len());
                        let width: f64 = widths[c..end].iter().sum();
                        let mut ll = String::new();
                        push_tenths(&mut ll, width, ".nr LL ", "n");
                        self.line(start, &ll);
                    }
                    if ms {
                        self.blocks(&cell.content, start)?;
                    } else {
                        self.man_cell_blocks(&cell.content, start)?;
                    }
                    self.line(start, "T}");
                }
                GridSlot::HSpan => unreachable!(),
            }
        }
        Ok(())
    }

    fn man_cell_blocks(&mut self, blocks: &[Block], start: weavon_layout::Mark) -> Result<()> {
        let Some(first) = blocks.first() else {
            return Ok(());
        };
        let starts_para = matches!(first, Block::Para(_) | Block::Plain(_));
        if !starts_para {
            self.line(start, ".PD 0");
        }
        let mut prev_para_or_plain = false;
        let mut after_header = false;
        for (i, block) in blocks.iter().enumerate() {
            match block {
                Block::Para(text) if i == 0 => {
                    below!(self, start, self.text(text, Breaks::Sentences))?;
                }
                Block::Para(text) if prev_para_or_plain => {
                    self.line(start, ".sp");
                    below!(self, start, self.text(text, Breaks::Sentences))?;
                }
                _ => {
                    below!(self, start, self.block(block, after_header))?;
                }
            }
            prev_para_or_plain = matches!(block, Block::Para(_) | Block::Plain(_));
            after_header = matches!(block, Block::Header(_));
        }
        if !starts_para {
            self.line(start, ".PD");
        }
        Ok(())
    }
}
