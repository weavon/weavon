//! The rows of a table, and the page breaks in them and between them.

use super::*;
use crate::display::{Artifact, Saved};
use weavon_ast::slicing::SliceExt as _;

pub(in crate::layout) struct TableRow {
    pub(super) cells: RowLayout,
    pub(super) rule: RowRule,
    pub(super) first: bool,
    pub(super) last: bool,
}

/// The rows that draw again on each page of a table.
#[derive(Clone, Copy)]
pub(in crate::layout) struct Repeat<'a> {
    pub(super) head: &'a [TableRow],
    pub(super) foot: &'a [TableRow],
    /// The height of `foot`.
    pub(super) reserve: f64,
}

impl Repeat<'_> {
    pub(super) const NONE: Self = Self {
        head: &[],
        foot: &[],
        reserve: 0.0,
    };
}

struct LineTops(Vec<Vec<f64>>);

impl LineTops {
    fn of(&self, cell: usize) -> &[f64] {
        self.0.get(cell).map_or(&[], Vec::as_slice)
    }
}

/// The lines of each cell that one page shows.
type Part = Vec<Range<usize>>;

fn lines_of<'l>(cell: &'l CellLayout, part: Option<&Range<usize>>) -> &'l [Line] {
    part.and_then(|part| cell.lines.get(part.clone()))
        .unwrap_or_default()
}

impl Layout<'_, '_> {
    /// Draws one table row. A row that does not fit goes to the next page or
    /// splits between pages, as its rule tells. A row taller than a page
    /// always splits. After each page break, the rows in `repeat` draw again.
    pub(super) fn table_row(
        &mut self,
        row: &TableRow,
        geometry: &TableGeometry<'_>,
        repeat: &Repeat<'_>,
    ) -> Result<()> {
        let page = self.top() - self.bottom() - 2.0 * self.reserved_bottom_pad() - repeat.reserve;
        let mut start = vec![0; row.cells.cells.len()];
        let fits_page = is_whole(row, &self.part(row, geometry, &start, page));
        let fits_page = fits_page && row.rule.least <= page;
        let line = geometry.lh
            + row
                .cells
                .cells
                .iter()
                .map(|cell| cell.pad.y())
                .fold(geometry.pad.y(), f64::max);
        let kept = if fits_page && !row.rule.splits {
            self.row_height(row, geometry).max(row.rule.least)
        } else {
            line
        };
        let mut first = true;
        // After a page break, the row draws at least one line once no earlier
        // note continues, so the loop always ends.
        let mut fresh = false;
        loop {
            let room = self.y - self.content_bottom() - repeat.reserve;
            let mut part = self.part(row, geometry, &start, room);
            let whole = is_whole(row, &part);
            let stuck = is_stuck(row, &part, first);
            let least_fits = row.rule.least <= room + 0.01;
            let stays = if whole { least_fits } else { row.rule.splits };
            let moves = stuck || (first && fits_page && !stays);
            if moves && !fresh && !self.at_fresh_top() {
                self.table_break(geometry, repeat, if first { kept } else { line })?;
                fresh = true;
                continue;
            }
            if stuck {
                for (cell, part) in row.cells.cells.iter().zip(&mut part) {
                    part.end = part.end.max(part.start + 1).min(cell.lines.len());
                }
            }
            let Some(part) = self.admit_row_notes(row, geometry, part, repeat.reserve, fresh)?
            else {
                self.table_break(geometry, repeat, if first { kept } else { line })?;
                fresh = true;
                continue;
            };
            self.table_segment(row, geometry, &part)?;
            if is_whole(row, &part) {
                return Ok(());
            }
            start = part.into_iter().map(|part| part.end).collect();
            first = false;
            self.table_break(geometry, repeat, line)?;
            fresh = true;
        }
    }

