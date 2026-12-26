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
/// A span stops at the last free column and at the last row, so the size of the grid does not
/// come from the spans. A cell with no free slot is dropped.
fn layout_section<'a>(
    rows: &'a [Row],
    columns: usize,
    remaining_cells: &mut usize,
) -> Result<Vec<Vec<GridSlot<'a>>>> {
    for row in rows {
        charge_cells(columns.saturating_sub(row.cells.len()), remaining_cells)?;
    }
    let mut grid = vec![vec![GridSlot::Padding; columns]; rows.len()];
    for (r, row) in rows.iter().enumerate() {
        let Some((slots, below)) = grid[r..].split_first_mut() else {
            break;
        };
        let mut start = 0;
        for cell in &row.cells {
            let taken = slots[start..]
                .iter()
                .take_while(|slot| !matches!(slot, GridSlot::Padding));
            start += taken.count();
            let col_span = slots[start..]
                .iter()
                .take(cell.col_span.max(1) as usize)
                .take_while(|slot| matches!(slot, GridSlot::Padding))
                .count();
            if col_span == 0 {
                break;
            }
            let end = start + col_span;
            slots[start..end].fill(GridSlot::HSpan);
            slots[start] = GridSlot::Cell { cell, col_span };
            for row in below.iter_mut().take(cell.row_span.max(1) as usize - 1) {
                row[start..end].fill(GridSlot::HSpan);
                row[start] = GridSlot::VSpan;
            }
            start = end;
        }
    }
    Ok(grid)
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
        if !spec.is_empty() {
            spec.push(' ');
        }
        match slot {
            GridSlot::HSpan => spec.push('s'),
            GridSlot::VSpan => spec.push('^'),
            GridSlot::Cell { .. } | GridSlot::Padding => {
                let align = table
                    .col_specs
                    .get(c)
                    .map_or(Alignment::AlignDefault, |col| col.align);
                spec.push(match align {
                    Alignment::AlignCenter => 'c',
                    Alignment::AlignRight => 'r',
                    _ => 'l',
                });
                if is_head {
                    spec.push('b');
                }
                let width = widths.get(c).copied().unwrap_or(0.0);
                if fixed && (width > 0.0 || !ms) {
                    spec.push_str(&format!("w({width:.1}n)"));
                }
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

        let body_parts = table
            .bodies
            .iter()
            .flat_map(|body| [&body.head, &body.body])
            .chain([&table.foot.rows]);
        let mut columns = table.col_specs.len();
        if self.ctx.compat_mode().is_native() {
            // Native mode adds columns for the cells that Pandoc drops.
            let rows = body_parts.clone().flatten().chain(&table.head.rows);
            columns = rows.fold(columns, |columns, row| columns.max(row.cells.len()));
            widths.resize(columns, 0.0);
        }
        let mut sections = Vec::new();
        let head = layout_section(&table.head.rows, columns, &mut self.cells)?;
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
        for part in body_parts {
            sections.push(SectionGrid {
                is_head: false,
                rows: layout_section(part, columns, &mut self.cells)?,
            });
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
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push(match col.align {
                    Alignment::AlignCenter => 'c',
                    Alignment::AlignRight => 'r',
                    _ => 'l',
                });
                let width = widths.get(c).copied().unwrap_or(0.0);
                if fixed && (width > 0.0 || !ms) {
                    line.push_str(&format!("w({width:.1}n)"));
                }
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
        self.below(start, |out| out.text(&caption, Breaks::Lines))?;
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
                        self.line(start, &format!(".nr LL {width:.1}n"));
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
                        self.line(start, &format!(".nr LL {width:.1}n"));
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
                    self.below(start, |out| out.text(text, Breaks::Sentences))?;
                }
                Block::Para(text) if prev_para_or_plain => {
                    self.line(start, ".sp");
                    self.below(start, |out| out.text(text, Breaks::Sentences))?;
                }
                _ => {
                    self.below(start, |out| out.block(block, after_header))?;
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
