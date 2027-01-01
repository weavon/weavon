//! The format of a Word table.

use weavon_scene::tree::{PandocCell, table_shape};
use weavon_scene::{CellAlign, CellFormat, Insets, RowHeight, TableFormat, Width};

use super::*;

/// The format of a Word table cell. The borders are at the top, the end, the
/// bottom and the start.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct SourceCell {
    pub(crate) fill: Option<Rgb>,
    pub(crate) edges: [Option<Edge>; 4],
    /// The part of the free height of the cell above its lines: 0 at the
    /// top, 0.5 in the centre and 1 at the bottom.
    pub(crate) valign: f64,
    /// The height of the empty paragraphs at the end of the cell, in points.
    pub(crate) tail: f64,
    pub(crate) pad: Option<Pad>,
}

/// The space between the edges of a table cell and its lines, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pad {
    pub(crate) top: f64,
    pub(crate) end: f64,
    pub(crate) bottom: f64,
    pub(crate) start: f64,
}

impl Pad {
    pub(crate) fn even(x: f64, y: f64) -> Self {
        Self {
            top: y,
            end: x,
            bottom: y,
            start: x,
        }
    }

    pub(crate) fn x(&self) -> f64 {
        self.start + self.end
    }

    pub(crate) fn y(&self) -> f64 {
        self.top + self.bottom
    }

    pub(crate) fn clamp_x(self, width: f64, min_inner: f64) -> Self {
        let (start, end) = clamp_pair(self.start, self.end, width, min_inner);
        Self { start, end, ..self }
    }

    pub(crate) fn clamp_y(self, height: f64, min_inner: f64) -> Self {
        let (top, bottom) = clamp_pair(self.top, self.bottom, height, min_inner);
        Self {
            top,
            bottom,
            ..self
        }
    }
}

#[inline(never)]
fn clamp_pair(a: f64, b: f64, limit: f64, min_inner: f64) -> (f64, f64) {
    let a = a.max(0.0);
    let b = b.max(0.0);
    let sum = a + b;
    let max_pad = (limit - min_inner.clamp(0.0, limit.max(0.0))).max(0.0);
    if sum <= max_pad || sum <= 0.0 {
        return (a, b);
    }
    let scale = max_pad / sum;
    (a * scale, b * scale)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TablePlace {
    align: SourceAlign,
    indent: f64,
}

impl TablePlace {
    pub(super) fn of(format: &TableFormat) -> Self {
        Self {
            align: format.align,
            indent: signed_points(format.indent),
        }
    }

    pub(crate) fn left(&self, x: f64, w: f64, total: f64) -> f64 {
        match self.align {
            SourceAlign::Center => x + (w - total) / 2.0,
            SourceAlign::End => x + w - total,
            _ => x + self.indent,
        }
    }
}

/// The largest difference between the total of a grid and the preferred
/// width of the table in Word, as a part of that width. Word saves the grid
/// of its own layout. A grid that is not near is from another program.
const GRID_TOLERANCE: f64 = 0.05;

/// How a table row takes its height and breaks between pages.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct RowRule {
    /// The smallest height, in points.
    pub(crate) least: f64,
    /// The row is never higher than `least`.
    pub(crate) exact: bool,
    /// The row breaks where the page ends. Else a row that fits on one page
    /// goes to the next page as a whole.
    pub(crate) splits: bool,
    /// The row draws again on each page of the table.
    header: bool,
}

/// A Word table, in the coordinates of its tree table.
#[derive(Debug)]
pub(crate) struct SourceTable {
    /// The width of each grid column in points.
    grid: Vec<f64>,
    part: Option<f64>,
    pub(crate) place: TablePlace,
    rows: Vec<RowRule>,
    /// The cells of each row, in the order of `Slot::Cell`.
    cells: Vec<Vec<Option<SourceCell>>>,
    pub(crate) pad: Pad,
}

