//! The notes at the foot of the columns and at the end of the document.
use super::*;
use crate::tables::NoteCosts;

/// A part of a note in a column.
#[derive(Clone)]
pub(super) struct NotePiece<'b, 'a> {
    flow: Rc<Flow<'b, 'a>>,
    from: Cut,
    to: Cut,
    x: i64,
    height: i64,
}
/// A part of a note that has its place at the foot of the page.
#[derive(Clone)]
pub(super) struct Waiting<'b, 'a> {
    piece: NotePiece<'b, 'a>,
    /// The number of sections that ended on the page before it.
    band: usize,
    /// Its top when no other section has notes below it.
    top: i64,
    block: usize,
}
/// The notes at the foot of the present column.
#[derive(Clone, Default)]
pub(super) struct Foot<'b, 'a> {
    pub(super) placed: Vec<NotePiece<'b, 'a>>,
    /// The height of the notes with the line above them.
    pub(super) height: i64,
    /// The notes of the columns that are full. The page paints them at its end.
    pub(super) waiting: Vec<Waiting<'b, 'a>>,
    /// The heights of the notes of the sections that ended on the page.
    pub(super) held: Vec<i64>,
    /// The notes that go on in the next column.
    pub(super) carried: Vec<(Rc<Flow<'b, 'a>>, Cut)>,
    /// The number of notes that start on the page.
    pub(super) count: i64,
    /// The column starts with notes from the column before. Word splits no note in it.
    pub(super) continued: bool,
}

