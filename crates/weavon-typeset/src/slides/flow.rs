//! The paragraphs and the tables of a text box, one below the other.

use weavon_scene::{
    Border, CellAlign, Content, Insets, RowHeight, StoryId, Table as SourceTable, TableId,
};

use super::stage::{ARIAL_LINE, Area, BLACK, Look, Stage, WHITE, points};
use super::text::{self, Fit, Laid, Para, Piece, Tagging, source_para};
use crate::PdfResult as Result;
use crate::font::Font;
use crate::layout::Align;
use crate::tags::{Attributes, HeaderScope, Mark};

/// The most tables inside each other that the layout draws.
const MAX_TABLE_DEPTH: usize = 8;

enum Block {
    Text(Laid),
    Table(Table),
}

/// The laid out content of a story.
#[derive(Default)]
pub(crate) struct Flow {
    blocks: Vec<(f64, Block)>,
    pub(crate) height: f64,
    /// The width of the widest line or table.
    pub(crate) width: f64,
}

struct Table {
    id: TableId,
    /// The left edge of each column and the right edge of the last one.
    cols: Vec<f64>,
    /// The top edge of each row and the bottom edge of the last one.
    rows: Vec<f64>,
    /// The content of each cell, in the order of the table.
    cells: Vec<Flow>,
}

pub(crate) fn lay_out(
    stage: &mut Stage,
    story: StoryId,
    width: f64,
    fit: Fit,
    wrap: bool,
    depth: usize,
) -> Result<Flow> {
    let scene = stage.scene;
    let mut flow = Flow::default();
    let mut paras: Vec<Para> = Vec::new();
    for item in scene.story(story).items() {
        match item {
            Content::Para { para } => paras.push(source_para(stage, scene.para(*para), fit)?),
            Content::Table { table } if depth < MAX_TABLE_DEPTH => {
                flow.push_text(stage, &mut paras, width, wrap);
                let table = lay_out_table(stage, *table, fit, depth)?;
                flow.push(
                    table.rows.last().copied().unwrap_or_default(),
                    table.cols.last().copied().unwrap_or_default(),
                    Block::Table(table),
                );
            }
            _ => {}
        }
    }
    flow.push_text(stage, &mut paras, width, wrap);
    Ok(flow)
}

impl Flow {
    fn push(&mut self, height: f64, width: f64, block: Block) {
        self.blocks.push((self.height, block));
        self.height += height;
        self.width = self.width.max(width);
    }

    fn push_text(&mut self, stage: &mut Stage, paras: &mut Vec<Para>, width: f64, wrap: bool) {
        if !paras.is_empty() {
            let laid = text::lay_out(stage, &std::mem::take(paras), width, wrap);
            self.push(laid.height, laid.width, Block::Text(laid));
        }
    }
}

/// The distance from each edge of a cell to its text.
fn margins(source: &SourceTable, own: Option<Insets>) -> Insets {
    own.unwrap_or(source.format().cell_margins)
}

/// Adds up sizes to positions that start at 0.
fn positions(sizes: &[f64]) -> Vec<f64> {
    let mut at = 0.0;
    let mut out = vec![0.0];
    for size in sizes {
        at += size;
        out.push(at);
    }
    out
}

fn between(positions: &[f64], from: u32, count: u32) -> (f64, f64) {
    let at = |index: u32| positions.get(index as usize).copied().unwrap_or_default();
    let start = at(from);
    (start, (at(from.saturating_add(count)) - start).max(0.0))
}

fn lay_out_table(stage: &mut Stage, id: TableId, fit: Fit, depth: usize) -> Result<Table> {
    let scene = stage.scene;
    let source = scene.table(id);
    let widths: Vec<f64> = source.grid().iter().map(|width| points(*width)).collect();
    let cols = positions(&widths);
    let mut heights: Vec<f64> = source
        .rows()
        .iter()
        .map(|row| match row.height {
            RowHeight::AtLeast { length } | RowHeight::Exact { length } => points(length),
            _ => 0.0,
        })
        .collect();
    let mut cells = Vec::with_capacity(source.cells().len());
    for (index, cell) in source.cells().iter().enumerate() {
        let insets = margins(source, cell.format.margins);
        let (_, width) = between(&cols, cell.col, cell.cols.get());
        let inner = (width - points(insets.start) - points(insets.end)).max(1.0);
        let flow = match scene.cell_story(id, index as u32) {
            Some(story) => lay_out(stage, story, inner, fit, true, depth + 1)?,
            None => Flow::default(),
        };
        // The last row of a cell takes the height that the other rows do not
        // have.
        let first = cell.row as usize;
        let last = first + cell.rows.get() as usize - 1;
        let need = flow.height + points(insets.top) + points(insets.bottom);
        let have: f64 = heights.get(first..=last).unwrap_or_default().iter().sum();
        if let Some(height) = heights.get_mut(last) {
            *height += (need - have).max(0.0);
        }
        cells.push(flow);
    }
    Ok(Table {
        id,
        cols,
        rows: positions(&heights),
        cells,
    })
}

