//! The cells of one page, with their fills, their borders and their tags.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use weavon_scene::{
    Border, CellHAlign, CellPos, CellRange, CellValue, ColIx, ColorRef, DataBar, Fill, Fraction,
    Gradient, GradientPath, GradientStop, GradientStops, GridIndex, Paint, RowIx, SheetCell,
    SheetSection, SheetStyle,
};

use super::cells::{self, Place};
use super::icon;
use super::style::{self, Styles};
use super::track::{Band, Track};
use super::{HEADING_SIZE, RangePlan, SheetPlan};
use crate::PdfResult as Result;
use crate::display::Pen;
use crate::font::Rgb;
use crate::layout::Align;
use crate::slides::paint::fill_area;
use crate::slides::stage::{Area, Stage, WHITE, part};
use crate::slides::text::{self, Para, Piece, Tagging};
use crate::tags::{Attributes, HeaderScope, Mark};

/// The most cells of a page that get a structure element without a text.
const MAX_EMPTY_CELLS: usize = 20_000;
const GRIDLINE: Rgb = [0.75; 3];

/// The part of a page that shows a block of cells: the repeated titles, or
/// the cells of the page.
pub(super) struct Pane<'a> {
    pub(super) sheet: &'a SheetSection,
    pub(super) links: &'a HashMap<CellPos, usize>,
    pub(super) scale: f64,
    /// The area on the page.
    pub(super) area: Area,
    cols: &'a Track,
    rows: &'a Track,
    /// The positions of the first column and the first row of the area.
    from: (f64, f64),
    /// The columns and the rows with a part in the area.
    col_range: Range<u32>,
    row_range: Range<u32>,
    /// The left and the right edge of all cells of the page, for a sheet from
    /// right to left.
    mirror: Option<(f64, f64)>,
}

impl Pane<'_> {
    fn x(&self, position: f64) -> f64 {
        (position - self.from.0) * self.scale + self.start()
    }

    /// The left edge of the area in a sheet from left to right.
    fn start(&self) -> f64 {
        match self.mirror {
            Some((left, right)) => left + right - self.area.right(),
            None => self.area.x,
        }
    }

    fn y(&self, position: f64) -> f64 {
        self.area.y + (position - self.from.1) * self.scale
    }

    /// The area between two positions on each axis.
    fn place(&self, (x1, x2): (f64, f64), (y1, y2): (f64, f64)) -> Area {
        let (mut left, right) = (self.x(x1), self.x(x2));
        let (top, bottom) = (self.y(y1), self.y(y2));
        if let Some((page_left, page_right)) = self.mirror {
            left = page_left + page_right - right;
            return Area::new(left, top, (x2 - x1) * self.scale, bottom - top);
        }
        Area::new(left, top, right - left, bottom - top)
    }

    fn range_area(&self, range: &CellRange) -> Area {
        self.place(
            (
                self.cols.start(range.cols.first().get()),
                self.cols.end(range.cols.last().get()),
            ),
            (
                self.rows.start(range.rows.first().get()),
                self.rows.end(range.rows.last().get()),
            ),
        )
    }
}

fn pos(row: u32, col: u32) -> Option<CellPos> {
    Some(CellPos::new(RowIx::new(row)?, ColIx::new(col)?))
}

/// The titles or the cells of a page on one axis.
struct Part<'a> {
    track: &'a Track,
    from: f64,
    to: f64,
    /// The distance from the first part, in points at full scale.
    at: f64,
}

fn parts<'a>(band: Band, titles: Option<&'a Track>, track: &'a Track) -> Vec<Part<'a>> {
    let titles = titles.filter(|_| band.titles > 0.0).map(|track| Part {
        track,
        from: 0.0,
        to: track.total(),
        at: 0.0,
    });
    let body = Part {
        track,
        from: band.from,
        to: band.to,
        at: band.titles,
    };
    titles.into_iter().chain([body]).collect()
}