    /// The lines from `start` of each cell that fit in the height `room`.
    fn part(
        &self,
        row: &TableRow,
        geometry: &TableGeometry<'_>,
        start: &[usize],
        room: f64,
    ) -> Part {
        let cells = row.cells.cells.iter().zip(start);
        if row.rule.exact {
            return cells.map(|(cell, &from)| from..cell.lines.len()).collect();
        }
        if !geometry.word {
            return cells
                .map(|(cell, &from)| {
                    let room = (room - cell.pad.y()).max(0.0);
                    let count = (room / geometry.lh).floor().max(0.0) as usize;
                    let end = (from + count).min(cell.lines.len());
                    from..end
                })
                .collect();
        }
        cells
            .map(|(cell, &from)| {
                let room = (room - cell.pad.y()).max(0.0);
                let mut used = 0.0;
                let lines = (from..cell.lines.len()).take_while(|&k| {
                    let (above, below) = self.line_space(cell, k, geometry);
                    used += above + below;
                    used <= room + 0.01
                });
                let end = from + lines.count();
                let last = (from..end).last().and_then(|k| cell.boxes.get(k));
                let label_alone = end < cell.lines.len() && last.is_some_and(|line| line.label);
                from..end - usize::from(label_alone)
            })
            .collect()
    }

    /// The space of the line `k` of `cell` above its top edge, and from its
    /// top edge to the next line.
    fn line_space(&self, cell: &CellLayout, k: usize, geometry: &TableGeometry<'_>) -> (f64, f64) {
        let line = cell.line_box(k, geometry.size, geometry.lh);
        let (above, below) = cell.lines.get(k).map_or((0.0, 0.0), |text| {
            text.line_vertical_extra(line.size, line.lh, &self.ts)
        });
        let below = if line.label {
            0.0
        } else {
            line.lh + below.max(0.0) + line.after
        };
        (line.before + above.max(0.0), below)
    }

    /// Returns the start of `part` that stays on this page with room for the
    /// notes that it calls, or `None` when the row must go to the next page.
    /// With `force`, the lines stay unless an earlier note continues on the
    /// next pages.
    fn admit_row_notes(
        &mut self,
        row: &TableRow,
        geometry: &TableGeometry<'_>,
        part: Part,
        reserve: f64,
        force: bool,
    ) -> Result<Option<Part>> {
        let calls_in = |layout: &Self, part: &Part| {
            let mut calls = Vec::new();
            for (cell, part) in row.cells.cells.iter().zip(part) {
                layout.add_note_calls(lines_of(cell, Some(part)), &mut calls);
            }
            calls
        };
        if calls_in(self, &part).is_empty() {
            return Ok(Some(part));
        }
        let count = part.iter().map(Range::len).max().unwrap_or(0);
        for lines in (1..=count).rev() {
            let shorter: Part = part
                .iter()
                .map(|part| part.start..part.end.min(part.start + lines))
                .collect();
            let calls = calls_in(self, &shorter);
            let height = self.segment_metrics(row, geometry, &shorter).1 + reserve;
            if calls.is_empty() || self.reserve_notes(&calls, height, false)? {
                return Ok(Some(shorter));
            }
        }
        if force {
            let calls = calls_in(self, &part);
            let height = self.segment_metrics(row, geometry, &part).1 + reserve;
            if self.reserve_notes(&calls, height, true)? {
                return Ok(Some(part));
            }
        }
        Ok(None)
    }

    /// Draws the foot rows, starts a new page and draws the header rows. The
    /// repeated rows are artifact content, as one copy of them is the document
    /// content. A column that is too short for them and `least` stays empty.
    fn table_break(
        &mut self,
        geometry: &TableGeometry<'_>,
        repeat: &Repeat<'_>,
        least: f64,
    ) -> Result<()> {
        self.repeated_rows(repeat.foot, geometry)?;
        self.new_page()?;
        if self.at_short_top() {
            let rows = repeat.head.iter();
            let head: f64 = rows.map(|row| self.row_height(row, geometry)).sum();
            self.ensure(head + least + repeat.reserve)?;
        }
        self.repeated_rows(repeat.head, geometry)
    }

    pub(super) fn row_height(&self, row: &TableRow, geometry: &TableGeometry<'_>) -> f64 {
        let part: Part = row.cells.cells.iter().map(|c| 0..c.lines.len()).collect();
        self.segment_metrics(row, geometry, &part).1
    }