pub(crate) fn draw(stage: &mut Stage, flow: &Flow, area: Area, tagging: Tagging) -> Result<()> {
    for (top, block) in &flow.blocks {
        let area = Area::new(area.x, area.y + top, area.w, area.h - top);
        match block {
            Block::Text(laid) => text::draw(stage, laid, area, tagging),
            Block::Table(table) => draw_table(stage, table, area)?,
        }
    }
    Ok(())
}

fn draw_table(stage: &mut Stage, table: &Table, area: Area) -> Result<()> {
    let source = stage.scene.table(table.id);
    let place = |cell: &weavon_scene::Cell| {
        let (x, w) = between(&table.cols, cell.col, cell.cols.get());
        let (y, h) = between(&table.rows, cell.row, cell.rows.get());
        Area::new(area.x + x, area.y + y, w, h)
    };
    stage.mark(Mark::Artifact);
    for cell in source.cells() {
        if let Some(shading) = cell.format.shading {
            let color = stage.color(shading.fill, WHITE);
            stage.fill(place(cell), color);
        }
    }
    draw_borders(stage, source, &place);
    stage.tags.begin("Table");
    let mut row = None;
    for (cell, flow) in source.cells().iter().zip(&table.cells) {
        if row != Some(cell.row) {
            if row.is_some() {
                stage.tags.end();
            }
            stage.tags.begin("TR");
            row = Some(cell.row);
        }
        let header = source
            .rows()
            .get(cell.row as usize)
            .is_some_and(|row| row.header);
        let elem = stage.tags.begin(if header { "TH" } else { "TD" });
        stage.tags.set_attributes(
            elem,
            Attributes::Cell {
                scope: header.then_some(HeaderScope::Column),
                columns: cell.cols.get() as usize,
                rows: cell.rows.get() as usize,
            },
        );
        let area = place(cell);
        let insets = margins(source, cell.format.margins);
        let (top, bottom) = (points(insets.top), points(insets.bottom));
        let free = (area.h - top - bottom - flow.height).max(0.0);
        let shift = match cell.format.vertical_align {
            CellAlign::Center => free / 2.0,
            CellAlign::Bottom => free,
            _ => 0.0,
        };
        let inner = Area::new(
            area.x + points(insets.start),
            area.y + top + shift,
            (area.w - points(insets.start) - points(insets.end)).max(1.0),
            flow.height,
        );
        draw(stage, flow, inner, Tagging::Each("P"))?;
        stage.tags.end();
    }
    if row.is_some() {
        stage.tags.end();
    }
    stage.tags.end();
    Ok(())
}

fn draw_borders(
    stage: &mut Stage,
    source: &SourceTable,
    place: &dyn Fn(&weavon_scene::Cell) -> Area,
) {
    let outer = source.format().borders;
    let (rows, cols) = (source.rows().len() as u32, source.grid().len() as u32);
    for cell in source.cells() {
        let own = cell.format.borders;
        let edge = |own: Option<Border>, at_edge: bool, outer: Option<Border>, inside| {
            own.or(if at_edge { outer } else { inside })
        };
        let Area { x, y, w, h } = place(cell);
        let (last_row, last_col) = (cell.row + cell.rows.get(), cell.col + cell.cols.get());
        let edges = [
            (
                edge(own.top, cell.row == 0, outer.top, outer.inside_h),
                [x, y, x + w, y],
            ),
            (
                edge(own.bottom, last_row >= rows, outer.bottom, outer.inside_h),
                [x, y + h, x + w, y + h],
            ),
            (
                edge(own.start, cell.col == 0, outer.start, outer.inside_v),
                [x, y, x, y + h],
            ),
            (
                edge(own.end, last_col >= cols, outer.end, outer.inside_v),
                [x + w, y, x + w, y + h],
            ),
        ];
        for (border, line) in edges {
            if let Some(border) = border.filter(|border| points(border.width) > 0.0) {
                stage.border(&border, line, 1.0);
            }
        }
    }
}

/// Draws a short text in the center of `area`, for content that the page
/// cannot show.
pub(crate) fn draw_note(stage: &mut Stage, area: Area, note: &str) {
    let look = Look {
        font: Font::REGULAR,
        size: 10.0,
        line: ARIAL_LINE,
        color: BLACK,
        underline: false,
        strike: false,
        highlight: None,
        rise: 0.0,
        spacing: 0.0,
        link: None,
    };
    let mut para = Para::new(Align::Center, look);
    para.pieces.push(Piece::Text(note.to_owned(), look));
    let laid = text::lay_out(stage, &[para], area.w, true);
    let top = area.y + ((area.h - laid.height) / 2.0).max(0.0);
    let area = Area::new(area.x, top, area.w, laid.height);
    text::draw(stage, &laid, area, Tagging::Inside);
}
