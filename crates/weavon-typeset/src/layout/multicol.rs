use super::*;
use crate::css::MAX_COLUMNS;
use weavon_ast::slicing::SliceExt as _;

/// The content of the columns on one page.
struct ColumnPage {
    page: usize,
    top: f64,
    /// The lowest position of each column. An empty column has infinity.
    low: [f64; MAX_COLUMNS],
}

impl ColumnPage {
    fn lowest(&self) -> f64 {
        self.low.iter().copied().fold(f64::INFINITY, f64::min)
    }
}

/// The state of a column flow that belongs to one position. [`FlowPos`] saves
/// it, so tracks that start side by side break at the same places.
#[derive(Clone, Copy)]
pub(super) struct ColumnState {
    /// The height of the content that balanced columns still take. `None`
    /// fills each column to the end of the page.
    remaining: Option<f64>,
    /// The first position for content in the current column, under the open
    /// frames and the space before the content.
    head: f64,
    keep_bottom: f64,
}

fn column_count(spec: Option<usize>, width: Option<f64>, gap: f64, full: f64) -> usize {
    let gap = gap.max(0.0);
    let fit = width.filter(|w| *w > 0.0 && w.is_finite()).map(|w| {
        let stride = w + gap;
        let count = if stride > 0.0 {
            ((full + gap) / stride).floor().max(0.0) as usize
        } else {
            MAX_COLUMNS
        };
        count.max(1)
    });
    let count = match (spec, fit) {
        (Some(spec), Some(fit)) => spec.min(fit),
        (Some(spec), None) => spec,
        (None, Some(fit)) => fit,
        (None, None) => 1,
    };
    count.clamp(1, MAX_COLUMNS)
}

pub(super) struct ColumnFlow {
    count: Option<usize>,
    width: Option<f64>,
    gap: f64,
    rule: Option<(Rgb, f64)>,
    pub(super) state: ColumnState,
    /// Each page of the flow. Tracks side by side visit a page more than once.
    pages: Vec<ColumnPage>,
}

impl ColumnFlow {
    fn new(count: Option<usize>, width: Option<f64>, gap: f64, rule: Option<(Rgb, f64)>) -> Self {
        Self {
            count,
            width,
            gap,
            rule,
            state: ColumnState {
                remaining: None,
                head: f64::INFINITY,
                keep_bottom: f64::INFINITY,
            },
            pages: Vec::new(),
        }
    }

    fn geometry(&self, full: f64) -> (usize, f64, f64) {
        let count = column_count(self.count, self.width, self.gap, full)
            .min((full / MIN_COLUMN_WIDTH) as usize)
            .max(1);
        let n = count as f64;
        let gap = self
            .gap
            .min(((full - n * MIN_COLUMN_WIDTH) / (n - 1.0).max(1.0)).max(0.0));
        (count, (full - gap * (n - 1.0)) / n, gap)
    }

    fn page(&self, page: usize) -> Option<&ColumnPage> {
        self.pages.iter().rfind(|entry| entry.page == page)
    }

    pub(super) fn is_balanced(&self) -> bool {
        self.state.remaining.is_some()
    }

    /// The end of the content in a column that balancing keeps short.
    pub(super) fn balanced_low(&self, page: usize, col: usize) -> Option<f64> {
        let low = self.page(page)?.low.get(col).copied()?;
        (self.is_balanced() && low.is_finite()).then_some(low)
    }
}