    /// Draws the lines `part` of the cells of a row, with their fills and
    /// borders.
    fn table_segment(
        &mut self,
        row: &TableRow,
        geometry: &TableGeometry<'_>,
        part: &Part,
    ) -> Result<()> {
        let TableGeometry {
            lefts,
            widths,
            size,
            lh,
            ..
        } = *geometry;
        let top = self.y;
        let (cell_tops, height) = self.segment_metrics(row, geometry, part);
        let table_border = if geometry.table_edges.iter().any(Option::is_some) {
            let table_x = lefts.first().copied().unwrap_or(0.0);
            let table_w: f64 = widths.iter().sum();
            let first_part = part.iter().all(|part| part.start == 0);
            Some((
                [self.shift_x(table_x), top - height, table_w, height],
                row.first && first_part,
                row.last && is_whole(row, part),
            ))
        } else {
            None
        };
        let place = |layout: &Self, col: usize, span: usize| {
            let x = lefts.get(col).copied().unwrap_or(0.0);
            let w: f64 = widths.get(col..col + span).unwrap_or(&[]).iter().sum();
            (x, w, [layout.shift_x(x), top - height, w, height])
        };
        let mut grid = DisplayList::new(self.canvas);
        let mut fills = DisplayList::new(self.canvas);
        let stroke_table = |grid: &mut DisplayList| {
            if let Some((rect, top_edge, bottom_edge)) = table_border {
                stroke_edges(grid, &geometry.table_edges, rect, top_edge, bottom_edge);
            }
        };
        if geometry.collapsed {
            stroke_table(&mut grid);
        }
        for (index, cell) in row.cells.cells.iter().enumerate() {
            let tops = cell_tops.of(index);
            let (cell_x, cell_w, rect) = place(self, cell.col, cell.span);
            if let Some(color) = cell.fill {
                let [x, y, w, h] = rect;
                fill(&mut fills, color, x, y, w, h);
            }
            let from = part.get(index).map_or(0, |part| part.start);
            let lines = lines_of(cell, part.get(index));
            let used = (lines.len().checked_sub(1))
                .and_then(|last| Some((tops.get(last)?, cell.line_box(from + last, size, lh))))
                .map_or(cell.pad.top, |(offset, line)| offset + line.lh + line.after);
            let free = height - cell.pad.bottom - used;
            let clip = row.rule.exact && free < -0.01;
            if clip {
                self.clip(Some(rect));
            }
            let drop = cell.valign * free.max(0.0);
            if cell.elem == REPEATED {
                self.tags.begin_artifact(Artifact::Layout);
            }
            self.tags.push(cell.elem);
            for (offset, line) in lines.iter().enumerate() {
                let line_top = tops
                    .get(offset)
                    .map_or(top - cell.pad.top - offset as f64 * lh, |offset| {
                        top - offset
                    });
                let line_box = cell.line_box(from + offset, size, lh);
                self.draw_line(
                    line,
                    cell_x + cell.pad.start + line_box.start,
                    cell_w - cell.pad.x() - line_box.start - line_box.end,
                    line_top - drop,
                    line_box.lh,
                    line_box.size,
                    line_box.align,
                );
            }
            self.tags.end();
            if cell.elem == REPEATED {
                self.tags.end_artifact();
            }
            if clip {
                self.clip(None);
            }
            let whole = cell.row_span <= 1;
            match &cell.edges {
                Some(edges) => stroke_edges(&mut grid, edges, rect, true, whole),
                None if whole => {
                    let [x, y, w, h] = rect;
                    stroke_rect(&mut grid, GRID, x, y, w, h);
                }
                None => {
                    let [x, y, w, h] = rect;
                    stroke_cell_edges(&mut grid, GRID, x, y, w, h, true, false);
                }
            }
        }
        for gap in &row.cells.spanned_gaps {
            let (_, _, rect) = place(self, gap.col, gap.col_span);
            let [x, y, w, h] = rect;
            if let Some(color) = gap.fill {
                fill(&mut fills, color, x, y, w, h);
            }
            match &gap.edges {
                Some(edges) => stroke_edges(&mut grid, edges, rect, false, gap.rows_left == 1),
                None => stroke_cell_edges(&mut grid, GRID, x, y, w, h, false, gap.rows_left == 1),
            }
        }
        if geometry.table_edges.iter().any(Option::is_some) && !geometry.collapsed {
            stroke_table(&mut grid);
        }
        if !fills.is_empty() {
            let z = self.frame_z + self.frames.len() + 1;
            self.bg(z).append(fills);
        }
        self.fg(Mark::Artifact).append(grid);
        self.y -= height;
        self.check_size()
    }

