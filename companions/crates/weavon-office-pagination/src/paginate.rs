//! Puts the blocks of a document on pages.

use std::fmt;
use std::ops::Range;

use crate::lines::{KeepRules, Line, LineKind, Notes};
use crate::room::{Below, Room};
use crate::section::{Body, Section, SectionStart};
use crate::spacing::{Above, Compat, ParagraphSpacing, WordMode};

/// A paragraph whose text is broken into lines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Paragraph {
    /// The space around the paragraph.
    pub spacing: ParagraphSpacing,
    /// The settings that control page breaks.
    pub keep: KeepRules,
    /// The lines. An empty paragraph has one line of the kind
    /// [`LineKind::Mark`].
    pub lines: Vec<Line>,
}

/// A part of a table that stays on one page. A table row that can split is
/// one `Row` for each part that cannot.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Row {
    /// The height of the row with its borders.
    pub height: f64,
    /// The footnotes of the row.
    pub notes: Notes,
    /// The first paragraph of the first cell has `w:keepNext`.
    pub keep_next: bool,
}

impl Row {
    fn line(&self) -> Line {
        Line {
            notes: self.notes,
            ..Line::new(self.height)
        }
    }
}

/// A table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    /// The rows.
    pub rows: Vec<Row>,
    /// The number of first rows that each later page repeats
    /// (`w:tblHeader`). A page does not repeat them when they leave no room
    /// for its first row.
    pub header_rows: usize,
}

/// A block of the body.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// A paragraph.
    Paragraph(Paragraph),
    /// A table.
    Table(Table),
    /// The start of a section after the first one.
    Section(Section),
}

/// A document to put on pages.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// The compatibility settings.
    pub compat: Compat,
    /// The first section.
    pub section: Section,
    /// The height of the line above the footnotes of a page, with its space.
    pub note_separator: f64,
    /// The blocks of the body.
    pub blocks: Vec<Block>,
    /// The most pages to make.
    pub max_pages: usize,
}

/// The lines of one block on one page.
#[derive(Debug, Clone, PartialEq)]
pub struct Fragment {
    /// The index of the block in [`Document::blocks`].
    pub block: usize,
    /// The lines of the paragraph, or the rows of the table.
    pub lines: Range<usize>,
    /// The top of the first of these lines, from the top of the page.
    pub top: f64,
}

/// A page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// The number of the page.
    pub number: u32,
    /// The index of the section whose header and footer the page shows. The
    /// first section has the index zero.
    pub section: usize,
    /// The body of the page.
    pub body: Body,
    /// The height of the footnotes with the line above them.
    pub note_area: f64,
    /// Word added the page so that the next section starts on an even or an
    /// odd page. The page shows no header and no footer. It can hold empty
    /// paragraphs that follow a page break.
    pub blank: bool,
    /// What is on the page, from top to bottom.
    pub fragments: Vec<Fragment>,
}

/// The document needs more pages than [`Document::max_pages`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooManyPages {
    /// The limit of the document.
    pub limit: usize,
}

impl fmt::Display for TooManyPages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the document needs more than {} pages", self.limit)
    }
}

impl std::error::Error for TooManyPages {}

/// Puts the blocks of `document` on pages, as Word does.
///
/// Each line and each row is on exactly one page, in the order of the
/// document. A page without content gets at least one line, also when the
/// line is higher than the page.
///
/// # Errors
///
/// Returns [`TooManyPages`] when the pages exceed [`Document::max_pages`].
pub fn paginate(document: &Document) -> Result<Vec<Page>, TooManyPages> {
    paginate_inner(document, None)
}

/// Accumulate line and paragraph advances in scaled points. Snap each absolute
/// fragment top and fit boundary without rounding the next line's origin.
pub fn paginate_on_grid(
    document: &Document,
    grid: crate::LayoutGrid,
) -> Result<Vec<Page>, TooManyPages> {
    paginate_inner(document, Some(grid))
}

