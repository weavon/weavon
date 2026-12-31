use super::*;
use crate::{
    anchors,
    breaker::{Line, Rules, Slot},
    fields::Fields,
    flow::{Cut, Flow, Item},
    sections::Area,
    shaping::{Live, Object, Show},
    story::Paragraph,
    tables::{Grid, Piece},
};
use weavon_flow::{BboxSp, PlacedAnchor, PlacedReplayLine, ReplayPageSummary};

/// A result that the end of the layout writes into the text of an atom.
#[derive(Clone, Copy)]
enum Source {
    Field(usize),
    Note(usize),
}
struct Patch {
    atom: usize,
    start: usize,
    end: usize,
    source: Source,
}
/// The pages of the document as they grow.
pub(crate) struct Output<'b> {
    rules: Rules,
    pub pages: BoundedVec<ReplayPageSummary>,
    pub lines: BoundedVec<PlacedReplayLine>,
    pub anchors: BoundedVec<PlacedAnchor>,
    pub atoms: BoundedVec<PageAtom>,
    patches: BoundedVec<Patch>,
    pub fields: Fields<'b>,
    /// The marks of the notes.
    pub labels: Vec<String>,
    /// The notes of the cells that came last.
    pub notes: BoundedVec<usize>,
    pub block: usize,
    pub section: usize,
}
/// The lengths of the lists of an [`Output`].
#[derive(Clone, Copy)]
pub(crate) struct Lengths([usize; 11]);

fn shorten<T>(list: &mut BoundedVec<T>, length: usize) {
    while list.len() > length {
        list.pop();
    }
}
/// The text of the piece of a cell on a page.
struct CellText {
    text: String,
    hash: Sha256,
    patches: BoundedVec<(usize, usize, Source)>,
}
/// The parts of a flow to paint. A cell shows its text as one atom before the rest.
enum Pass<'c> {
    All,
    Text(&'c mut CellText),
    Rest,
}
fn rect(x: i64, y: i64, w: i64, h: i64) -> Result<BboxSp> {
    Ok(BboxSp::new(Sp(x), Sp(y), Sp(w), Sp(h))?)
}
/// Whether text in a story of this kind is on the page only once.
fn in_body(kind: AtomKind) -> bool {
    matches!(kind, AtomKind::Text | AtomKind::Endnote)
}