    /// Starts or ends the clip of the page content to a rectangle.
    fn clip(&mut self, rect: Option<[f64; 4]>) {
        let page = self.pages.at_mut(self.page);
        self.tags.close(&mut page.fg);
        page.fg.push(match rect {
            Some([x, y, w, h]) => DrawOp::Save(Saved::Clip([x + self.col_dx, y, w, h].into())),
            None => DrawOp::Restore,
        });
    }

    fn segment_metrics(
        &self,
        row: &TableRow,
        geometry: &TableGeometry<'_>,
        part: &Part,
    ) -> (LineTops, f64) {
        let TableGeometry { size, lh, .. } = *geometry;
        let cells = || row.cells.cells.iter().zip(part);
        if geometry.word {
            let mut height: f64 = 0.0;
            let tops = cells()
                .map(|(cell, part)| {
                    let mut cursor = cell.pad.top;
                    let tops = part.clone().map(|k| {
                        let (above, below) = self.line_space(cell, k, geometry);
                        let top = cursor + above;
                        cursor = top + below;
                        top
                    });
                    let tops = tops.collect();
                    height = height.max(cursor + cell.pad.bottom);
                    tops
                })
                .collect();
            let first = part.iter().all(|part| part.start == 0);
            if row.rule.exact {
                height = row.rule.least;
            } else if first && is_whole(row, part) {
                height = height.max(row.rule.least);
            }
            return (LineTops(tops), height);
        }
        let line_count = part.iter().map(Range::len).max().unwrap_or(0).max(1);
        let mut line_above = vec![0.0f64; line_count];
        let mut line_below = vec![0.0f64; line_count];
        for (cell, part) in cells() {
            for (offset, line) in lines_of(cell, Some(part)).iter().enumerate() {
                let (above, below) = line.line_vertical_extra(size, lh, &self.ts);
                if let Some(slot) = line_above.get_mut(offset) {
                    *slot = slot.max(above.max(0.0));
                }
                if let Some(slot) = line_below.get_mut(offset) {
                    *slot = slot.max(below.max(0.0));
                }
            }
        }
        let mut line_offsets = Vec::with_capacity(line_count);
        let mut cursor = 0.0;
        for (above, below) in line_above.iter().zip(&line_below) {
            cursor += above;
            line_offsets.push(cursor);
            cursor += lh + below;
        }
        let mut height: f64 = 0.0;
        let tops = cells()
            .map(|(cell, _)| {
                height = height
                    .max(cell.pad.top + cursor + cell.pad.bottom)
                    .max(line_count as f64 * lh + cell.pad.y());
                line_offsets
                    .iter()
                    .map(|offset| offset + cell.pad.top)
                    .collect()
            })
            .collect();
        (LineTops(tops), height)
    }

    fn repeated_rows(&mut self, rows: &[TableRow], geometry: &TableGeometry<'_>) -> Result<()> {
        self.tags.begin_artifact(Artifact::Layout);
        let result = rows.iter().try_for_each(|row| {
            let part: Part = row.cells.cells.iter().map(|c| 0..c.lines.len()).collect();
            self.table_segment(row, geometry, &part)
        });
        self.tags.end_artifact();
        result
    }
}

/// The part shows the last line of each cell.
fn is_whole(row: &TableRow, part: &Part) -> bool {
    let mut cells = row.cells.cells.iter().zip(part);
    cells.all(|(cell, part)| part.end >= cell.lines.len())
}

/// A cell of a row that starts has no line in `part`, or no cell of a row
/// that continues has one.
fn is_stuck(row: &TableRow, part: &Part, first: bool) -> bool {
    let cells = row.cells.cells.iter().zip(part);
    let mut open = cells
        .filter(|(cell, part)| part.start < cell.lines.len())
        .map(|(_, part)| part.is_empty())
        .peekable();
    open.peek().is_some()
        && if first {
            open.any(|e| e)
        } else {
            open.all(|e| e)
        }
}
