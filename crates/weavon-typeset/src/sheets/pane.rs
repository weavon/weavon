use std::ops::Range;

use weavon_ast::{SortCold as _, SortColdFn as _};
use weavon_scene::{
    CellHAlign, CellPos, CellRange, CellValue, ColIx, GridIndex, RowIx, SheetCell, SheetSection,
    SheetStyle,
};

use super::cells::{self, Place};
use super::contents::{Contents, MergesByRow, by_row, in_cols, indexes_of};
use super::side::Side;
use super::style::{self, Styles};
use super::table::Table;
use super::track::{Band, Track};
use super::work::{LINE, PATH, TEXT, Work};
use super::{HEADING_SIZE, RangePlan, SheetPage, SheetPlan, borders, fills};
use crate::display::{Artifact, Pen};
use crate::font::Rgb;
use crate::layout::Align;
use crate::slides::stage::{Area, Stage, WHITE};
use crate::slides::text::{self, Para, Piece, Tagging};
use crate::tags::{Attributes, HeaderScope, Mark};
use crate::{PdfResult as Result, pdf_err};

const MAX_TAGS_WITH_EACH_EMPTY_CELL: usize = 10_000;
const MAX_TAGS_WITH_EMPTY_CELLS: usize = 20_000;
const MAX_PANE_CELLS: usize = 1 << 20;
const GRIDLINE: Rgb = [0.75; 3];

pub(super) struct Pane<'a> {
    pub(super) contents: &'a Contents<'a>,
    pub(super) links: &'a [(CellPos, usize)],
    pub(super) scale: f64,
    pub(super) area: Area,
    pub(super) cols: Side<'a>,
    pub(super) rows: Side<'a>,
    pub(super) from: (f64, f64),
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

    pub(super) fn place(&self, (x1, x2): (f64, f64), (y1, y2): (f64, f64)) -> Area {
        let (mut left, right) = (self.x(x1), self.x(x2));
        let (top, bottom) = (self.y(y1), self.y(y2));
        if let Some((page_left, page_right)) = self.mirror {
            left = page_left + page_right - right;
            return Area::new(left, top, (x2 - x1) * self.scale, bottom - top);
        }
        Area::new(left, top, right - left, bottom - top)
    }

    pub(super) fn area_of(&self, rows: &Range<u32>, cols: &Range<u32>) -> Area {
        self.place(self.cols.edges(cols), self.rows.edges(rows))
    }

    pub(super) fn shown_area(&self, rows: &Range<u32>, cols: &Range<u32>) -> Option<Area> {
        self.area_of(rows, cols).intersect(&self.area)
    }

    fn range_area(&self, range: &CellRange) -> Area {
        self.area_of(&indexes_of(range.rows), &indexes_of(range.cols))
    }

    pub(super) fn end(&self) -> (f64, f64) {
        (
            self.from.0 + self.area.w / self.scale,
            self.from.1 + self.area.h / self.scale,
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
    let mut out = Vec::with_capacity(2);
    if band.titles > 0.0
        && let Some(track) = titles
    {
        out.push(Part {
            track,
            from: 0.0,
            to: track.total(),
            at: 0.0,
        });
    }
    out.push(Part {
        track,
        from: band.from,
        to: band.to,
        at: band.titles,
    });
    out
}

#[derive(Default)]
pub(super) struct Tags {
    tables: Vec<(usize, TableTags)>,
    last_elem: usize,
}

struct TableTags {
    elem: usize,
    rows: Vec<(u32, RowTags)>,
}

#[derive(Clone, Copy)]
struct RowTags {
    elem: usize,
    next_col: u32,
}

pub(super) fn draw_page(
    stage: &mut Stage,
    plan: &SheetPlan,
    range: &RangePlan,
    &SheetPage { rows, cols, table }: &SheetPage,
    tags: &mut Tags,
    work: &mut Work,
) -> Result<()> {
    let sheet = plan.contents.sheet;
    let page = &sheet.page;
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
    let mirror = sheet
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
            let (cols, rows) = (Side::new(cols, x1, x2), Side::new(rows, y1, y2));
            let count = |side: &Side| side.shown.len() as usize;
            if count(&cols).saturating_mul(count(&rows)) > MAX_PANE_CELLS {
                return Err(pdf_err(crate::cold_tables::message(
                    crate::cold_tables::SHEET_TOO_MANY_PAGE,
                    &[&sheet.name],
                )));
            }
            let ranges = cols.shown.0.len() + rows.shown.0.len();
            work.charge(stage.context, 1 + ranges)?;
            panes.push(Pane {
                contents: &plan.contents,
                links: &plan.links,
                scale,
                area,
                cols,
                rows,
                from: (x1, y1),
                mirror,
            });
        }
    }
    stage.mark(Mark::Artifact);
    for pane in &panes {
        if page.gridlines {
            draw_gridlines(stage, pane, work)?;
        }
        if !page.black_and_white {
            fills::draw(stage, pane, work)?;
        }
        borders::draw(stage, pane, work)?;
    }
    if page.headings {
        draw_headings(stage, plan, &panes, (left, top), work)?;
    }
    let Some(shape) = range.tables.get(table) else {
        return Ok(());
    };
    let scope = |row: u32, col: u32| {
        let within = |track: &Option<Track>, at: u32| {
            let track = track.as_ref();
            track.is_some_and(|track| track.end(at) > track.start(at))
        };
        if within(&range.title_rows, row) || range.header_row == Some(row) {
            return Some(HeaderScope::Column);
        }
        within(&range.title_cols, col).then_some(HeaderScope::Row)
    };
    let table = PageTable {
        id: table,
        shape,
        scope: &scope,
    };
    for pane in &panes {
        draw_cells(stage, &plan.styles, pane, &table, tags, work)?;
    }
    Ok(())
}