impl SourceTable {
    /// The table of the scene node `source` for the tree table `tree`, when
    /// the rows of both have the same number of cells. `ends` has the last
    /// item of each story that the tree shows.
    pub(super) fn new(
        scene: &SceneDoc,
        source: NodeIx,
        tree: &Table,
        ends: &[(StoryId, usize)],
    ) -> Option<Self> {
        let Some(Attach::Table { table: id }) = &scene.node(source).attach else {
            return None;
        };
        let table = scene.table(*id);
        let shape = scene.table_rows(source);
        if table_shape(tree) != shape {
            return None;
        }
        let format = table.format();
        let pad = pad(format.cell_margins);
        let (mut rows, mut cells) = (Vec::new(), Vec::new());
        let mut last_row = None;
        for (row, &count) in shape.iter().enumerate() {
            let (mut line, mut empty) = (Vec::new(), 0.0f64);
            let mut word_row = last_row.map_or(0, |row: usize| row + 1);
            for col in 0..count {
                let word = scene.cell_source(source, PandocCell::new(row as u32, col));
                let cell = word.and_then(|word| Some((word, table.cells().get(word as usize)?)));
                line.push(cell.map(|(word, cell)| {
                    word_row = cell.row as usize;
                    let tail = scene.cell_story(*id, word).map_or(0.0, |story| {
                        let end = ends
                            .binary_search_by_key(&story, |&(id, _)| id)
                            .ok()
                            .map(|at| ends[at].1 + 1);
                        let items = cell_items(scene, story, cell);
                        let items = items.get(end.unwrap_or(0)..);
                        let tail = blank_height(scene, items.unwrap_or_default());
                        if end.is_none() && cell.rows.get() == 1 {
                            empty = empty.max(tail + pad.y());
                        }
                        tail
                    });
                    source_cell(&cell.format, tail)
                }));
            }
            cells.push(line);
            let mut rule = table.rows().get(word_row).map(row_rule).unwrap_or_default();
            if !rule.exact {
                rule.least = rule.least.max(empty);
            }
            rows.push(rule);
            last_row = Some(word_row);
        }
        Some(Self {
            grid: table.grid().iter().map(|width| points(*width)).collect(),
            part: match format.width {
                Width::Pct { pct } => Some(f64::from(pct.get()) / 5000.0),
                _ => None,
            },
            place: TablePlace::of(format),
            rows,
            cells,
            pad,
        })
    }

    pub(crate) fn cell(&self, row: usize, col: usize) -> SourceCell {
        let cell = self.cells.get(row).and_then(|row| row.get(col));
        cell.copied().flatten().unwrap_or_default()
    }

    pub(crate) fn row(&self, row: usize) -> RowRule {
        self.rows.get(row).copied().unwrap_or_default()
    }

    pub(crate) fn header_rows(&self) -> usize {
        self.rows.iter().take_while(|row| row.header).count()
    }

    pub(crate) fn widths(&self, columns: usize, w: f64, room: f64) -> Option<Vec<f64>> {
        if self.grid.len() != columns || self.grid.iter().any(|width| *width <= 0.0) {
            return None;
        }
        let grid: f64 = self.grid.iter().sum();
        let preferred = self.part.map(|part| part * w);
        let total = preferred.filter(|total| (grid / total - 1.0).abs() > GRID_TOLERANCE);
        let scale = total.unwrap_or(grid).min(room) / grid;
        Some(self.grid.iter().map(|width| width * scale).collect())
    }
}

pub(super) fn source_cell(format: &CellFormat, tail: f64) -> SourceCell {
    let b = format.borders;
    SourceCell {
        fill: format.shading.and_then(|shading| rgb(shading.fill)),
        edges: [edge(b.top), edge(b.end), edge(b.bottom), edge(b.start)],
        valign: match format.vertical_align {
            CellAlign::Center => 0.5,
            CellAlign::Bottom => 1.0,
            _ => 0.0,
        },
        tail,
        pad: format.margins.map(pad),
    }
}

pub(super) fn pad(margins: Insets) -> Pad {
    Pad {
        top: points(margins.top),
        end: points(margins.end),
        bottom: points(margins.bottom),
        start: points(margins.start),
    }
}

pub(super) fn row_rule(row: &weavon_scene::Row) -> RowRule {
    let (least, exact) = match row.height {
        RowHeight::AtLeast { length } => (points(length), false),
        RowHeight::Exact { length } => (points(length), true),
        _ => (0.0, false),
    };
    RowRule {
        least,
        exact: exact && least > 0.0,
        splits: !row.cant_split,
        header: row.header,
    }
}

/// The items of a cell. A cell over more than one row also has the empty
/// paragraphs of the cells that continue it, and Word does not show them.
pub(super) fn cell_items<'s>(
    scene: &'s SceneDoc,
    story: StoryId,
    cell: &weavon_scene::Cell,
) -> &'s [Content] {
    let mut items = scene.story(story).items();
    for _ in 1..cell.rows.get() {
        match items.split_last() {
            Some((Content::Para { para }, rest)) if blank(scene, *para).is_some() => items = rest,
            _ => break,
        }
    }
    items
}

fn blank_height(scene: &SceneDoc, items: &[Content]) -> f64 {
    let blanks = items.iter().filter_map(|item| match item {
        Content::Para { para } => match blank(scene, *para) {
            Some(Blank::Line(format)) => Some(format.full_height()),
            _ => None,
        },
        _ => None,
    });
    blanks.sum()
}