/// The structure elements of a printed range over all its pages.
#[derive(Default)]
pub(super) struct TableTags {
    table: Option<usize>,
    rows: HashMap<u32, usize>,
    seen: HashSet<(u32, u32)>,
}

/// Draws the cells of one page.
pub(super) fn draw_page(
    stage: &mut Stage,
    plan: &SheetPlan,
    range: &RangePlan,
    rows: Band,
    cols: Band,
    tags: &mut TableTags,
) -> Result<()> {
    let page = &plan.sheet.page;
    let scale = range.scale;
    let heading = if page.headings {
        HEADING_SIZE
    } else {
        (0.0, 0.0)
    };
    let width = (heading.0 + cols.size()) * scale;
    let height = (heading.1 + rows.size()) * scale;
    let centered = |on: bool, free: f64| if on { (free / 2.0).max(0.0) } else { 0.0 };
    let left = plan.body.x + centered(page.center_h, plan.body.w - width);
    let top = plan.body.y + centered(page.center_v, plan.body.h - height);
    let mirror = plan
        .sheet
        .right_to_left
        .then(|| (plan.body.x, plan.body.right()));
    let col_parts = parts(cols, range.title_cols.as_ref(), &range.cols);
    let row_parts = parts(rows, range.title_rows.as_ref(), &range.rows);
    let (first_x, first_y) = (left + heading.0 * scale, top + heading.1 * scale);
    let mut panes = Vec::with_capacity(4);
    for &Part {
        track: rows,
        from: y1,
        to: y2,
        at: y,
    } in &row_parts
    {
        for &Part {
            track: cols,
            from: x1,
            to: x2,
            at: x,
        } in &col_parts
        {
            let mut area = Area::new(
                first_x + x * scale,
                first_y + y * scale,
                (x2 - x1) * scale,
                (y2 - y1) * scale,
            );
            if let Some((page_left, page_right)) = mirror {
                area.x = page_left + page_right - area.right();
            }
            panes.push(Pane {
                sheet: plan.sheet,
                links: &plan.links,
                scale,
                area,
                cols,
                rows,
                from: (x1, y1),
                col_range: cols.between(x1, x2),
                row_range: rows.between(y1, y2),
                mirror,
            });
        }
    }
    stage.mark(Mark::Artifact);
    for pane in &panes {
        let merged = merged_cells(pane);
        if page.gridlines {
            draw_gridlines(stage, pane, &merged);
        }
        if !page.black_and_white {
            draw_fills(stage, pane, &merged)?;
        }
        draw_borders(stage, pane, &merged);
    }
    if page.headings {
        draw_headings(stage, plan, &panes, (left, top));
    }
    let table = *tags
        .table
        .get_or_insert_with(|| stage.tags.create("Table", crate::tags::DOCUMENT));
    stage.tags.push(table);
    let header = header_row(range, plan.sheet);
    for pane in &panes {
        draw_cells(stage, &plan.styles, pane, range, header, tags)?;
    }
    stage.tags.end();
    Ok(())
}

/// The first row of a range without repeated titles, when each cell of the
/// row that is not empty has a text.
fn header_row(range: &RangePlan, sheet: &SheetSection) -> Option<u32> {
    if range.title_rows.is_some() || range.title_cols.is_some() {
        return None;
    }
    let cells = sheet.grid.row(RowIx::new(range.rows.first)?);
    let mut shown = cells.iter().filter(|cell| cells::has_text(cell)).peekable();
    shown.peek()?;
    shown
        .all(|cell| cell.value == CellValue::Text)
        .then_some(range.rows.first)
}

