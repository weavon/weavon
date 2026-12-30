//! Row heights, cells merged over rows, and the breaks of a table across pages.

use crate::CompatMode;
use crate::units::Twips;

/// The height rule of a row (`w:trHeight` with `w:hRule`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowHeight {
    /// As tall as the content.
    #[default]
    Auto,
    /// Room for the content of at least this height. This is the rule when `w:hRule` is absent.
    AtLeast(Twips),
    /// This height. Word cuts off content that does not fit.
    Exact(Twips),
}

/// The heights of one cell that [`RowHeight::resolve`] reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellHeight {
    /// The height of the content, with the space before and after its paragraphs. Zero for a
    /// cell that is merged over several rows.
    pub content: Twips,
    /// The top margin of the cell.
    pub margin_top: Twips,
    /// The bottom margin of the cell.
    pub margin_bottom: Twips,
}

fn bottom_margin(cells: &[CellHeight]) -> Twips {
    cells
        .iter()
        .map(|cell| cell.margin_bottom)
        .max()
        .unwrap_or_default()
        .at_least_zero()
}

impl RowHeight {
    /// A row with a minimum height reserves its largest top margin above all cells.
    #[must_use]
    pub fn shared_top(self, cells: &[CellHeight]) -> Twips {
        if matches!(self, Self::AtLeast(_)) {
            cells
                .iter()
                .map(|cell| cell.margin_top)
                .max()
                .unwrap_or_default()
                .at_least_zero()
        } else {
            Twips::ZERO
        }
    }

    /// The distance from the top line of a row to the top line of the row below it.
    ///
    /// `top_line` comes from [`top_line`]. The line and the cell margins come on top of a least
    /// height. An exact height holds the line and the top margins, and only the largest bottom
    /// margin comes on top of it.
    #[must_use]
    pub fn resolve(self, top_line: Twips, cells: &[CellHeight]) -> Twips {
        if let Self::Exact(height) = self {
            return height.at_least_zero() + bottom_margin(cells);
        }
        let top_line = top_line.at_least_zero();
        let top = self.shared_top(cells);
        let content = cells
            .iter()
            .map(|cell| {
                cell.margin_top.max(top)
                    + cell.content.at_least_zero()
                    + cell.margin_bottom.at_least_zero()
            })
            .max()
            .unwrap_or_default();
        self.least(top_line, cells).max(top_line + content)
    }

    /// The part of the row's height that does not depend on its content. A row starts on a page
    /// only where this part fits.
    #[must_use]
    pub fn least(self, top_line: Twips, cells: &[CellHeight]) -> Twips {
        let top_line = top_line.at_least_zero();
        match self {
            Self::Auto => top_line,
            Self::AtLeast(height) => {
                top_line + self.shared_top(cells) + bottom_margin(cells) + height.at_least_zero()
            }
            Self::Exact(_) => self.resolve(top_line, cells),
        }
    }
}

/// The width of the line at the top of a row, which takes room in the row.
///
/// `own` is the widest top line of the cells of the row, and `above` the widest bottom line of
/// the cells of the row before it, in eighths of a point. From compatibility mode 15 on, the
/// line above does not count: a row with `nil` top lines has no line.
#[must_use]
pub fn top_line(mode: CompatMode, own: i64, above: i64) -> Twips {
    if mode.aligns_table_borders() {
        Twips::border(own)
    } else {
        Twips::border(own.max(above))
    }
}

/// Where the content of a cell lies between the top and the bottom of the cell (`w:vAlign`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VerticalAlignment {
    /// At the top.
    #[default]
    Top,
    /// In the middle.
    Center,
    /// At the bottom.
    Bottom,
}

impl VerticalAlignment {
    /// The distance from the top of the free space to the content, when a cell has `free`
    /// twips more than its content needs. Content that is too tall starts at the top.
    #[must_use]
    pub fn offset(self, free: Twips) -> Twips {
        let free = free.at_least_zero();
        match self {
            Self::Top => Twips::ZERO,
            Self::Center => Twips(free.0 / 2),
            Self::Bottom => free,
        }
    }
}

