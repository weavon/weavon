use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use weavon_scene::{
    Border, CellHAlign, CellPos, CellRange, CellValue, ColIx, ColorRef, DataBar, Fill, Fraction,
    Gradient, GradientPath, GradientStop, GradientStops, GridIndex, Paint, RowIx, SheetCell,
    SheetSection, SheetStyle,
};

use super::cells::{self, Place};
use super::icon;
use super::style::{self, Styles};
use super::table::Table;
use super::track::{Band, Track};
use super::{HEADING_SIZE, RangePlan, SheetPage, SheetPlan};
use crate::display::{Artifact, Pen};
use crate::font::Rgb;
use crate::layout::Align;
use crate::slides::paint::fill_area;
use crate::slides::stage::{Area, Stage, WHITE, part};
use crate::slides::text::{self, Para, Piece, Tagging};
use crate::tags::{Attributes, HeaderScope, Mark};
use crate::{PdfResult as Result, pdf_err};

const MAX_EMPTY_CELLS: usize = 20_000;
/// A sheet at the smallest scale has less than a tenth of these cells on an A4
/// page.
const MAX_PANE_CELLS: usize = 1 << 20;
const GRIDLINE: Rgb = [0.75; 3];

pub(super) struct Pane<'a> {
    pub(super) sheet: &'a SheetSection,
    pub(super) links: &'a HashMap<CellPos, usize>,
    pub(super) scale: f64,
    pub(super) area: Area,
    cols: &'a Track,
    rows: &'a Track,
    from: (f64, f64),
    /// The columns of the pane that are not hidden.
    shown_cols: Vec<u32>,
    /// The rows of the pane that are not hidden.
    shown_rows: Vec<u32>,
    /// The left and the right edge of all cells of the page, for a sheet from
    /// right to left.
    mirror: Option<(f64, f64)>,
}

impl Pane<'_> {
    fn x(&self, position: f64) -> f64 {
        (position - self.from.0) * self.scale + self.start()
    }

    fn start(&self) -> f64 {
        match self.mirror {
            Some((left, right)) => left + right - self.area.right(),
            None => self.area.x,
        }
    }

    fn y(&self, position: f64) -> f64 {
        self.area.y + (position - self.from.1) * self.scale
    }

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

struct Part<'a> {
    track: &'a Track,
    from: f64,
    to: f64,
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

/// The tags of each table of a range. The key is the index of the table.
pub(super) type Tags = HashMap<usize, TableTags>;

pub(super) struct TableTags {
    elem: usize,
    rows: HashMap<u32, RowTags>,
}

#[derive(Clone, Copy)]
struct RowTags {
    elem: usize,
    /// The first column without a cell. The pages add the columns in order.
    next: u32,
}

pub(super) fn draw_page(
    stage: &mut Stage,
    plan: &SheetPlan,
    range: &RangePlan,
    &SheetPage { rows, cols, table }: &SheetPage,
    tags: &mut Tags,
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
            let shown = |track: &Track, from: f64, to: f64| -> Vec<u32> {
                track
                    .shown_runs(track.between(from, to))
                    .flatten()
                    .collect()
            };
            let (shown_cols, shown_rows) = (shown(cols, x1, x2), shown(rows, y1, y2));
            if shown_cols.len().saturating_mul(shown_rows.len()) > MAX_PANE_CELLS {
                return Err(pdf_err(weavon_ast::join_text!(
                    "The sheet ",
                    plan.sheet.name,
                    " has too many cells for one page. Set a larger scale for the sheet."
                )));
            }
            panes.push(Pane {
                sheet: plan.sheet,
                links: &plan.links,
                scale,
                area,
                cols,
                rows,
                from: (x1, y1),
                shown_cols,
                shown_rows,
                mirror,
            });
        }
    }
    stage.mark(Mark::Artifact);
    let merged: Vec<Merged> = panes.iter().map(merged_cells).collect();
    for (pane, merged) in panes.iter().zip(&merged) {
        if page.gridlines {
            draw_gridlines(stage, pane);
        }
        if !page.black_and_white {
            draw_fills(stage, pane, merged)?;
        }
        draw_borders(stage, pane, merged)?;
    }
    if page.headings {
        draw_headings(stage, plan, &panes, (left, top));
    }
    let tags = tags.entry(table).or_insert_with(|| TableTags {
        elem: stage.tags.create("Table", crate::tags::DOCUMENT),
        rows: HashMap::new(),
    });
    let Some(table) = range.tables.get(table) else {
        return Ok(());
    };
    stage.tags.push(tags.elem);
    let header = header_row(range, plan.sheet);
    let scope = |row: u32, col: u32| {
        let within = |track: &Option<Track>, at: u32| {
            let track = track.as_ref();
            track.is_some_and(|track| track.end(at) > track.start(at))
        };
        if within(&range.title_rows, row) || header == Some(row) {
            return Some(HeaderScope::Column);
        }
        within(&range.title_cols, col).then_some(HeaderScope::Row)
    };
    for (pane, merged) in panes.iter().zip(&merged) {
        draw_cells(stage, &plan.styles, pane, merged, table, &scope, tags)?;
    }
    stage.tags.end();
    Ok(())
}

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

