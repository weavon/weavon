use super::*;
use crate::source::PagePlace;
use weavon_ast::slicing::SliceExt as _;

/// The name of the running string with the [`PagePlace`] of the pages where a
/// section of the source starts.
const SECTIONS: &str = "-weavon-sections";

impl<'d> Layout<'d, '_> {
    // Geometry.

    pub(super) fn page_geom(&self, page_index: usize) -> PageGeom {
        self.page_geom_with_blank(page_index, false)
    }

    pub(super) fn page_geom_with_blank(&self, page_index: usize, blank: bool) -> PageGeom {
        let geom = if page_index <= self.page {
            self.s
                .page_geom_with_blank(page_index, &self.page_names, blank)
        } else {
            // Pages ahead of this pass use the names of the previous pass.
            self.s
                .page_geom_with_blank(page_index, &self.known_page_names, blank)
        };
        let source = &self.s.source;
        let Some(first) = source.page.filter(|_| source.has_section_pages) else {
            return geom;
        };
        let Some(own) = source.stories.page(self.page_place(page_index)) else {
            return geom;
        };
        let mut page = geom;
        if (geom.width, geom.height) == (first.width, first.height)
            && (geom.left, geom.right) == (first.left, first.right)
        {
            (page.width, page.height) = (own.width, own.height);
            (page.left, page.right) = (own.left, own.right);
        }
        if (geom.top, geom.bottom) == (first.top, first.bottom) {
            (page.top, page.bottom) = (own.top, own.bottom);
            (page.margin_top, page.margin_bottom) = (own.margin_top, own.margin_bottom);
        }
        let has_body = page.width - page.left - page.right >= 72.0
            && page.height - page.top - page.bottom >= 72.0;
        if has_body { page } else { geom }
    }

    pub(super) fn page_place(&self, page_index: usize) -> PagePlace {
        let strings = self.page_strings.iter().find(|(name, _)| name == SECTIONS);
        let starts = strings.map_or(&[][..], |(_, starts)| starts);
        let after = starts.partition_point(|entry| entry.page <= page_index);
        starts
            .get(..after)
            .and_then(<[_]>::last)
            .and_then(|entry| {
                Some(PagePlace::from_text(&entry.text)?.after(page_index - entry.page))
            })
            .unwrap_or_else(|| self.s.source.stories.first_page().after(page_index))
    }

    /// Starts a section of the source at the current position. A section that
    /// starts in a page takes effect on the next page.
    pub(super) fn start_section(&mut self, section: usize) {
        let at_top = self.at_physical_page_top();
        let old_top = self.top();
        let page = self.page + usize::from(!at_top);
        let number = self.page_place(page).number;
        let place = self.s.source.stories.start(section, number, at_top);
        self.record_string_set(SECTIONS, page, &place.to_text(), true);
        if at_top {
            let dy = self.top() - old_top;
            self.y += dy;
            self.col_top += dy;
            self.page_top += dy;
        }
    }

    pub(super) fn shift_x(&self, x: f64) -> f64 {
        x + (self.page_geom(self.page).left - self.x_ref_left)
    }

    /// Computes the effective available width for a box originally sized to `w`
    /// at nominal `x`, adapting cleanly when a page break changes page width or
    /// horizontal margins (`@page :first` / `:left` / `:right`).
    pub(super) fn effective_width(&self, x: f64, w: f64) -> f64 {
        let (cur_x, cur_w) = self.content_box();
        let dw = cur_w - self.w_ref;
        if dw.abs() < 0.01 {
            return w;
        }
        let sx = self.shift_x(x);
        let max_avail = (cur_x + cur_w - sx).max(1.0);
        if self.frame_z == 0 {
            (w + dw).clamp(1.0, max_avail)
        } else {
            w.min(max_avail).max(1.0)
        }
    }

    pub(super) fn content_box_for(&self, page_index: usize) -> (f64, f64) {
        let g = self.page_geom(page_index);
        (g.left, self.column_geometry(g).1)
    }

    pub(super) fn top(&self) -> f64 {
        let g = self.page_geom(self.page);
        g.height - g.top
    }

    /// Returns the lowest position of the body: the bottom margin and the
    /// note area of the page. A note keeps the bottom margin.
    pub(super) fn bottom(&self) -> f64 {
        let margin = self.page_geom(self.page).bottom;
        if self.foot.in_note() {
            margin
        } else {
            margin + self.foot.reserved(self.page)
        }
    }

    pub(super) fn bottom_of(&self, page: usize) -> f64 {
        self.page_geom(page).bottom + self.foot.reserved(page)
    }

    pub(super) fn content_box(&self) -> (f64, f64) {
        self.content_box_for(self.page)
    }

    pub(super) fn body_lh(&self) -> f64 {
        self.s.font_size * self.s.line_height
    }

    pub(super) fn para_gap(&self) -> f64 {
        self.s.font_size * 0.6
    }

    pub(super) fn page_index(&self) -> usize {
        self.page
    }

    #[inline(never)]
    pub(super) fn page_mut(&mut self, index: usize) -> &mut PageBuf {
        self.pages.at_mut(index)
    }

    pub(super) fn page(&mut self) -> &mut PageBuf {
        let index = self.page;
        self.page_mut(index)
    }

    /// Returns the foreground of the current page, with the marked-content
    /// sequence of `mark` open.
    #[inline(never)]
    pub(super) fn fg(&mut self, mark: Mark) -> &mut DisplayList {
        let index = self.page;
        let page = self.pages.at_mut(index);
        self.tags.mark(&mut page.fg, index, mark);
        &mut page.fg
    }

    /// Opens a structure element, runs `body` and closes the element.
    pub(super) fn tagged(
        &mut self,
        tag: &'static str,
        body: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.tags.begin(tag);
        let result = body(self);
        self.tags.end();
        result
    }

    pub(super) fn at_top(&self) -> bool {
        self.y >= self.page_top - 0.01
    }

    pub(super) fn at_physical_page_top(&self) -> bool {
        self.col == 0 && self.at_top()
    }

    #[inline(never)]
    pub(super) fn bg(&mut self, z: usize) -> &mut DisplayList {
        let dx = self.col_dx;
        let layer = DisplayList::new(self.canvas);
        let page = self.page();
        if let Some((_, _, ops)) = page.bg.last() {
            page.bg_done += ops.byte_len();
        }
        page.bg.push((z, dx, layer));
        let last = page.bg.len() - 1;
        &mut page.bg[last].2
    }

    pub(super) fn effective_dir(&self) -> Option<Direction> {
        self.dir_stack.last().copied()
    }

    // Vertical flow.

    pub(super) fn flow_pos(&self) -> FlowPos {
        FlowPos {
            page: self.page,
            col: self.col,
            col_dx: self.col_dx,
            col_top: self.col_top,
            page_top: self.page_top,
            y: self.y,
            column: self.columns.as_ref().map(|flow| flow.state),
        }
    }

    pub(super) fn switch_page(&mut self, target: usize) {
        let old = self.page;
        if old != target {
            let old_len = if let Some(p) = self.pages.get_mut(old) {
                self.tags.close(&mut p.fg);
                p.byte_len()
            } else {
                0
            };
            let target_len = self.pages.get(target).map_or(0, PageBuf::byte_len);
            self.content_bytes = self
                .content_bytes
                .saturating_add(old_len)
                .saturating_sub(target_len);
            self.page = target;
        }
    }

    pub(super) fn switch_pos(&mut self, pos: FlowPos) {
        let old = self.page;
        self.leave_position(old);
        if let Some(p) = self.pages.get_mut(old) {
            self.tags.set_offset(&mut p.fg, pos.col_dx);
        }
        self.switch_page(pos.page);
        self.col = pos.col;
        self.col_dx = pos.col_dx;
        self.col_top = pos.col_top;
        self.page_top = pos.page_top;
        self.y = pos.y;
        if let (Some(flow), Some(state)) = (&mut self.columns, pos.column) {
            flow.state = state;
        }
        self.pending_gap = 0.0;
    }

    pub(super) fn total_frame_pad(&self) -> f64 {
        self.outer_frame_pad
            + self
                .frames
                .iter()
                .map(|frame| frame.kind.pad_bottom())
                .sum::<f64>()
    }

    pub(super) fn max_frame_pad(&self) -> f64 {
        ((self.top() - self.bottom() - self.body_lh()).max(0.0)) * 0.5
    }

    pub(super) fn reserved_bottom_pad(&self) -> f64 {
        self.total_frame_pad().min(self.max_frame_pad())
    }

    pub(super) fn page_content_bottom(&self) -> f64 {
        self.bottom() + self.reserved_bottom_pad()
    }

    pub(super) fn content_bottom(&self) -> f64 {
        self.column_floor(self.bottom()) + self.reserved_bottom_pad()
    }

    pub(super) fn gap(&mut self, gap: f64) {
        self.pending_gap = self.pending_gap.max(gap);
    }

    pub(super) fn flush_gap(&mut self) {
        if !self.at_top() {
            let is_empty = self.at_column_top();
            let mut floor = self.content_bottom();
            if self.y < floor {
                floor = self.page_content_bottom();
            }
            if self.y >= floor {
                self.y = (self.y - self.pending_gap).max(floor);
            } else {
                self.y -= self.pending_gap;
            }
            if is_empty {
                self.set_column_head();
            }
        }
        self.pending_gap = 0.0;
    }

    pub(super) fn ensure(&mut self, height: f64) -> Result<()> {
        if self.foot.in_note() {
            return Ok(());
        }
        while self.y - height < self.content_bottom() - 0.01 && !self.at_fresh_top() {
            self.new_page()?;
        }
        Ok(())
    }

    /// Draws the active frames on the outgoing page or column before a break,
    /// stepping each enclosing frame below its inner frame by its bottom padding
    /// while staying above the content area bottom when content fit above it.
    pub(super) fn draw_outgoing_frames(&mut self) {
        if self.frames.is_empty() || self.at_short_top() {
            return;
        }
        let max_pad = self.max_frame_pad();
        let mut prefix_pads = Vec::with_capacity(self.frames.len());
        let mut pad_acc = self.outer_frame_pad;
        for frame in &self.frames {
            prefix_pads.push(pad_acc.min(max_pad));
            pad_acc += frame.kind.pad_top();
        }
        let mut bottoms = vec![0.0; self.frames.len()];
        let mut bottom = self.y;
        for ((frame, &pad), slot) in self.frames.iter().zip(&prefix_pads).zip(&mut bottoms).rev() {
            let floor = (self.bottom() + pad).min(self.y);
            bottom = (bottom - frame.kind.pad_bottom()).max(floor);
            *slot = bottom;
        }
        let frames = self.frames.clone();
        for (frame, bottom) in frames.into_iter().zip(bottoms) {
            self.draw_frame(frame, frame.top, bottom);
        }
    }

    pub(super) fn new_page(&mut self) -> Result<()> {
        if self.foot.in_note() {
            return Ok(());
        }
        self.ctx.check_deadline()?;
        if self.col + 1 < self.column_geometry(self.page_geom(self.page)).0 && !self.at_short_top()
        {
            return self.next_column();
        }
        self.new_physical_page()
    }

    /// Advances directly to column 0 of the next physical page, finishing all
    /// columns on the current page (used by CSS `break-before: page|left|right`).
    /// A page that continuing notes fill is passed.
    pub(super) fn new_physical_page(&mut self) -> Result<()> {
        if self.foot.in_note() {
            return Ok(());
        }
        loop {
            let fresh = self.advance_page()?;
            if !self.drain_notes(fresh)? {
                return Ok(());
            }
        }
    }

    /// Opens the next physical page and returns `true` when the page is new.
    fn advance_page(&mut self) -> Result<bool> {
        self.ctx.check_deadline()?;
        let next = self.page + 1;
        if next >= self.pages.len() && self.pages.len() >= self.s.max_pages {
            return Err(pdf_err(cat_u2(
                "The document needs more than ",
                self.s.max_pages as u64,
                " pages. Increase the limit with -V pdf-max-pages=N (up to ",
                MAX_PAGE_LIMIT as u64,
                ") or shorten the document.",
            )));
        }
        self.draw_outgoing_frames();
        let old = self.page;
        self.leave_position(old);
        self.finish_column();
        let (old_box_x, old_box_w) = self.content_box();
        if let Some(p) = self.pages.get_mut(old) {
            self.tags.set_offset(&mut p.fg, 0.0);
        }
        let fresh = next >= self.pages.len();
        if fresh {
            let page = self.page().empty_like();
            self.pages.push(page);
        }
        self.switch_page(next);
        self.check_size()?;
        let (new_box_x, new_box_w) = self.content_box();
        self.y = self.top();
        self.col = 0;
        self.col_dx = 0.0;
        self.col_top = self.y;
        self.y -= self.outer_frame_pad.min(self.max_frame_pad());
        self.reopen_frames(old_box_x, old_box_w, new_box_x, new_box_w);
        Ok(fresh)
    }

    /// Moves the flow to the top of the next column of the page. The new
    /// column draws with a translation, so the layout keeps the
    /// coordinates of the first column.
    pub(super) fn next_column(&mut self) -> Result<()> {
        self.draw_outgoing_frames();
        let index = self.page_index();
        self.leave_position(index);
        self.finish_column();
        self.col += 1;
        let g = self.page_geom(index);
        let (_, w, gap) = self.column_geometry(g);
        self.col_dx = self.col as f64 * (w + gap);
        if let Some(p) = self.pages.get_mut(index) {
            self.tags.set_offset(&mut p.fg, self.col_dx);
        }
        self.y = self.col_top - self.outer_frame_pad.min(self.max_frame_pad());
        self.reopen_frames(g.left, w, g.left, w);
        Ok(())
    }

    pub(super) fn reopen_frames(
        &mut self,
        old_box_x: f64,
        old_box_w: f64,
        new_box_x: f64,
        new_box_w: f64,
    ) {
        let dx = new_box_x - old_box_x;
        let dw = new_box_w - old_box_w;
        let new_right = new_box_x + new_box_w;
        let max_pad = self.max_frame_pad();
        let mut used_pad = self.outer_frame_pad.min(max_pad);
        for frame in &mut self.frames {
            frame.x += dx;
            if dw.abs() >= 0.01 {
                if self.frame_z == 0 {
                    let max_w = (new_right - frame.x).max(1.0);
                    frame.w = (frame.w + dw).clamp(1.0, max_w);
                } else {
                    if frame.x >= new_right - 1.0 {
                        frame.x = new_box_x;
                    }
                    frame.w = frame.w.min((new_right - frame.x).max(1.0)).max(1.0);
                }
            }
            frame.top = self.y;
            let next_used = (used_pad + frame.kind.pad_top()).min(max_pad);
            self.y -= (next_used - used_pad).max(0.0);
            used_pad = next_used;
        }
        self.page_top = self.y;
        self.set_column_head();
    }

    /// Stops the layout when the finished pages and the current page
    /// together pass the output limit.
    pub(super) fn check_size(&mut self) -> Result<()> {
        let current = self.page().byte_len();
        if self.content_bytes.saturating_add(current) > self.output_limit {
            return Err(pdf_err(cat_u(
                "The PDF output exceeds ",
                self.output_limit as u64,
                " bytes.",
            )));
        }
        Ok(())
    }

    pub(super) fn begin_frame(
        &mut self,
        kind: FrameKind,
        x: f64,
        w: f64,
        min_height: f64,
    ) -> Result<()> {
        self.flush_gap();
        self.ensure(min_height)?;
        let at_top = self.at_top();
        let is_empty = self.at_column_top();
        let frame_x = self.shift_x(x);
        let frame_w = self.effective_width(x, w);
        self.frames.push(Frame {
            kind,
            x: frame_x,
            w: frame_w,
            top: self.y,
            z: self.frame_z + self.frames.len() + 1,
        });
        self.y -= kind.pad_top();
        // A frame that opens at the top of a page keeps the page top inside
        // the frame, so the first block does not break the page again.
        if at_top {
            self.page_top = self.y;
        }
        if is_empty {
            self.set_column_head();
        }
        Ok(())
    }

    pub(super) fn end_frame(&mut self) {
        self.pending_gap = 0.0;
        if let Some(frame) = self.frames.pop() {
            self.y -= frame.kind.pad_bottom();
            self.draw_frame(frame, frame.top, self.y);
        }
        let gap = self.para_gap();
        self.gap(gap);
    }

    pub(super) fn draw_frame(&mut self, frame: Frame, top: f64, bottom: f64) {
        let height = top - bottom;
        if height < 0.5 {
            return;
        }
        let out = self.bg(frame.z);
        match frame.kind {
            FrameKind::Quote => fill(out, QUOTE_BAR, frame.x, bottom, 2.5, height),
            FrameKind::Callout { accent, fill: tint } => {
                fill(out, tint, frame.x, bottom, frame.w, height);
                fill(out, accent, frame.x, bottom, 3.0, height);
            }
            FrameKind::Code { fill: bg, borders } => {
                if let Some(color) = bg {
                    fill(out, color, frame.x, bottom, frame.w, height);
                }
                if let Some((stroke, width)) = borders[0]
                    && borders.iter().all(|border| *border == borders[0])
                {
                    stroke_rect_width(out, stroke, width, frame.x, bottom, frame.w, height);
                } else {
                    stroke_box_borders(out, &borders, [frame.x, bottom, frame.w, height]);
                }
            }
            FrameKind::Box {
                fill: bg,
                borders,
                radius,
                ..
            } => {
                let uniform =
                    borders[0].is_some() && borders.iter().all(|border| *border == borders[0]);
                if radius > 0.01 {
                    if let Some(color) = bg {
                        fill_rounded_rect(out, color, frame.x, bottom, frame.w, height, radius);
                    }
                    if uniform && let Some((color, width)) = borders[0] {
                        stroke_rounded_rect(
                            out, color, width, frame.x, bottom, frame.w, height, radius,
                        );
                    } else {
                        stroke_box_borders(out, &borders, [frame.x, bottom, frame.w, height]);
                    }
                } else {
                    if let Some(color) = bg {
                        fill(out, color, frame.x, bottom, frame.w, height);
                    }
                    stroke_box_borders(out, &borders, [frame.x, bottom, frame.w, height]);
                }
            }
            FrameKind::Word {
                fill: bg,
                start,
                end,
            } => {
                if let Some(color) = bg {
                    fill(out, color, frame.x, bottom, frame.w, height);
                }
                let half = |edge: Option<Edge>| edge.map_or(0.0, |edge| edge.width / 2.0);
                let x = frame.x - half(start);
                let w = frame.w + half(start) + half(end);
                let sides = [None, end, None, start];
                stroke_edges(out, &sides, [x, bottom, w, height], false, false);
            }
        }
    }

    /// Starts the fill and the borders of a Word paragraph whose text is
    /// `w` wide at `x`, and draws its top line. The page must have `room` for
    /// the first lines.
    #[inline(never)]
    pub(super) fn open_box(
        &mut self,
        format: &BlockFormat,
        x: f64,
        w: f64,
        room: f64,
    ) -> Result<()> {
        let [top, end, _, start] = format.edges;
        self.flush_gap();
        self.ensure(space(top) + line(top) + room)?;
        let (bx, bw) = (x - space(start), w + space(start) + space(end));
        let lx = self.shift_x(bx) - line(start);
        self.rule(top, lx, bw + line(start) + line(end));
        self.y -= line(top);
        let kind = FrameKind::Word {
            fill: format.fill,
            start,
            end,
        };
        self.begin_frame(kind, bx, bw, 0.0)?;
        let here = (self.page, self.col);
        let end = self.box_end.filter(|end| (end.page, end.col) == here);
        if format.joined
            && let (Some(end), Some(frame)) = (end, self.frames.last_mut())
        {
            frame.top = end.y;
        }
        self.y -= space(top);
        Ok(())
    }

    /// Ends the box that [`Self::open_box`] started, and draws its bottom
    /// line.
    #[inline(never)]
    pub(super) fn close_box(&mut self, format: &BlockFormat) {
        let [_, end, bottom, start] = format.edges;
        let gap = std::mem::take(&mut self.pending_gap);
        self.y -= space(bottom);
        if let Some(frame) = self.frames.pop() {
            self.draw_frame(frame, frame.top, self.y);
            let w = frame.w + line(start) + line(end);
            self.rule(bottom, frame.x - line(start), w);
        }
        self.y -= line(bottom);
        self.box_end = Some(self.flow_pos());
        self.gap(gap);
    }

    fn rule(&mut self, edge: Option<Edge>, x: f64, w: f64) {
        let rect = [x, self.y - line(edge) / 2.0, w, 0.0];
        stroke_edges(
            self.fg(Mark::Artifact),
            &[edge, None, None, None],
            rect,
            true,
            false,
        );
    }

    /// Draws detached enclosing frames once on every page or newspaper column
    /// spanned between `start_pos` and `furthest`, and returns them ready to
    /// resume on `furthest` with each frame positioned inside its enclosing
    /// frames' top padding.
    pub(super) fn draw_outer_frames_across(
        &mut self,
        mut outer_frames: Vec<Frame>,
        prev_outer_pad: f64,
        start_pos: FlowPos,
        furthest: FlowPos,
    ) -> Vec<Frame> {
        if outer_frames.is_empty()
            || (furthest.page, furthest.col) <= (start_pos.page, start_pos.col)
        {
            return outer_frames;
        }
        let max_pad = self.max_frame_pad();
        let mut prefix_pads = Vec::with_capacity(outer_frames.len());
        let mut pad_acc = prev_outer_pad;
        for frame in &outer_frames {
            prefix_pads.push(pad_acc.min(max_pad));
            pad_acc += frame.kind.pad_top();
        }
        let (saved_page, saved_dx) = (self.page, self.col_dx);
        let (start_box_x, start_box_w) = self.content_box_for(start_pos.page);
        let start_left = self.page_geom(start_pos.page).left;
        // Balanced columns end above the page bottom, and so do their frames.
        let frames_bottom = |layout: &Self, page: usize, col: usize| {
            let flow = layout.columns.as_ref();
            let bottom = layout.bottom_of(page);
            flow.and_then(|flow| flow.balanced_low(page, col))
                .map_or(bottom, |low| bottom.max(low))
        };
        let start_bottom = frames_bottom(self, start_pos.page, start_pos.col);
        self.switch_page(start_pos.page);
        self.col_dx = start_pos.col_dx;
        for (&frame, &prefix_pad) in outer_frames.iter().zip(&prefix_pads) {
            self.draw_frame(frame, frame.top, start_bottom + prefix_pad);
        }
        let (mut p, mut c) = (start_pos.page, start_pos.col);
        while (p, c) < (furthest.page, furthest.col) {
            let g = self.page_geom(p);
            let (count, cw, gap) = self.column_geometry(g);
            let (slot_top, dx) = if c + 1 < count {
                c += 1;
                let top = if p == start_pos.page {
                    start_pos.col_top
                } else {
                    g.height - g.top
                };
                (top, c as f64 * (cw + gap))
            } else {
                p += 1;
                c = 0;
                let g = self.page_geom(p);
                (g.height - g.top, 0.0)
            };
            if (p, c) < (furthest.page, furthest.col) {
                let g = self.page_geom(p);
                let (box_x, box_w) = self.content_box_for(p);
                let frame_dx = g.left - start_left;
                let frame_dw = box_w - start_box_w;
                let box_right = box_x + box_w;
                self.switch_page(p);
                self.col_dx = dx;
                for (&frame, &prefix_pad) in outer_frames.iter().zip(&prefix_pads) {
                    let mut shifted = frame;
                    shifted.x += frame_dx;
                    if frame_dw.abs() >= 0.01 {
                        if self.frame_z == 0 {
                            let max_w = (box_right - shifted.x).max(1.0);
                            shifted.w = (shifted.w + frame_dw).clamp(1.0, max_w);
                        } else {
                            shifted.w = shifted.w.min((box_right - shifted.x).max(1.0)).max(1.0);
                        }
                    }
                    let bottom = frames_bottom(self, p, c);
                    self.draw_frame(shifted, slot_top - prefix_pad, bottom + prefix_pad);
                }
            }
        }
        self.switch_page(saved_page);
        self.col_dx = saved_dx;
        let furthest_dx = self.page_geom(furthest.page).left - start_left;
        let (furthest_box_x, furthest_box_w) = self.content_box_for(furthest.page);
        let furthest_dw = furthest_box_w - start_box_w;
        let furthest_right = furthest_box_x + furthest_box_w;
        let _ = start_box_x;
        for (frame, &prefix_pad) in outer_frames.iter_mut().zip(&prefix_pads) {
            frame.x += furthest_dx;
            if furthest_dw.abs() >= 0.01 {
                if self.frame_z == 0 {
                    let max_w = (furthest_right - frame.x).max(1.0);
                    frame.w = (frame.w + furthest_dw).clamp(1.0, max_w);
                } else {
                    frame.w = frame.w.min((furthest_right - frame.x).max(1.0)).max(1.0);
                }
            }
            frame.top = furthest.col_top - prefix_pad;
        }
        outer_frames
    }
}

fn space(edge: Option<Edge>) -> f64 {
    edge.map_or(0.0, |edge| edge.space)
}

fn line(edge: Option<Edge>) -> f64 {
    edge.map_or(0.0, |edge| edge.width)
}
