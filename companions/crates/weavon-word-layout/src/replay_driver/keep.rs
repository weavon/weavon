//! The lines that stay on a page by the keep rules of Word.
use super::*;
use crate::breaker::Line;

/// Whether a line shows nothing.
pub(super) fn blank(p: &Paragraph<'_>, line: &Line) -> bool {
    let mut tokens = p.content.tokens[line.start..line.end].iter();
    tokens.all(|token| token.is_blank())
}

/// The whole scaled point of a place, on the same dot as the place itself. A half dot rounds up,
/// so a place that rounds down to a scaled point can lose its dot.
fn on_dot(place: VerticalPosition, grid: LayoutGrid) -> i64 {
    let y = exact(place);
    y + i64::from(below(y).position(grid) < place.position(grid))
}

impl<'a, 'b> Engine<'a, 'b, '_> {
    /// The number of lines that stay in this column by the keep rules of Word.
    /// Heights of notes are whole scaled points, so a line has `ROUNDING` of room below the text
    /// area.
    pub(super) fn approve(
        &mut self,
        blocks: &'b [Block<'a>],
        at: usize,
        (p, start): (&Paragraph<'a>, usize),
        gap: f64,
        shots: &[Shot],
        f: &mut Fuel,
    ) -> Result<usize> {
        let grid = self.config.grid();
        let low = self.bottom() + pts(ROUNDING);
        let bottom = from_points(low).position(grid).0;
        let fits = |shot: &Shot| shot.top.advanced(shot.line.text).position(grid).0 <= bottom;
        f.step(shots.len())?;
        if start == 0
            && let Some(&count) = self.approved.get(&at)
        {
            return Ok(shots
                .iter()
                .take(count)
                .take_while(|shot| fits(shot))
                .count());
        }
        let Some(last) = shots.last().map(|shot| shot.line) else {
            return Ok(0);
        };
        let ends = last.end >= p.content.tokens.len();
        let next = p.para.keep.next && ends && !last.ends_page();
        let whole = (ends || last.ends_page()) && shots.iter().all(fits);
        if whole && !next && p.notes.is_empty() {
            return Ok(shots.len());
        }
        if self.section_mark(blocks, at, p).is_some() {
            return Ok(shots.len());
        }
        let breaks = |line: &Line| line.ends_page() && blank(p, line);
        if !shots.first().is_some_and(|s| fits(s) || breaks(&s.line)) {
            return Ok(0);
        }
        let y = on_dot(self.pen.cursor, grid);
        let top = on_dot(self.pen.cursor.advanced(gap), grid);
        let mut window = Vec::new();
        if !self.pen.fresh {
            window.push(pg::Block::Paragraph(pg::Paragraph {
                lines: alloc::vec![pg::Line::new(pts(y) - self.pen.region)],
                ..Default::default()
            }));
        }
        let first = window.len();
        let spacing = pg::ParagraphSpacing {
            before: pg::Space::Points(pts(top - y)),
            contextual: false,
            ..p.para.spacing
        };
        let keep = pg::KeepRules {
            break_before: false,
            ..p.para.keep
        };
        let lines = self.page_lines(p, top, shots, grid, f)?;
        let mut count = lines.len() + p.notes.len();
        window.push(pg::Block::Paragraph(pg::Paragraph {
            spacing,
            keep,
            lines,
        }));
        if next {
            count += self.chain(blocks, at + 1, &mut window, f)?;
        }
        let separator = if self.foot.placed.is_empty() {
            self.separator_height(f)?
        } else {
            0
        };
        f.step(count.saturating_mul(16))?;
        reserve(f, count + 4, 512)?;
        let document = pg::Document {
            compat: self.rules.compat.pages,
            section: pg::Section {
                page: pg::PageSetup {
                    top: self.pen.region,
                    height: low,
                    ..Default::default()
                },
                ..Default::default()
            },
            note_separator: pts(separator),
            blocks: window,
            max_pages: count.saturating_mul(4) + 8,
        };
        let pages = pg::paginate_on_grid(&document, grid)
            .map_err(|_| WordLayoutError::Invalid("keep rules"))?;
        let here = |block: usize| {
            let fragments = pages.first().map_or(&[][..], |page| &page.fragments);
            let own = fragments.iter().filter(|part| part.block == block);
            own.map(|part| part.lines.len()).sum::<usize>()
        };
        let own = here(first);
        for (index, block) in document.blocks.iter().enumerate().skip(first + 1) {
            if let pg::Block::Paragraph(kept) = block
                && kept.keep.next
            {
                f.reserve(64)?;
                self.approved.insert(at + index - first, here(index));
            }
        }
        Ok(own)
    }

    /// The lines of a paragraph for the page rules. `top` is the end of the text above them.
    fn page_lines(
        &mut self,
        p: &Paragraph<'a>,
        mut top: i64,
        shots: &[Shot],
        grid: LayoutGrid,
        f: &mut Fuel,
    ) -> Result<Vec<pg::Line>> {
        reserve(f, shots.len(), core::mem::size_of::<pg::Line>())?;
        let mut out = Vec::with_capacity(shots.len());
        for shot in shots {
            f.step(1)?;
            let line = &shot.line;
            let end = on_dot(shot.end(), grid);
            let text = on_dot(shot.top.advanced(line.text), grid);
            let kind = match (line.ends_page(), blank(p, line)) {
                (true, true) => pg::LineKind::Break,
                (true, false) => pg::LineKind::TextThenBreak,
                (false, _) if p.content.tokens.is_empty() => pg::LineKind::Mark,
                (false, _) => pg::LineKind::Text,
            };
            out.push(pg::Line {
                height: pts(end - top),
                text: pts(text - top),
                notes: self.line_notes(p.notes_of(line), f)?,
                kind,
            });
            top = end;
        }
        Ok(out)
    }

    /// Adds the blocks that a kept paragraph needs below it, and returns their number of lines.
    fn chain(
        &mut self,
        blocks: &'b [Block<'a>],
        from: usize,
        window: &mut Vec<pg::Block>,
        f: &mut Fuel,
    ) -> Result<usize> {
        let room = sp(self.bottom() - self.pen.region);
        let column = (self.pen.area.left, self.pen.area.width());
        let (mut height, mut count) = (0, 0);
        for (index, block) in blocks.iter().enumerate().skip(from) {
            f.step(1)?;
            f.reserve(core::mem::size_of::<pg::Block>())?;
            match block {
                Block::Paragraph(p) => {
                    let free = Obstacles::default();
                    let place = (&free, Some(room));
                    let shots = self.rules.lines(p, 0, column, below(0), place, f)?;
                    let lines = self.page_lines(p, 0, &shots, LayoutGrid::Unquantized, f)?;
                    count += lines.len() + p.notes.len();
                    height += shots.last().map_or(0, |shot| exact(shot.end()));
                    window.push(pg::Block::Paragraph(pg::Paragraph {
                        spacing: p.para.spacing,
                        keep: p.para.keep,
                        lines,
                    }));
                    if !p.para.keep.next || height > room {
                        return Ok(count);
                    }
                }
                Block::Table(table) if table.float().is_some() => {
                    window.push(pg::Block::Paragraph(pg::Paragraph::default()));
                }
                Block::Table(table) => {
                    let grid = self.table_grid(index, table, f)?;
                    let mut own = pg::Table::default();
                    for (height, keep_next) in grid.first_rows() {
                        f.step(1)?;
                        f.reserve(core::mem::size_of::<pg::Row>())?;
                        own.rows.push(pg::Row {
                            height: pts(height),
                            keep_next,
                            ..Default::default()
                        });
                        count += 1;
                        if !keep_next {
                            break;
                        }
                    }
                    window.push(pg::Block::Table(own));
                    return Ok(count);
                }
                Block::Section => return Ok(count),
            }
        }
        Ok(count)
    }
}
