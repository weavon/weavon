use super::*;
use crate::{
    breaker::Rules,
    flow::{Cut, Flow, natural},
    story::{Block, Merge, Table},
    xml::El,
};
use alloc::{collections::BTreeMap, rc::Rc};
use core::ops::Range;
use weavon_office_layout_rules::{
    table_layout::{
        rows::{CellHeight, RowHeight, VerticalAlignment, top_line},
        *,
    },
    units::Twips,
};

/// The rounding of a height to twips.
pub(crate) const SLACK: i64 = PT / 40 + 1;

/// Where a table lies.
#[derive(Clone, Copy)]
pub(crate) enum Place {
    Column,
    Nested,
    Floating(FloatingPlace),
}
/// The heights of the notes that a table refers to.
#[derive(Default)]
pub(crate) struct NoteCosts {
    /// The full height of each note and the height of its first line.
    pub heights: BTreeMap<usize, (i64, i64)>,
    /// The height of the separator, or zero when the page has one.
    pub separator: i64,
}
impl NoteCosts {
    /// The height of notes, and the least height that they need where only the last one splits.
    fn of(&self, notes: &[usize], first: bool) -> (i64, i64) {
        let height = |note: &usize| self.heights.get(note).copied().unwrap_or_default();
        let Some((last, others)) = notes.split_last() else {
            return (0, 0);
        };
        let start = if first { self.separator } else { 0 };
        let start = others.iter().map(height).fold(start, |sum, h| sum + h.0);
        (start + height(last).0, start + height(last).1)
    }
}
/// The room for a piece of a table.
#[derive(Clone, Copy)]
pub(crate) struct Fit<'n> {
    pub room: i64,
    /// The room of an empty page.
    pub page: i64,
    /// Repeat the header rows.
    pub header: bool,
    /// The piece needs at least one line, also when it is too tall.
    pub forced: bool,
    pub notes: Option<&'n NoteCosts>,
}
impl Fit<'_> {
    pub fn unbounded() -> Self {
        Self {
            room: MAX_LENGTH * 16,
            page: MAX_LENGTH * 16,
            header: false,
            forced: true,
            notes: None,
        }
    }
}
/// Where a table goes on after a page break.
#[derive(Clone, Default)]
pub(crate) struct State {
    row: usize,
    /// Whether the row has a part before the break.
    inside: bool,
    /// The cells that go on, with the ends of their first parts.
    open: Rc<Vec<(usize, Cut)>>,
}

pub(crate) struct RowPiece {
    pub y: i64,
    pub height: i64,
}
pub(crate) struct CellPiece {
    pub cell: usize,
    /// The index of its first row in the piece.
    pub row: usize,
    pub y: i64,
    pub height: i64,
    /// The top of the content.
    pub content: i64,
    pub from: Cut,
    pub to: Cut,
}
/// The part of a table on one page.
#[derive(Default)]
pub(crate) struct Piece {
    pub rows: BoundedVec<RowPiece>,
    pub cells: BoundedVec<CellPiece>,
    pub height: i64,
    pub next: Option<State>,
    /// The number of rows that are higher than the page and of cells that hide some text.
    pub clipped: u64,
    /// The number of header rows that the piece shows again.
    pub repeated: usize,
}

pub(crate) struct CellBox<'b, 'a> {
    pub x: i64,
    pub width: i64,
    pub flow: Flow<'b, 'a>,
    pub paint: Digest32,
    /// The last row that the cell covers.
    last: usize,
    top: Twips,
    bottom: Twips,
    align: VerticalAlignment,
}
struct RowBox {
    rule: RowHeight,
    /// The width of the line above the row.
    line: Twips,
    height: Twips,
    /// The height that must fit where the row starts.
    least: Twips,
    whole: bool,
    keep: bool,
    cells: Range<usize>,
}
pub(crate) struct Grid<'b, 'a> {
    rows: BoundedVec<RowBox>,
    pub cells: BoundedVec<CellBox<'b, 'a>>,
    header: usize,
    pub x: i64,
    pub width: i64,
    pub paint: Digest32,
    /// All rows without a page break.
    pub whole: Piece,
}

