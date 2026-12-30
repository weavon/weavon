//! Joins the fragments of one table that an earlier step cut into pieces.
//!
//! Two fragments join when the second is directly below the first, their
//! columns are at the same places, and no other text is between them. A
//! fragment with its own column headings starts a new table, unless it
//! repeats the headings of the first fragment.

use crate::geometry::Interval;
use crate::grid::{Cell, Column, TableGrid};

const LOOK_BACK: usize = 64;

/// One item of the page, in reading order.
#[derive(Clone, Debug, PartialEq)]
pub enum FlowItem {
    /// A table, or a fragment of one.
    Table(TableGrid),
    /// Text that ends a table, with its horizontal range.
    Text(Interval),
    /// The header or the footer of a page.
    RunningHeader,
    /// The end of a page. The next item is at the top of a new page.
    PageBreak,
}

/// Limits for [`merge_fragments`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergeOptions {
    /// The largest vertical gap between two fragments of one table, as a
    /// multiple of the font size.
    pub max_gap_em: f32,
    /// How far apart the edges of two texts in one column can be, as a
    /// multiple of the font size. It applies when the texts do not overlap.
    pub column_tolerance_em: f32,
    /// Whether a table continues below a running header and on the next page.
    pub across_running_headers: bool,
}

impl Default for MergeOptions {
    /// A gap of 2.5 em, a tolerance of 0.5 em, and no table across a running
    /// header.
    fn default() -> Self {
        Self {
            max_gap_em: 2.5,
            column_tolerance_em: 0.5,
            across_running_headers: false,
        }
    }
}

/// Joins the table fragments of `items`. All other items keep their order.
/// The search for the first part of a table ends 64 items above the fragment.
///
/// The field [`Row::source`] of each row becomes the index in `items` of the
/// fragment that had the row.
///
/// [`Row::source`]: crate::grid::Row::source
pub fn merge_fragments(items: Vec<FlowItem>, options: &MergeOptions) -> Vec<FlowItem> {
    merge_with_budget(items, options, usize::MAX)
}

struct FragmentEnd {
    page: usize,
    bottom: f32,
    em: f32,
}

pub(crate) fn merge_with_budget(
    items: Vec<FlowItem>,
    options: &MergeOptions,
    mut cells_left: usize,
) -> Vec<FlowItem> {
    let mut merged = Vec::with_capacity(items.len());
    let mut page = 0;
    for (source, item) in items.into_iter().enumerate() {
        let FlowItem::Table(mut grid) = item else {
            if matches!(item, FlowItem::PageBreak) {
                page += 1;
            }
            merged.push((item, None));
            continue;
        };
        for row in &mut grid.rows {
            row.source = source;
        }
        let end = FragmentEnd {
            page,
            bottom: grid.y.hi,
            em: grid.em,
        };
        if let Some((above, previous)) = table_above(&mut merged, grid.x, options)
            && let Some(places) = continuation(above, &grid, previous, page, options)
            && let Some(remaining) = budget_after_merge(above, &grid, &places, cells_left)
            && let Some(layout) = layout(above, &grid, &places)
        {
            append(above, grid, layout);
            *previous = end;
            cells_left = remaining;
        } else {
            merged.push((FlowItem::Table(grid), Some(end)));
        }
    }
    merged.into_iter().map(|(item, _)| item).collect()
}

fn table_above<'g>(
    items: &'g mut [(FlowItem, Option<FragmentEnd>)],
    x: Interval,
    options: &MergeOptions,
) -> Option<(&'g mut TableGrid, &'g mut FragmentEnd)> {
    for (item, end) in items.iter_mut().rev().take(LOOK_BACK) {
        match item {
            FlowItem::Table(grid) if grid.x.overlap(x) > 0.0 => return Some((grid, end.as_mut()?)),
            FlowItem::Text(text) if text.overlap(x) > 0.0 => return None,
            FlowItem::Table(_) | FlowItem::Text(_) => {}
            FlowItem::RunningHeader | FlowItem::PageBreak if options.across_running_headers => {}
            FlowItem::RunningHeader | FlowItem::PageBreak => return None,
        }
    }
    None
}

#[derive(Clone, Copy)]
enum Place {
    Existing(usize, usize),
    New,
}

fn continuation(
    above: &TableGrid,
    below: &TableGrid,
    previous: &FragmentEnd,
    page: usize,
    options: &MergeOptions,
) -> Option<Vec<Place>> {
    if !above.is_consistent() || !below.is_consistent() {
        return None;
    }
    let em = previous.em.max(below.em);
    let gap = below.y.lo - previous.bottom;
    if previous.page == page && !(-0.5 * em..=options.max_gap_em * em).contains(&gap) {
        return None;
    }
    if below.header_rows > 0 && !same_header(above, below) {
        return None;
    }
    align(
        &above.columns,
        &below.columns,
        options.column_tolerance_em * em,
    )
}

fn same_header(above: &TableGrid, below: &TableGrid) -> bool {
    fn heading(cell: &Cell) -> (usize, usize, &str) {
        (cell.column, cell.col_span, &cell.text)
    }
    let upper = &above.rows[..above.header_rows];
    let lower = &below.rows[..below.header_rows];
    upper.len() == lower.len()
        && upper
            .iter()
            .zip(lower)
            .all(|(a, b)| a.cells.iter().map(heading).eq(b.cells.iter().map(heading)))
}