/// The cells of the pane that a merged range covers.
fn merged_cells(pane: &Pane) -> HashMap<(u32, u32), CellRange> {
    let mut out = HashMap::new();
    for merge in pane.sheet.grid.merges() {
        let rows = merge
            .rows
            .first()
            .get()
            .max(pane.row_range.start.saturating_sub(1))
            ..=merge.rows.last().get().min(pane.row_range.end);
        for row in rows {
            let cols = merge
                .cols
                .first()
                .get()
                .max(pane.col_range.start.saturating_sub(1))
                ..=merge.cols.last().get().min(pane.col_range.end);
            out.extend(cols.map(|col| ((row, col), *merge)));
        }
    }
    out
}

fn draw_gridlines(stage: &mut Stage, pane: &Pane, merged: &HashMap<(u32, u32), CellRange>) {
    let Area { x, y, .. } = pane.area;
    let (right, bottom) = (pane.area.right(), pane.area.bottom());
    let mut lines = Vec::new();
    for row in pane.row_range.start..=pane.row_range.end {
        let at = pane.y(pane.rows.start(row)).clamp(y, bottom);
        lines.push([x, at, right, at]);
    }
    for col in pane.col_range.start..=pane.col_range.end {
        let edge = pane.cols.start(col);
        let at = pane.place((edge, edge), (0.0, 0.0)).x.clamp(x, right);
        lines.push([at, y, at, bottom]);
    }
    stage.lines(Pen::stroke(GRIDLINE, 0.25), &lines);
    let mut done = HashSet::new();
    for merge in merged.values() {
        if done.insert(merge.first())
            && let Some(area) = pane.range_area(merge).intersect(&pane.area)
        {
            let inner = Area::new(area.x + 0.2, area.y + 0.2, area.w - 0.4, area.h - 0.4);
            stage.fill(inner, WHITE);
        }
    }
}

/// A filled rectangle that can still grow down.
struct Patch {
    area: Area,
    color: Rgb,
}

fn draw_fills(
    stage: &mut Stage,
    pane: &Pane,
    merged: &HashMap<(u32, u32), CellRange>,
) -> Result<()> {
    let scene = stage.scene;
    let mut open: Vec<Patch> = Vec::new();
    let mut bars = Vec::new();
    for row in pane.row_range.clone() {
        let mut runs: Vec<Patch> = Vec::new();
        for col in pane.col_range.clone() {
            let (Some(own), merge) = (pos(row, col), merged.get(&(row, col))) else {
                continue;
            };
            let first = merge.map_or(own, CellRange::first);
            let cell = pane.sheet.grid.cell(first);
            let span = CellRange::new(own, own);
            let Some(area) = pane.range_area(&span).intersect(&pane.area) else {
                continue;
            };
            if let Some(cell) = cell.filter(|_| first == own)
                && let Some(format) = &cell.conditional
            {
                let full = merge.map_or(area, |merge| pane.range_area(merge));
                bars.push((full, format));
            }
            let style = style::at(scene, pane.sheet, first, cell);
            match style.and_then(|style| style.fill.as_ref()) {
                Some(Fill::Solid { paint }) => {
                    let (color, _) = stage.paint(paint, WHITE);
                    match runs.last_mut() {
                        Some(run)
                            if run.color == color && (run.area.right() - area.x).abs() < 0.01 =>
                        {
                            run.area.w = area.right() - run.area.x;
                        }
                        _ => runs.push(Patch { area, color }),
                    }
                }
                Some(fill) => fill_area(stage, area, fill)?,
                None => {}
            }
        }
        // Cells of one color become one rectangle, so no thin line shows
        // between them.
        let mut next = Vec::with_capacity(runs.len());
        for mut run in runs {
            let above = open.iter().position(|patch| {
                patch.color == run.color
                    && (patch.area.x - run.area.x).abs() < 0.01
                    && (patch.area.w - run.area.w).abs() < 0.01
                    && (patch.area.bottom() - run.area.y).abs() < 0.01
            });
            if let Some(patch) = above.map(|at| open.swap_remove(at)) {
                run.area.h = run.area.bottom() - patch.area.y;
                run.area.y = patch.area.y;
            }
            next.push(run);
        }
        for patch in std::mem::replace(&mut open, next) {
            stage.fill(patch.area, patch.color);
        }
    }
    for patch in open {
        stage.fill(patch.area, patch.color);
    }
    for (area, format) in bars {
        if let Some(bar) = &format.bar {
            draw_bar(stage, pane, area, bar)?;
        }
        if let Some(icon) = &format.icon {
            icon::draw(stage, pane.scale, area, icon)?;
        }
    }
    Ok(())
}

