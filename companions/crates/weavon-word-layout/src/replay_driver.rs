use super::*;
use crate::{
    anchors::{self, Obstacles, emu},
    breaker::Rules,
    fields::{Heading, Numbered},
    flow::{Cut, Flow, ROUNDING, Shot, below, exact, from_points},
    paint::{Lengths, Output},
    sections::{Area, Section},
    shaping::{Break, Host},
    story::{Anchor, Block, Paragraph, set_page},
    tables::Grid,
    xml::Parts,
};
use alloc::{collections::BTreeMap, rc::Rc};
use foot::Foot;
use weavon_flow::{BoundaryState, PlacedReplayLine, ReplayPageSummary};
use weavon_office_layout_rules::{drawing_wrap::Rect, units::Twips};
use weavon_office_metrics::VerticalPosition;
use weavon_office_pagination as pg;

mod foot;
mod keep;
mod table;

/// The whole text of the document in reading order.
pub(crate) struct Book<'a> {
    pub body: BoundedVec<Block<'a>>,
    pub notes: crate::notes::Notes<'a>,
    /// The line above the footnotes.
    pub separator: BoundedVec<Block<'a>>,
    /// The headers and the footers by the names of their parts.
    pub headers: BTreeMap<&'a str, BoundedVec<Block<'a>>>,
    pub gaps: Vec<SkippedContent>,
}

/// The present place on the present page.
#[derive(Clone, Copy)]
struct Pen {
    number: i64,
    /// The heights of the header and the footer.
    stories: [i64; 2],
    area: Area,
    column: usize,
    /// The top of the columns of the section on this page, in points.
    region: f64,
    /// The lowest end of the columns that are full.
    lowest: i64,
    /// The height of the notes of the sections that ended on this page.
    held: i64,
    /// The height of the notes in the highest full column of the present section.
    band: i64,
    cursor: VerticalPosition,
    above: pg::Above,
    /// Nothing is in the column, and the next page has no more room than it.
    fresh: bool,
}
/// The state of the layout in front of a block.
struct Mark<'b, 'a> {
    at: usize,
    pen: Pen,
    foot: Foot<'b, 'a>,
    obstacles: Obstacles,
    lengths: Lengths,
    page: Option<ReplayPageSummary>,
    section_pages: i64,
}
pub(crate) struct Engine<'a, 'b, 's> {
    parts: &'a Parts<'a>,
    book: &'b Book<'a>,
    headers: BTreeMap<&'a str, BoundedVec<Block<'a>>>,
    host: Host<'s>,
    rules: Rules,
    config: WordLayoutConfig,
    section: Section<'a>,
    /// How the section after the present one starts.
    next: Option<Next>,
    out: Output<'b>,
    pen: Pen,
    foot: Foot<'b, 'a>,
    obstacles: Obstacles,
    kind: AtomKind,
    /// The number of lines that stay on this page, for the paragraphs of a kept chain.
    approved: BTreeMap<usize, usize>,
    /// The lowest place for text on a page whose columns the layout balances, in points.
    limit: Option<(u64, f64)>,
    /// The block that was in progress when the present page started.
    crossing: Option<Mark<'b, 'a>>,
    /// The layout of the notes for a column width.
    notes: BTreeMap<usize, (i64, Rc<Flow<'b, 'a>>)>,
    separator: (i64, i64),
    grid: Option<(usize, i64, Rc<Grid<'b, 'a>>)>,
}