impl<'d> Layout<'d, '_> {
    pub(super) fn column_geometry(&self, g: PageGeom) -> (usize, f64, f64) {
        let full = g.width - g.left - g.right;
        self.columns
            .as_ref()
            .map_or((1, full, 0.0), |flow| flow.geometry(full))
    }

    /// Starts the columns that the `body` rule or the options give.
    pub(super) fn start_body_columns(&mut self, blocks: &'d [Block]) -> Result<()> {
        self.flush_gap();
        let body = &self.s.sheet.body;
        let size = self.s.font_size;
        let gap = body
            .column_gap
            .map_or(size * 2.0, |gap| gap.resolve(size, size));
        let rule = body
            .column_rule
            .and_then(|edge| edge.resolved(self.s.color));
        let balance = body.balance == Some(true);
        let column_width = body.column_width.and_then(|width| {
            let resolved = width.resolve(self.s.font_size);
            (resolved > 0.0 && resolved.is_finite()).then_some(resolved)
        });
        let count = if let Some(count) = body.columns {
            Some(count)
        } else if self.s.columns > 1 {
            Some(self.s.columns)
        } else {
            None
        };
        self.columns = Some(ColumnFlow::new(count, column_width, gap, rule));
        self.col_top = self.y;
        self.page_top = self.y;
        if balance {
            let (_, width) = self.content_box();
            let height = self.measure_blocks_height(blocks, width, 0)?;
            if let Some(flow) = &mut self.columns {
                flow.state.remaining = Some(height);
            }
        }
        Ok(())
    }

    pub(super) fn can_flow_columns(&self, style: &DivStyle, w: f64) -> bool {
        (style.columns > 1 || style.column_width.is_some())
            && !style.has_box()
            && self.columns.is_none()
            && self.frames.is_empty()
            && self.frame_z == 0
            && !self.foot.in_note()
            && (w - self.w_ref).abs() < 0.01
    }

    fn section_flow(&self, style: &DivStyle) -> ColumnFlow {
        let gap = style.column_gap.unwrap_or(self.s.font_size * 2.0);
        let count = (style.columns > 0).then_some(style.columns);
        ColumnFlow::new(count, style.column_width, gap, style.column_rule)
    }

    #[inline(never)]
    pub(super) fn ensure_section_start_with(
        &mut self,
        style: &DivStyle,
        w: f64,
        first_unit: &mut dyn FnMut(&mut Self, f64) -> Result<f64>,
    ) -> Result<()> {
        let (_, width, _) = self.section_flow(style).geometry(w);
        let height = first_unit(self, width)?;
        self.ensure(height.max(self.body_lh()))
    }

    /// Moves to a page with room for the first unit of a section with columns.
    pub(super) fn ensure_section_start(
        &mut self,
        style: &DivStyle,
        children: &'d [Block],
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.ensure_section_start_with(style, w, &mut |layout, width| {
            layout.first_unit_height(children, width, depth)
        })
    }

    #[inline(never)]
    pub(super) fn flow_columns_with(
        &mut self,
        style: &DivStyle,
        x: f64,
        w: f64,
        measure: &mut dyn FnMut(&mut Self, f64) -> Result<f64>,
        draw: &mut dyn FnMut(&mut Self, f64, f64) -> Result<()>,
    ) -> Result<()> {
        let mut flow = self.section_flow(style);
        let (count, width, _) = flow.geometry(w);
        if count == 1 {
            return draw(self, x, w);
        }
        flow.state.head = self.y;
        if style.balance {
            flow.state.remaining = Some(measure(self, width)?);
        }
        let start = self.flow_pos();
        let outer_width = self.w_ref;
        self.columns = Some(flow);
        self.col_top = self.y;
        self.w_ref = width;
        let result = draw(self, x, width);
        self.finish_columns();
        self.w_ref = outer_width;
        if self.page == start.page {
            self.col_top = start.col_top;
            self.page_top = start.page_top;
        } else {
            self.page_top = self.top();
        }
        result
    }

    pub(super) fn flow_columns(
        &mut self,
        style: &DivStyle,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let mut start = 0usize;
        for (index, block) in children.iter().enumerate() {
            if self.is_hidden_block(block) || !self.block_column_span(block) {
                continue;
            }
            if start < index {
                self.flow_column_segment(style, &children[start..index], x, w, depth)?;
            }
            self.blocks(std::slice::from_ref(block), x, w, depth)?;
            start = index + 1;
        }
        if start < children.len() {
            self.flow_column_segment(style, &children[start..], x, w, depth)?;
        }
        Ok(())
    }

    fn flow_column_segment(
        &mut self,
        style: &DivStyle,
        blocks: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.flow_columns_with(
            style,
            x,
            w,
            &mut |layout, width| layout.measure_blocks_height(blocks, width, depth),
            &mut |layout, col_x, width| layout.blocks(blocks, col_x, width, depth),
        )
    }

    pub(super) fn block_column_span(&self, block: &Block) -> bool {
        if let Some((attr, inner, _)) = unwrap_wrapper_para(block) {
            return self.paragraph_box_rule_for(inner, Some(attr)).column_span == Some(true);
        }
        match block {
            Block::Div(b) => self.resolve_div_style(&b.0).column_span,
            Block::Para(_) | Block::Plain(_) => {
                self.paragraph_box_rule(block).column_span == Some(true)
            }
            Block::Header(b) => {
                let (_, tag) = heading_tag(b.0);
                self.resolve_element_box_rule(tag, &b.1).column_span == Some(true)
            }
            Block::CodeBlock(b) => {
                self.resolve_element_box_rule("pre", &b.0).column_span == Some(true)
            }
            Block::Table(table) => {
                self.resolve_element_box_rule("table", &table.attr)
                    .column_span
                    == Some(true)
            }
            _ => false,
        }
    }

    pub(super) fn flow_body_column_blocks(&mut self, blocks: &'d [Block]) -> Result<()> {
        let mut start = 0usize;
        for (index, block) in blocks.iter().enumerate() {
            if self.is_hidden_block(block) || !self.block_column_span(block) {
                continue;
            }
            if start < index {
                self.body_column_segment(&blocks[start..index])?;
            }
            let (x, w) = self.content_box();
            self.x_ref_left = x;
            self.w_ref = w;
            self.blocks(std::slice::from_ref(block), x, w, 0)?;
            start = index + 1;
        }
        if start < blocks.len() {
            self.body_column_segment(&blocks[start..])?;
        }
        Ok(())
    }

    fn body_column_segment(&mut self, blocks: &'d [Block]) -> Result<()> {
        self.start_body_columns(blocks)?;
        let (x, w) = self.content_box();
        self.x_ref_left = x;
        self.w_ref = w;
        let result = self.blocks(blocks, x, w, 0);
        self.finish_columns();
        result
    }

    pub(super) fn keep_in_column(&mut self, height: f64) {
        if self.at_column_top()
            && height <= self.y - self.page_content_bottom() + 0.01
            && let Some(flow) = &mut self.columns
        {
            flow.state.keep_bottom = flow.state.keep_bottom.min(self.y - height);
        }
    }

    pub(super) fn column_floor(&self, bottom: f64) -> f64 {
        let Some(flow) = &self.columns else {
            return bottom;
        };
        let Some(remaining) = flow.state.remaining else {
            return bottom;
        };
        let (count, _, _) = self.column_geometry(self.page_geom(self.page));
        let slots = count.saturating_sub(self.col);
        if slots <= 1 || self.at_column_top() {
            return bottom;
        }
        let line = self.body_lh();
        let target = (remaining / slots as f64 + line * 0.5).max(line);
        bottom.max((self.col_top - target).min(flow.state.keep_bottom))
    }

    /// Returns `true` when the current column has no content.
    pub(super) fn at_column_top(&self) -> bool {
        let head = self.columns.as_ref().map(|flow| flow.state.head);
        self.at_top() || head.is_some_and(|head| self.y >= head - 0.01)
    }

    /// Returns `true` at the top of a column when no later column or page has
    /// more room. A section that starts in a page has short columns, and notes
    /// take room from the columns of their page.
    pub(super) fn at_fresh_top(&self) -> bool {
        let is_full = self.columns.is_none()
            || (self.col_top >= self.top() - 0.01
                && (self.col == 0 || self.foot.reserved(self.page) <= 0.0));
        is_full && self.at_top()
    }

    /// Returns `true` at the top of a column that is shorter than a page. The
    /// later columns of the page are as short, so a unit that does not fit
    /// goes to the next page.
    pub(super) fn at_short_top(&self) -> bool {
        self.at_column_top() && !self.at_fresh_top()
    }

    pub(super) fn set_column_head(&mut self) {
        if let Some(flow) = &mut self.columns {
            flow.state.head = self.y;
        }
    }

    /// Records the end of the content and of its frames in the current column.
    pub(super) fn record_column(&mut self) {
        let filled = !self.at_column_top();
        let (page, top) = (self.page, self.col_top);
        let end = (self.y - self.reserved_bottom_pad()).max(self.bottom());
        let end = end.min(self.y);
        let Some(flow) = &mut self.columns else {
            return;
        };
        if flow.page(page).is_none() {
            flow.pages.push(ColumnPage {
                page,
                top,
                low: [f64::INFINITY; MAX_COLUMNS],
            });
        }
        let entry = flow.pages.iter_mut().rfind(|entry| entry.page == page);
        if filled && let Some(low) = entry.and_then(|entry| entry.low.get_mut(self.col)) {
            *low = low.min(end);
        }
    }

    pub(super) fn finish_column(&mut self) {
        if let Some(flow) = &mut self.columns
            && let Some(remaining) = &mut flow.state.remaining
        {
            *remaining = (*remaining - (self.col_top - self.y)).max(0.0);
            flow.state.keep_bottom = f64::INFINITY;
        }
    }

    /// Ends the columns, draws their rules, and resumes under the lowest
    /// column.
    pub(super) fn finish_columns(&mut self) {
        self.record_column();
        let Some(flow) = self.columns.take() else {
            return;
        };
        self.col = 0;
        self.col_dx = 0.0;
        self.tags
            .set_offset(&mut self.pages.at_mut(self.page).fg, 0.0);
        let low = flow.page(self.page).map(ColumnPage::lowest);
        if let Some(low) = low.filter(|low| low.is_finite()) {
            self.y = low;
        }
        self.draw_column_rules(&flow);
    }

    /// Draws one rule between each two columns with content on each page.
    fn draw_column_rules(&mut self, flow: &ColumnFlow) {
        let Some((color, thickness)) = flow.rule else {
            return;
        };
        let current = self.page;
        for entry in &flow.pages {
            let g = self.page_geom(entry.page);
            let (_, width, gap) = flow.geometry(g.width - g.left - g.right);
            let thickness = thickness.min(gap);
            let bottom = entry.lowest().max(self.bottom_of(entry.page));
            let height = entry.top - bottom;
            if thickness <= 0.0 || height <= 0.0 {
                continue;
            }
            self.switch_page(entry.page);
            for (col, pair) in entry.low.windows(2).enumerate() {
                if pair.iter().all(|low| low.is_finite()) {
                    let middle = g.left + (col + 1) as f64 * (width + gap) - gap * 0.5;
                    let x = middle - thickness * 0.5;
                    fill(self.bg(0), color, x, bottom, thickness, height);
                }
            }
        }
        self.switch_page(current);
    }
}