fn draw_bar(stage: &mut Stage, pane: &Pane, cell: Area, bar: &DataBar) -> Result<()> {
    let inset = 1.0 * pane.scale;
    let width = (cell.w - 2.0 * inset).max(0.0);
    let (axis, end) = (part(bar.axis) * width, part(bar.end) * width);
    let area = Area::new(
        cell.x + inset + axis.min(end),
        cell.y + inset,
        (end - axis).abs(),
        cell.h - 2.0 * inset,
    );
    let Some(area) = area.intersect(&pane.area) else {
        return Ok(());
    };
    let (color, _) = stage.paint(&bar.paint, WHITE);
    let light = color.map(|channel| channel + (1.0 - channel) * 0.85);
    let stops = [(0, color), (Fraction::FULL.get(), light)].map(|(at, color)| {
        let [r, g, b] = color.map(|channel| (channel * 255.0).round() as u8);
        let color = ColorRef::Rgb {
            color: weavon_scene::Color::rgb(r, g, b),
        };
        GradientStop::new(Fraction::new(at).unwrap_or_default(), Paint::new(color))
    });
    match GradientStops::from_source(stops.to_vec()) {
        Some(stops) if bar.gradient => {
            let mut angle = weavon_scene::Rotation::default();
            if end < axis {
                angle.angle = 180 * 60_000;
            }
            let path = GradientPath::Linear {
                angle,
                scaled: false,
            };
            let gradient = Gradient::new(stops, path);
            fill_area(stage, area, &Fill::Gradient { gradient })
        }
        _ => {
            stage.fill(area, color);
            Ok(())
        }
    }
}

/// The borders on one line of the grid, by the line and the place on it.
type Edges = BTreeMap<(u32, u32), Border>;

fn put(edges: &mut Edges, key: (u32, u32), border: Option<Border>) {
    let Some(border) = border else { return };
    edges
        .entry(key)
        .and_modify(|old| {
            if style::weight(&border) > style::weight(old) {
                *old = border;
            }
        })
        .or_insert(border);
}