fn budget_after_merge(
    above: &TableGrid,
    below: &TableGrid,
    places: &[Place],
    spare: usize,
) -> Option<usize> {
    let added = places
        .iter()
        .filter(|place| matches!(place, Place::New))
        .count();
    let columns = above.columns.len().checked_add(added)?;
    let rows = above
        .rows
        .len()
        .checked_add(below.rows.len() - below.header_rows)?;
    let merged = rows.checked_mul(columns)?;
    let upper = above.rows.len().checked_mul(above.columns.len())?;
    let lower = below.rows.len().checked_mul(below.columns.len())?;
    spare
        .saturating_add(upper)
        .saturating_add(lower)
        .checked_sub(merged)
}

fn align(above: &[Column], below: &[Column], tolerance: f32) -> Option<Vec<Place>> {
    let mut places: Vec<Place> = Vec::with_capacity(below.len());
    let (mut next, mut matched) = (0, 0);
    for (index, column) in below.iter().enumerate() {
        let x = text_range(column);
        let near = |other: &Column| {
            let other = text_range(other);
            other.shares_column(x)
                || other.overlap(x) >= -tolerance && {
                    let edges = [
                        other.lo - x.lo,
                        other.hi - x.hi,
                        other.center() - x.center(),
                    ];
                    edges.iter().any(|edge| edge.abs() <= tolerance)
                }
        };
        let Some(first) = above.iter().position(near) else {
            places.push(Place::New);
            continue;
        };
        let last = above.iter().rposition(near)?;
        let is_label = index == 0;
        let shares_label = index == 1 && first == 0 && next == 1;
        if (last > first && !is_label) || (first < next && !shares_label) {
            return None;
        }
        places.push(Place::Existing(first, last));
        next = last + 1;
        matched += 1;
    }
    (matched >= 2 && matched * 2 >= below.len()).then_some(places)
}

struct Layout {
    columns: Vec<Column>,
    upper: Vec<usize>,
    lower: Vec<(usize, usize)>,
}

fn layout(above: &TableGrid, below: &TableGrid, places: &[Place]) -> Option<Layout> {
    let mut columns: Vec<(Column, Option<usize>)> = Vec::new();
    for (index, &column) in above.columns.iter().enumerate() {
        columns.push((column, Some(index)));
    }
    for (column, place) in below.columns.iter().zip(places) {
        match *place {
            Place::Existing(first, last) if first == last => {
                let old = &mut columns[first].0;
                old.ink = old
                    .ink
                    .into_iter()
                    .chain(column.ink)
                    .reduce(Interval::union);
            }
            Place::Existing(..) => {}
            Place::New => columns.push((*column, None)),
        }
    }
    weavon_base::sort::sort_by(&mut columns, |a, b| {
        text_range(&a.0)
            .center()
            .total_cmp(&text_range(&b.0).center())
    });

    let mut old_places = vec![0; above.columns.len()];
    let mut new_places = Vec::new();
    for (index, (_, old)) in columns.iter().enumerate() {
        match *old {
            Some(old) => old_places[old] = index,
            None => new_places.push(index),
        }
    }
    if !old_places.is_sorted() {
        return None;
    }
    let mut new_places = new_places.into_iter();
    let mut spans = Vec::with_capacity(places.len());
    for place in places {
        spans.push(match *place {
            Place::Existing(first, last) => (old_places[first], old_places[last]),
            Place::New => {
                let index = new_places.next()?;
                (index, index)
            }
        });
    }
    if !spans.windows(2).all(|pair| pair[0].1 <= pair[1].0) {
        return None;
    }
    Some(Layout {
        columns: columns.into_iter().map(|(column, _)| column).collect(),
        upper: old_places,
        lower: spans,
    })
}

fn append(above: &mut TableGrid, below: TableGrid, layout: Layout) {
    for cell in above.rows.iter_mut().flat_map(|row| &mut row.cells) {
        let last = layout.upper[cell.column + cell.col_span - 1];
        cell.column = layout.upper[cell.column];
        cell.col_span = last.abs_diff(cell.column) + 1;
    }
    for mut row in below.rows.into_iter().skip(below.header_rows) {
        row.cells = moved_cells(row.cells, &layout.lower);
        above.rows.push(row);
    }
    above.columns = layout.columns;
    close_frames(&mut above.columns);
    above.x = above.x.union(below.x);
    above.y = above.y.union(below.y);
}

fn moved_cells(cells: Vec<Cell>, spans: &[(usize, usize)]) -> Vec<Cell> {
    let mut moved: Vec<Cell> = Vec::with_capacity(cells.len());
    for mut cell in cells {
        let last = spans[cell.column + cell.col_span - 1].1;
        cell.column = spans[cell.column].0;
        cell.col_span = last.abs_diff(cell.column) + 1;
        match moved.last_mut() {
            Some(before) if before.column + before.col_span > cell.column => {
                before.col_span = last.abs_diff(before.column) + 1;
                before.text.push(' ');
                before.text.push_str(&cell.text);
                before.pieces.append(&mut cell.pieces);
            }
            _ => moved.push(cell),
        }
    }
    moved
}

fn close_frames(columns: &mut [Column]) {
    for index in 1..columns.len() {
        let (left, right) = (text_range(&columns[index - 1]), text_range(&columns[index]));
        let border = columns[index].frame.lo;
        let is_shared = (columns[index - 1].frame.hi - border).abs() < 0.01;
        if !is_shared || border < left.hi || right.lo < border {
            let border = left.hi.midpoint(right.lo);
            columns[index - 1].frame.hi = border;
            columns[index].frame.lo = border;
        }
    }
}

fn text_range(column: &Column) -> Interval {
    column.ink.unwrap_or(column.frame)
}