struct Merge {
    range: CellRange,
    /// The first cell of the merge that the pane shows.
    start: Option<(u32, u32)>,
}

type Merged = HashMap<(u32, u32), Merge>;

/// The shown indexes of a pane, with the one before them and the one after
/// them.
fn around(track: &Track, shown: &[u32]) -> Vec<u32> {
    let (Some(&first), Some(&last)) = (shown.first(), shown.last()) else {
        return Vec::new();
    };
    let before = track.shown_before(first);
    let before = before.or_else(|| track.first.checked_sub(1));
    let shown = before.into_iter().chain(shown.iter().copied());
    shown.chain([track.next(last)]).collect()
}

fn merged_cells(pane: &Pane) -> Merged {
    let rows = around(pane.rows, &pane.shown_rows);
    let cols = around(pane.cols, &pane.shown_cols);
    let mut out = HashMap::new();
    for merge in pane.sheet.grid.merges() {
        let within = |indexes: &[u32], first: u32, last: u32| {
            let from = indexes.partition_point(|index| *index < first);
            from..indexes.partition_point(|index| *index <= last)
        };
        let (top, bottom) = (merge.rows.first().get(), merge.rows.last().get());
        let (left, right) = (merge.cols.first().get(), merge.cols.last().get());
        let first = |shown: &[u32], range: Range<usize>| shown.get(range)?.first().copied();
        let start_row = first(&pane.shown_rows, within(&pane.shown_rows, top, bottom));
        let start_col = first(&pane.shown_cols, within(&pane.shown_cols, left, right));
        let start = start_row.zip(start_col);
        for row in rows.get(within(&rows, top, bottom)).unwrap_or_default() {
            for col in cols.get(within(&cols, left, right)).unwrap_or_default() {
                let range = *merge;
                out.insert((*row, *col), Merge { range, start });
            }
        }
    }
    out
}

fn draw_gridlines(stage: &mut Stage, pane: &Pane) {
    let Area { x, y, .. } = pane.area;
    let (right, bottom) = (pane.area.right(), pane.area.bottom());
    let mut lines = Vec::new();
    let last_row = pane.shown_rows.last().map(|row| row + 1);
    for row in pane.shown_rows.iter().copied().chain(last_row) {
        let at = pane.y(pane.rows.start(row)).clamp(y, bottom);
        lines.push([x, at, right, at]);
    }
    let last_col = pane.shown_cols.last().map(|col| col + 1);
    for col in pane.shown_cols.iter().copied().chain(last_col) {
        let edge = pane.cols.start(col);
        let at = pane.place((edge, edge), (0.0, 0.0)).x.clamp(x, right);
        lines.push([at, y, at, bottom]);
    }
    stage.lines(Pen::stroke(GRIDLINE, 0.25), &lines);
    for merge in pane.sheet.grid.merges() {
        if let Some(area) = pane.range_area(merge).intersect(&pane.area) {
            let inner = Area::new(area.x + 0.2, area.y + 0.2, area.w - 0.4, area.h - 0.4);
            stage.fill(inner, WHITE);
        }
    }
}

struct Patch {
    area: Area,
    color: Rgb,
}