impl<'b> Output<'b> {
    pub fn new(rules: Rules, labels: Vec<String>) -> Self {
        Self {
            rules,
            pages: BoundedVec::new(),
            lines: BoundedVec::new(),
            anchors: BoundedVec::new(),
            atoms: BoundedVec::new(),
            patches: BoundedVec::new(),
            fields: Fields::default(),
            labels,
            notes: BoundedVec::new(),
            block: 0,
            section: 0,
        }
    }
    pub fn page(&self) -> u64 {
        self.pages.len() as u64
    }
    pub fn lengths(&self) -> Lengths {
        let fields = &self.fields;
        Lengths([
            self.pages.len(),
            self.lines.len(),
            self.anchors.len(),
            self.atoms.len(),
            self.patches.len(),
            fields.items.len(),
            fields.bookmarks.len(),
            fields.headings.len(),
            fields.pages.len(),
            fields.section_pages.len(),
            self.notes.len(),
        ])
    }
    /// Removes everything that came after the lengths.
    pub fn go_back(&mut self, to: Lengths) {
        let [
            pages,
            lines,
            anchors,
            atoms,
            patches,
            items,
            bookmarks,
            headings,
            numbers,
            sections,
            notes,
        ] = to.0;
        shorten(&mut self.pages, pages);
        shorten(&mut self.lines, lines);
        shorten(&mut self.anchors, anchors);
        shorten(&mut self.atoms, atoms);
        shorten(&mut self.patches, patches);
        self.fields.shorten(items);
        shorten(&mut self.fields.bookmarks, bookmarks);
        shorten(&mut self.fields.headings, headings);
        shorten(&mut self.fields.pages, numbers);
        shorten(&mut self.fields.section_pages, sections);
        shorten(&mut self.notes, notes);
    }
    pub fn overflow(&mut self, boxes: u64) {
        if let Some(page) = self.pages.last_mut() {
            page.overflow_boxes += boxes;
        }
    }
    fn atom(
        &mut self,
        kind: AtomKind,
        bbox: BboxSp,
        (text, logical_byte): (String, usize),
        paint_digest: Digest32,
        f: &mut Fuel,
    ) -> Result<()> {
        let page = self.page();
        let last = self.atoms.last().filter(|last| last.page == page);
        let atom = PageAtom {
            page,
            paint_order: last.map_or(0, |last| last.paint_order + 1),
            block: self.block,
            kind,
            bbox,
            text,
            logical_byte,
            paint_digest,
        };
        self.atoms.push(atom, f)?;
        Ok(())
    }
    pub fn drawing(
        &mut self,
        bbox: BboxSp,
        paint: Digest32,
        body: bool,
        f: &mut Fuel,
    ) -> Result<()> {
        if body {
            if self.anchors.len() >= 50000 {
                return Err(WordLayoutError::Invalid("anchor count"));
            }
            let anchor = PlacedAnchor {
                id: self.anchors.len() as u64 + 1,
                page: self.page(),
                bbox,
            };
            self.anchors.push(anchor, f)?;
        }
        self.atom(AtomKind::Drawing, bbox, Default::default(), paint, f)
    }
    /// Records the bookmarks and the fields of a line, and returns the index of the first of its
    /// fields in the paragraph and in the document.
    fn marks(
        &mut self,
        p: &Paragraph<'b>,
        line: &Line,
        kind: AtomKind,
        f: &mut Fuel,
    ) -> Result<(usize, usize)> {
        let page = self.page();
        if !matches!(kind, AtomKind::Header | AtomKind::Footer) {
            for (_, name) in &p.bookmarks[p.span(line, &p.bookmarks, |mark| mark.0)] {
                self.fields.bookmarks.push((name, page), f)?;
            }
        }
        let own = p.span(line, &p.fields, |field| field.at);
        let first = (own.start, self.fields.items.len());
        for field in &p.fields[own] {
            self.fields.add(field, page, self.section, f)?;
        }
        Ok(first)
    }
    fn source(object: &Object, (from, first): (usize, usize)) -> Option<Source> {
        Some(match object.live? {
            Live::Field(field) => Source::Field(first + field - from),
            Live::Note(note) => Source::Note(note),
        })
    }
    /// The paint of a token. Spaces at the end of a line can lose their underline.
    fn paint_of(&self, p: &Paragraph<'_>, line: &Line, token: usize) -> Digest32 {
        let own = &p.content.tokens[token];
        let plain = &p.content.plain_spaces;
        if own.c == ' '
            && let Ok(at) = plain.binary_search_by_key(&token, |space| space.0)
            && p.content.tokens[token..line.end]
                .iter()
                .all(|t| t.is_blank())
        {
            plain[at].1
        } else {
            own.paint
        }
    }
    /// Paints a line whose top is at `y`. `dx` moves it from the place in its slot.
    pub fn line(
        &mut self,
        p: &Paragraph<'b>,
        (line, slot): (&Line, Slot),
        (dx, y): (i64, i64),
        kind: AtomKind,
        f: &mut Fuel,
    ) -> Result<()> {
        let fields = self.marks(p, line, kind, f)?;
        let height = sp(line.height());
        let placed = self.rules.arrange(p, line, slot, f)?;
        for item in placed.iter() {
            f.step(1)?;
            let token = &p.content.tokens[item.token];
            let (mut own, mut source) = (AtomKind::Text, None);
            let text = match token.show {
                Show::Object(at) => {
                    let object = &p.content.objects[at];
                    own = object.kind;
                    source = Self::source(object, fields);
                    object.text.as_str()
                }
                _ => &p.content.text[token.start..token.end],
            };
            f.reserve(text.len())?;
            let own = match (kind, own) {
                (AtomKind::Text, _) | (_, AtomKind::Drawing) => own,
                _ => kind,
            };
            if let Some(source) = source {
                let patch = Patch {
                    atom: self.atoms.len(),
                    start: 0,
                    end: text.len(),
                    source,
                };
                self.patches.push(patch, f)?;
            }
            let bbox = rect(item.x + dx, y, item.width, height)?;
            let paint = self.paint_of(p, line, item.token);
            self.atom(own, bbox, (text.into(), token.start), paint, f)?;
        }
        Ok(())
    }
    fn cell_line(
        &mut self,
        cell: &mut CellText,
        p: &Paragraph<'b>,
        (line, slot): (&Line, Slot),
        y: i64,
        kind: AtomKind,
        f: &mut Fuel,
    ) -> Result<()> {
        let fields = self.marks(p, line, kind, f)?;
        for &(_, note) in p.notes_of(line) {
            self.notes.push(note, f)?;
        }
        for token in &p.content.tokens[line.start..line.end] {
            f.step(1)?;
            let text = match token.show {
                Show::Object(at) => {
                    let object = &p.content.objects[at];
                    if let Some(source) = Self::source(object, fields) {
                        let start = cell.text.len();
                        let patch = (start, start + object.text.len(), source);
                        cell.patches.push(patch, f)?;
                    }
                    object.text.as_str()
                }
                Show::Text | Show::Place(..) => &p.content.text[token.start..token.end],
                _ => continue,
            };
            reserve(f, text.len(), 2)?;
            cell.text.push_str(text);
        }
        cell.hash.update(&y.to_be_bytes());
        cell.hash.update(&sp(line.height()).to_be_bytes());
        for item in self.rules.arrange(p, line, slot, f)?.iter() {
            f.step(1)?;
            let paint = self.paint_of(p, line, item.token);
            cell.hash.update(paint.as_bytes());
            cell.hash.update(&item.x.to_be_bytes());
            cell.hash.update(&item.width.to_be_bytes());
        }
        Ok(())
    }
    /// Paints the piece of a flow between two cuts with its top at `y`. `page` is the page of a
    /// header or a footer, whose drawings can lie anywhere on the page.
    pub fn flow(
        &mut self,
        flow: &Flow<'_, 'b>,
        (from, to): (&Cut, &Cut),
        (dx, y): (i64, i64),
        (kind, page): (AtomKind, Option<(Area, i64)>),
        f: &mut Fuel,
    ) -> Result<()> {
        self.pieces(flow, (from, to), (dx, y), (kind, page), Pass::All, f)
    }
    fn pieces(
        &mut self,
        flow: &Flow<'_, 'b>,
        (from, to): (&Cut, &Cut),
        (dx, y): (i64, i64),
        (kind, page): (AtomKind, Option<(Area, i64)>),
        pass: Pass<'_>,
        f: &mut Fuel,
    ) -> Result<()> {
        let (mut cell, in_cell) = match pass {
            Pass::All => (None, false),
            Pass::Text(cell) => (Some(cell), true),
            Pass::Rest => (None, true),
        };
        if !to.moved_from(from) {
            return Ok(());
        }
        let mut top = y - flow.top(from);
        let end = to.leaf + usize::from(to.inner.is_some());
        let lines_only = cell.is_some();
        for at in from.leaf..end.max(from.leaf) {
            f.step(1)?;
            let leaf = &flow.leaves[at];
            if !lines_only {
                for item in leaf.drawings.iter() {
                    let drawing = &item.anchor.drawing;
                    let place = match page {
                        Some((area, number)) => {
                            drawing.place(self.rules.compat.mode, area, top + item.top, number)
                        }
                        None => anchors::moved(item.rect, dx, top),
                    };
                    let body = in_body(kind);
                    self.drawing(anchors::bbox(place)?, drawing.paint, body, f)?;
                }
            }
            match &leaf.item {
                Item::Line(p, shot) => {
                    let place = (&shot.line, shot.slot);
                    if let Some(cell) = cell.as_deref_mut() {
                        self.cell_line(cell, p, place, leaf.top, kind, f)?;
                    } else if !in_cell {
                        self.line(p, place, (dx, top + leaf.top), kind, f)?;
                    }
                }
                Item::Table(grid) => {
                    let split = to.inner.as_ref().filter(|_| at == to.leaf);
                    let ended = to.ended.as_ref().filter(|(leaf, _)| *leaf == at);
                    let shown = split
                        .map(|split| &split.0)
                        .or(ended.map(|(_, last)| &**last));
                    let rest = match &from.inner {
                        Some(start) if shown.is_none() && at == from.leaf => {
                            Some(grid.place(&start.1, crate::tables::Fit::unbounded(), f)?)
                        }
                        _ => None,
                    };
                    let piece = shown.or(rest.as_ref()).unwrap_or(&grid.whole);
                    let begin = if at == from.leaf && from.inner.is_some() {
                        y
                    } else {
                        top + leaf.top
                    };
                    if !lines_only {
                        self.table(grid, piece, (dx, begin), kind, f)?;
                    }
                    top = begin + piece.height - leaf.top - leaf.height;
                }
            }
        }
        Ok(())
    }
    /// Paints the rows of a table on this page with the top at `y`.
    pub fn table(
        &mut self,
        grid: &Grid<'_, 'b>,
        piece: &Piece,
        (dx, y): (i64, i64),
        kind: AtomKind,
        f: &mut Fuel,
    ) -> Result<()> {
        self.overflow(piece.clipped);
        nested(f, |f| {
            let mut cells = piece.cells.iter().peekable();
            for (index, row) in piece.rows.iter().enumerate() {
                f.step(1)?;
                if in_body(kind) {
                    let bbox = rect(grid.x + dx, y + row.y, grid.width, row.height)?;
                    self.atom(AtomKind::Table, bbox, Default::default(), grid.paint, f)?;
                }
                while let Some(part) = cells.next_if(|part| part.row == index) {
                    let own = &grid.cells[part.cell];
                    let mut hash = Sha256::new();
                    hash.update(own.paint.as_bytes());
                    let mut text = CellText {
                        text: String::new(),
                        hash,
                        patches: BoundedVec::new(),
                    };
                    let cuts = (&part.from, &part.to);
                    let place = (dx, y + part.content);
                    let story = (kind, None);
                    let noted = self.notes.len();
                    self.pieces(&own.flow, cuts, place, story, Pass::Text(&mut text), f)?;
                    if index < piece.repeated {
                        shorten(&mut self.notes, noted);
                    }
                    for &(start, end, source) in text.patches.iter() {
                        let atom = self.atoms.len();
                        self.patches.push(
                            Patch {
                                atom,
                                start,
                                end,
                                source,
                            },
                            f,
                        )?;
                    }
                    let bbox = rect(own.x + dx, y + part.y, own.width, part.height)?;
                    let kind = if in_body(kind) { AtomKind::Cell } else { kind };
                    self.atom(kind, bbox, (text.text, 0), text.hash.finalize(), f)?;
                    self.pieces(&own.flow, cuts, place, story, Pass::Rest, f)?;
                }
            }
            Ok(())
        })
    }
    /// Writes the results of the fields and the marks of the notes into the atoms.
    pub fn finish(&mut self, recompute: bool, f: &mut Fuel) -> Result<()> {
        self.fields.finish(recompute, f)?;
        for patch in self.patches.iter().rev() {
            f.step(1)?;
            let value = match patch.source {
                Source::Field(field) => &self.fields.items[field].value,
                Source::Note(note) => &self.labels[note],
            };
            let text = &mut self.atoms[patch.atom].text;
            reserve(f, text.len() + value.len(), 2)?;
            text.replace_range(patch.start..patch.end, value);
        }
        Ok(())
    }
}
