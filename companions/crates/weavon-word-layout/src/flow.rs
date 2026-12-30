use super::*;
use crate::{
    anchors::{Obstacles, from_emu},
    breaker::{Line, Rules, Slot},
    sections::Area,
    story::{Anchor, Block, Paragraph},
    tables::{Fit, Grid, Piece, Place, State},
};
use alloc::rc::Rc;
use weavon_office_layout_rules::drawing_wrap::Rect;
use weavon_office_metrics::{Sp as Point, VerticalPosition};
use weavon_office_pagination as pg;

/// The difference that rounding to scaled points can add over a page.
pub(crate) const ROUNDING: i64 = 16;

/// A line with its place.
#[derive(Clone, Copy)]
pub(crate) struct Shot {
    pub line: Line,
    pub slot: Slot,
    pub top: VerticalPosition,
}
impl Shot {
    pub fn y(&self) -> i64 {
        exact(self.top)
    }
    pub fn end(&self) -> VerticalPosition {
        self.top.advanced(self.line.height())
    }
}
pub(crate) fn exact(at: VerticalPosition) -> i64 {
    at.position(LayoutGrid::Unquantized).0
}
pub(crate) fn below(y: i64) -> VerticalPosition {
    VerticalPosition::new(Point(y))
}
pub(crate) fn from_points(points: f64) -> VerticalPosition {
    VerticalPosition::default().advanced(points)
}

impl Rules {
    /// Lays out the next line of a paragraph in the column `(left, width)`, at `top` or below it.
    pub fn shoot(
        self,
        p: &Paragraph<'_>,
        start: usize,
        (left, width): (i64, i64),
        top: VerticalPosition,
        obstacles: &Obstacles,
        f: &mut Fuel,
    ) -> Result<Shot> {
        let indent = self.indent(p, start);
        let room = (width - indent - p.para.right).max(1);
        let x = left + if p.para.rtl { p.para.right } else { indent };
        let mut height = sp(p.mark.spaced(p.para.line).height()).max(1);
        loop {
            let (x, y, room) = obstacles.band((x, room), exact(top), height, p.para.rtl, f)?;
            let slot = Slot {
                x,
                room,
                start: if p.para.rtl {
                    left + width - x - room
                } else {
                    x - left
                },
                column: width,
            };
            let line = self.fit(p, start, slot, f)?;
            let own = sp(line.height());
            if own <= height || !obstacles.move_text() {
                let top = if y == exact(top) { top } else { below(y) };
                return Ok(Shot { line, slot, top });
            }
            height = own;
        }
    }
    /// Lays out the lines from the token `start`. With `bottom` they end at a page or column
    /// break, or a few lines below that place.
    pub fn lines(
        self,
        p: &Paragraph<'_>,
        mut start: usize,
        column: (i64, i64),
        mut top: VerticalPosition,
        (obstacles, bottom): (&Obstacles, Option<i64>),
        f: &mut Fuel,
    ) -> Result<BoundedVec<Shot>> {
        let mut out = BoundedVec::new();
        let mut spare = 4;
        loop {
            f.step(1)?;
            let shot = self.shoot(p, start, column, top, obstacles, f)?;
            top = shot.end();
            out.push(shot, f)?;
            if shot.line.end >= p.content.tokens.len() {
                return Ok(out);
            }
            if shot.line.end <= start {
                return Err(WordLayoutError::Invalid("line progress"));
            }
            start = shot.line.end;
            if let Some(bottom) = bottom {
                spare -= i32::from(exact(top) > bottom);
                if shot.line.ends_page() || spare == 0 {
                    return Ok(out);
                }
            }
        }
    }
}