/// The row that the placer looks at, and the room for it.
#[derive(Clone, Copy)]
struct Spot {
    row: usize,
    /// The index of the row in the piece.
    at: usize,
    inside: bool,
    y: Twips,
    height: Twips,
    left: i64,
}
/// The part of a cell on this page while its rows go down the page.
struct Strand {
    cell: usize,
    from: Cut,
    /// The end of a part that holds the whole rest of the cell.
    to: Option<Cut>,
    y: Twips,
    row: usize,
    /// The distance from the top of the cell to its content.
    lead: Twips,
}

/// The width in twips that has room for text of this width.
fn room_for(text: i64) -> Twips {
    as_tw(text.saturating_add(PT / 40 - 1))
}
fn preferred(e: El<'_>) -> PreferredWidth {
    let share = e.attr("w").and_then(|w| w.strip_suffix('%'));
    if let Some(share) = share.and_then(|w| w.parse::<f64>().ok()) {
        return PreferredWidth::Percent((share.clamp(0., 1e6) * 50.) as i64);
    }
    match e.attr("type") {
        Some("pct") => PreferredWidth::Percent(e.num("w", 0)),
        Some("auto" | "nil") => PreferredWidth::Auto,
        _ => match e.twips("w") {
            Some(w) if w > 0 => PreferredWidth::Fixed(Twips(w)),
            _ => PreferredWidth::Auto,
        },
    }
}
pub(crate) fn alignment(v: Option<&str>) -> TableAlignment {
    match v {
        Some("center") => TableAlignment::Center,
        Some("right" | "end" | "outside") => TableAlignment::End,
        _ => TableAlignment::Start,
    }
}
/// One of the sides of a cell, which has two names.
fn side<'a>(e: El<'a>, name: &str) -> El<'a> {
    let old = e.child(name);
    match name {
        _ if old.present() => old,
        "left" => e.child("start"),
        "right" => e.child("end"),
        _ => old,
    }
}
/// The width of a line in eighths of a point.
fn line(e: El<'_>) -> Option<i64> {
    e.present().then(|| match e.val() {
        Some("nil" | "none") => 0,
        _ => e.num("sz", 0).max(0),
    })
}
impl<'a> Table<'a> {
    /// A property of the table, or else of its style.
    pub fn prop(&self, name: &str) -> El<'a> {
        self.find(|props| props.child(name))
    }
    /// The place of a table that text flows around. Word ignores one without attributes.
    pub fn float(&self) -> Option<El<'a>> {
        Some(self.prop("tblpPr")).filter(|place| place.has_attributes())
    }
    fn part(&self, name: &str, of: &str) -> El<'a> {
        self.find(|props| side(props.child(name), of))
    }
    /// A margin of a cell, from the cell or from the table.
    fn margin(&self, cell: El<'a>, name: &str) -> Option<Twips> {
        let own = side(cell.child("tcMar"), name);
        let own = if own.present() {
            own
        } else {
            self.part("tblCellMar", name)
        };
        own.twips("w").map(Twips)
    }
    fn find(&self, get: impl Fn(El<'a>) -> El<'a>) -> El<'a> {
        let own = self.props.iter().rev().map(|props| get(*props));
        own.into_iter().find(|e| e.present()).unwrap_or_default()
    }
}

