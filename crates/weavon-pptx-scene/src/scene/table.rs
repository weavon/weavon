//! The grid of a table, and the formats of its cells.

use super::paint::{LineParts, Painter};
use super::text::{Writer, insets};
use super::{Cell, Table, table_style};
use crate::geometry::Emu;
use crate::inherit::Bases;
use crate::source::{self, LineSource, RunSource, Sides, TableCell, TablePartStyle, TableStyle};
use crate::units::mul_div;

/// What the lowering of a table found in the source.
#[derive(Default)]
pub(super) struct Faults {
    /// A merged cell covers a cell with its own text, or a place outside the
    /// table.
    pub(super) has_bad_merge: bool,
    /// The style of the table has no definition.
    pub(super) unknown_style: Option<String>,
}

/// The number of columns, which is the longest row or the grid.
pub(super) fn column_count(table: &source::Table) -> usize {
    let longest = table.rows.iter().map(|row| row.cells.len()).max();
    table.columns.len().max(longest.unwrap_or_default())
}

/// The table styles of a deck.
pub(super) type Styles<'a> = &'a [TableStyle];

pub(super) const fn styles(source: &[TableStyle]) -> Styles<'_> {
    source
}

#[inline(never)]
pub(super) fn lower(
    source: &source::Table,
    frame_width: Emu,
    bases: &Bases<'_>,
    writer: &Writer<'_>,
    styles: Styles<'_>,
) -> (Table, Faults) {
    let mut faults = Faults::default();
    let columns = column_count(source);
    let style = match &source.style {
        None => None,
        Some(id) => {
            let found = styles
                .iter()
                .find(|style| style.id.eq_ignore_ascii_case(id))
                .map(StyleSlot::Borrowed)
                .or_else(|| table_style::built_in(id).map(StyleSlot::Owned));
            if found.is_none() {
                faults.unknown_style = Some(id.clone());
            }
            found
        }
    };
    let look = Look {
        style,
        parts: source.parts,
        rows: source.rows.len(),
        columns,
    };
    let mut grid = Grid::new(source, columns);
    let mut cells = Vec::new();
    for (row, line) in source.rows.iter().enumerate() {
        let mut next = 0;
        for cell in &line.cells {
            if writer.painter.meter.is_over() {
                break;
            }
            let place = if grid.is_full(row) {
                Some(next)
            } else {
                grid.free_from(row, next)
            };
            let Some(column) = place else {
                faults.has_bad_merge = true;
                break;
            };
            next = column + 1;
            if is_covered(cell) {
                if grid.is_taken(row, column) {
                    continue;
                }
                faults.has_bad_merge = true;
                if !has_text(cell) {
                    continue;
                }
            }
            let place = grid.place(row, column, cell);
            faults.has_bad_merge |= place.is_cut;
            cells.push(look.cell(cell, &place, bases, writer));
        }
    }
    let table = Table {
        columns: widths(source, columns, frame_width),
        rows: source
            .rows
            .iter()
            .map(|row| row.height.max(Emu::ZERO))
            .collect(),
        has_header: source.parts.first_row,
        cells,
    };
    (table, faults)
}

/// The columns with no width share the part of the frame that the other
/// columns leave.
#[inline(never)]
fn widths(source: &source::Table, columns: usize, frame: Emu) -> Vec<Emu> {
    let mut widths: Vec<Emu> = source.columns.iter().map(|w| (*w).max(Emu::ZERO)).collect();
    widths.resize(columns, Emu::ZERO);
    let used = widths
        .iter()
        .fold(Emu::ZERO, |sum, width| sum.saturating_add(*width));
    let empty = widths.iter().filter(|width| **width == Emu::ZERO).count() as i128;
    let free = i128::from(frame.saturating_sub(used).max(Emu::ZERO).get());
    let edge = |index: i128| mul_div(free, index, empty) as i64;
    let zeros = widths.iter_mut().filter(|width| **width == Emu::ZERO);
    for (index, width) in (0..).zip(zeros) {
        *width = Emu::saturating(edge(index + 1) - edge(index));
    }
    widths
}

fn is_covered(cell: &TableCell) -> bool {
    cell.h_merge || cell.v_merge
}

