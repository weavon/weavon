//! Floating figures and tables.
//!
//! A top-level figure or table with a `latex-placement` attribute, or with
//! the CSS declaration `float: top` or `float: bottom`, may leave its place
//! in the text, so that the text fills the page under its reference. A float
//! that does not fit in the text waits in a queue. Each new page takes floats
//! from the front of the queue, so floats keep their order. The structure
//! element of a float stays at the place where the document has the float.

use std::collections::VecDeque;

use super::*;
use crate::css::PageFloat;

/// The largest part of a page for the floats above the text.
const TOP_FRACTION: f64 = 0.7;
/// The largest part of a page for the float under the text.
const BOTTOM_FRACTION: f64 = 0.3;
/// The part of a page that floats fill before they get a page of their own.
const PAGE_FRACTION: f64 = 0.5;
/// The fewest text lines on a page with floats.
const MIN_TEXT_LINES: f64 = 3.0;

/// The places that a float accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Spots {
    here: bool,
    top: bool,
    bottom: bool,
    page: bool,
    /// The float ignores [`TOP_FRACTION`] and [`BOTTOM_FRACTION`].
    relaxed: bool,
}

impl Spots {
    /// Reads a LaTeX placement such as `!htbp`. `H` and an unknown letter
    /// give `None`, which keeps the float in the text.
    fn from_latex(value: &str) -> Option<Self> {
        let mut spots = Spots::default();
        for letter in value.chars().filter(|c| !c.is_whitespace()) {
            match letter {
                'h' => spots.here = true,
                't' => spots.top = true,
                'b' => spots.bottom = true,
                'p' => spots.page = true,
                '!' => spots.relaxed = true,
                _ => return None,
            }
        }
        if !(spots.here || spots.top || spots.bottom || spots.page) {
            (spots.top, spots.bottom, spots.page) = (true, true, true);
        }
        // A float that does not fit in the text goes to the top of a page.
        spots.top |= spots.here;
        Some(spots)
    }

    fn from_css(float: PageFloat) -> Option<Self> {
        let relaxed = Spots {
            relaxed: true,
            ..Spots::default()
        };
        match float {
            PageFloat::None => None,
            PageFloat::Top => Some(Spots {
                top: true,
                ..relaxed
            }),
            PageFloat::Bottom => Some(Spots {
                bottom: true,
                ..relaxed
            }),
        }
    }
}

/// A float that waits for a page.
struct Float<'d> {
    block: &'d Block,
    spots: Spots,
    /// The structure element at the place of the float in the document.
    elem: usize,
    /// The figure and table numbers of the first caption in the float.
    numbers: (usize, usize),
}

#[derive(Clone, Copy, Debug)]
struct FloatSize {
    height: f64,
    /// The height for the image of a figure that fills the page with its
    /// caption.
    image_room: Option<f64>,
}

/// The heights that a page gives to floats.
#[derive(Clone, Copy, Debug)]
struct Limits {
    page: f64,
    text: f64,
    /// The space between a float and the text.
    text_gap: f64,
    /// The space between two floats.
    gap: f64,
}

impl Limits {
    fn share(self, spots: Spots, fraction: f64) -> f64 {
        let most = self.page - self.text - self.text_gap;
        if spots.relaxed {
            most
        } else {
            most.min(self.page * fraction)
        }
    }

    fn fits_top(self, spots: Spots, height: f64) -> bool {
        spots.top && height <= self.share(spots, TOP_FRACTION)
    }

    fn fits_bottom(self, spots: Spots, height: f64) -> bool {
        spots.bottom && height <= self.share(spots, BOTTOM_FRACTION)
    }

    /// Tells whether the float can share no page with text.
    fn needs_page(self, spots: Spots, height: f64) -> bool {
        !self.fits_top(spots, height) && !self.fits_bottom(spots, height)
    }
}

#[derive(Default)]
pub(super) struct Floats<'d> {
    queue: VecDeque<Float<'d>>,
    /// The block that the text flow leaves out, because it is a float.
    taken: Option<&'d Block>,
    /// The largest height of the image that a float draws now.
    pub(super) image_room: Option<f64>,
    /// The height of the floats at the top of each page that has some.
    tops: Vec<(usize, f64)>,
}

impl Floats<'_> {
    /// Tells whether `block` is a float that the text flow leaves out.
    pub(super) fn is_taken(&self, block: &Block) -> bool {
        self.taken.is_some_and(|taken| std::ptr::eq(taken, block))
    }
}