pub(super) fn header_row(contents: &Contents, rows: &Track) -> Option<u32> {
    let row = rows.first..rows.first + 1;
    let (row, cells) = by_row(&contents.texts, row).next()?;
    let all_text = cells.iter().all(|cell| cell.value == CellValue::Text);
    all_text.then_some(row)
}

fn draw_gridlines(stage: &mut Stage, pane: &Pane, work: &mut Work) -> Result<()> {
    let Area { x, y, .. } = pane.area;
    let (right, bottom) = (pane.area.right(), pane.area.bottom());
    let (rows, cols) = (pane.rows.shown.bounds(), pane.cols.shown.bounds());
    let count = pane.rows.shown.len() as usize + pane.cols.shown.len() as usize;
    work.draw(stage.context, LINE * count)?;
    let mut lines = Vec::with_capacity(count + 2);
    let last_row = (!rows.is_empty()).then_some(rows.end);
    for row in pane.rows.shown.each(&rows).chain(last_row) {
        let at = pane.y(pane.rows.track.start(row)).clamp(y, bottom);
        lines.push([x, at, right, at]);
    }
    let last_col = (!cols.is_empty()).then_some(cols.end);
    for col in pane.cols.shown.each(&cols).chain(last_col) {
        let edge = pane.cols.track.start(col);
        let at = pane.place((edge, edge), (0.0, 0.0)).x.clamp(x, right);
        lines.push([at, y, at, bottom]);
    }
    stage.lines(Pen::stroke(GRIDLINE, 0.25), &lines);
    work.charge(stage.context, pane.contents.merge_work(&rows))?;
    for merge in pane.contents.merges_in(rows) {
        if let Some(area) = pane.range_area(merge).intersect(&pane.area) {
            work.draw(stage.context, PATH)?;
            let inner = Area::new(area.x + 0.2, area.y + 0.2, area.w - 0.4, area.h - 0.4);
            stage.fill(inner, WHITE);
        }
    }
    Ok(())
}