/// The input of the column layout.
struct Specs {
    cells: BoundedVec<BoundedVec<CellSpec>>,
    /// The widest line at the top and at the bottom of each row.
    lines: BoundedVec<(i64, i64)>,
}
impl Specs {
    fn new(rules: Rules, table: &Table<'_>, f: &mut Fuel) -> Result<Self> {
        let fixed = table.prop("tblLayout").attr("type") == Some("fixed");
        let mirrored = table.prop("bidiVisual").on();
        let row_width = |row: &crate::story::Row<'_>| {
            let cells = row.cells.iter().map(|cell| cell.span);
            cells.fold(row.skipped, usize::saturating_add)
        };
        let columns = table.rows.iter().map(row_width).max().unwrap_or(0);
        let columns = columns.max(table.grid.len());
        let mut wide = [false; 64];
        for row in table.rows.iter() {
            f.step(row.cells.len() + 1)?;
            let mut at = row.skipped;
            for cell in row.cells.iter() {
                let end = at + cell.span;
                if preferred(cell.props.child("tcW")) != PreferredWidth::Auto {
                    wide[at..end].fill(true);
                }
                at = end;
            }
        }
        let (mut cells, mut lines) = (BoundedVec::new(), BoundedVec::new());
        let count = table.rows.len();
        for (index, row) in table.rows.iter().enumerate() {
            let mut specs = BoundedVec::new();
            let mut at = row.skipped;
            let mut edges = (0, 0);
            for cell in row.cells.iter() {
                f.step(8)?;
                let props = cell.props;
                let end = at + cell.span;
                let edge = |name: &str, outer: bool, inner: &str| {
                    line(side(props.child("tcBorders"), name))
                        .or_else(|| {
                            let shared = if outer { name } else { inner };
                            line(table.part("tblBorders", shared))
                        })
                        .unwrap_or(0)
                };
                let (first, last) = (at == 0, end == columns);
                let (left, right) = if mirrored {
                    (last, first)
                } else {
                    (first, last)
                };
                let top = edge("top", index == 0, "insideH");
                let bottom = edge("bottom", index + 1 == count, "insideH");
                edges = (edges.0.max(top), edges.1.max(bottom));
                let width = preferred(props.child("tcW"));
                let mut content = ContentWidth::default();
                if !fixed && cell.merge != Merge::Continued {
                    let (min, max) = natural(rules, &cell.blocks, f)?;
                    (content.min, content.max) = (room_for(min), room_for(max));
                    let held = width == PreferredWidth::Auto && wide[at..end].iter().all(|w| *w);
                    if held && !rules.compat.first_fixed {
                        content.max = content.min;
                    }
                }
                let spec = CellSpec {
                    span: cell.span,
                    width,
                    margins: Sides {
                        left: table.margin(props, "left"),
                        right: table.margin(props, "right"),
                    },
                    borders: Sides {
                        left: edge("left", left, "insideV"),
                        right: edge("right", right, "insideV"),
                    },
                    content,
                    no_wrap: props.child("noWrap").on(),
                    continues_merge: cell.merge == Merge::Continued,
                };
                specs.push(spec, f)?;
                at = end;
            }
            cells.push(specs, f)?;
            lines.push(edges, f)?;
        }
        let cost = count.checked_add(1).and_then(|n| n.checked_mul(4096));
        let cost = cost.ok_or(BudgetError::Overflow)?;
        f.reserve(cost)?;
        f.step(cost)?;
        Ok(Self { cells, lines })
    }
    fn rows<'t>(&'t self, table: &Table<'_>, f: &mut Fuel) -> Result<BoundedVec<RowSpec<'t>>> {
        let mut out = BoundedVec::new();
        for (row, cells) in table.rows.iter().zip(self.cells.iter()) {
            f.step(1)?;
            let after = row.props.child("gridAfter").num("val", 0);
            let row = RowSpec {
                skipped_before: row.skipped,
                width_before: preferred(row.props.child("wBefore")),
                skipped_after: after.clamp(0, 63) as usize,
                width_after: preferred(row.props.child("wAfter")),
                cells,
            };
            out.push(row, f)?;
        }
        Ok(out)
    }
}
fn spec<'t>(rules: Rules, table: &'t Table<'_>, rows: &'t [RowSpec<'t>]) -> TableSpec<'t> {
    let indent = table.prop("tblInd");
    let fixed = table.prop("tblLayout").attr("type") == Some("fixed");
    TableSpec {
        mode: rules.compat.mode,
        layout: if fixed {
            TableLayout::Fixed
        } else {
            TableLayout::Autofit
        },
        width: preferred(table.prop("tblW")),
        indent: indent
            .present()
            .then(|| Twips(indent.twips("w").unwrap_or(0))),
        alignment: alignment(table.prop("jc").val()),
        right_to_left: table.prop("bidiVisual").on(),
        cell_spacing: Twips(table.prop("tblCellSpacing").twips("w").unwrap_or(0)),
        grid: &table.grid,
        rows,
    }
}

impl<'b, 'a> Grid<'b, 'a> {
    /// The least and the greatest width of a table in the cell of another table.
    pub fn content_width(rules: Rules, table: &Table<'_>, f: &mut Fuel) -> Result<(i64, i64)> {
        let specs = Specs::new(rules, table, f)?;
        let rows = specs.rows(table, f)?;
        let width = spec(rules, table, &rows).content_width();
        Ok((tw(width.min.0), tw(width.max.0)))
    }
    /// Lays out a table in the column, or in the anchor area, `(left, width)`.
    pub fn new(
        rules: Rules,
        table: &'b Table<'a>,
        (left, width): (i64, i64),
        place: Place,
        f: &mut Fuel,
    ) -> Result<Self> {
        let specs = Specs::new(rules, table, f)?;
        let row_specs = specs.rows(table, f)?;
        let spec = spec(rules, table, &row_specs);
        let available = as_tw(width);
        let widths = spec.column_widths(available);
        let total: Twips = widths.iter().copied().sum();
        let edge = match place {
            Place::Column => spec.left_edge(available, total),
            Place::Nested => spec.nested_left_edge(available, total, None),
            Place::Floating(place) => spec.floating_edge(available, total, place),
        };
        let header = |row: &&crate::story::Row<'_>| row.props.child("tblHeader").on();
        let header = table.rows.iter().take_while(header).count();
        let mut out = Self {
            rows: BoundedVec::new(),
            cells: BoundedVec::new(),
            header: if header == table.rows.len() {
                0
            } else {
                header
            },
            x: left + tw(edge.0),
            width: tw(total.0).max(1),
            paint: table.paint,
            whole: Piece::default(),
        };
        let mut above = 0;
        for (index, row) in table.rows.iter().enumerate() {
            f.step(1)?;
            let first = out.cells.len();
            let frames = spec.cell_frames(&row_specs[index], &widths, edge);
            for (cell, frame) in row.cells.iter().zip(frames) {
                f.step(1)?;
                let rows = match cell.merge {
                    Merge::Continued => continue,
                    Merge::First(rows) => rows,
                    Merge::None => 1,
                };
                let margin = |name| {
                    let own = table.margin(cell.props, name);
                    own.unwrap_or_default().at_least_zero()
                };
                let (x, end) = (left + tw(frame.left.0), left + tw(frame.right.0));
                let text = left + tw(frame.text_left.0);
                let room = (left + tw(frame.text_right.0) - text).max(1);
                let item = CellBox {
                    x,
                    width: (end - x).max(0),
                    flow: Flow::new(rules, &cell.blocks, (text, room), None, f)?,
                    paint: cell.paint,
                    last: index + rows - 1,
                    top: margin("top"),
                    bottom: margin("bottom"),
                    align: match cell.props.child("vAlign").val() {
                        Some("center" | "both") => VerticalAlignment::Center,
                        Some("bottom") => VerticalAlignment::Bottom,
                        _ => VerticalAlignment::Top,
                    },
                };
                out.cells.push(item, f)?;
            }
            let height = row.props.child("trHeight");
            let value = Twips(height.twips("val").unwrap_or(0));
            let rule = match height.attr("hRule") {
                Some("exact") => RowHeight::Exact(value),
                Some("auto") => RowHeight::Auto,
                _ if height.present() => RowHeight::AtLeast(value),
                _ => RowHeight::Auto,
            };
            let (own, below) = specs.lines[index];
            let kept = match row.cells.first().and_then(|cell| cell.blocks.first()) {
                Some(Block::Paragraph(p)) => p.para.keep.next,
                _ => false,
            };
            let exact = matches!(rule, RowHeight::Exact(_));
            let item = RowBox {
                rule,
                line: top_line(rules.compat.mode, own, above),
                height: Twips::ZERO,
                least: Twips::ZERO,
                whole: exact || row.props.child("cantSplit").on(),
                keep: kept,
                cells: first..out.cells.len(),
            };
            above = below;
            out.rows.push(item, f)?;
        }
        out.whole = out.place(&State::default(), Fit::unbounded(), f)?;
        for (at, piece) in out.whole.rows.iter().enumerate() {
            f.step(1)?;
            let row = &mut out.rows[at];
            row.height = as_tw(piece.height);
            row.least = row.height;
            if !row.whole {
                let mut heights = BoundedVec::new();
                for cell in &out.cells[row.cells.clone()] {
                    let single = cell.last == at;
                    heights.push(cell.height(if single { cell.flow.least } else { 0 }), f)?;
                }
                let start = RowHeight::Auto.resolve(row.line, &heights);
                row.least = row.rule.least(row.line, &heights).max(start);
            }
        }
        Ok(out)
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    fn sum(&self, rows: Range<usize>) -> Twips {
        self.rows[rows].iter().map(|row| row.height).sum()
    }
    /// The height that must fit where the table starts.
    pub fn least(&self) -> i64 {
        let first = self.rows.get(self.header).map_or(Twips::ZERO, |r| r.least);
        tw((self.sum(0..self.header) + first).0)
    }
    /// The rows for the page rules of a kept paragraph above the table.
    pub fn first_rows(&self) -> impl Iterator<Item = (i64, bool)> {
        let rows = self.rows.iter().skip(self.header);
        rows.map(|row| (tw(row.least.0), row.keep))
    }
    /// The notes that a piece of the table refers to.
    pub fn notes(&self, piece: &Piece, out: &mut BoundedVec<usize>, f: &mut Fuel) -> Result<()> {
        for part in piece.cells.iter() {
            f.step(1)?;
            let flow = &self.cells[part.cell].flow;
            flow.notes(&part.from, &part.to, out, f)?;
        }
        Ok(())
    }
    /// Places rows from a state on until the room ends.
    pub fn place(&self, from: &State, fit: Fit<'_>, f: &mut Fuel) -> Result<Piece> {
        let mut piece = Piece::default();
        let mut y = Twips::ZERO;
        if fit.header && self.header > 0 && from.row >= self.header {
            let head = self.sum(0..self.header);
            let next = self.rows.get(from.row).map_or(Twips::ZERO, |r| r.least);
            if tw((head + next).0) <= fit.page {
                y = head;
                self.repeat_header(&mut piece, f)?;
            }
        }
        let headers = piece.rows.len();
        piece.repeated = headers;
        let mut strands = BoundedVec::new();
        for (cell, cut) in from.open.iter() {
            let strand = Strand {
                cell: *cell,
                from: cut.clone(),
                to: None,
                y,
                row: headers,
                lead: Twips::ZERO,
            };
            strands.push(strand, f)?;
        }
        let (mut row, mut inside) = (from.row, from.inside);
        let mut fresh = fit.forced;
        let mut noted = 0i64;
        let mut kept = 0;
        while let Some(this) = self.rows.get(row) {
            f.step(1)?;
            let at = piece.rows.len();
            if !inside {
                for cell in this.cells.clone() {
                    let strand = Strand {
                        cell,
                        from: Cut::default(),
                        to: None,
                        y,
                        row: at,
                        lead: Twips::ZERO,
                    };
                    strands.push(strand, f)?;
                }
            }
            let height = self.row_height(row, inside, (y, at), &mut strands, f)?;
            let left = fit.room - tw(y.0) - noted;
            let costs = match fit.notes {
                Some(costs) => {
                    let mut notes = BoundedVec::new();
                    for strand in strands.iter().filter(|s| s.row == at) {
                        let flow = &self.cells[strand.cell].flow;
                        flow.notes(&strand.from, &flow.end(), &mut notes, f)?;
                    }
                    costs.of(&notes, noted == 0)
                }
                None => (0, 0),
            };
            let mut moves = false;
            if !fresh && !inside && row >= kept {
                let head = if row == 0 { self.header } else { 0 };
                let (end, chain) = self.chain(row + head, f)?;
                let need = tw((self.sum(row..row + head) + chain).0);
                moves = need > left + SLACK && need <= fit.page;
                kept = end;
            }
            if !moves && tw(height.0) + costs.1 <= left + SLACK {
                push_row(&mut piece, y, height, f)?;
                y += height;
                noted += costs.0;
                self.close(&mut piece, &mut strands, y, |cell| cell.last == row, f)?;
                (row, inside, fresh) = (row + 1, false, false);
                continue;
            }
            if fresh || !moves && !this.whole {
                let spot = Spot {
                    row,
                    at,
                    inside,
                    y,
                    height,
                    left,
                };
                if let Some((cuts, used)) = self.split(spot, &strands, fresh, fit.notes, f)? {
                    let done = |(s, cut): (&Strand, &Cut)| self.cells[s.cell].flow.is_end(cut);
                    let ends = strands.iter().zip(cuts.iter()).all(done);
                    push_row(&mut piece, y, used, f)?;
                    y += used;
                    if ends {
                        noted += costs.0;
                        for (strand, cut) in strands.iter_mut().zip(cuts.into_vec()) {
                            strand.to = Some(cut).filter(|cut| cut.ended.is_some());
                        }
                        self.close(&mut piece, &mut strands, y, |cell| cell.last == row, f)?;
                        (row, inside, fresh) = (row + 1, false, false);
                        continue;
                    }
                    let mut open = Vec::new();
                    reserve(f, cuts.len(), core::mem::size_of::<(usize, Cut)>())?;
                    for (strand, cut) in strands.iter_mut().zip(cuts.into_vec()) {
                        open.push((strand.cell, cut.clone()));
                        self.push_cell(&mut piece, strand, cut, y, f)?;
                    }
                    piece.next = Some(State {
                        row,
                        inside: true,
                        open: open.into(),
                    });
                    return self.finish(piece, y, f);
                }
            }
            if fresh {
                push_row(&mut piece, y, height, f)?;
                piece.clipped += 1;
                y += height;
                self.close(&mut piece, &mut strands, y, |cell| cell.last == row, f)?;
                (row, inside, fresh) = (row + 1, false, false);
                continue;
            }
            if at == headers {
                return Ok(Piece {
                    next: Some(from.clone()),
                    ..Piece::default()
                });
            }
            let mut open = Vec::new();
            for strand in strands.iter_mut().filter(|s| s.row < at) {
                f.reserve(core::mem::size_of::<(usize, Cut)>())?;
                let cell = &self.cells[strand.cell];
                let room = y - strand.y - strand.lead - cell.bottom;
                let (cut, _) = cell.flow.part(&strand.from, tw(room.0), false, f)?;
                open.push((strand.cell, cut.clone()));
                self.push_cell(&mut piece, strand, cut, y, f)?;
            }
            piece.next = Some(State {
                row,
                inside: false,
                open: open.into(),
            });
            return self.finish(piece, y, f);
        }
        self.finish(piece, y, f)
    }
    fn finish(&self, mut piece: Piece, y: Twips, f: &mut Fuel) -> Result<Piece> {
        piece.height = tw(y.0);
        let count = piece.cells.len();
        f.step(count.saturating_mul(count.max(1).ilog2() as usize + 1))?;
        piece
            .cells
            .sort_unstable_by_key(|cell| (cell.row, cell.cell));
        Ok(piece)
    }
    fn repeat_header(&self, piece: &mut Piece, f: &mut Fuel) -> Result<()> {
        let mut y = Twips::ZERO;
        let mut strands = BoundedVec::new();
        for (row, this) in self.rows[..self.header].iter().enumerate() {
            f.step(1)?;
            for cell in this.cells.clone() {
                let strand = Strand {
                    cell,
                    from: Cut::default(),
                    to: None,
                    y,
                    row,
                    lead: Twips::ZERO,
                };
                strands.push(strand, f)?;
            }
            self.row_height(row, false, (y, row), &mut strands, f)?;
            push_row(piece, y, this.height, f)?;
            y += this.height;
            let end = |cell: &CellBox<'_, '_>| cell.last == row || row + 1 == self.header;
            self.close(piece, &mut strands, y, end, f)?;
        }
        Ok(())
    }
    /// The height of the rest of a row, with the cells that end in it.
    fn row_height(
        &self,
        row: usize,
        inside: bool,
        (y, at): (Twips, usize),
        strands: &mut [Strand],
        f: &mut Fuel,
    ) -> Result<Twips> {
        let this = &self.rows[row];
        let mut heights = BoundedVec::new();
        for strand in strands.iter().filter(|s| s.row == at) {
            let cell = &self.cells[strand.cell];
            let rest = if cell.last == row {
                cell.flow.rest(&strand.from, f)?
            } else {
                0
            };
            heights.push(cell.height(rest), f)?;
        }
        let rule = if inside { RowHeight::Auto } else { this.rule };
        let shared = rule.shared_top(&heights);
        let mut height = rule.resolve(this.line, &heights);
        let grows = !matches!(rule, RowHeight::Exact(_));
        for strand in strands.iter_mut() {
            f.step(1)?;
            let cell = &self.cells[strand.cell];
            if strand.row == at {
                strand.lead = this.line + cell.top.max(shared);
            } else if cell.last == row && grows {
                let rest = as_tw(cell.flow.rest(&strand.from, f)?);
                height = height.max(strand.lead + rest + cell.bottom - (y - strand.y));
            }
        }
        Ok(height)
    }
    /// The end of the rows that stay together from `row` on, and the height that they need.
    fn chain(&self, row: usize, f: &mut Fuel) -> Result<(usize, Twips)> {
        let kept = self.rows[row..].iter().take_while(|r| r.keep).count();
        f.step(kept + 1)?;
        let end = (row + kept).min(self.rows.len() - 1);
        Ok((end, self.sum(row..end) + self.rows[end].least))
    }
    /// The ends of the parts of the cells that fit in the room, and the height of the part of the
    /// row.
    fn split(
        &self,
        mut spot: Spot,
        strands: &[Strand],
        forced: bool,
        notes: Option<&NoteCosts>,
        f: &mut Fuel,
    ) -> Result<Option<(BoundedVec<Cut>, Twips)>> {
        let left = spot.left;
        for last in [false, true] {
            let Some((cuts, height, ends)) = self.cut(spot, strands, forced, f)? else {
                return Ok(None);
            };
            let mut found = BoundedVec::new();
            for (strand, cut) in strands.iter().zip(cuts.iter()) {
                let flow = &self.cells[strand.cell].flow;
                flow.notes(&strand.from, cut, &mut found, f)?;
            }
            let (full, least) = notes.map_or((0, 0), |costs| costs.of(&found, true));
            let fits = tw(height.0) + least <= left + SLACK;
            if fits && (forced || !ends) || forced && (last || full == 0) {
                return Ok(Some((cuts, height)));
            }
            if full == 0 {
                return Ok(None);
            }
            spot.left = left - full;
        }
        Ok(None)
    }
    /// The ends of the parts, the height of the part of the row, and whether all cells end.
    fn cut(
        &self,
        spot: Spot,
        strands: &[Strand],
        forced: bool,
        f: &mut Fuel,
    ) -> Result<Option<(BoundedVec<Cut>, Twips, bool)>> {
        let this = &self.rows[spot.row];
        let left = Twips((spot.left.max(0) * 20) / PT);
        if !forced && !spot.inside && this.least > left {
            return Ok(None);
        }
        let mut cuts = BoundedVec::new();
        let (mut height, mut moved, mut ends) = (this.line, false, true);
        for strand in strands {
            f.step(1)?;
            let cell = &self.cells[strand.cell];
            let above = spot.y - strand.y;
            if cell.flow.is_end(&strand.from) {
                cuts.push(strand.from.clone(), f)?;
                continue;
            }
            let room = tw((left + above - strand.lead - cell.bottom).0);
            let (cut, used) = cell.flow.part(&strand.from, room, forced, f)?;
            if cut.moved_from(&strand.from) {
                moved = true;
            } else if strand.row == spot.at {
                return Ok(None);
            }
            ends &= cell.flow.is_end(&cut);
            height = height.max(strand.lead + as_tw(used) + cell.bottom - above);
            cuts.push(cut, f)?;
        }
        if ends {
            height = spot.height.min(left);
        }
        let part = (cuts, height.at_least_zero(), ends);
        Ok((moved || ends).then_some(part))
    }
    /// Ends the cells for which `ends` is true at the bottom of the present row.
    fn close(
        &self,
        piece: &mut Piece,
        strands: &mut BoundedVec<Strand>,
        y: Twips,
        ends: impl Fn(&CellBox<'_, '_>) -> bool,
        f: &mut Fuel,
    ) -> Result<()> {
        let mut open = BoundedVec::new();
        for mut strand in core::mem::take(strands).into_vec() {
            f.step(1)?;
            let cell = &self.cells[strand.cell];
            if ends(cell) {
                let end = strand.to.take().unwrap_or_else(|| cell.flow.end());
                self.push_cell(piece, &mut strand, end, y, f)?;
            } else {
                strand.to = None;
                open.push(strand, f)?;
            }
        }
        *strands = open;
        Ok(())
    }
    fn push_cell(
        &self,
        piece: &mut Piece,
        strand: &mut Strand,
        to: Cut,
        y: Twips,
        f: &mut Fuel,
    ) -> Result<()> {
        let cell = &self.cells[strand.cell];
        let from = core::mem::take(&mut strand.from);
        let height = y - strand.y;
        let mut content = strand.y + strand.lead;
        if cell.flow.is_end(&to) {
            let used = strand.lead + as_tw(cell.flow.rest(&from, f)?) + cell.bottom;
            piece.clipped += u64::from(tw((used - height).0) > SLACK);
            if from.is_start() {
                content += cell.align.offset(height - used);
            }
        }
        let item = CellPiece {
            cell: strand.cell,
            row: strand.row,
            y: tw(strand.y.0),
            height: tw(y.0) - tw(strand.y.0),
            content: tw(content.0),
            from,
            to,
        };
        piece.cells.push(item, f)?;
        Ok(())
    }
}
impl CellBox<'_, '_> {
    fn height(&self, content: i64) -> CellHeight {
        CellHeight {
            content: as_tw(content),
            margin_top: self.top,
            margin_bottom: self.bottom,
        }
    }
}
fn push_row(piece: &mut Piece, y: Twips, height: Twips, f: &mut Fuel) -> Result<()> {
    let row = RowPiece {
        y: tw(y.0),
        height: tw((y + height).0) - tw(y.0),
    };
    piece.rows.push(row, f)?;
    Ok(())
}