fn draw_borders(stage: &mut Stage, pane: &Pane, merged: &HashMap<(u32, u32), CellRange>) {
    let scene = stage.scene;
    let (rows, cols) = (&pane.row_range, &pane.col_range);
    let (mut across, mut down) = (Edges::new(), Edges::new());
    let mut diagonals: Vec<(Border, [f64; 4])> = Vec::new();
    // The cells around the pane share a line with its outer cells.
    for row in rows.start.saturating_sub(1)..=rows.end {
        for col in cols.start.saturating_sub(1)..=cols.end {
            let Some(own) = pos(row, col) else { continue };
            let merge = merged.get(&(row, col));
            let first = merge.map_or(own, CellRange::first);
            let cell = pane.sheet.grid.cell(own);
            let cell = cell.or_else(|| pane.sheet.grid.cell(first));
            let Some(style) = style::at(scene, pane.sheet, own, cell) else {
                continue;
            };
            if !style::has_borders(style) {
                continue;
            }
            let b = &style.borders;
            let inner = |edge: bool| merge.is_some() && !edge;
            let range = merge.copied().unwrap_or(CellRange::new(own, own));
            if cols.contains(&col) {
                if !inner(range.rows.first().get() == row) {
                    put(&mut across, (row, col), b.top);
                }
                if !inner(range.rows.last().get() == row) {
                    put(&mut across, (row + 1, col), b.bottom);
                }
            }
            if rows.contains(&row) {
                if !inner(range.cols.first().get() == col) {
                    put(&mut down, (col, row), b.start);
                }
                if !inner(range.cols.last().get() == col) {
                    put(&mut down, (col + 1, row), b.end);
                }
            }
            if first == own && rows.contains(&row) && cols.contains(&col) {
                let area = pane.range_area(&range);
                let (x1, y1, x2, y2) = (area.x, area.y, area.right(), area.bottom());
                let lines = [
                    (b.diagonal_down, [x1, y1, x2, y2]),
                    (b.diagonal_up, [x1, y2, x2, y1]),
                ];
                for (border, line) in lines {
                    diagonals.extend(border.map(|border| (border, line)));
                }
            }
        }
    }
    let black = pane.sheet.page.black_and_white;
    let draw = |stage: &mut Stage, mut border: Border, line: [f64; 4]| {
        if black {
            border.color = ColorRef::Auto;
        }
        stage.border(&border, line, pane.scale);
    };
    let (from, to) = (pane.from, pane.end());
    for ((line, first, last), border) in runs(across) {
        let y = pane.rows.start(line);
        if line >= rows.start && line <= rows.end && y >= from.1 - 0.01 && y <= to.1 + 0.01 {
            let x1 = pane.cols.start(first).max(from.0);
            let x2 = pane.cols.end(last).min(to.0);
            let area = pane.place((x1, x2), (y, y));
            if area.w > 0.0 {
                draw(stage, border, [area.x, area.y, area.right(), area.y]);
            }
        }
    }
    for ((line, first, last), border) in runs(down) {
        let x = pane.cols.start(line);
        if line >= cols.start && line <= cols.end && x >= from.0 - 0.01 && x <= to.0 + 0.01 {
            let y1 = pane.rows.start(first).max(from.1);
            let y2 = pane.rows.end(last).min(to.1);
            let area = pane.place((x, x), (y1, y2));
            if area.h > 0.0 {
                draw(stage, border, [area.x, area.y, area.x, area.bottom()]);
            }
        }
    }
    for (border, line) in diagonals {
        draw(stage, border, line);
    }
}

impl Pane<'_> {
    /// The positions after the last column and the last row of the area.
    fn end(&self) -> (f64, f64) {
        (
            self.from.0 + self.area.w / self.scale,
            self.from.1 + self.area.h / self.scale,
        )
    }
}

/// Joins equal borders beside each other to `(line, first, last)`.
fn runs(edges: Edges) -> Vec<((u32, u32, u32), Border)> {
    let mut out: Vec<((u32, u32, u32), Border)> = Vec::new();
    for ((line, at), border) in edges {
        match out.last_mut() {
            Some(((old_line, _, last), old))
                if *old_line == line && *last + 1 == at && *old == border =>
            {
                *last = at;
            }
            _ => out.push(((line, at, at), border)),
        }
    }
    out
}