/// Counts the figure and table numbers that the layout of `blocks` uses.
fn count_numbers(blocks: &[Block]) -> (usize, usize) {
    let (mut figures, mut tables) = (0, 0);
    let mut open: Vec<&Block> = blocks.iter().collect();
    while let Some(block) = open.pop() {
        match block {
            Block::Figure(b) => {
                figures += 1;
                open.extend(&b.2);
            }
            Block::Table(_) => tables += 1,
            Block::Div(b) => open.extend(&b.1),
            Block::Para(inlines) | Block::Plain(inlines)
                if single_image(inlines)
                    .is_some_and(|(_, _, target)| target.title.starts_with("fig:")) =>
            {
                figures += 1;
            }
            _ => {}
        }
    }
    (figures, tables)
}

impl<'d> Layout<'d, '_> {
    fn float_limits(&self) -> Limits {
        let geom = self.page_geom(self.page);
        Limits {
            page: geom.height - geom.top - geom.bottom,
            text: MIN_TEXT_LINES * self.body_lh(),
            text_gap: self.s.font_size * 1.6,
            gap: self.s.font_size,
        }
    }

    fn float_spots(&self, block: &Block) -> Option<Spots> {
        let (tag, attr) = match block {
            Block::Figure(b) => ("figure", &b.0),
            Block::Table(table) => ("table", &table.attr),
            _ => return None,
        };
        // A block of the document text has no enclosing box that the float
        // would leave.
        if !self
            .blocks
            .as_ptr_range()
            .contains(&std::ptr::from_ref(block))
            || !self.ctx.compat_mode().is_native()
        {
            return None;
        }
        let rule = self.resolve_element_box_rule(tag, attr);
        if rule.break_before.is_some() || rule.break_after == Some(BreakAfter::Page) {
            return None;
        }
        match rule.float {
            Some(float) => Spots::from_css(float),
            None => attr
                .attributes
                .iter()
                .find(|(key, _)| key.as_str() == "latex-placement")
                .and_then(|(_, value)| Spots::from_latex(value)),
        }
    }

    /// Returns the index of the first block after `blocks[at]` that is no float.
    pub(super) fn next_in_text(&self, blocks: &[Block], at: usize) -> Option<usize> {
        (at + 1..blocks.len()).find(|&index| {
            blocks
                .get(index)
                .is_some_and(|b| self.float_spots(b).is_none())
        })
    }

    /// Measures a float for a column of width `w` on the current page.
    /// Returns `None` for a float that needs more than one page.
    fn float_size(&mut self, block: &'d Block, w: f64) -> Result<Option<FloatSize>> {
        let page = self.float_limits().page;
        let whole = |height: f64| FloatSize {
            height,
            image_room: None,
        };
        let (body, caption, single) = match block {
            Block::Figure(b) => {
                let caption = b.1.long.as_slice();
                let single = match b.2.as_slice() {
                    [Block::Plain(inlines) | Block::Para(inlines)] => {
                        single_image(inlines).is_some()
                    }
                    _ => false,
                };
                self.mods.push(Mod::Caption);
                let height = self.stacked_height(caption, w);
                self.mods.pop();
                (self.stacked_height(&b.2, w)?, height?, single)
            }
            Block::Table(table) => {
                let gap = if table.caption.long.is_empty() {
                    0.0
                } else {
                    self.para_gap()
                };
                (self.measure_block_height(block, w, 1)?, gap, false)
            }
            _ => return Ok(None),
        };
        if body + caption <= page {
            return Ok(Some(whole(body + caption)));
        }
        Ok((single && caption < page * 0.5).then_some(FloatSize {
            height: page,
            image_room: Some(page - caption),
        }))
    }

    /// Measures `blocks` with the space under each one, which is at least the
    /// space that the layout keeps under an image.
    fn stacked_height(&mut self, blocks: &'d [Block], w: f64) -> Result<f64> {
        let least = self.s.font_size * 0.3;
        blocks.iter().try_fold(0.0, |sum, block| {
            let (height, gap) = self.measure_block_height_with_gap(block, w, 2)?;
            Ok(sum + height + gap.max(least))
        })
    }

    /// Takes `block` out of the text when it is a float that has no room
    /// here. The caller then draws `block` only when the text keeps it.
    pub(super) fn take_float(&mut self, block: &'d Block) -> Result<()> {
        self.foot.floats.taken = None;
        let Some(spots) = self.float_spots(block) else {
            return Ok(());
        };
        let (_, w) = self.content_box();
        let Some(FloatSize { height, .. }) = self.float_size(block, w)? else {
            return Ok(());
        };
        let room = self.y.min(self.foot.low(self.page)) - self.content_bottom();
        let first = self.foot.floats.queue.is_empty();
        let in_text = first
            && ((spots.top && self.at_physical_page_top())
                || (spots.here && height + self.pending_gap <= room));
        if in_text {
            return Ok(());
        }
        let numbers = (self.figure_counter, self.table_counter);
        let (figures, tables) = count_numbers(slice::from_ref(block));
        self.figure_counter += figures;
        self.table_counter += tables;
        let float = Float {
            block,
            spots,
            elem: self.tags.create("Div", self.tags.top()),
            numbers,
        };
        let limits = self.float_limits();
        if first
            && !self.columns_on
            && self.foot.float_height(self.page) == 0.0
            && limits.fits_bottom(spots, height)
            && height + limits.text_gap <= room
        {
            self.place_bottom(&float, height, limits)?;
        } else {
            self.foot.floats.queue.push_back(float);
        }
        self.foot.floats.taken = Some(block);
        Ok(())
    }

    /// Puts floats from the queue on the new page. Returns `true` when the
    /// floats leave no room for text.
    pub(super) fn place_floats(&mut self, fresh: bool) -> Result<bool> {
        if !fresh {
            // A column beside another one comes back to a page with floats.
            let page = self.page;
            let tops = &self.foot.floats.tops;
            let height = tops.iter().find(|(at, _)| *at == page).map(|(_, h)| *h);
            return Ok(height.is_some_and(|height| self.leave_float_room(height)));
        }
        if self.foot.floats.queue.is_empty()
            || self.tags.is_artifact()
            || self.frame_z > 0
            || self.outer_frame_pad > 0.0
        {
            return Ok(false);
        }
        let limits = self.float_limits();
        let (_, w) = self.content_box();
        if self.place_float_page(limits, w)? {
            return Ok(true);
        }
        let top = self.top();
        let mut used = 0.0;
        while let Some(float) = self.foot.floats.queue.pop_front() {
            let size = self.float_size(float.block, w)?;
            let Some(FloatSize { height, .. }) = size else {
                self.foot.floats.queue.push_front(float);
                break;
            };
            let bottom = self.foot.float_height(self.page);
            let free = limits.page - limits.text - limits.text_gap - bottom;
            let gap = if used > 0.0 { limits.gap } else { 0.0 };
            if limits.fits_top(float.spots, used + gap + height) && used + gap + height <= free {
                let under = self.draw_float(&float, top - used - gap, None)?;
                used = top - under;
            } else if bottom == 0.0
                && !self.columns_on
                && limits.fits_bottom(float.spots, height)
                && used + height + limits.text_gap <= free
            {
                self.place_bottom(&float, height, limits)?;
            } else {
                self.foot.floats.queue.push_front(float);
                break;
            }
        }
        if used > 0.0 {
            let height = used + limits.text_gap;
            self.foot.floats.tops.push((self.page, height));
            self.leave_float_room(height);
        }
        Ok(false)
    }

    /// Fills the page with floats when the first float of the queue can
    /// share no page with text. Small floats wait for more floats.
    fn place_float_page(&mut self, limits: Limits, w: f64) -> Result<bool> {
        let mut sizes = Vec::new();
        let mut total = 0.0;
        for index in 0..self.foot.floats.queue.len() {
            let Some((block, spots)) = self
                .foot
                .floats
                .queue
                .get(index)
                .map(|f| (f.block, f.spots))
            else {
                break;
            };
            let Some(size) = self.float_size(block, w)? else {
                break;
            };
            let gap = if index > 0 { limits.gap } else { 0.0 };
            let joins = limits.needs_page(spots, size.height) || (index > 0 && spots.page);
            if !joins || total + gap + size.height > limits.page {
                break;
            }
            total += gap + size.height;
            sizes.push(size);
        }
        if sizes.is_empty() || total < limits.page * PAGE_FRACTION {
            return Ok(false);
        }
        let mut y = self.top() - (limits.page - total) / 2.0;
        for size in sizes {
            if let Some(float) = self.foot.floats.queue.pop_front() {
                y = self.draw_float(&float, y, size.image_room)? - limits.gap;
            }
        }
        self.foot.floats.tops.push((self.page, limits.page));
        Ok(self.leave_float_room(limits.page))
    }

    /// Draws a float at the foot of the current page, under the notes.
    fn place_bottom(&mut self, float: &Float<'d>, height: f64, limits: Limits) -> Result<()> {
        let bottom = self.page_geom(self.page).bottom;
        self.foot.reserve_float(self.page, height + limits.text_gap);
        self.draw_float(float, bottom + height, None)?;
        Ok(())
    }

    /// Moves the text and the open frames of a new page under floats of
    /// `height`. Returns `true` when the floats fill the page.
    fn leave_float_room(&mut self, height: f64) -> bool {
        let full = height >= self.float_limits().page;
        self.y = if full { self.bottom() } else { self.y - height };
        for frame in &mut self.frames {
            // An open box draws nothing on a page without text.
            frame.top = if full { self.y } else { frame.top - height };
        }
        full
    }

    /// Draws a float with its top at `y` on the current page and returns
    /// the position under it. The text flow keeps its state.
    fn draw_float(&mut self, float: &Float<'d>, y: f64, image_room: Option<f64>) -> Result<f64> {
        let (_, w) = self.content_box();
        let first_note = self.notes.len();
        let text = self.flow_pos();
        let gap = std::mem::take(&mut self.pending_gap);
        let format = self.drawn_para_format.take();
        let leader = self.pending_leader.take();
        let scope = self.enter_note();
        let (x, full) = self.content_box();
        (self.x_ref_left, self.w_ref) = (x, full);
        self.y = y;
        self.page_top = y;
        self.foot.floats.image_room = image_room;
        let result = self.draw_queued(float, x, w);
        self.foot.floats.image_room = None;
        let under = self.y;
        self.leave_note(scope);
        self.drawn_para_format = format;
        self.pending_leader = leader;
        self.pending_gap = gap;
        self.y = text.y;
        self.page_top = text.page_top;
        result?;
        self.tags.push(float.elem);
        let notes = self.start_float_notes(first_note);
        self.tags.end();
        notes?;
        self.check_size()?;
        Ok(under)
    }

    /// Draws the block of a float inside its structure element, with the
    /// caption numbers of its place in the document.
    fn draw_queued(&mut self, float: &Float<'d>, x: f64, w: f64) -> Result<()> {
        let taken = self.foot.floats.taken.take();
        let numbers = (self.figure_counter, self.table_counter);
        (self.figure_counter, self.table_counter) = float.numbers;
        self.tags.push(float.elem);
        let result = self.block(float.block, x, w, 1);
        self.tags.end();
        (self.figure_counter, self.table_counter) = numbers;
        self.foot.floats.taken = taken;
        result
    }

    /// Puts the floats of the queue in the text here. A forced page break
    /// and the end of the document keep the floats before them.
    pub(super) fn flush_floats(&mut self) -> Result<()> {
        if self.foot.floats.queue.is_empty()
            || !self.frames.is_empty()
            || self.frame_z > 0
            || self.list_depth > 0
            || self.marker.is_some()
        {
            return Ok(());
        }
        let refs = (self.x_ref_left, self.w_ref);
        let gap = self.float_limits().text_gap;
        for float in std::mem::take(&mut self.foot.floats.queue) {
            let (_, w) = self.refresh_content_box();
            self.gap(gap);
            if let Some(size) = self.float_size(float.block, w)? {
                self.ensure_keep_together(size.height)?;
                self.foot.floats.image_room = size.image_room;
            }
            let (x, w) = self.refresh_content_box();
            let result = self.draw_queued(&float, x, w);
            self.foot.floats.image_room = None;
            result?;
            self.gap(gap);
        }
        (self.x_ref_left, self.w_ref) = refs;
        Ok(())
    }

    /// Makes room for a block of `height` that cannot split. A page can
    /// start with floats, so the block passes each page without the room.
    pub(super) fn ensure_whole(&mut self, height: f64) -> Result<()> {
        if self.foot.in_note() {
            return Ok(());
        }
        while self.y - height < self.content_bottom() - 0.01 && !self.at_top() {
            self.new_page()?;
        }
        Ok(())
    }
}