fn has_text(cell: &TableCell) -> bool {
    let mut paragraphs = cell.text.paragraphs.iter();
    paragraphs.any(|paragraph| !paragraph.runs.is_empty())
}

struct Place {
    row: usize,
    column: usize,
    row_span: usize,
    column_span: usize,
    /// The spans of the source are larger.
    is_cut: bool,
}

struct Grid<'a> {
    source: &'a source::Table,
    columns: usize,
    taken: Vec<bool>,
    /// PowerPoint writes one `a:tc` per column. For a compact row, count the
    /// omitted cells that a span can still cover.
    omitted: Vec<Option<usize>>,
}

impl<'a> Grid<'a> {
    #[inline(never)]
    fn new(source: &'a source::Table, columns: usize) -> Self {
        let is_full =
            |row: &source::TableRow| row.cells.len() >= columns || row.cells.iter().any(is_covered);
        Self {
            source,
            columns,
            taken: vec![false; columns * source.rows.len()],
            omitted: source
                .rows
                .iter()
                .map(|row| (!is_full(row)).then(|| columns - row.cells.len()))
                .collect(),
        }
    }

    fn is_full(&self, row: usize) -> bool {
        self.omitted.get(row).is_some_and(Option::is_none)
    }

    fn is_taken(&self, row: usize, column: usize) -> bool {
        let index = row * self.columns + column;
        self.taken.get(index).copied().unwrap_or(true)
    }

    fn free_from(&self, row: usize, column: usize) -> Option<usize> {
        (column..self.columns).find(|column| !self.is_taken(row, *column))
    }

    fn can_cover(&self, row: usize, column: usize) -> bool {
        let cell = self
            .source
            .rows
            .get(row)
            .and_then(|row| row.cells.get(column));
        column < self.columns
            && !self.is_taken(row, column)
            && (!self.is_full(row) || cell.is_none_or(is_covered))
    }

    #[inline(never)]
    fn place(&mut self, row: usize, column: usize, cell: &TableCell) -> Place {
        let span = |span: Option<u32>| span.unwrap_or(1).max(1) as usize;
        let (rows, columns) = if is_covered(cell) {
            (1, 1)
        } else {
            (span(cell.row_span), span(cell.grid_span))
        };
        let available = |row: usize| {
            self.omitted
                .get(row)
                .copied()
                .flatten()
                .unwrap_or(usize::MAX)
        };
        let column_span = 1
            + (1..columns)
                .take(available(row))
                .take_while(|next| self.can_cover(row, column + next))
                .count();
        let covered = column..column + column_span;
        let row_span = 1
            + (1..rows)
                .take_while(|next| {
                    available(row + next) >= column_span
                        && covered
                            .clone()
                            .all(|column| self.can_cover(row + next, column))
                })
                .count();
        for (offset, row) in (row..row + row_span).enumerate() {
            if let Some(Some(remaining)) = self.omitted.get_mut(row) {
                *remaining -= column_span - usize::from(offset == 0);
            }
            let start = row * self.columns;
            let slots = self.taken.iter_mut().skip(start + column);
            slots.take(column_span).for_each(|slot| *slot = true);
        }
        Place {
            row,
            column,
            row_span,
            column_span,
            is_cut: row_span < rows || column_span < columns,
        }
    }
}

enum StyleSlot<'a> {
    Borrowed(&'a TableStyle),
    Owned(Box<TableStyle>),
}

impl StyleSlot<'_> {
    fn get(&self) -> &TableStyle {
        match self {
            Self::Borrowed(style) => style,
            Self::Owned(style) => style,
        }
    }
}

impl Drop for StyleSlot<'_> {
    #[inline(never)]
    fn drop(&mut self) {}
}

/// The style of a table, and the parts of it that apply.
struct Look<'a> {
    style: Option<StyleSlot<'a>>,
    parts: source::TableParts,
    rows: usize,
    columns: usize,
}

/// A part of a table style, and the edges of its area that a cell touches.
struct Touch<'a> {
    style: &'a TablePartStyle,
    at: Sides<bool>,
}