impl<'a, 'b, 's> Engine<'a, 'b, 's> {
    pub fn new(
        parts: &'a Parts<'a>,
        (book, headers): (&'b Book<'a>, BTreeMap<&'a str, BoundedVec<Block<'a>>>),
        host: Host<'s>,
        rules: Rules,
        config: WordLayoutConfig,
        f: &mut Fuel,
    ) -> Result<Self> {
        let mut labels = Vec::new();
        for note in book.notes.items.iter() {
            f.step(1)?;
            reserve(f, note.label.len() + 32, 2)?;
            labels.push(note.label.clone());
        }
        Ok(Self {
            parts,
            book,
            headers,
            host,
            rules,
            config,
            section: Section::default(),
            next: None,
            out: Output::new(rules, labels),
            pen: Pen {
                number: 1,
                stories: [0; 2],
                area: Area::default(),
                column: 0,
                region: 0.,
                lowest: 0,
                held: 0,
                band: 0,
                cursor: VerticalPosition::default(),
                above: pg::Above::DocumentStart,
                fresh: true,
            },
            foot: Foot::default(),
            obstacles: Obstacles::default(),
            kind: AtomKind::Text,
            approved: BTreeMap::new(),
            limit: None,
            crossing: None,
            notes: BTreeMap::new(),
            separator: (-1, 0),
            grid: None,
        })
    }
    fn y(&self) -> i64 {
        exact(self.pen.cursor)
    }
    /// The top of the notes at the foot of the column, in points.
    fn floor(&self) -> f64 {
        self.pen.area.bottom - pts(self.pen.held + self.foot.height)
    }
    /// The lowest place for text in the column, in points.
    fn bottom(&self) -> f64 {
        match self.limit {
            Some((page, limit)) if page == self.out.page() => self.floor().min(limit),
            _ => self.floor(),
        }
    }
    /// Whether no text is on the page. Notes can be there that go on from the page before.
    fn blank(&self) -> bool {
        let top =
            self.pen.region == self.pen.area.top && self.pen.cursor == from_points(self.pen.region);
        self.pen.column == 0 && (self.pen.fresh || self.foot.continued && top)
    }
    fn gap(&self, p: &Paragraph<'_>) -> f64 {
        let pages = self.rules.compat.pages;
        self.pen.above.gap(&p.para.spacing, pages).total()
    }

    /// Lays out the document.
    pub fn run(&mut self, f: &mut Fuel) -> Result<()> {
        let book = self.book;
        let sections = book.notes.sections.len();
        let mut start = 0;
        let mut blocks = 0;
        for index in 0..sections {
            f.step(1)?;
            let ends = book.body[start..]
                .iter()
                .position(|block| matches!(block, Block::Section));
            let end = ends.map_or(book.body.len(), |at| start + at);
            f.step(end - start)?;
            let last = index + 1 == sections;
            if last && start == end && index > 0 && !book.notes.sections[index].present() {
                break;
            }
            self.start_section(index, f)?;
            self.out.block = blocks;
            self.next = self.next_section(index, f)?;
            let continues = self.next.is_some_and(Next::continues);
            let columns = self.section.equal_columns();
            let balance = continues && columns > 1 && !self.rules.compat.no_balance;
            let body = &book.body[start..end];
            self.columns(body, balance, f)?;
            blocks += body.len();
            self.out.block = blocks;
            if last || book.notes.ends_section() {
                self.endnotes(index, f)?;
                blocks = self.out.block;
            }
            start = end + 1;
        }
        self.end_page(f)
    }
    fn next_section(&self, index: usize, f: &mut Fuel) -> Result<Option<Next>> {
        let Some(&next) = self.book.notes.sections.get(index + 1) else {
            return Ok(None);
        };
        let mut section = Section::default();
        section.set(next, self.parts, f)?;
        let setup = self.section.setup;
        let page = section.first_page(self.pen.number, (setup.width, setup.height));
        Ok(Some(Next {
            same_page: page.same_page,
            next_column: section.starts_in_column(),
        }))
    }
    fn start_section(&mut self, index: usize, f: &mut Fuel) -> Result<()> {
        let setup = self.section.setup;
        let columns = self.section.equal_columns();
        let previous = match self.pen.above {
            pg::Above::Paragraph(spacing) => Some(spacing),
            pg::Above::PageBreak(spacing) | pg::Above::Section(spacing) => spacing,
            _ => None,
        };
        let element = self.book.notes.sections[index];
        self.section.set(element, self.parts, f)?;
        self.out.section = index;
        self.out.fields.section_pages.push(0, f)?;
        if self.out.page() == 0 {
            self.pen.number = self.section.restart.unwrap_or(1);
            self.open_page(false, f)?;
            self.pen.above = pg::Above::DocumentStart;
            return Ok(());
        }
        let first = self
            .section
            .first_page(self.pen.number, (setup.width, setup.height));
        if !first.same_page {
            self.close_column(f)?;
            if first.blank_before {
                self.pen.number = first.number.saturating_sub(1);
                self.open_page(true, f)?;
            }
            self.pen.number = first.number;
            self.open_page(false, f)?;
            self.finish_carried(f)?;
            self.pen.above = pg::Above::Section(previous);
            return Ok(());
        }
        self.section.first = false;
        self.add_section_page(1);
        if self.section.starts_in_column() {
            self.advance(false, f)?;
            self.pen.above = pg::Above::Section(previous);
            return Ok(());
        }
        let area = self.column_area(0)?;
        if columns > 1 || self.section.equal_columns() > 1 || self.pen.column > 0 {
            let space = self.pen.above.gap_to_table(self.rules.compat.pages);
            self.close_column(f)?;
            let end = (self.y() + sp(space)).max(self.pen.lowest);
            f.reserve(16)?;
            self.foot.held.push(self.pen.band);
            self.pen.held += core::mem::take(&mut self.pen.band);
            self.pen.region = pts(end).min(area.bottom - pts(self.pen.held));
            self.pen.cursor = from_points(self.pen.region);
            self.pen.above = pg::Above::Section(previous);
        } else {
            self.pen.region = pts(self.y());
        }
        self.pen.column = 0;
        self.pen.area = area;
        self.pen.lowest = sp(self.pen.region);
        self.pen.fresh = false;
        Ok(())
    }
    fn add_section_page(&mut self, pages: i64) {
        if let Some(count) = self.out.fields.section_pages.last_mut() {
            *count += pages;
        }
    }
    fn column_area(&self, column: usize) -> Result<Area> {
        self.section
            .column(column, self.pen.number, self.pen.stories)
            .ok_or(WordLayoutError::Invalid("column"))
    }