fn draw_fills(stage: &mut Stage, pane: &Pane, merged: &Merged) -> Result<()> {
    let scene = stage.scene;
    let mut open: Vec<Patch> = Vec::new();
    let mut bars = Vec::new();
    for &row in &pane.shown_rows {
        stage.context.check_deadline()?;
        let mut runs: Vec<Patch> = Vec::new();
        for &col in &pane.shown_cols {
            let Some(own) = pos(row, col) else { continue };
            let merge = merged.get(&(row, col)).map(|merge| &merge.range);
            let first = merge.map_or(own, CellRange::first);
            let cell = pane.sheet.grid.cell(first);
            let span = CellRange::new(own, own);
            let Some(area) = pane.range_area(&span).intersect(&pane.area) else {
                continue;
            };
            let starts =
                pane.rows.starts(first.row.get(), row) && pane.cols.starts(first.col.get(), col);
            if let Some(cell) = cell.filter(|_| starts)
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

fn draw_borders(stage: &mut Stage, pane: &Pane, merged: &Merged) -> Result<()> {
    let scene = stage.scene;
    let last = |shown: &[u32]| shown.last().copied().unwrap_or_default();
    let first = |shown: &[u32]| shown.first().copied().unwrap_or_default();
    let rows = first(&pane.shown_rows)..=last(&pane.shown_rows);
    let cols = first(&pane.shown_cols)..=last(&pane.shown_cols);
    let (mut across, mut down) = (Edges::new(), Edges::new());
    let mut diagonals: Vec<(Border, [f64; 4])> = Vec::new();
    // The cells around the pane share a line with its outer cells.
    let cols_around = around(pane.cols, &pane.shown_cols);
    for row in around(pane.rows, &pane.shown_rows) {
        stage.context.check_deadline()?;
        for &col in &cols_around {
            let Some(own) = pos(row, col) else { continue };
            let merge = merged.get(&(row, col)).map(|merge| merge.range);
            let range = merge.unwrap_or(CellRange::new(own, own));
            let cell = pane.sheet.grid.cell(own);
            let cell = cell.or_else(|| pane.sheet.grid.cell(range.first()));
            let Some(style) = style::at(scene, pane.sheet, own, cell) else {
                continue;
            };
            if !style::has_borders(style) {
                continue;
            }
            let b = &style.borders;
            let top = pane.rows.starts(range.rows.first().get(), row);
            let start = pane.cols.starts(range.cols.first().get(), col);
            if cols.contains(&col) {
                if top {
                    put(&mut across, (row, col), b.top);
                }
                if pane.rows.ends(range.rows.last().get(), row) {
                    put(&mut across, (pane.rows.next(row), col), b.bottom);
                }
            }
            if rows.contains(&row) {
                if start {
                    put(&mut down, (col, row), b.start);
                }
                if pane.cols.ends(range.cols.last().get(), col) {
                    put(&mut down, (pane.cols.next(col), row), b.end);
                }
            }
            if top && start && rows.contains(&row) && cols.contains(&col) {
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
    let lines = |track: &Track, shown: std::ops::RangeInclusive<u32>| {
        *shown.start()..=track.next(*shown.end())
    };
    let (across_lines, down_lines) = (lines(pane.rows, rows), lines(pane.cols, cols));
    for ((line, first, last), border) in runs(across, pane.cols) {
        let y = pane.rows.start(line);
        if across_lines.contains(&line) && y >= from.1 - 0.01 && y <= to.1 + 0.01 {
            let x1 = pane.cols.start(first).max(from.0);
            let x2 = pane.cols.end(last).min(to.0);
            let area = pane.place((x1, x2), (y, y));
            if area.w > 0.0 {
                draw(stage, border, [area.x, area.y, area.right(), area.y]);
            }
        }
    }
    for ((line, first, last), border) in runs(down, pane.rows) {
        let x = pane.cols.start(line);
        if down_lines.contains(&line) && x >= from.0 - 0.01 && x <= to.0 + 0.01 {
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
    Ok(())
}

impl Pane<'_> {
    fn end(&self) -> (f64, f64) {
        (
            self.from.0 + self.area.w / self.scale,
            self.from.1 + self.area.h / self.scale,
        )
    }
}

/// Joins equal borders of cells side by side on `track`.
fn runs(edges: Edges, track: &Track) -> Vec<((u32, u32, u32), Border)> {
    let mut out: Vec<((u32, u32, u32), Border)> = Vec::new();
    for ((line, at), border) in edges {
        match out.last_mut() {
            Some(((old_line, _, last), old))
                if *old_line == line && track.next(*last) == at && *old == border =>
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
            for &col in &pane.shown_cols {
                let edges = (pane.cols.start(col), pane.cols.end(col));
                let area = pane.place(edges, (0.0, 0.0));
                labels.push((Area::new(area.x, top, area.w, h), column_name(col)));
            }
        }
        if (pane.start() - left - w).abs() < 0.01 {
            for &row in &pane.shown_rows {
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
        stage.tags.begin_artifact(Artifact::Layout);
        let line = Area::new(x, y, area.w, laid.height);
        text::draw(stage, &laid, line, Tagging::Inside);
        stage.tags.end_artifact();
    }
}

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

/// Opens a `TD` or a `TH` that covers `columns` and `rows` of the table.
fn begin_cell(stage: &mut Stage, scope: Option<HeaderScope>, (columns, rows): (u32, u32)) {
    let elem = stage.tags.begin(if scope.is_some() { "TH" } else { "TD" });
    let attributes = Attributes::Cell {
        scope,
        columns: columns as usize,
        rows: rows as usize,
    };
    stage.tags.set_attributes(elem, attributes);
}

fn draw_cells(
    stage: &mut Stage,
    styles: &Styles,
    pane: &Pane,
    merged: &Merged,
    table: &Table,
    scope: &dyn Fn(u32, u32) -> Option<HeaderScope>,
    tags: &mut TableTags,
) -> Result<()> {
    let with_empty = pane.shown_rows.len() * pane.shown_cols.len() <= MAX_EMPTY_CELLS;
    for &row in &pane.shown_rows {
        stage.context.check_deadline()?;
        let Some(row_ix) = RowIx::new(row) else {
            continue;
        };
        // A row that is not in the table shows the content of other rows.
        let elem = tags.elem;
        let mut row_tags = table.rows.contains(row).then(|| {
            tags.rows.entry(row).or_insert_with(|| RowTags {
                elem: stage.tags.create("TR", elem),
                next: 0,
            })
        });
        if let Some(tags) = &row_tags {
            stage.tags.push(tags.elem);
        }
        let cells = pane.sheet.grid.row(row_ix);
        draw_overflow(stage, styles, pane, merged, cells)?;
        let mut empty = 0;
        for &col in &pane.shown_cols {
            let Some(own) = pos(row, col) else { continue };
            let merge = merged.get(&(row, col));
            let is_new = row_tags
                .as_deref_mut()
                .filter(|tags| col >= tags.next && table.cols.contains(col))
                .is_some_and(|tags| {
                    tags.next = col + 1;
                    let first = merge.map(|merge| table.first_cell(&merge.range));
                    first.is_none_or(|first| first == Some((row, col)))
                });
            let starts = merge.is_none_or(|merge| merge.start == Some((row, col)));
            let first = merge.map_or(own, |merge| merge.range.first());
            let cell = pane.sheet.grid.cell(first).filter(|cell| {
                let format = cell.conditional.as_ref();
                starts && cells::has_text(cell) && !format.is_some_and(|format| format.hide_text)
            });
            if is_new && !with_empty && merge.is_none() && cell.is_none() {
                empty += 1;
                continue;
            }
            if empty > 0 {
                begin_cell(stage, None, (std::mem::take(&mut empty), 1));
                stage.tags.end();
            }
            if is_new {
                let spans = merge.map_or((1, 1), |Merge { range, .. }| {
                    (table.cols.count(range.cols), table.rows.count(range.rows))
                });
                begin_cell(stage, scope(row, col), spans);
            } else if cell.is_some() {
                stage.tags.begin_artifact(Artifact::Layout);
            }
            let result = match cell {
                Some(cell) => {
                    let place = if merge.is_none() && is_across(stage.scene, pane.sheet, cell) {
                        across(stage, pane, cell)
                    } else {
                        place(pane, cells, cell, merge.map(|merge| &merge.range))
                    };
                    cells::draw(stage, styles, pane, cell, &place)
                }
                None => Ok(()),
            };
            if is_new {
                stage.tags.end();
            } else if cell.is_some() {
                stage.tags.end_artifact();
            }
            result?;
        }
        if empty > 0 {
            begin_cell(stage, None, (empty, 1));
            stage.tags.end();
        }
        if row_tags.is_some() {
            stage.tags.end();
        }
    }
    Ok(())
}

/// Draws the text of the nearest cell on each side of the pane, because it can
/// continue on this page.
fn draw_overflow(
    stage: &mut Stage,
    styles: &Styles,
    pane: &Pane,
    merged: &Merged,
    row: &[SheetCell],
) -> Result<()> {
    let first = pane.shown_cols.first().copied().unwrap_or_default();
    let last = pane.shown_cols.last().copied().unwrap_or_default();
    let has_text = |cell: &&SheetCell| cells::has_text(cell);
    let left = row.partition_point(|cell| cell.pos.col.get() < first);
    let left = row.iter().take(left).rev().find(has_text);
    let right = row.partition_point(|cell| cell.pos.col.get() <= last);
    let right = row.iter().skip(right).find(has_text);
    for cell in left.into_iter().chain(right) {
        let col = cell.pos.col.get();
        let hidden = pane.cols.end(col) <= pane.cols.start(col);
        if hidden || merged.contains_key(&(cell.pos.row.get(), col)) {
            continue;
        }
        stage.tags.begin_artifact(Artifact::Layout);
        let place = place(pane, row, cell, None);
        let result = cells::draw(stage, styles, pane, cell, &place);
        stage.tags.end_artifact();
        result?;
    }
    Ok(())
}

fn is_across(scene: &weavon_scene::SceneDoc, sheet: &SheetSection, cell: &SheetCell) -> bool {
    let style: Option<&SheetStyle> = style::at(scene, sheet, cell.pos, Some(cell));
    style.is_some_and(|style| style.h == CellHAlign::CenterAcross)
}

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