impl Look<'_> {
    /// The parts of the style for a cell. A later part counts before an
    /// earlier part (ECMA-376 17.7.6).
    #[inline(never)]
    fn touches(&self, place: &Place) -> Vec<Touch<'_>> {
        let Some(slot) = &self.style else {
            return Vec::new();
        };
        let (style, parts) = (slot.get(), self.parts);
        let table = Sides {
            left: place.column == 0,
            top: place.row == 0,
            right: place.column + place.column_span >= self.columns,
            bottom: place.row + place.row_span >= self.rows,
        };
        let row = Sides {
            top: true,
            bottom: true,
            ..table
        };
        let column = Sides {
            left: true,
            right: true,
            ..table
        };
        let in_head = parts.first_row && table.top;
        let in_foot = parts.last_row && table.bottom;
        let in_first = parts.first_column && table.left;
        let in_last = parts.last_column && table.right;
        let is_odd =
            |index: usize, has_head: bool| (index - usize::from(has_head)).is_multiple_of(2);
        let mut found = vec![Touch {
            style: &style.whole,
            at: table,
        }];
        let mut add = |applies: bool, style, at| {
            if applies {
                found.push(Touch { style, at });
            }
        };
        if parts.band_columns && !in_first && !in_last {
            let is_first = is_odd(place.column, parts.first_column);
            add(is_first, &style.band1_columns, column);
            add(!is_first, &style.band2_columns, column);
        }
        if parts.band_rows && !in_head && !in_foot {
            let is_first = is_odd(place.row, parts.first_row);
            add(is_first, &style.band1_rows, row);
            add(!is_first, &style.band2_rows, row);
        }
        add(in_head, &style.first_row, row);
        add(in_foot, &style.last_row, row);
        add(in_first, &style.first_column, column);
        add(in_last, &style.last_column, column);
        found
    }

    #[inline(never)]
    fn cell(
        &self,
        source: &TableCell,
        place: &Place,
        bases: &Bases<'_>,
        writer: &Writer<'_>,
    ) -> Cell {
        let painter = &writer.painter;
        painter.meter.add(size_of::<Cell>());
        let touches = self.touches(place);
        let mut text = RunSource::default();
        for touch in touches.iter().rev() {
            text.inherit(&touch.style.text);
        }
        let of_style = |touch: &Touch<'_>| match (&touch.style.fill, &touch.style.fill_ref) {
            (Some(own), _) => Some(painter.fill(own, None)),
            (None, Some(reference)) => Some(painter.styled_fill(reference)),
            (None, None) => None,
        };
        let fill = match &source.fill {
            Some(own) => painter.fill(own, None),
            None => touches.iter().rev().find_map(of_style).flatten(),
        };
        let mut lines = Sides::<LineParts>::default();
        for Touch { style, at } in touches {
            let (edges, h, v) = (&style.lines, &style.inside_h, &style.inside_v);
            lines.apply(
                painter,
                [
                    if at.left { &edges.left } else { v },
                    if at.top { &edges.top } else { h },
                    if at.right { &edges.right } else { v },
                    if at.bottom { &edges.bottom } else { h },
                ],
            );
        }
        let own = &source.lines;
        lines.apply(painter, [&own.left, &own.top, &own.right, &own.bottom]);
        let cascade = bases.text_of_other(text, Some(&source.text.list_style));
        Cell {
            row: place.row as u32,
            column: place.column as u32,
            row_span: place.row_span as u32,
            column_span: place.column_span as u32,
            insets: insets(source.insets),
            anchor: source.anchor.unwrap_or_default(),
            direction: source.direction.unwrap_or_default(),
            fill,
            lines: Sides {
                left: lines.left.finish(),
                top: lines.top.finish(),
                right: lines.right.finish(),
                bottom: lines.bottom.finish(),
            },
            paragraphs: writer.paragraphs(&source.text.paragraphs, &cascade),
        }
    }
}

impl Sides<LineParts> {
    /// `over` has the left, the top, the right and the bottom line.
    #[inline(never)]
    fn apply(&mut self, painter: &Painter<'_>, over: [&Option<LineSource>; 4]) {
        let sides = [
            &mut self.left,
            &mut self.top,
            &mut self.right,
            &mut self.bottom,
        ];
        for (side, own) in sides.into_iter().zip(over) {
            if let Some(own) = own {
                side.apply(painter, own);
            }
        }
    }
}