/// A drawing whose place follows from a paragraph of the flow.
pub(crate) struct Floating<'b> {
    pub anchor: &'b Anchor,
    /// The top of the paragraph.
    pub top: i64,
    pub rect: Rect,
}
pub(crate) enum Item<'b, 'a> {
    Line(&'b Paragraph<'a>, Shot),
    Table(Box<Grid<'b, 'a>>),
}
/// A line or a nested table.
pub(crate) struct Leaf<'b, 'a> {
    /// The index of its block in the flow.
    block: usize,
    pub top: i64,
    pub height: i64,
    pub item: Item<'b, 'a>,
    pub drawings: BoundedVec<Floating<'b>>,
}
impl Leaf<'_, '_> {
    fn bottom(&self) -> i64 {
        self.top + self.height
    }
}
/// The blocks of a cell, a note, a header or a footer, from the top down.
#[derive(Default)]
pub(crate) struct Flow<'b, 'a> {
    blocks: &'b [Block<'a>],
    width: i64,
    pub leaves: BoundedVec<Leaf<'b, 'a>>,
    pub height: i64,
    /// The height of the lines or the row that must fit where the flow starts.
    pub least: i64,
}
/// The place between two pieces of a flow.
#[derive(Clone, Default)]
pub(crate) struct Cut {
    pub leaf: usize,
    /// The rows of a nested table before the cut, and where the table goes on.
    pub inner: Option<Rc<(Piece, State)>>,
    /// The index and the last rows of a nested table that ends before the cut in less room than
    /// its row heights ask for.
    pub ended: Option<(usize, Rc<Piece>)>,
}
impl Cut {
    pub fn is_start(&self) -> bool {
        self.leaf == 0 && self.inner.is_none()
    }
    pub fn moved_from(&self, from: &Self) -> bool {
        self.leaf != from.leaf || self.inner.is_some() && !same(&self.inner, &from.inner)
    }
}
fn same(a: &Option<Rc<(Piece, State)>>, b: &Option<Rc<(Piece, State)>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}
impl<'b, 'a> Flow<'b, 'a> {
    /// Lays out blocks in the column `(left, width)`. Without `page` the flow is a cell, and its
    /// drawings lie in the cell.
    pub fn new(
        rules: Rules,
        blocks: &'b [Block<'a>],
        (left, width): (i64, i64),
        page: Option<Area>,
        f: &mut Fuel,
    ) -> Result<Self> {
        Self::build(rules, (blocks, None), (left, width), page, f)
    }
    /// The text after a cut in a column of another width. A nested table that is cut keeps its
    /// width, and then the answer is `None`.
    pub fn after(&self, cut: &Cut, rules: Rules, width: i64, f: &mut Fuel) -> Result<Option<Self>> {
        let Some(leaf) = self.leaves.get(cut.leaf) else {
            return Ok(None);
        };
        if self.width == width || cut.inner.is_some() {
            return Ok(None);
        }
        let start = match &leaf.item {
            Item::Line(_, shot) => shot.line.start,
            Item::Table(_) => 0,
        };
        let blocks = (&self.blocks[leaf.block..], Some(start));
        Self::build(rules, blocks, (0, width), None, f).map(Some)
    }
    /// With `start` the flow goes on at this token of its first block, without space above it.
    fn build(
        rules: Rules,
        (blocks, start): (&'b [Block<'a>], Option<usize>),
        (left, width): (i64, i64),
        page: Option<Area>,
        f: &mut Fuel,
    ) -> Result<Self> {
        nested(f, |f| {
            let area = page.unwrap_or(Area {
                left,
                right: left + width,
                page_width: width,
                ..Area::default()
            });
            let pages = rules.compat.pages;
            let mut out = Self {
                blocks,
                width,
                ..Self::default()
            };
            let mut above = pg::Above::DocumentStart;
            let mut obstacles = Obstacles::default();
            let mut top = below(0);
            let mut deepest = 0;
            for (index, block) in blocks.iter().enumerate() {
                f.step(1)?;
                let start = start.filter(|_| index == 0);
                match block {
                    Block::Paragraph(p) => {
                        if start.is_none() {
                            top = top.advanced(above.gap(&p.para.spacing, pages).total());
                        }
                        let start = start.unwrap_or(0);
                        let mut drawings = BoundedVec::new();
                        for anchor in p.anchors.iter().filter(|_| start == 0) {
                            f.step(1)?;
                            let y = exact(top);
                            let place = anchor.drawing.place(rules.compat.mode, area, y, 1);
                            let rect = obstacles.drawing_rect(&anchor.drawing, place, f)?;
                            if page.is_none() || anchor.drawing.follows_text() {
                                obstacles.drawing(rect, &anchor.drawing, f)?;
                            }
                            if page.is_none() && anchor.drawing.moves_text() {
                                deepest = deepest.max(from_emu(rect.bottom));
                            }
                            let top = y;
                            drawings.push(Floating { anchor, top, rect }, f)?;
                        }
                        let room = (&obstacles, None);
                        for shot in rules.lines(p, start, (left, width), top, room, f)?.iter() {
                            top = shot.end();
                            let leaf = Leaf {
                                block: index,
                                top: shot.y(),
                                height: exact(top) - shot.y(),
                                item: Item::Line(p, *shot),
                                drawings: core::mem::take(&mut drawings),
                            };
                            out.leaves.push(leaf, f)?;
                        }
                        above = pg::Above::Paragraph(p.para.spacing);
                    }
                    Block::Table(table) => {
                        top = top.advanced(above.gap_to_table(pages));
                        let grid = Grid::new(rules, table, (left, width), Place::Nested, f)?;
                        if grid.is_empty() {
                            continue;
                        }
                        f.reserve(core::mem::size_of::<Grid<'_, '_>>())?;
                        let leaf = Leaf {
                            block: index,
                            top: exact(top),
                            height: grid.whole.height,
                            item: Item::Table(Box::new(grid)),
                            drawings: BoundedVec::new(),
                        };
                        top = top.advanced(pts(leaf.height));
                        out.leaves.push(leaf, f)?;
                        above = pg::Above::Table;
                    }
                    Block::Section => {}
                }
            }
            out.height = exact(top.advanced(above.gap_to_table(pages))).max(deepest);
            out.least = out.first_part(f)?;
            Ok(out)
        })
    }
    fn first_part(&self, f: &mut Fuel) -> Result<i64> {
        let Some(first) = self.leaves.first() else {
            return Ok(0);
        };
        f.step(self.leaves.len())?;
        Ok(match &first.item {
            Item::Line(p, _) => {
                let same = |i: &usize| self.paragraph(*i).is_some_and(|q| core::ptr::eq(*p, q));
                let count = (0..self.leaves.len()).take_while(same).count();
                self.leaves[p.para.keep.least_lines(count).max(1) - 1].bottom()
            }
            Item::Table(grid) => first.top + grid.least(),
        })
    }
    /// The top of the piece that starts at a cut.
    pub fn top(&self, from: &Cut) -> i64 {
        if from.is_start() {
            return 0;
        }
        self.leaves.get(from.leaf).map_or(0, |leaf| leaf.top)
    }
    pub fn end(&self) -> Cut {
        Cut {
            leaf: self.leaves.len(),
            ..Cut::default()
        }
    }
    pub fn is_end(&self, cut: &Cut) -> bool {
        cut.leaf >= self.leaves.len()
    }
    /// The height of what comes after a cut.
    pub fn rest(&self, from: &Cut, f: &mut Fuel) -> Result<i64> {
        f.step(1)?;
        if from.is_start() {
            return Ok(self.height);
        }
        let Some(leaf) = self.leaves.get(from.leaf) else {
            return Ok(0);
        };
        match (&leaf.item, &from.inner) {
            (Item::Table(grid), Some(split)) => {
                let piece = grid.place(&split.1, Fit::unbounded(), f)?;
                Ok(piece.height + self.height - leaf.bottom())
            }
            _ => Ok(self.height - leaf.top),
        }
    }
    /// The largest piece from a cut on that fits in `room`, and its height. With `forced` the
    /// piece has at least one line.
    pub fn part(&self, from: &Cut, room: i64, forced: bool, f: &mut Fuel) -> Result<(Cut, i64)> {
        let mut at = Cut {
            ended: None,
            ..from.clone()
        };
        let (mut used, mut above) = (0, -self.top(from));
        let fit = |used: i64, forced: bool| Fit {
            room: room - used,
            page: room,
            forced,
            ..Fit::unbounded()
        };
        if let (
            Some(split),
            Some(Leaf {
                item: Item::Table(grid),
                ..
            }),
        ) = (&from.inner, self.leaves.get(from.leaf))
        {
            let mut piece = grid.place(&split.1, fit(0, forced), f)?;
            used = piece.height;
            if let Some(next) = piece.next.take() {
                if !piece.rows.is_empty() {
                    at.inner = Some(Rc::new((piece, next)));
                }
                return Ok((at, used));
            }
            above = used - self.leaves[from.leaf].bottom();
            at = Cut {
                leaf: from.leaf + 1,
                inner: None,
                ended: Some((from.leaf, Rc::new(piece))),
            };
        }
        while let Some(leaf) = self.leaves.get(at.leaf) {
            f.step(1)?;
            if above + leaf.bottom() > room + ROUNDING {
                break;
            }
            at.leaf += 1;
            used = above + leaf.bottom();
        }
        if at.leaf == self.leaves.len() {
            let whole = (above + self.height).min(room.max(used));
            return Ok((at, whole));
        }
        if let Item::Table(grid) = &self.leaves[at.leaf].item {
            let top = above + self.leaves[at.leaf].top;
            let forced = forced && at.leaf == from.leaf;
            let mut piece = grid.place(&State::default(), fit(top, forced), f)?;
            if !piece.rows.is_empty() {
                used = top + piece.height;
                if let Some(next) = piece.next.take() {
                    at.inner = Some(Rc::new((piece, next)));
                } else {
                    at.ended = Some((at.leaf, Rc::new(piece)));
                    at.leaf += 1;
                }
            }
            return Ok((at, used));
        }
        at.leaf = self.keep_lines(from.leaf, at.leaf, forced, f)?;
        if at.leaf == from.leaf && forced {
            at.leaf += 1;
        }
        used = match at.leaf.checked_sub(1) {
            Some(last) if last >= from.leaf => above + self.leaves[last].bottom(),
            _ => 0,
        };
        Ok((at, used))
    }
    /// Moves a cut between two lines of a paragraph to a place that its keep rules allow.
    fn keep_lines(&self, from: usize, at: usize, forced: bool, f: &mut Fuel) -> Result<usize> {
        let Some(p) = self.paragraph(at) else {
            return Ok(at);
        };
        let same = |i: &usize| self.paragraph(*i).is_some_and(|q| core::ptr::eq(p, q));
        let first = (from..at).rev().take_while(same).last().unwrap_or(at);
        let count = (at..self.leaves.len()).take_while(same).count() + at - first;
        f.step(count)?;
        let here = first + p.para.keep.lines_here(at - first, count);
        Ok(if here == from && forced { at } else { here })
    }
    fn paragraph(&self, leaf: usize) -> Option<&'b Paragraph<'a>> {
        match self.leaves.get(leaf)?.item {
            Item::Line(p, _) => Some(p),
            Item::Table(_) => None,
        }
    }
    /// The notes that the piece between two cuts refers to.
    pub fn notes(
        &self,
        from: &Cut,
        to: &Cut,
        out: &mut BoundedVec<usize>,
        f: &mut Fuel,
    ) -> Result<()> {
        if !to.moved_from(from) {
            return Ok(());
        }
        let end = to.leaf + usize::from(to.inner.is_some());
        for at in from.leaf..end {
            let leaf = &self.leaves[at];
            f.step(1)?;
            match &leaf.item {
                Item::Line(p, shot) => {
                    for &(_, note) in p.notes_of(&shot.line) {
                        out.push(note, f)?;
                    }
                }
                Item::Table(grid) => match (&to.inner, &from.inner) {
                    (Some(split), _) if at == to.leaf => grid.notes(&split.0, out, f)?,
                    (_, Some(start)) if at == from.leaf => {
                        let rest = grid.place(&start.1, Fit::unbounded(), f)?;
                        grid.notes(&rest, out, f)?;
                    }
                    _ => grid.notes(&grid.whole, out, f)?,
                },
            }
        }
        Ok(())
    }
}
/// The widths of the longest word and of the longest line of blocks.
pub(crate) fn natural(rules: Rules, blocks: &[Block<'_>], f: &mut Fuel) -> Result<(i64, i64)> {
    nested(f, |f| {
        let (mut least, mut most) = (0i64, 0i64);
        for block in blocks {
            f.step(1)?;
            let (min, max) = match block {
                Block::Paragraph(p) => paragraph_width(rules, p, f)?,
                Block::Table(table) => Grid::content_width(rules, table, f)?,
                Block::Section => continue,
            };
            (least, most) = (least.max(min), most.max(max));
        }
        Ok((least, most))
    })
}
fn paragraph_width(rules: Rules, p: &Paragraph<'_>, f: &mut Fuel) -> Result<(i64, i64)> {
    let tokens = &p.content.tokens;
    f.step(tokens.len())?;
    let (mut word, mut line) = (0i64, 0i64);
    let (mut least, mut most) = (0i64, 0i64);
    let stop = tw(rules.default_tab).max(1);
    for token in tokens {
        if token.joint >= crate::unicode::lines::Joint::Open {
            word = 0;
        }
        let width = if token.is_tab() {
            stop - line % stop
        } else {
            token.width + token.lead
        };
        line = line.saturating_add(width);
        if !token.is_blank() {
            word = word.saturating_add(width);
        }
        (least, most) = (least.max(word), most.max(line));
        if matches!(token.show, crate::shaping::Show::Break(_)) {
            line = 0;
        }
    }
    let sides = p.para.left.saturating_add(p.para.right);
    let first = sides.saturating_add(p.para.first).max(sides);
    let clamp = |v: i64| v.clamp(0, MAX_LENGTH);
    Ok((
        clamp(least.saturating_add(sides)),
        clamp(most.saturating_add(first)),
    ))
}