fn paginate_inner(
    document: &Document,
    grid: Option<crate::LayoutGrid>,
) -> Result<Vec<Page>, TooManyPages> {
    let mut flow = Flow {
        grid,
        document,
        section: Active {
            index: 0,
            section: document.section,
            first_page: true,
        },
        pending: None,
        pages: Vec::new(),
        page: Page::default(),
        room: Room::default(),
        above: Above::DocumentStart,
        chained: false,
        open_break: false,
    };
    flow.open_page(document.section.first_number.unwrap_or(1), 0.0)?;
    for (index, block) in document.blocks.iter().enumerate() {
        match block {
            Block::Paragraph(paragraph) => flow.paragraph(index, paragraph)?,
            Block::Table(table) => flow.table(index, table)?,
            Block::Section(section) => flow.section(*section)?,
        }
    }
    while flow.room.carried() > 0.0 {
        flow.next_page(Above::FullPage)?;
    }
    flow.close_page();
    Ok(flow.pages)
}

/// The section that gives the current page its size.
#[derive(Debug, Clone, Copy)]
struct Active {
    index: usize,
    section: Section,
    /// The page is the first one of the section.
    first_page: bool,
}

/// How a block goes on with a chain of kept blocks.
enum Link {
    /// The page has no room for the block.
    NoRoom,
    /// The page has room, and the chain ends in the block.
    Ends,
    /// The page has room, and the next block is in the chain.
    Continues,
}

struct Flow<'a> {
    grid: Option<crate::LayoutGrid>,
    document: &'a Document,
    section: Active,
    /// The continuous section that started on this page. It gives the next
    /// page its size.
    pending: Option<Active>,
    pages: Vec<Page>,
    page: Page,
    room: Room,
    above: Above,
    /// The block before is kept with the next one, so a chain that starts
    /// there made the decision for this block.
    chained: bool,
    /// A page break opened the page, and only empty paragraphs are on it.
    open_break: bool,
}