fn draw_headings(stage: &mut Stage, plan: &SheetPlan, panes: &[Pane], (left, top): (f64, f64)) {
    let Some(pane) = panes.first() else { return };
    let scale = pane.scale;
    let (w, h) = (HEADING_SIZE.0 * scale, HEADING_SIZE.1 * scale);
    let mut labels: Vec<(Area, String)> = Vec::new();
    for pane in panes {
        if (pane.area.y - top - h).abs() < 0.01 {
            for col in pane.col_range.clone() {
                let edges = (pane.cols.start(col), pane.cols.end(col));
                let area = pane.place(edges, (0.0, 0.0));
                labels.push((Area::new(area.x, top, area.w, h), column_name(col)));
            }
        }
        if (pane.start() - left - w).abs() < 0.01 {
            for row in pane.row_range.clone() {
                let y = pane.y(pane.rows.start(row));
                let height = pane.y(pane.rows.end(row)) - y;
                let x = match pane.mirror {
                    Some((page_left, page_right)) => page_left + page_right - left - w,
                    None => left,
                };
                labels.push((Area::new(x, y, w, height), (row + 1).to_string()));
            }
        }
    }
    let mut look = plan.styles.look;
    look.size *= scale;
    for (area, label) in labels {
        if area.w <= 0.0 || area.h <= 0.0 {
            continue;
        }
        let Area { x, y, .. } = area;
        let (right, bottom) = (area.right(), area.bottom());
        let sides = [
            [x, y, right, y],
            [right, y, right, bottom],
            [right, bottom, x, bottom],
            [x, bottom, x, y],
        ];
        stage.lines(Pen::stroke(GRIDLINE, 0.25), &sides);
        let mut para = Para::new(Align::Center, look);
        para.pieces.push(Piece::Text(label, look));
        let laid = text::lay_out(stage, &[para], area.w, false);
        let y = y + (area.h - laid.height) / 2.0;
        stage.tags.begin_artifact();
        let line = Area::new(x, y, area.w, laid.height);
        text::draw(stage, &laid, line, Tagging::Inside);
        stage.tags.end_artifact();
    }
}

/// The letters of a column. The column 0 is `A`, and the column 26 is `AA`.
fn column_name(col: u32) -> String {
    let mut letters = Vec::new();
    let mut rest = col + 1;
    while rest > 0 {
        rest -= 1;
        letters.push(char::from(b'A' + (rest % 26) as u8));
        rest /= 26;
    }
    letters.iter().rev().collect()
}

fn draw_cells(
    stage: &mut Stage,
    styles: &Styles,
    pane: &Pane,
    range: &RangePlan,
    header: Option<u32>,
    tags: &mut TableTags,
) -> Result<()> {
    let scene = stage.scene;
    let merged = merged_cells(pane);
    let with_empty = pane.row_range.len() * pane.col_range.len() <= MAX_EMPTY_CELLS;
    for row in pane.row_range.clone() {
        let Some(row_ix) = RowIx::new(row) else {
            continue;
        };
        if pane.rows.end(row) <= pane.rows.start(row) {
            continue;
        }
        let elem = match tags.rows.get(&row) {
            Some(elem) => *elem,
            None => {
                let elem = stage.tags.create("TR", stage.tags.top());
                tags.rows.insert(row, elem);
                elem
            }
        };
        stage.tags.push(elem);
        let cells = pane.sheet.grid.row(row_ix);
        let own_text = |cell: &&SheetCell| cells::has_text(cell);
        // A text of a cell on another page can continue on this page.
        let before = cells.partition_point(|cell| cell.pos.col.get() < pane.col_range.start);
        let after = cells.partition_point(|cell| cell.pos.col.get() < pane.col_range.end);
        let (left, right) = cells.split_at(before);
        let left = left.iter().rev().find(own_text);
        let right = right
            .get(after - before..)
            .unwrap_or_default()
            .iter()
            .find(own_text);
        for cell in left.into_iter().chain(right) {
            let col = cell.pos.col.get();
            if merged.contains_key(&(row, col)) || col < pane.cols.first {
                continue;
            }
            stage.tags.begin_artifact();
            let place = place(pane, cells, cell, None);
            let result = cells::draw(stage, styles, pane, cell, &place);
            stage.tags.end_artifact();
            result?;
        }
        for col in pane.col_range.clone() {
            let Some(own) = pos(row, col) else { continue };
            if pane.cols.end(col) <= pane.cols.start(col) {
                continue;
            }
            let merge = merged.get(&(row, col));
            let first = merge.map_or(own, CellRange::first);
            // A merged range draws from its first cell on this page.
            let starts = first == own
                || (row == first.row.get().max(pane.row_range.start)
                    && col == first.col.get().max(pane.col_range.start));
            if !starts {
                continue;
            }
            let cell = pane.sheet.grid.cell(first);
            let text = cell.filter(|cell| {
                cells::has_text(cell)
                    && !cell
                        .conditional
                        .as_ref()
                        .is_some_and(|format| format.hide_text)
            });
            if text.is_none() && !with_empty {
                continue;
            }
            let fresh = tags.seen.insert((first.row.get(), first.col.get()));
            if fresh {
                let titles = (&range.title_rows, &range.title_cols);
                let within = |track: &Option<Track>, at: u32| {
                    track
                        .as_ref()
                        .is_some_and(|track| at >= track.first && track.end(at) > track.start(at))
                };
                let scope = if within(titles.0, row) || header == Some(row) {
                    Some(HeaderScope::Column)
                } else if within(titles.1, col) {
                    Some(HeaderScope::Row)
                } else {
                    None
                };
                let elem = stage.tags.begin(if scope.is_some() { "TH" } else { "TD" });
                let count = |span: Option<(u32, u32)>| {
                    span.map_or(1, |(first, last)| (last - first + 1) as usize)
                };
                let columns = count(merge.map(|m| (m.cols.first().get(), m.cols.last().get())));
                let rows = count(merge.map(|m| (m.rows.first().get(), m.rows.last().get())));
                stage.tags.set_attributes(
                    elem,
                    Attributes::Cell {
                        scope,
                        columns,
                        rows,
                    },
                );
            } else {
                stage.tags.begin_artifact();
            }
            let result = match text {
                Some(cell) => {
                    let place = if merge.is_none() && is_across(scene, pane.sheet, cell) {
                        across(stage, pane, cell)
                    } else {
                        place(pane, cells, cell, merge)
                    };
                    cells::draw(stage, styles, pane, cell, &place)
                }
                None => Ok(()),
            };
            if fresh {
                stage.tags.end();
            } else {
                stage.tags.end_artifact();
            }
            result?;
        }
        stage.tags.end();
    }
    Ok(())
}