impl<'a, 'b> Engine<'a, 'b, '_> {
    /// Lays out the endnotes of a section, or all of them at the end of the document.
    pub(super) fn endnotes(&mut self, section: usize, f: &mut Fuel) -> Result<()> {
        let book = self.book;
        let own = book.notes.ends_section();
        let mut first = true;
        self.kind = AtomKind::Endnote;
        for note in book.notes.items.iter() {
            f.step(1)?;
            if !note.end || own && note.section != section {
                continue;
            }
            if core::mem::take(&mut first) {
                let height = self.separator_height(f)?;
                let gap = self.pen.above.gap_to_table(self.rules.compat.pages);
                let width = self.pen.area.width();
                let least = Flow::new(self.rules, &note.blocks, (0, width), None, f)?.least;
                let end = self.y() + sp(gap) + height + least;
                if end > sp(self.bottom()) + ROUNDING && !self.pen.fresh {
                    self.advance(false, f)?;
                } else {
                    self.pen.cursor = self.pen.cursor.advanced(gap);
                }
                self.pen.cursor = self.pen.cursor.advanced(pts(height));
                self.pen.above = pg::Above::Table;
            }
            let start = self.out.block;
            self.blocks(&note.blocks, 0, false, f)?;
            self.out.block = start + note.blocks.len();
        }
        self.kind = AtomKind::Text;
        Ok(())
    }

    /// Places the notes that go on from the column before. Notes that fill a column leave no
    /// room for text in it.
    pub(super) fn finish_carried(&mut self, f: &mut Fuel) -> Result<()> {
        while !self.foot.carried.is_empty() {
            self.foot.continued = true;
            self.pen.fresh = false;
            let width = self.pen.area.width();
            let carried = core::mem::take(&mut self.foot.carried);
            for (at, (flow, from)) in carried.into_iter().enumerate() {
                match flow.after(&from, self.rules, width, f)? {
                    Some(flow) => self.put_note(Rc::new(flow), Cut::default(), at == 0, f)?,
                    None => self.put_note(flow, from, at == 0, f)?,
                }
            }
            if self.foot.carried.is_empty() {
                break;
            }
            self.close_column(f)?;
            self.next_column(false, f)?;
        }
        Ok(())
    }

    pub(super) fn separator_height(&mut self, f: &mut Fuel) -> Result<i64> {
        let width = self.pen.area.width();
        if self.separator.0 != width {
            let blocks = &self.book.separator;
            let flow = Flow::new(self.rules, blocks, (0, width), None, f)?;
            self.separator = (width, flow.height);
        }
        Ok(self.separator.1)
    }

    fn note(&mut self, note: usize, f: &mut Fuel) -> Result<Rc<Flow<'b, 'a>>> {
        let width = self.pen.area.width();
        if let Some((own, flow)) = self.notes.get(&note)
            && *own == width
        {
            return Ok(flow.clone());
        }
        let blocks = &self.book.notes.items[note].blocks;
        let flow = Rc::new(Flow::new(self.rules, blocks, (0, width), None, f)?);
        f.reserve(256)?;
        self.notes.insert(note, (width, flow.clone()));
        Ok(flow)
    }

    /// Starts a note at the foot of the column.
    pub(super) fn add_note(&mut self, note: usize, f: &mut Fuel) -> Result<()> {
        if let Some((format, first)) = self.book.notes.items[note].by_page {
            self.out.labels[note] = format.format(first.saturating_add(self.foot.count));
            self.foot.count += 1;
        }
        let flow = self.note(note, f)?;
        self.put_note(flow, Cut::default(), false, f)
    }

    /// Puts the rest of a note at the foot of the column. What does not fit goes on in the next
    /// column.
    fn put_note(
        &mut self,
        flow: Rc<Flow<'b, 'a>>,
        from: Cut,
        forced: bool,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(1)?;
        f.reserve(core::mem::size_of::<NotePiece<'_, '_>>())?;
        if !self.foot.carried.is_empty() {
            self.foot.carried.push((flow, from));
            return Ok(());
        }
        let start = if self.foot.placed.is_empty() {
            self.separator_height(f)?
        } else {
            0
        };
        let room = sp(self.floor()) - self.y() - start;
        let rest = flow.rest(&from, f)?;
        let (to, height) = if rest <= room + ROUNDING {
            (flow.end(), rest)
        } else {
            flow.part(&from, room, forced, f)?
        };
        if !flow.is_end(&to) {
            self.foot.carried.push((flow.clone(), to.clone()));
        }
        if height > 0 {
            self.out.overflow(u64::from(height > room + ROUNDING));
            self.foot.height += start + height;
            self.foot.placed.push(NotePiece {
                flow,
                from,
                to,
                x: self.pen.area.left,
                height,
            });
        }
        Ok(())
    }

    /// Gives the notes at the foot of the column their places. Notes below the text are part of
    /// the column, and the other ones wait for the end of the page.
    pub(super) fn close_column(&mut self, f: &mut Fuel) -> Result<()> {
        let placed = core::mem::take(&mut self.foot.placed);
        let height = core::mem::take(&mut self.foot.height);
        self.foot.continued = false;
        if placed.is_empty() {
            return Ok(());
        }
        let notes: i64 = placed.iter().map(|piece| piece.height).sum();
        let below_text = self.book.notes.below_text(self.out.section);
        let bottom = sp(self.pen.area.bottom);
        let mut y = if below_text {
            let end = (self.y() + height).min(bottom - self.pen.held);
            self.pen.cursor = below(end);
            end - notes
        } else {
            self.pen.band = self.pen.band.max(height);
            bottom - notes
        };
        for piece in placed {
            f.step(1)?;
            let height = piece.height;
            if below_text {
                self.paint_note(&piece, y, f)?;
            } else {
                f.reserve(core::mem::size_of::<Waiting<'_, '_>>())?;
                self.foot.waiting.push(Waiting {
                    piece,
                    band: self.foot.held.len(),
                    top: y,
                    block: self.out.block,
                });
            }
            y += height;
        }
        Ok(())
    }

    fn paint_note(&mut self, piece: &NotePiece<'b, 'a>, y: i64, f: &mut Fuel) -> Result<()> {
        let cuts = (&piece.from, &piece.to);
        let kind = (AtomKind::Footnote, None);
        self.out.flow(&piece.flow, cuts, (piece.x, y), kind, f)
    }

    /// Paints the notes at the foot of the page. The notes of a section are above the notes of
    /// the sections after it.
    pub(super) fn paint_notes(&mut self, f: &mut Fuel) -> Result<()> {
        let block = self.out.block;
        self.foot.held.push(self.pen.band);
        for item in core::mem::take(&mut self.foot.waiting) {
            f.step(1 + self.foot.held.len())?;
            let later: i64 = self.foot.held[item.band + 1..].iter().sum();
            self.out.block = item.block;
            self.paint_note(&item.piece, item.top - later, f)?;
        }
        self.out.block = block;
        Ok(())
    }

    /// The heights of the notes of a table in this column.
    pub(super) fn note_costs(&mut self, grid: &Grid<'b, 'a>, f: &mut Fuel) -> Result<NoteCosts> {
        let mut notes = BoundedVec::new();
        grid.notes(&grid.whole, &mut notes, f)?;
        let mut costs = NoteCosts::default();
        for &note in notes.iter() {
            f.reserve(128)?;
            let flow = self.note(note, f)?;
            costs.heights.insert(note, (flow.height, flow.least));
        }
        if !notes.is_empty() && self.foot.placed.is_empty() {
            costs.separator = self.separator_height(f)?;
        }
        Ok(costs)
    }

    pub(super) fn table_notes(&mut self, f: &mut Fuel) -> Result<()> {
        for note in core::mem::take(&mut self.out.notes).into_vec() {
            self.add_note(note, f)?;
        }
        Ok(())
    }

    /// The heights of notes. Only the last one can split. A note counts with the height of two
    /// columns at most, because only the lines of the first page matter.
    pub(super) fn line_notes(
        &mut self,
        notes: &[(usize, usize)],
        f: &mut Fuel,
    ) -> Result<pg::Notes> {
        let most = sp(self.bottom() - self.pen.region).max(PT) * 2;
        let mut height = 0;
        let mut split = None;
        for &(_, note) in notes {
            let flow = self.note(note, f)?;
            let last = flow.leaves.last().map_or(0, |leaf| leaf.top);
            let own = flow.height.min(most);
            let least = flow.least.min(own);
            let goes = (flow.height - last).min(own - least);
            split = (flow.least <= last && !self.foot.continued).then(|| pg::NoteSplit {
                stays: pts(height + least),
                goes: pts(goes),
                line: 0.,
            });
            height += own;
        }
        Ok(pg::Notes {
            height: pts(height),
            split,
        })
    }
}