impl Flow<'_> {
    fn has_content(&self) -> bool {
        !self.page.fragments.is_empty()
    }

    /// Tells whether the next page has no more room than this one, so that a
    /// line without room must stay here.
    fn is_untouched(&self) -> bool {
        !self.has_content() && self.room.note_area() <= 0.0
    }

    fn close_page(&mut self) {
        self.page.note_area = self.room.note_area();
        self.pages.push(std::mem::take(&mut self.page));
    }

    fn open_page(&mut self, number: u32, carried: f64) -> Result<(), TooManyPages> {
        let limit = self.document.max_pages;
        if self.pages.len() >= limit {
            return Err(TooManyPages { limit });
        }
        let Active {
            index,
            section,
            first_page,
        } = self.section;
        let body = section.page.body(section.page.kind(number, first_page));
        self.page = Page {
            number,
            section: index,
            body,
            ..Page::default()
        };
        self.room = Room::new(body, self.document.note_separator, carried, self.grid);
        self.open_break = false;
        Ok(())
    }

    fn next_page(&mut self, above: Above) -> Result<(), TooManyPages> {
        let mut number = self.page.number.saturating_add(1);
        self.section.first_page = false;
        if let Some(pending) = self.pending.take() {
            self.section = pending;
            number = pending.section.first_number.unwrap_or(number);
        }
        let carried = self.room.carried();
        self.close_page();
        self.above = above;
        self.open_page(number, carried)
    }

    fn section(&mut self, section: Section) -> Result<(), TooManyPages> {
        self.chained = false;
        let next = Active {
            index: self.pending.unwrap_or(self.section).index + 1,
            section,
            first_page: true,
        };
        if self.has_content() && self.stays_on_page(&section) {
            self.pending = Some(Active {
                first_page: false,
                ..next
            });
            return Ok(());
        }
        let above = Above::Section(self.above.paragraph());
        if self.has_content() && !self.open_break {
            self.pending = Some(next);
            self.next_page(above)?;
        } else {
            self.section = next;
            self.reopen_page(section.first_number.unwrap_or(self.page.number))?;
            self.above = above;
        }
        let previous = self.pages.last();
        if previous.is_some_and(|page| section.needs_blank_page(self.page.number, page.number)) {
            self.page.blank = true;
            self.pending = Some(next);
            self.next_page(above)?;
        }
        Ok(())
    }

    /// Gives the present page to the present section. The empty paragraphs
    /// on the page take no room from the section.
    fn reopen_page(&mut self, number: u32) -> Result<(), TooManyPages> {
        let old = std::mem::take(&mut self.page);
        self.open_page(number, self.room.all_notes())?;
        self.page.fragments = old.fragments;
        for fragment in &mut self.page.fragments {
            fragment.top = ((fragment.top - old.body.top) + self.page.body.top).min(f64::MAX);
        }
        Ok(())
    }

    /// Tells whether `section` starts on the present page.
    fn stays_on_page(&self, section: &Section) -> bool {
        section.start == SectionStart::Continuous
            && self.section.section.page.same_size(&section.page)
    }

    fn paragraph(&mut self, index: usize, paragraph: &Paragraph) -> Result<(), TooManyPages> {
        let Paragraph {
            spacing,
            keep,
            lines,
        } = paragraph;
        if keep.break_before && self.has_content() {
            self.next_page(Above::PageBreak(self.above.paragraph()))?;
        }
        let gap = self.above.gap(spacing, self.document.compat);
        if self.hides_section_mark(index, paragraph) {
            self.room.advance(gap.after);
            self.put(index, 0..1);
            self.above = Above::Section(Some(*spacing));
            return Ok(());
        }
        self.room.advance(gap.total());
        if keep.next && self.starts_chain() && self.chain_breaks((index, 0), false) {
            self.next_page(Above::FullPage)?;
        }
        let after = self.space_below(index, spacing);
        let first_text = lines.iter().position(|line| line.kind != LineKind::Break);
        let mut start = 0;
        for part in lines.split_inclusive(Line::ends_page) {
            self.above = Above::Paragraph(*spacing);
            let mut rest = part;
            while !rest.is_empty() {
                let keep = self.keep_here(paragraph, start);
                let count = self.lines_here(index, paragraph, (start, rest));
                let (here, left) = rest.split_at_checked(count).unwrap_or((rest, &[]));
                if !here.is_empty() {
                    self.put(index, start..start + here.len());
                }
                for (at, line) in here.iter().enumerate() {
                    start += 1;
                    if !self
                        .room
                        .take(line, below(keep, (rest, at), lines.len() - start, after))
                    {
                        self.room.force(line);
                    }
                    self.open_break &= line.kind == LineKind::Mark;
                }
                rest = left;
                if !rest.is_empty() {
                    self.next_page(self.above)?;
                }
            }
            if part.last().is_some_and(Line::ends_page) {
                self.next_page(Above::PageBreak(Some(*spacing)))?;
                self.open_break = true;
                if first_text == Some(start) && self.document.compat.mode == WordMode::Before2013 {
                    self.room.advance(gap.before);
                }
            }
        }
        self.chained = keep.next && !lines.last().is_some_and(Line::ends_page);
        Ok(())
    }

    /// The number of lines of `rest` that go on this page. `rest` starts at
    /// the line `start` of the paragraph.
    fn lines_here(
        &self,
        index: usize,
        paragraph: &Paragraph,
        (start, rest): (usize, &[Line]),
    ) -> usize {
        let (keep, count) = (self.keep_here(paragraph, start), rest.len());
        if self.section_after_mark(index, paragraph).is_some() {
            return count;
        }
        let after = self.space_below(index, &paragraph.spacing);
        let mut room = self.room;
        let fitting = rest
            .iter()
            .enumerate()
            .take_while(|(at, line)| {
                let remaining = paragraph.lines.len() - (start + at + 1);
                room.take(line, below(keep, (rest, *at), remaining, after))
            })
            .count();
        let here = keep.lines_here(fitting, count);
        if here == 0 && self.is_untouched() {
            return fitting.max(1);
        }
        let kept_tail = paragraph
            .keep
            .tail_lines(count)
            .filter(|_| start + here == paragraph.lines.len())
            .filter(|_| self.document.compat.mode == WordMode::Since2013)
            .filter(|_| self.chain_breaks((index, start), true));
        here - kept_tail.unwrap_or(0)
    }

    /// The settings for the lines from `start` on this page. A paragraph with
    /// `w:keepLines` that is higher than a page splits from the top of a page.
    fn keep_here(&self, paragraph: &Paragraph, start: usize) -> KeepRules {
        let keep = paragraph.keep;
        KeepRules {
            lines: keep.lines && start == 0 && !self.is_untouched(),
            ..keep
        }
    }

    fn table(&mut self, index: usize, table: &Table) -> Result<(), TooManyPages> {
        let headers = table.rows.iter().take(table.header_rows);
        let headers = headers
            .map(|row| crate::length(row.height))
            .sum::<f64>()
            .min(f64::MAX);
        self.room
            .advance(self.above.gap_to_table(self.document.compat));
        self.above = Above::Table;
        for (at, row) in table.rows.iter().enumerate() {
            let line = row.line();
            let mut leaves =
                row.keep_next && self.starts_chain() && self.chain_breaks((index, at), false);
            while leaves || !(self.is_untouched() || self.has_room(&line)) {
                self.next_page(Above::Table)?;
                let top = self.room;
                if at >= table.header_rows {
                    self.room.advance(headers);
                }
                if !self.has_room(&line) {
                    self.room = top;
                }
                leaves = false;
            }
            self.put(index, at..at + 1);
            if !self.room.take(&line, Below::default()) {
                self.room.force(&line);
            }
            self.open_break = false;
            self.chained = row.keep_next;
        }
        Ok(())
    }

    fn has_room(&self, line: &Line) -> bool {
        let mut room = self.room;
        room.take(line, Below::default())
    }

    /// Tells whether a kept block here must look at the blocks after it.
    fn starts_chain(&self) -> bool {
        !self.chained && !self.is_untouched()
    }

    fn put(&mut self, block: usize, lines: Range<usize>) {
        let top = self.room.top();
        match self.page.fragments.last_mut() {
            Some(last) if last.block == block && last.lines.end == lines.start => {
                last.lines.end = lines.end;
            }
            _ => self.page.fragments.push(Fragment { block, lines, top }),
        }
    }

    /// The space after the paragraph `index` that counts before the next
    /// block.
    fn space_below(&self, index: usize, spacing: &ParagraphSpacing) -> f64 {
        let (above, compat) = (Above::Paragraph(*spacing), self.document.compat);
        match self.document.blocks.get(index + 1) {
            Some(Block::Paragraph(next)) => above.gap(&next.spacing, compat).after,
            _ => above.gap_to_table(compat),
        }
    }

    /// The section after an empty paragraph that ends its section. The line
    /// of such a paragraph needs no room at the foot of a page.
    fn section_after_mark(&self, index: usize, paragraph: &Paragraph) -> Option<&Section> {
        let empty = matches!(paragraph.lines.as_slice(), [line]
            if line.kind == LineKind::Mark && line.notes == Notes::default());
        match self.document.blocks.get(index + 1) {
            Some(Block::Section(next)) if empty => Some(next),
            _ => None,
        }
    }

    /// Tells whether Word gives the paragraph no line: it is the empty one
    /// that ends a section before a continuous section, and the section has
    /// a block before it.
    fn hides_section_mark(&self, index: usize, paragraph: &Paragraph) -> bool {
        let before = index
            .checked_sub(1)
            .and_then(|at| self.document.blocks.get(at));
        let follows = match before {
            Some(Block::Paragraph(_)) => true,
            Some(Block::Table(_)) => self.document.compat.mode == WordMode::Before2013,
            Some(Block::Section(_)) | None => false,
        };
        let next = self.section_after_mark(index, paragraph);
        follows && next.is_some_and(|next| self.stays_on_page(next))
    }

    /// Tells whether the page has no room for the chain of kept blocks that
    /// starts at the line or row `offset` of the block `index` and for the
    /// start of the block after the chain. The first line starts at the
    /// present position.
    ///
    /// Only the first block of a chain asks this. So a chain that is higher
    /// than a page moves once, fills the page and breaks at its foot. With
    /// `whole`, the first paragraph must fit with all its lines.
    fn chain_breaks(&self, (index, offset): (usize, usize), whole: bool) -> bool {
        let compat = self.document.compat;
        let mut room = self.room;
        let mut above: Option<Above> = None;
        let blocks = self.document.blocks.iter().enumerate().skip(index);
        for (at, block) in blocks {
            match block {
                Block::Section(_) => return false,
                Block::Paragraph(paragraph) => {
                    if let Some(above) = above.replace(Above::Paragraph(paragraph.spacing)) {
                        if paragraph.keep.break_before {
                            return false;
                        }
                        room.advance(above.gap(&paragraph.spacing, compat).total());
                    }
                    let start = if at == index { offset } else { 0 };
                    match self.link(&mut room, at, paragraph, start, whole && at == index) {
                        Link::NoRoom => return true,
                        Link::Ends => return false,
                        Link::Continues => {}
                    }
                }
                Block::Table(table) => {
                    if let Some(above) = above.replace(Above::Table) {
                        room.advance(above.gap_to_table(compat));
                    }
                    let first = if at == index { offset } else { 0 };
                    for row in table.rows.iter().skip(first) {
                        if !room.take(&row.line(), Below::default()) {
                            return true;
                        }
                        if !row.keep_next {
                            return false;
                        }
                    }
                }
            }
        }
        false
    }

    fn link(
        &self,
        room: &mut Room,
        index: usize,
        paragraph: &Paragraph,
        start: usize,
        whole: bool,
    ) -> Link {
        let Paragraph {
            spacing,
            keep,
            lines,
        } = paragraph;
        let part = lines
            .get(start..)
            .and_then(|rest| rest.split_inclusive(Line::ends_page).next());
        let part = part.unwrap_or(&[]);
        if self.section_after_mark(index, paragraph).is_some() {
            return Link::Ends;
        }
        let count = part.len();
        let splits = !whole && keep.tail_lines(count).is_some();
        let least = keep.least_lines(count);
        let needed = if whole || keep.next { count } else { least };
        let after = self.space_below(index, spacing);
        for (at, line) in part.iter().take(needed).enumerate() {
            let remaining = lines.len() - (start + at + 1);
            if !room.take(line, below(*keep, (part, at), remaining, after)) {
                return if splits && at >= least {
                    Link::Ends
                } else {
                    Link::NoRoom
                };
            }
            if line.ends_page() {
                return Link::Ends;
            }
        }
        if !keep.next || (splits && self.document.compat.mode == WordMode::Since2013) {
            Link::Ends
        } else {
            Link::Continues
        }
    }
}

/// What must be below the line `at` of `lines`.
fn below(
    keep: KeepRules,
    (lines, at): (&[Line], usize),
    remaining: usize,
    after: f64,
) -> Below<'_> {
    let bound = keep.bound_lines(at, lines.len());
    Below {
        after: if bound == remaining { after } else { 0.0 },
        bound: lines.get(at + 1..=at + bound).unwrap_or(&[]),
        whole: keep.lines && at + 1 < lines.len(),
    }
}