fn is_across(scene: &weavon_scene::SceneDoc, sheet: &SheetSection, cell: &SheetCell) -> bool {
    let style: Option<&SheetStyle> = style::at(scene, sheet, cell.pos, Some(cell));
    style.is_some_and(|style| style.h == CellHAlign::CenterAcross)
}

/// The place of a cell whose text is centered over the empty cells after it.
fn across(stage: &Stage, pane: &Pane, cell: &SheetCell) -> Place {
    let mut last = cell.pos;
    while let Some(next) = pos(last.row.get(), last.col.get() + 1)
        && let Some(cell) = pane.sheet.grid.cell(next)
        && !cells::has_text(cell)
        && is_across(stage.scene, pane.sheet, cell)
    {
        last = next;
    }
    let area = pane.range_area(&CellRange::new(cell.pos, last));
    Place {
        area,
        limits: (area.x, area.right()),
    }
}

/// The place of a cell, and the empty cells that its text can use.
fn place(pane: &Pane, row: &[SheetCell], cell: &SheetCell, merge: Option<&CellRange>) -> Place {
    let own = CellRange::new(cell.pos, cell.pos);
    let area = pane.range_area(merge.unwrap_or(&own));
    if merge.is_some() {
        return Place {
            area,
            limits: (area.x, area.right()),
        };
    }
    let at = row.partition_point(|other| other.pos.col < cell.pos.col);
    let text = |cell: &&SheetCell| cells::has_text(cell);
    let before = row.get(..at).unwrap_or_default().iter().rev().find(text);
    let after = row.get(at + 1..).unwrap_or_default().iter().find(text);
    let from = before.map_or(0.0, |cell| pane.cols.end(cell.pos.col.get()));
    let to = after.map_or(pane.cols.total(), |cell| {
        pane.cols.start(cell.pos.col.get())
    });
    let room = pane.place((from, to), (0.0, 0.0));
    Place {
        area,
        limits: (room.x.min(area.x), room.right().max(area.right())),
    }
}