    /// Opens a page with its header and footer. Word leaves a blank page empty.
    fn open_page(&mut self, blank: bool, f: &mut Fuel) -> Result<()> {
        self.paint_notes(f)?;
        let limit = self.config.max_pages.min(25000);
        if self.out.pages.len() >= limit as usize {
            return Err(WordLayoutError::TooManyPages { limit });
        }
        let page = self.out.page() + 1;
        let shown = Numbered {
            number: self.pen.number,
            format: self.section.format,
        };
        self.out.fields.pages.push(shown, f)?;
        let setup = self.section.setup;
        self.out.pages.push(
            ReplayPageSummary {
                page,
                width_sp: Sp(tw(setup.width.0)),
                height_sp: Sp(tw(setup.height.0)),
                line_count: 0,
                overflow_boxes: 0,
                boundary_in: BoundaryState::flushed(page),
                boundary_out: BoundaryState::flushed(page + 1),
            },
            f,
        )?;
        self.obstacles = Obstacles::default();
        self.foot.count = 0;
        self.foot.held.clear();
        (self.pen.held, self.pen.band) = (0, 0);
        self.pen.stories = [0; 2];
        if !blank {
            self.add_section_page(1);
            let stories = self.section.stories(self.pen.number);
            for (at, path) in stories.into_iter().enumerate() {
                if let Some(path) = path {
                    self.header(at, path, shown, f)?;
                }
            }
            self.section.first = false;
        }
        self.pen.area = self.column_area(0)?;
        self.pen.region = self.pen.area.top;
        self.pen.lowest = sp(self.pen.area.top);
        self.pen.column = 0;
        self.open_column();
        Ok(())
    }
    fn header(&mut self, at: usize, path: &'a str, shown: Numbered, f: &mut Fuel) -> Result<()> {
        let Some(mut blocks) = self.headers.remove(path) else {
            return Ok(());
        };
        set_page(&mut self.host, &mut blocks, &shown.label(), f)?;
        let setup = self.section.setup;
        let body = setup.body(self.pen.number % 2 == 0, Twips(0), Twips(0));
        let area = Area {
            left: tw(body.left.0),
            right: tw(body.left.0) + tw(body.width().0).max(1),
            top: exact_pts(body.top),
            bottom: exact_pts(body.bottom),
            page_width: tw(setup.width.0),
            page_height: tw(setup.height.0),
        };
        let column = (area.left, area.width());
        let flow = Flow::new(self.rules, &blocks, column, Some(area), f)?;
        self.pen.stories[at] = flow.height;
        let (kind, top) = if at == 0 {
            (AtomKind::Header, setup.header)
        } else {
            (AtomKind::Footer, setup.footer_top(as_tw(flow.height)))
        };
        let top = tw(top.0);
        let page = Some((area, self.pen.number));
        let cuts = (&Cut::default(), &flow.end());
        self.out.flow(&flow, cuts, (0, top), (kind, page), f)?;
        for item in flow.leaves.iter().flat_map(|leaf| leaf.drawings.iter()) {
            f.step(1)?;
            let drawing = &item.anchor.drawing;
            if drawing.moves_text() {
                let mode = self.rules.compat.mode;
                let rect = drawing.place(mode, area, top + item.top, self.pen.number);
                self.obstacles.drawing(rect, drawing, f)?;
            }
        }
        drop(flow);
        self.headers.insert(path, blocks);
        Ok(())
    }
    /// Puts the cursor at the top of the present column.
    fn open_column(&mut self) {
        let limited = self.limit.is_some_and(|(page, _)| page == self.out.page());
        self.pen.cursor = from_points(self.pen.region);
        self.pen.above = pg::Above::FullPage;
        self.pen.fresh = !limited && self.pen.region == self.pen.area.top;
    }
    /// Goes to the next column, or to the next page.
    fn advance(&mut self, page: bool, f: &mut Fuel) -> Result<()> {
        self.close_column(f)?;
        self.next_column(page, f)?;
        self.finish_carried(f)
    }
    fn next_column(&mut self, page: bool, f: &mut Fuel) -> Result<()> {
        self.approved.clear();
        let next = self.pen.column + 1;
        let area = self
            .section
            .column(next, self.pen.number, self.pen.stories)
            .filter(|_| !page);
        if let Some(area) = area {
            self.pen.lowest = self.pen.lowest.max(self.y());
            self.pen.column = next;
            self.pen.area = area;
            self.open_column();
            return Ok(());
        }
        self.pen.number = self.pen.number.saturating_add(1);
        self.open_page(false, f)
    }
    fn end_page(&mut self, f: &mut Fuel) -> Result<()> {
        self.close_column(f)?;
        if !self.foot.carried.is_empty() {
            self.next_column(false, f)?;
            self.finish_carried(f)?;
            self.close_column(f)?;
        }
        self.paint_notes(f)
    }

