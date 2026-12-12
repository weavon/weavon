//! Page footnotes: note bodies at the bottom of the page of their marker.
//!
//! A note marker is laid out inline as before. When the line that holds the
//! marker is drawn, the note is anchored on that page and the page reserves
//! its measured height at the bottom, so later body text breaks above the
//! footnote area. When the page ends, its notes are drawn from the top of
//! the reserved area down; a note that does not fit goes to the next page.
//!
//! `-V notes=endnotes` (or `-V endnotes`) keeps the old Notes section at the
//! end of the document instead.

use super::*;

/// The horizontal space between a footnote number and its body text.
const NOTE_GUTTER: f64 = 22.0;

impl<'d> Layout<'d, '_> {
    /// Registers a note body and returns its 0-based index. In footnote mode
    /// the body is measured so its page can reserve room for it.
    pub(super) fn register_note(&mut self, blocks: &'d [Block]) -> Result<usize> {
        self.notes.push(blocks);
        let index = self.notes.len() - 1;
        let height = if self.s.endnotes {
            0.0
        } else {
            let (_, w) = self.note_box(self.page);
            let nw = (w - NOTE_GUTTER).max(MIN_LIST_BODY_WIDTH.min(w));
            self.measure_blocks_height(blocks, nw, 1)?
                + self.s.font_size * 0.3
                + self.body_lh() * 0.5
        };
        // A note taller than any footnote area is never anchored, so it goes
        // straight to the Notes section instead of squeezing every page.
        let deferred = !self.s.endnotes && height + self.separator_height() > self.note_capacity();
        self.note_heights.push(height);
        self.note_page.push(None);
        self.note_rendered.push(false);
        self.note_deferred.push(deferred);
        if self.footnote_depth > 0 && !self.s.endnotes && !deferred {
            // A note inside a footnote body goes to the next page's area.
            self.note_carry.push(index);
        }
        Ok(index)
    }

    /// The full-width content box of `page`, ignoring newspaper columns.
    pub(super) fn note_box(&self, page: usize) -> (f64, f64) {
        let g = self.page_geom(page);
        (g.left, (g.width - g.left - g.right).max(1.0))
    }

    /// The points reserved for footnotes at the bottom of the current page,
    /// capped so body text keeps at least three lines.
    pub(super) fn footnote_reserve(&self) -> f64 {
        if self.footnote_depth > 0 {
            // Inside the footnote area the flow may use it all.
            return 0.0;
        }
        let reserved = self.note_reserved.get(self.page).copied().unwrap_or(0.0);
        reserved.min(self.note_capacity())
    }

    /// The tallest footnote area that leaves three body lines on the page.
    fn note_capacity(&self) -> f64 {
        (self.top() - self.bottom() - self.reserved_bottom_pad() - 3.0 * self.body_lh()).max(0.0)
    }

    fn reserve_note_space(&mut self, page: usize, height: f64) {
        if self.note_reserved.len() <= page {
            self.note_reserved.resize(page + 1, 0.0);
        }
        // Never reserve past the line that just anchored the note; a note
        // that does not fit is carried to the next page when the page ends.
        let room = if page == self.page {
            (self.y - self.body_lh() - self.bottom() - self.reserved_bottom_pad()).max(0.0)
        } else {
            height
        };
        self.note_reserved[page] += height.min(room);
    }

    fn separator_height(&self) -> f64 {
        self.s.font_size * 0.9
    }

    /// The note indices of the markers that the segments of `line` hold.
    fn line_notes(&self, line: &Line) -> Vec<usize> {
        let mut out = Vec::new();
        if self.notes.is_empty() {
            return out;
        }
        for seg in &line.segs {
            let Some(link) = self.ts.style(seg.style).link else {
                continue;
            };
            let Some(LinkTarget::Note(note)) = self.links.get(link).map(|l| &l.target) else {
                continue;
            };
            if !out.contains(note) {
                out.push(*note);
            }
        }
        out
    }

    /// The height that the not yet anchored notes of `line` need at the
    /// bottom of the page, for the page-break check before drawing it.
    pub(super) fn line_notes_height(&self, line: &Line) -> f64 {
        if self.s.endnotes {
            return 0.0;
        }
        let mut total = 0.0;
        for note in self.line_notes(line) {
            if self.note_page.get(note).copied().flatten().is_some()
                || self.note_deferred.get(note).copied().unwrap_or(false)
            {
                continue;
            }
            total += self.note_heights.get(note).copied().unwrap_or(0.0);
        }
        if total > 0.0 && self.note_pages.get(self.page).is_none_or(Vec::is_empty) {
            total += self.separator_height();
        }
        total
    }

    /// Anchors the notes of `line` on the current page and reserves their
    /// room at the bottom of it.
    pub(super) fn anchor_line_notes(&mut self, line: &Line) {
        if self.s.endnotes || self.footnote_depth > 0 {
            return;
        }
        for note in self.line_notes(line) {
            if self.note_page.get(note).copied().flatten().is_some()
                || self.note_deferred.get(note).copied().unwrap_or(false)
            {
                continue;
            }
            let page = self.page;
            if self.note_page.len() <= note {
                self.note_page.resize(note + 1, None);
            }
            self.note_page[note] = Some(page);
            if self.note_pages.len() <= page {
                self.note_pages.resize(page + 1, Vec::new());
            }
            let first = self.note_pages[page].is_empty();
            self.note_pages[page].push(note);
            let mut h = self.note_heights.get(note).copied().unwrap_or(0.0);
            if first {
                h += self.separator_height();
            }
            self.reserve_note_space(page, h);
        }
    }

    /// Ensures the next line, plus the footnotes that it needs, fits.
    pub(super) fn ensure_line(&mut self, line: &Line, height: f64) -> Result<()> {
        if self.footnote_depth > 0 {
            return Ok(());
        }
        let extra = self.line_notes_height(line);
        if self.y - height - extra < self.content_bottom() - 0.01 && !self.at_top() {
            self.new_page()?;
        }
        Ok(())
    }

    /// The measured height of note `index` at body width `w`.
    fn note_body_height(&mut self, index: usize, w: f64) -> Result<f64> {
        let Some(blocks) = self.notes.get(index).copied() else {
            return Ok(0.0);
        };
        let nw = (w - NOTE_GUTTER).max(MIN_LIST_BODY_WIDTH.min(w));
        Ok(self.measure_blocks_height(blocks, nw, 1)?
            + self.s.font_size * 0.3
            + self.body_lh() * 0.5)
    }

    /// Draws one note body with its number label from the current `y`.
    pub(super) fn draw_note_body(
        &mut self,
        index: usize,
        x: f64,
        w: f64,
        size: f64,
        lh: f64,
    ) -> Result<()> {
        let Some(blocks) = self.notes.get(index).copied() else {
            return Ok(());
        };
        let stacked_marker = w - NOTE_GUTTER < MIN_LIST_BODY_WIDTH;
        let (cx, cw) = if stacked_marker {
            (x, w)
        } else {
            (x + NOTE_GUTTER, w - NOTE_GUTTER)
        };
        if self.note_anchors.len() <= index {
            self.note_anchors.resize(index + 1, None);
        }
        let pos = (self.page_index(), x + self.col_dx, self.y);
        if let Some(slot) = self.note_anchors.get_mut(index) {
            *slot = Some(pos);
        }
        if self.note_rendered.len() <= index {
            self.note_rendered.resize(index + 1, false);
        }
        self.note_rendered[index] = true;
        let note = self.tags.begin("Note");
        let style = self.style(size);
        let lbl_elem = self.tags.create("Lbl", note);
        let note_dir = self.effective_dir().unwrap_or(Direction::Ltr);
        if stacked_marker {
            self.marker = Some(Marker {
                kind: MarkerKind::Text(cat_u("", (index + 1) as u64, ".")),
                style: self.ts.intern(&style)?,
                pos: MarkerPos::LeftAligned { x, max_w: w },
                elem: lbl_elem,
                dir: note_dir,
            });
            self.place_marker()?;
            self.y -= lh;
        } else {
            self.marker = Some(Marker {
                kind: MarkerKind::Text(cat_u("", (index + 1) as u64, ".")),
                style: self.ts.intern(&style)?,
                pos: MarkerPos::RightAligned {
                    right: cx - 6.0,
                    min_x: x,
                },
                elem: lbl_elem,
                dir: note_dir,
            });
        }
        self.blocks(blocks, cx, cw, 1)?;
        if self.marker.is_some() {
            self.place_marker()?;
            self.y -= lh;
        }
        self.tags.end();
        Ok(())
    }

    /// Draws the footnote area of the page that is ending, and carries the
    /// notes that do not fit to the next page.
    pub(super) fn finish_page_footnotes(&mut self) -> Result<()> {
        if self.s.endnotes {
            return Ok(());
        }
        let page = self.page;
        if self.note_pages.get(page).is_none_or(Vec::is_empty) {
            return Ok(());
        }
        let notes = std::mem::take(&mut self.note_pages[page]);
        if let Some(p) = self.pages.get_mut(page) {
            self.tags.set_offset(&mut p.fg, 0.0);
        }
        let saved_y = self.y;
        let saved_top = self.page_top;
        let saved_col = self.col;
        let saved_dx = self.col_dx;
        let saved_gap = self.pending_gap;
        let saved_x_ref = self.x_ref_left;
        let saved_w_ref = self.w_ref;
        let saved_marker = self.marker.take();
        let saved_columns = self.columns_on;
        let (x, w) = self.note_box(page);
        let bottom = self.page_geom(page).bottom;
        // The reserve cap uses the frame padding of the page, so read it
        // before the frames are detached.
        let area_top = bottom + self.footnote_reserve();
        let saved_frames = std::mem::take(&mut self.frames);
        let size = self.s.font_size;
        let lh = self.body_lh();
        self.y = area_top;
        self.page_top = area_top;
        self.col = 0;
        self.col_dx = 0.0;
        self.columns_on = false;
        self.footnote_depth += 1;
        let result = (|| -> Result<()> {
            let mut cursor = area_top;
            let mut drew = false;
            for index in notes {
                let h = self.note_body_height(index, w)?;
                let sep = if drew { 0.0 } else { self.separator_height() };
                if cursor - sep - h < bottom - 0.01 {
                    self.note_carry.push(index);
                    continue;
                }
                if !drew {
                    line_to(
                        self.fg(Mark::Artifact),
                        RULE,
                        0.6,
                        x,
                        cursor - size * 0.5,
                        x + w * 0.3,
                    );
                    cursor -= sep;
                    drew = true;
                }
                self.y = cursor;
                self.x_ref_left = x;
                self.w_ref = w;
                self.draw_note_body(index, x, w, size, lh)?;
                cursor = self.y - size * 0.3;
            }
            Ok(())
        })();
        self.footnote_depth -= 1;
        self.columns_on = saved_columns;
        self.frames = saved_frames;
        self.marker = saved_marker;
        self.col = saved_col;
        self.col_dx = saved_dx;
        self.pending_gap = saved_gap;
        self.x_ref_left = saved_x_ref;
        self.w_ref = saved_w_ref;
        self.page_top = saved_top;
        self.y = saved_y;
        result
    }

    /// Reserves room on the new page for notes carried from the page before.
    pub(super) fn start_page_footnotes(&mut self) {
        if self.s.endnotes || self.note_carry.is_empty() {
            return;
        }
        let page = self.page;
        let carried = std::mem::take(&mut self.note_carry);
        for index in carried {
            if self.note_pages.len() <= page {
                self.note_pages.resize(page + 1, Vec::new());
            }
            let first = self.note_pages[page].is_empty();
            self.note_pages[page].push(index);
            if self.note_page.len() <= index {
                self.note_page.resize(index + 1, None);
            }
            self.note_page[index] = Some(page);
            let mut h = self.note_heights.get(index).copied().unwrap_or(0.0);
            if first {
                h += self.separator_height();
            }
            self.reserve_note_space(page, h);
        }
    }
}