/// A cell that covers several rows (`w:vMerge`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergedCell {
    /// The row that starts the cell.
    pub first: usize,
    /// The number of rows that the cell covers.
    pub rows: usize,
    /// The height that the cell needs: the top line of its first row, its margins and its
    /// content.
    pub needed: Twips,
}

/// Makes the last row of each merged cell taller until the rows hold its content. A row of an
/// exact height does not grow.
pub fn grow_for_merged_cells(heights: &mut [Twips], rules: &[RowHeight], cells: &[MergedCell]) {
    for cell in cells {
        let end = cell.first.saturating_add(cell.rows).min(heights.len());
        let Some(covered) = heights.get_mut(cell.first..end) else {
            continue;
        };
        let missing = cell.needed - covered.iter().copied().sum();
        let exact = end
            .checked_sub(1)
            .and_then(|last| rules.get(last))
            .is_some_and(|rule| matches!(rule, RowHeight::Exact(_)));
        if let Some(last) = covered
            .last_mut()
            .filter(|_| missing > Twips::ZERO && !exact)
        {
            *last += missing;
        }
    }
}

/// One row for [`paginate`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowFlow<'a> {
    /// The height of the row, from [`RowHeight::resolve`].
    pub height: Twips,
    /// The height that must fit for the row to start on a page, from [`RowHeight::least`].
    pub least: Twips,
    /// The height of the top line and the top margin, which each later part of the row repeats.
    pub lead: Twips,
    /// The height of the bottom margin, which each part of the row needs below its last line.
    pub trail: Twips,
    /// Whether the row repeats at the top of each page (`w:tblHeader`).
    pub header: bool,
    /// Whether the row stays on one page (`w:cantSplit`, or an exact height).
    pub cant_split: bool,
    /// For each cell, the places at which its content can break, from the top of the row and in
    /// rising order. The last one is the end of the content. Empty for a cell without content.
    pub breaks: &'a [&'a [Twips]],
}

/// A row, or a part of a row, on a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowPiece {
    /// The index of the row.
    pub row: usize,
    /// The page, counted from the page on which the table starts.
    pub page: usize,
    /// The top of the piece below the top of the table's area on the page.
    pub top: Twips,
    /// The height of the piece.
    pub height: Twips,
    /// Whether the piece repeats a header row.
    pub repeated: bool,
    /// For each cell, the place in the row at which this piece ends. Empty for a row that does
    /// not split.
    pub cuts: Vec<Twips>,
}