    fn mark(&self, at: usize, f: &mut Fuel) -> Result<Mark<'b, 'a>> {
        let foot = &self.foot;
        let notes = foot.placed.len() + foot.carried.len() + foot.waiting.len();
        reserve(f, notes + foot.held.len(), 256)?;
        f.reserve(core::mem::size_of::<Mark<'_, '_>>())?;
        Ok(Mark {
            at,
            pen: self.pen,
            foot: self.foot.clone(),
            obstacles: self.obstacles.copy(f)?,
            lengths: self.out.lengths(),
            page: self.out.pages.last().cloned(),
            section_pages: self.out.fields.section_pages.last().copied().unwrap_or(0),
        })
    }
    fn go_back(&mut self, to: &Mark<'b, 'a>, f: &mut Fuel) -> Result<()> {
        self.pen = to.pen;
        self.foot = to.foot.clone();
        self.obstacles = to.obstacles.copy(f)?;
        self.approved.clear();
        self.out.go_back(to.lengths);
        if let (Some(page), Some(old)) = (self.out.pages.last_mut(), &to.page) {
            page.clone_from(old);
        }
        if let Some(count) = self.out.fields.section_pages.last_mut() {
            *count = to.section_pages;
        }
        Ok(())
    }
    /// Lays out the blocks of a section. With `balance` its columns on the last page end at
    /// about the same height.
    fn columns(&mut self, blocks: &'b [Block<'a>], balance: bool, f: &mut Fuel) -> Result<()> {
        if !balance {
            return self.blocks(blocks, 0, false, f);
        }
        let start = self.mark(0, f)?;
        let first = self.out.block;
        self.crossing = None;
        self.blocks(blocks, 0, true, f)?;
        let page = self.out.page();
        let from = self.crossing.take().unwrap_or(start);
        let top = self.pen.region;
        let (mut low, mut high) = (0., self.pen.area.bottom - pts(self.pen.held) - top);
        let attempt = |engine: &mut Self, height: f64, f: &mut Fuel| {
            engine.go_back(&from, f)?;
            engine.limit = Some((page, top + height));
            engine.out.block = first;
            engine.blocks(blocks, from.at, false, f)?;
            Ok::<_, WordLayoutError>(engine.out.page() == page)
        };
        while high - low > 1. {
            let middle = low + (high - low) / 2.;
            if attempt(self, middle, f)? {
                high = middle;
            } else {
                low = middle;
            }
        }
        attempt(self, high, f)?;
        self.limit = None;
        Ok(())
    }
    fn blocks(
        &mut self,
        blocks: &'b [Block<'a>],
        from: usize,
        marks: bool,
        f: &mut Fuel,
    ) -> Result<()> {
        let first = self.out.block;
        self.approved.clear();
        self.grid = None;
        for (at, block) in blocks.iter().enumerate().skip(from) {
            f.step(1)?;
            let page = self.out.page();
            if self.limit.is_some_and(|(last, _)| page > last) {
                return Ok(());
            }
            self.out.block = first + at;
            let mark = if marks { Some(self.mark(at, f)?) } else { None };
            match block {
                Block::Paragraph(p) => self.paragraph(blocks, at, p, f)?,
                Block::Table(table) => self.table(at, table, f)?,
                Block::Section => {}
            }
            if self.out.page() != page && mark.is_some() {
                self.crossing = mark;
            }
        }
        Ok(())
    }

    /// How the next section starts when the paragraph is the empty one that ends its section.
    fn section_mark(&self, blocks: &[Block<'_>], at: usize, p: &Paragraph<'_>) -> Option<Next> {
        let ends = p.content.tokens.is_empty() && p.anchors.is_empty() && at + 1 == blocks.len();
        self.next.filter(|_| ends && self.kind == AtomKind::Text)
    }
    /// Whether Word gives no room to the paragraph. It is the empty one between the text of a
    /// section and a continuous section.
    fn hidden(&self, blocks: &[Block<'_>], at: usize, p: &Paragraph<'_>) -> bool {
        let next = self.section_mark(blocks, at, p);
        next.is_some_and(Next::continues)
            && match at.checked_sub(1).and_then(|before| blocks.get(before)) {
                Some(Block::Paragraph(_)) => true,
                Some(Block::Table(_)) => self.rules.compat.pages.mode == pg::WordMode::Before2013,
                Some(Block::Section) | None => false,
            }
    }
    fn paragraph(
        &mut self,
        blocks: &'b [Block<'a>],
        at: usize,
        p: &'b Paragraph<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        if p.para.keep.break_before && !self.blank() {
            self.advance(true, f)?;
            self.pen.above = pg::Above::PageBreak(None);
        }
        let tokens = &p.content.tokens;
        if self.hidden(blocks, at, p) {
            let gap = self.pen.above.gap(&p.para.spacing, self.rules.compat.pages);
            let top = self.pen.cursor.advanced(gap.after);
            let column = (self.pen.area.left, self.pen.area.width());
            let shot = self.rules.shoot(p, 0, column, top, &self.obstacles, f)?;
            self.line(p, &shot, f)?;
            self.pen.cursor = top;
            self.pen.above = pg::Above::Section(Some(p.para.spacing));
            return Ok(());
        }
        let (mut start, mut anchor) = (0, 0);
        loop {
            f.step(1)?;
            let gap = if start == 0 { self.gap(p) } else { 0. };
            let top = self.pen.cursor.advanced(gap);
            let column = (self.pen.area.left, self.pen.area.width());
            let own = self.drawings(p, start, anchor, f)?;
            let bottom = Some(sp(self.bottom()));
            let shots = if own.is_empty() {
                let room = (&self.obstacles, bottom);
                self.rules.lines(p, start, column, top, room, f)?
            } else {
                let mut obstacles = self.obstacles.copy(f)?;
                for item in own.iter() {
                    let place = self.drawing_place(item, exact(top));
                    let rect = obstacles.drawing_rect(&item.drawing, place, f)?;
                    obstacles.drawing(rect, &item.drawing, f)?;
                }
                let room = (&obstacles, bottom);
                self.rules.lines(p, start, column, top, room, f)?
            };
            let count = self.approve(blocks, at, (p, start), gap, &shots, f)?;
            if count == 0 && !self.pen.fresh {
                self.advance(false, f)?;
                continue;
            }
            if !own.is_empty() {
                anchor += own.len();
                for item in own.iter() {
                    self.place_drawing(item, gap, f)?;
                }
                self.pen.fresh = false;
                continue;
            }
            if start == 0 {
                self.heading(p, f)?;
            }
            let count = count.max(1);
            for shot in &shots[..count] {
                self.line(p, shot, f)?;
            }
            for shot in &shots[..count] {
                for &(_, note) in p.notes_of(&shot.line) {
                    self.add_note(note, f)?;
                }
            }
            let last = &shots[count - 1].line;
            start = last.end;
            self.pen.above = pg::Above::Paragraph(p.para.spacing);
            if last.ends_page() {
                self.advance(last.hard == Some(Break::Page), f)?;
                self.pen.above = pg::Above::PageBreak(Some(p.para.spacing));
            }
            if start >= tokens.len() {
                return Ok(());
            }
            if !last.ends_page() {
                self.advance(false, f)?;
            }
        }
    }
    fn heading(&mut self, p: &'b Paragraph<'a>, f: &mut Fuel) -> Result<()> {
        if self.kind == AtomKind::Text && (!p.para.style.is_empty() || p.para.outline.is_some()) {
            let heading = Heading {
                text: &p.heading,
                number: &p.number,
                style: p.para.style,
                outline: p.para.outline,
                page: self.out.page(),
            };
            self.out.fields.headings.push(heading, f)?;
        }
        Ok(())
    }
    /// The drawings between a token and the next page or column break, in the order in which
    /// they take their places.
    fn drawings(
        &self,
        p: &'b Paragraph<'a>,
        start: usize,
        from: usize,
        f: &mut Fuel,
    ) -> Result<BoundedVec<&'b Anchor>> {
        let mut own = BoundedVec::new();
        if from >= p.anchors.len() {
            return Ok(own);
        }
        let tokens = &p.content.tokens[start..];
        let ends = |show| {
            matches!(
                show,
                crate::shaping::Show::Break(Break::Page | Break::Column)
            )
        };
        let end = tokens.iter().find(|token| ends(token.show));
        f.step(tokens.len())?;
        let end = end.map_or(usize::MAX, |token| token.start);
        for item in p.anchors[from..].iter().take_while(|item| item.at <= end) {
            own.push(item, f)?;
        }
        let count = own.len();
        f.step(count * (count.max(1).ilog2() as usize + 1))?;
        own.sort_by_key(|item| item.id);
        Ok(own)
    }
    fn drawing_place(&self, item: &Anchor, y: i64) -> Rect {
        let mode = self.rules.compat.mode;
        item.drawing.place(mode, self.pen.area, y, self.pen.number)
    }
    fn place_drawing(&mut self, item: &Anchor, gap: f64, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        let drawing = &item.drawing;
        let place = self.drawing_place(item, exact(self.pen.cursor.advanced(gap)));
        let mut rect = self.obstacles.drawing_rect(drawing, place, f)?;
        let page_end = emu(self.pen.area.page_height);
        if rect.top > place.top && rect.bottom > page_end {
            self.advance(true, f)?;
            rect = self.drawing_place(item, self.y());
        }
        self.out.overflow(u64::from(rect.bottom > page_end));
        self.out
            .drawing(anchors::bbox(rect)?, drawing.paint, true, f)?;
        self.obstacles.drawing(rect, drawing, f)
    }
    fn line(&mut self, p: &'b Paragraph<'a>, shot: &Shot, f: &mut Fuel) -> Result<()> {
        let (line, slot) = (&shot.line, shot.slot);
        let y = shot.top.position(self.config.grid()).0;
        let low = exact(shot.top.advanced(line.text)) > sp(self.bottom()) + ROUNDING;
        let over = line.overfull || low;
        self.out.lines.push(
            PlacedReplayLine {
                page: self.out.page(),
                block_index: self.out.block,
                y_top_sp: Sp(y),
                x_left_sp: Sp(self.rules.left(p, line, slot)),
                measure_sp: Sp(slot.room),
                end_item_index: line.end,
                is_overfull: over,
            },
            f,
        )?;
        if let Some(page) = self.out.pages.last_mut() {
            page.line_count += 1;
            page.overflow_boxes += u64::from(over);
        }
        self.out.line(p, (line, slot), (0, y), self.kind, f)?;
        self.pen.cursor = shot.end();
        self.pen.fresh = false;
        Ok(())
    }

    pub fn finish(
        mut self,
        f: &mut Fuel,
    ) -> Result<(WordReplayOutput, Vec<PageAtom>, Vec<FieldResult>)> {
        self.out.finish(self.config.recompute_stale_fields, f)?;
        let replay = WordReplayOutput {
            pages: self.out.pages.into_vec(),
            lines: self.out.lines.into_vec(),
            anchors: self.out.anchors.into_vec(),
            steps_executed: 0,
        };
        let fields = self.out.fields.items.into_vec();
        Ok((replay, self.out.atoms.into_vec(), fields))
    }
}
/// How the next section starts.
#[derive(Clone, Copy)]
struct Next {
    same_page: bool,
    next_column: bool,
}
impl Next {
    /// Whether it goes on below the present one.
    fn continues(self) -> bool {
        self.same_page && !self.next_column
    }
}