fn draw_headings(
    stage: &mut Stage,
    plan: &SheetPlan,
    panes: &[Pane],
    (left, top): (f64, f64),
    work: &mut Work,
) -> Result<()> {
    let Some(pane) = panes.first() else {
        return Ok(());
    };
    let scale = pane.scale;
    let (w, h) = (HEADING_SIZE.0 * scale, HEADING_SIZE.1 * scale);
    let mut labels: Vec<(Area, String)> = Vec::new();
    for pane in panes {
        if (pane.area.y - top - h).abs() < 0.01 {
            work.draw(stage.context, TEXT * pane.cols.shown.len() as usize)?;
            for col in pane.cols.shown.each(&pane.cols.shown.bounds()) {
                let edges = pane.cols.edges(&(col..col + 1));
                let area = pane.place(edges, (0.0, 0.0));
                labels.push((Area::new(area.x, top, area.w, h), column_name(col)));
            }
        }
        if (pane.start() - left - w).abs() < 0.01 {
            work.draw(stage.context, TEXT * pane.rows.shown.len() as usize)?;
            for row in pane.rows.shown.each(&pane.rows.shown.bounds()) {
                let (from, to) = pane.rows.edges(&(row..row + 1));
                let y = pane.y(from);
                let height = pane.y(to) - y;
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
    Ok(())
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

struct PageTable<'a> {
    id: usize,
    shape: &'a Table,
    scope: &'a dyn Fn(u32, u32) -> Option<HeaderScope>,
}

impl Tags {
    fn row(&mut self, stage: &mut Stage, table: &PageTable, row: u32) -> &mut RowTags {
        let pos = match self.tables.iter().position(|(id, _)| *id == table.id) {
            Some(pos) => pos,
            None => {
                self.tables.push((
                    table.id,
                    TableTags {
                        elem: stage.tags.create("Table", crate::tags::DOCUMENT),
                        rows: Vec::new(),
                    },
                ));
                self.tables.len() - 1
            }
        };
        let table = &mut self.tables[pos].1;
        let elem = table.elem;
        let row_pos = match table.rows.binary_search_by_key(&row, |&(r, _)| r) {
            Ok(idx) => idx,
            Err(idx) => {
                let row_elem = stage.tags.create("TR", elem);
                self.last_elem = row_elem;
                table.rows.insert(
                    idx,
                    (
                        row,
                        RowTags {
                            elem: row_elem,
                            next_col: 0,
                        },
                    ),
                );
                idx
            }
        };
        &mut table.rows[row_pos].1
    }
}

fn begin_cell(stage: &mut Stage, scope: Option<HeaderScope>, (columns, rows): (u32, u32)) -> usize {
    let elem = stage.tags.begin(if scope.is_some() { "TH" } else { "TD" });
    let attributes = Attributes::Cell {
        scope,
        columns: columns as usize,
        rows: rows as usize,
    };
    stage.tags.set_attributes(elem, attributes);
    elem
}

struct Shown<'a> {
    cols: Range<u32>,
    merge: Option<&'a CellRange>,
    cell: Option<&'a SheetCell>,
}

fn draw_cells(
    stage: &mut Stage,
    styles: &Styles,
    pane: &Pane,
    table: &PageTable,
    tags: &mut Tags,
    work: &mut Work,
) -> Result<()> {
    let contents = pane.contents;
    let (rows, all_cols) = (pane.rows.shown.bounds(), pane.cols.shown.bounds());
    let mut with_cells: Vec<u32> = Vec::new();
    for (row, _) in by_row(&contents.texts, rows.clone()) {
        if pane.rows.shown.contains(row) {
            with_cells.push(row);
        }
    }
    for merge in contents.merges_in(rows.clone()) {
        if contents.has_text(merge.first())
            && let Some(row) = pane.rows.shown.first(&indexes_of(merge.rows))
            && pane.rows.shown.contains(row)
        {
            with_cells.push(row);
        }
    }
    for row in table.shape.rows.each(&rows) {
        if pane.rows.shown.contains(row) {
            with_cells.push(row);
        }
    }
    let units = with_cells.len() + contents.merge_work(&rows);
    work.charge(stage.context, units)?;
    with_cells.sort_cold();
    with_cells.dedup();
    let mut merges = contents.merges_by_row(rows);
    let mut shown: Vec<Shown> = Vec::new();
    for row in with_cells {
        merges.go_to(row);
        let texts = by_row(&contents.texts, row..row + 1).next();
        let texts = texts.map_or(&[][..], |(_, cells)| cells);
        shown.clear();
        find_shown(pane, row, texts, &merges, &mut shown);
        work.charge(stage.context, 1 + shown.len())?;
        let in_table = table.shape.rows.contains(row);
        if in_table {
            let elem = tags.row(stage, table, row).elem;
            stage.tags.push(elem);
        }
        draw_overflow(stage, styles, pane, &merges, texts, work)?;
        let mut at = all_cols.start;
        for (
            index,
            &Shown {
                ref cols,
                merge,
                cell,
            },
        ) in shown.iter().enumerate()
        {
            let mut tagged = cols.clone();
            let is_new = in_table && {
                let next_col = tags.row(stage, table, row).next_col;
                let first = match merge {
                    Some(merge) => table.shape.first_cell(merge),
                    None => table.shape.cols.first(cols).map(|col| (row, col)),
                };
                first.is_some_and(|(first_row, col)| {
                    first_row == row && cols.contains(&col) && col >= next_col
                })
            };
            if is_new && merge.is_none() && tags.last_elem >= MAX_TAGS_WITH_EMPTY_CELLS {
                let next = shown.get(index + 1);
                tagged = at..next.map_or(all_cols.end, |next| next.cols.start);
            } else if in_table {
                tag_empty_cells(stage, table, tags, row, at..cols.start);
            }
            at = tagged.end;
            if in_table {
                let next_col = &mut tags.row(stage, table, row).next_col;
                tagged.start = tagged.start.max(*next_col);
                *next_col = tagged.end.max(*next_col);
            }
            if is_new {
                let spans = match merge {
                    Some(merge) => table.shape.columns_and_rows(merge),
                    None => (table.shape.cols.count(&tagged), 1),
                };
                tags.last_elem = begin_cell(stage, (table.scope)(row, cols.start), spans);
            } else if cell.is_some() {
                stage.tags.begin_artifact(Artifact::Layout);
            }
            let result = match cell {
                Some(cell) => draw_cell(stage, styles, pane, texts, (cell, merge), work),
                None => Ok(()),
            };
            if is_new {
                stage.tags.end();
            } else if cell.is_some() {
                stage.tags.end_artifact();
            }
            result?;
        }
        if in_table {
            tag_empty_cells(stage, table, tags, row, at..all_cols.end);
            stage.tags.end();
        }
    }
    Ok(())
}

fn find_shown<'a>(
    pane: &Pane<'a>,
    row: u32,
    texts: &[&'a SheetCell],
    merges: &MergesByRow<'a>,
    out: &mut Vec<Shown<'a>>,
) {
    let sheet = pane.contents.sheet;
    let is_text = |cell: &&SheetCell| {
        let format = cell.conditional.as_ref();
        cells::has_text(cell) && !format.is_some_and(|format| format.hide_text)
    };
    let cols = pane.cols.shown.bounds();
    for &cell in in_cols(texts, &cols) {
        let col = cell.pos.col.get();
        if is_text(&cell) && pane.cols.shown.contains(col) && !merges.covers(col) {
            out.push(Shown {
                cols: indexes_of(CellRange::new(cell.pos, cell.pos).cols),
                merge: None,
                cell: Some(cell),
            });
        }
    }
    for (cols, merge) in merges.in_cols(cols) {
        let Some(cols) = pane.cols.shown.trim(&cols) else {
            continue;
        };
        let starts = pane.rows.shown.first(&indexes_of(merge.rows)) == Some(row);
        let cell = sheet.grid.cell(merge.first());
        out.push(Shown {
            cols,
            merge: Some(merge),
            cell: cell.filter(is_text).filter(|_| starts),
        });
    }
    out.sort_cold_fn(|a, b| a.cols.start.cmp(&b.cols.start));
}

fn tag_empty_cells(
    stage: &mut Stage,
    table: &PageTable,
    tags: &mut Tags,
    row: u32,
    cols: Range<u32>,
) {
    let next_col = &mut tags.row(stage, table, row).next_col;
    let cols = cols.start.max(*next_col)..cols.end;
    *next_col = cols.end.max(*next_col);
    let count = table.shape.cols.count(&cols);
    if tags.last_elem + count as usize <= MAX_TAGS_WITH_EACH_EMPTY_CELL {
        for col in table.shape.cols.each(&cols) {
            tags.last_elem = begin_cell(stage, (table.scope)(row, col), (1, 1));
            stage.tags.end();
        }
    } else if count > 0 {
        tags.last_elem = begin_cell(stage, None, (count, 1));
        stage.tags.end();
    }
}

fn draw_cell(
    stage: &mut Stage,
    styles: &Styles,
    pane: &Pane,
    texts: &[&SheetCell],
    (cell, merge): (&SheetCell, Option<&CellRange>),
    work: &mut Work,
) -> Result<()> {
    work.draw(stage.context, cells::text_work(cell))?;
    let place = if merge.is_none() && is_across(stage.scene, pane.contents.sheet, cell) {
        across(stage, pane, cell, work)?
    } else {
        place(pane, texts, cell, merge)
    };
    cells::draw(stage, styles, pane, cell, &place)
}

fn draw_overflow(
    stage: &mut Stage,
    styles: &Styles,
    pane: &Pane,
    merges: &MergesByRow,
    texts: &[&SheetCell],
    work: &mut Work,
) -> Result<()> {
    let cols = pane.cols.shown.bounds();
    let left = in_cols(texts, &(0..cols.start)).last();
    let right = in_cols(texts, &(cols.end..u32::MAX)).first();
    for cell in left.into_iter().chain(right) {
        let col = cell.pos.col.get();
        let (from, to) = pane.cols.edges(&(col..col + 1));
        if to <= from || merges.covers(col) {
            continue;
        }
        work.draw(stage.context, cells::text_work(cell))?;
        stage.tags.begin_artifact(Artifact::Layout);
        let place = place(pane, texts, cell, None);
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

fn across(stage: &Stage, pane: &Pane, cell: &SheetCell, work: &mut Work) -> Result<Place> {
    let grid = &pane.contents.sheet.grid;
    let mut last = cell.pos;
    while let Some(next) = pos(last.row.get(), last.col.get() + 1)
        && let Some(cell) = grid.cell(next)
        && !cells::has_text(cell)
        && is_across(stage.scene, pane.contents.sheet, cell)
    {
        last = next;
    }
    let columns = last.col.get() - cell.pos.col.get();
    work.charge(stage.context, columns as usize)?;
    let area = pane.range_area(&CellRange::new(cell.pos, last));
    Ok(Place {
        area,
        limits: (area.x, area.right()),
    })
}

fn place(pane: &Pane, texts: &[&SheetCell], cell: &SheetCell, merge: Option<&CellRange>) -> Place {
    if let Some(merge) = merge {
        let area = pane.range_area(merge);
        return Place {
            area,
            limits: (area.x, area.right()),
        };
    }
    let col = cell.pos.col.get();
    let area = pane.range_area(&CellRange::new(cell.pos, cell.pos));
    let before = in_cols(texts, &(0..col)).last();
    let after = in_cols(texts, &(col + 1..u32::MAX)).first();
    let track = pane.cols.track;
    let from = before.map_or(0.0, |cell| track.end(cell.pos.col.get()));
    let to = after.map_or(track.total(), |cell| track.start(cell.pos.col.get()));
    let room = pane.place((from, to), (0.0, 0.0));
    Place {
        area,
        limits: (room.x.min(area.x), room.right().max(area.right())),
    }
}