/// The number of header rows that repeat: the rows with `w:tblHeader` from the first row on
/// without a gap. Zero when every row is a header row.
#[must_use]
pub fn header_row_count(rows: &[RowFlow<'_>]) -> usize {
    let count = rows.iter().take_while(|row| row.header).count();
    if count == rows.len() { 0 } else { count }
}

/// The part of a row between the cuts `from` and the last breaks that fit in `room`. `None` when
/// a cell has content left of which nothing fits.
fn cut(row: &RowFlow<'_>, from: &[Twips], room: Twips) -> Option<Vec<Twips>> {
    row.breaks
        .iter()
        .enumerate()
        .map(|(index, breaks)| {
            let start = from.get(index).copied();
            let past = |place: &Twips| start.is_none_or(|start| *place > start);
            let height = |place: Twips| match start {
                Some(start) => (place - start) + row.lead + row.trail,
                None => place + row.trail,
            };
            if !breaks.iter().any(past) {
                return Some(start.unwrap_or_default());
            }
            breaks
                .iter()
                .copied()
                .rfind(|place| past(place) && height(*place) <= room)
        })
        .collect()
}

/// The height of the part of a row between two sets of cuts.
fn part_height(row: &RowFlow<'_>, from: &[Twips], to: &[Twips]) -> Twips {
    let mut from = from.iter();
    to.iter()
        .map(|end| match from.next() {
            Some(start) => (*end - *start).at_least_zero() + row.lead,
            None => *end,
        })
        .max()
        .map_or(Twips::ZERO, |height| height + row.trail)
}

/// Places the rows of a table on pages. The first page has `first_room` left, and each later
/// page has `page_room`.
///
/// - A row that does not fit splits when its least height fits, and also the first lines of each
///   cell with content. Each cell breaks at its own last place that fits.
/// - Any other row that does not fit moves to the next page.
/// - A row that does not fit on a whole page splits there, also when it is `cant_split`.
/// - The header rows repeat on each later page, unless they fill it.
#[must_use]
pub fn paginate(rows: &[RowFlow<'_>], first_room: Twips, page_room: Twips) -> Vec<RowPiece> {
    let first_room = first_room.at_least_zero();
    let page_room = page_room.at_least_zero();
    let headers = header_row_count(rows);
    let header_height: Twips = rows
        .iter()
        .take(headers)
        .map(|row| row.height.at_least_zero())
        .sum();
    let repeats = headers > 0 && header_height < page_room;
    let mut pages = Pages {
        pieces: Vec::with_capacity(rows.len()),
        page: 0,
        top: Twips::ZERO,
        room: first_room,
        page_room,
        fresh: first_room >= page_room,
    };
    if repeats && first_room < page_room {
        let room = first_room - header_height;
        let body = &rows[headers];
        let can_start = body.height <= room
            || (!body.cant_split
                && body.least <= room
                && cut(body, &[], room)
                    .is_some_and(|cuts| cuts.iter().any(|end| *end > Twips::ZERO)));
        if room < Twips::ZERO || !can_start {
            pages.turn(&[]);
        }
    }
    for (index, row) in rows.iter().enumerate() {
        let repeated = if index >= headers && repeats {
            rows.get(..headers).unwrap_or_default()
        } else {
            &[]
        };
        let row = RowFlow {
            height: row.height.at_least_zero(),
            least: row.least.at_least_zero(),
            lead: row.lead.at_least_zero(),
            trail: row.trail.at_least_zero(),
            ..*row
        };
        pages.place(index, &row, repeated);
        if repeats && index + 1 == headers && pages.room == page_room {
            pages.fresh = true;
        }
    }
    pages.pieces
}

/// The state of [`paginate`].
struct Pages {
    pieces: Vec<RowPiece>,
    page: usize,
    top: Twips,
    /// The room of the current page.
    room: Twips,
    page_room: Twips,
    /// Whether the current page holds nothing but repeated header rows.
    fresh: bool,
}

impl Pages {
    fn place(&mut self, index: usize, row: &RowFlow<'_>, headers: &[RowFlow<'_>]) {
        let end: Vec<Twips> = row
            .breaks
            .iter()
            .map(|breaks| breaks.last().copied().unwrap_or_default())
            .collect();
        let mut from: Vec<Twips> = Vec::new();
        loop {
            let split = !from.is_empty();
            let rest = if split {
                part_height(row, &from, &end)
            } else {
                row.height
            };
            let room = self.room - self.top;
            if rest <= room {
                let cuts = if split { end } else { Vec::new() };
                return self.push(index, rest, false, cuts);
            }
            let starts = split || row.least <= room;
            let to = if self.fresh || (starts && !row.cant_split) {
                cut(row, &from, room)
            } else {
                None
            };
            match to {
                Some(to) if to.iter().any(|cut| *cut > Twips::ZERO) && to != from => {
                    self.push(index, part_height(row, &from, &to), false, to.clone());
                    from = to;
                }
                _ if self.fresh => {
                    let cuts = if split { end } else { Vec::new() };
                    return self.push(index, rest, false, cuts);
                }
                _ => {}
            }
            self.turn(headers);
        }
    }

    fn push(&mut self, row: usize, height: Twips, repeated: bool, cuts: Vec<Twips>) {
        self.pieces.push(RowPiece {
            row,
            page: self.page,
            top: self.top,
            height,
            repeated,
            cuts,
        });
        self.top += height;
        self.fresh = repeated;
    }

    fn turn(&mut self, headers: &[RowFlow<'_>]) {
        self.page += 1;
        self.top = Twips::ZERO;
        self.room = self.page_room;
        self.fresh = true;
        for (row, header) in headers.iter().enumerate() {
            self.push(row, header.height.at_least_zero(), true, Vec::new());
        }
    }
}
