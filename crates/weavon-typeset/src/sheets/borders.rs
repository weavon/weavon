use std::ops::Range;

use weavon_ast::{SortCold as _, SortColdFn as _};
use weavon_scene::{
    BasicBorder, Border, CellRange, ColIx, ColorRef, GridIndex as _, RowIx, SheetBorders,
};

use super::contents::indexes_of;
use super::pane::Pane;
use super::side::Side;
use super::strips::{MergeStyle, Strips};
use super::style;
use super::table::Indexes;
use super::track::Track;
use super::work::{LINE, PATH, Work};
use crate::PdfResult as Result;
use crate::slides::stage::{Stage, points};

struct Edge {
    line: u32,
    cell_is_after: bool,
    at: Range<u32>,
    border: Border,
}

pub(super) fn draw(stage: &mut Stage, pane: &Pane, work: &mut Work) -> Result<()> {
    // The cells around the pane share a line with its outer cells.
    let around_rows = pane.rows.with_neighbors(|i| RowIx::new(i).is_some());
    let around_cols = pane.cols.with_neighbors(|i| ColIx::new(i).is_some());
    let bounds = (around_rows.bounds(), around_cols.bounds());
    let mut strips = Strips::new(
        stage.context,
        stage.scene,
        pane.contents,
        bounds,
        MergeStyle::OwnOrFirstCell,
        work,
    )?;
    let (mut across, mut down) = (Vec::new(), Vec::new());
    let mut diagonals: Vec<(Border, [f64; 4])> = Vec::new();
    while let Some((rows, parts)) = strips.next(stage.context, work)? {
        for part in parts {
            let Some(style) = part.style.filter(|style| style::has_borders(style)) else {
                continue;
            };
            let b = &style.borders;
            let row_lines = Lines::of(
                &pane.rows,
                &rows,
                part.merge.map(|merge| indexes_of(merge.rows)),
            );
            let col_lines = Lines::of(
                &pane.cols,
                &part.cols,
                part.merge.map(|merge| indexes_of(merge.cols)),
            );
            let shown_rows = pane.rows.shown.trim(&rows);
            let shown_cols = pane.cols.shown.trim(&part.cols);
            if let Some(cols) = shown_cols.clone() {
                work.charge(stage.context, 2 * LINE * row_lines.count(&around_rows))?;
                row_lines.put(
                    &mut across,
                    (&pane.rows, &around_rows),
                    &cols,
                    (b.top, b.bottom),
                );
            }
            if let Some(rows) = shown_rows.clone() {
                work.charge(stage.context, 2 * LINE * col_lines.count(&around_cols))?;
                col_lines.put(
                    &mut down,
                    (&pane.cols, &around_cols),
                    &rows,
                    (b.start, b.end),
                );
            }
            if (b.diagonal_down.is_some() || b.diagonal_up.is_some())
                && shown_rows.is_some()
                && shown_cols.is_some()
            {
                for row in pane.rows.shown.each(&row_lines.before) {
                    for col in pane.cols.shown.each(&col_lines.before) {
                        work.charge(stage.context, 2 * LINE)?;
                        push_diagonal_lines(&mut diagonals, pane, part.merge, (row, col), b);
                    }
                }
            }
        }
    }
    let mut draw = |stage: &mut Stage, mut border: Border, line: [f64; 4]| -> Result<()> {
        if pane.contents.sheet.page.black_and_white {
            border.color = ColorRef::Auto;
        }
        work.draw(stage.context, line_work(&border, line, pane.scale))?;
        stage.border(&border, line, pane.scale);
        Ok(())
    };
    let (from, to) = (pane.from, pane.end());
    let across_lines = lines_of(&pane.rows);
    for Edge {
        line, at, border, ..
    } in join_heavier(across, pane.cols.track)
    {
        let y = pane.rows.track.start(line);
        if across_lines.contains(&line) && y >= from.1 - 0.01 && y <= to.1 + 0.01 {
            let (x1, x2) = pane.cols.edges(&at);
            let area = pane.place((x1.max(from.0), x2.min(to.0)), (y, y));
            if area.w > 0.0 {
                draw(stage, border, [area.x, area.y, area.right(), area.y])?;
            }
        }
    }
    let down_lines = lines_of(&pane.cols);
    for Edge {
        line, at, border, ..
    } in join_heavier(down, pane.rows.track)
    {
        let x = pane.cols.track.start(line);
        if down_lines.contains(&line) && x >= from.0 - 0.01 && x <= to.0 + 0.01 {
            let (y1, y2) = pane.rows.edges(&at);
            let area = pane.place((x, x), (y1.max(from.1), y2.min(to.1)));
            if area.h > 0.0 {
                draw(stage, border, [area.x, area.y, area.x, area.bottom()])?;
            }
        }
    }
    for (border, line) in diagonals {
        draw(stage, border, line)?;
    }
    Ok(())
}

fn lines_of(side: &Side) -> std::ops::RangeInclusive<u32> {
    let Range { start, end } = side.shown.bounds();
    start..=side.track.next_shown(end.saturating_sub(1))
}

struct Lines {
    before: Range<u32>,
    after: Range<u32>,
}

impl Lines {
    fn of(side: &Side, part: &Range<u32>, merge: Option<Range<u32>>) -> Self {
        let Some(merge) = merge else {
            return Self {
                before: part.clone(),
                after: part.clone(),
            };
        };
        let only = |index: Option<u32>| match index {
            Some(index) if part.contains(&index) => index..index + 1,
            _ => 0..0,
        };
        Self {
            before: only(side.track.first_shown(merge.start)),
            after: only(side.track.last_shown(merge.end - 1)),
        }
    }

    fn count(&self, around: &Indexes) -> usize {
        (around.count(&self.before) + around.count(&self.after)) as usize
    }

    fn put(
        &self,
        out: &mut Vec<Edge>,
        (side, around): (&Side, &Indexes),
        at: &Range<u32>,
        (before, after): (Option<Border>, Option<Border>),
    ) {
        let edge = |line, cell_is_after, border| Edge {
            line,
            cell_is_after,
            at: at.clone(),
            border,
        };
        if let Some(border) = before {
            let lines = around.each(&self.before);
            out.extend(lines.map(|index| edge(index, true, border)));
        }
        if let Some(border) = after {
            let lines = around.each(&self.after);
            out.extend(lines.map(|index| edge(side.track.next_shown(index), false, border)));
        }
    }
}

fn push_diagonal_lines(
    out: &mut Vec<(Border, [f64; 4])>,
    pane: &Pane,
    merge: Option<&CellRange>,
    (row, col): (u32, u32),
    borders: &SheetBorders,
) {
    let area = match merge {
        Some(merge) => pane.area_of(&indexes_of(merge.rows), &indexes_of(merge.cols)),
        None => pane.area_of(&(row..row + 1), &(col..col + 1)),
    };
    let (x1, y1, x2, y2) = (area.x, area.y, area.right(), area.bottom());
    if let Some(border) = borders.diagonal_down {
        out.push((border, [x1, y1, x2, y2]));
    }
    if let Some(border) = borders.diagonal_up {
        out.push((border, [x1, y2, x2, y1]));
    }
}

fn line_work(border: &Border, [x1, y1, x2, y2]: [f64; 4], scale: f64) -> usize {
    let width = (points(border.width) * scale).clamp(0.2, 12.0);
    let widths = (x2 - x1).hypot(y2 - y1) / width;
    let lines = match border.style.basic() {
        BasicBorder::Solid => 1.0,
        BasicBorder::Double => 2.0,
        BasicBorder::Dotted => widths / 2.0,
        BasicBorder::Dashed => widths / 4.8,
    };
    PATH + LINE * lines.clamp(1.0, 2000.0).ceil() as usize
}

fn join_heavier(mut edges: Vec<Edge>, track: &Track) -> Vec<Edge> {
    edges.sort_cold_fn(|a, b| {
        (a.line, a.cell_is_after, a.at.start).cmp(&(b.line, b.cell_is_after, b.at.start))
    });
    let mut out: Vec<Edge> = Vec::with_capacity(edges.len());
    for edges in edges.chunk_by(|a, b| a.line == b.line) {
        let (before, after) = edges.split_at(edges.partition_point(|edge| !edge.cell_is_after));
        let mut cuts: Vec<u32> = Vec::with_capacity(edges.len() * 2);
        for edge in edges {
            cuts.push(edge.at.start);
            cuts.push(edge.at.end);
        }
        cuts.sort_cold();
        cuts.dedup();
        let (mut before, mut after) = (before.iter().peekable(), after.iter().peekable());
        let mut cuts = cuts.into_iter().peekable();
        while let Some(start) = cuts.next()
            && let Some(&end) = cuts.peek()
        {
            while before.next_if(|edge| edge.at.end <= start).is_some() {}
            while after.next_if(|edge| edge.at.end <= start).is_some() {}
            let first = before.peek().filter(|edge| edge.at.start <= start);
            let second = after.peek().filter(|edge| edge.at.start <= start);
            let edge = match (first, second) {
                (Some(first), Some(second))
                    if style::weight(&second.border) > style::weight(&first.border) =>
                {
                    second
                }
                (Some(edge), _) | (None, Some(edge)) => edge,
                (None, None) => continue,
            };
            match out.last_mut() {
                Some(last)
                    if last.line == edge.line
                        && last.border == edge.border
                        && (last.at.end == start || track.next_shown(last.at.end - 1) == start) =>
                {
                    last.at.end = end;
                }
                _ => out.push(Edge {
                    line: edge.line,
                    cell_is_after: edge.cell_is_after,
                    at: start..end,
                    border: edge.border,
                }),
            }
        }
    }
    out
}
