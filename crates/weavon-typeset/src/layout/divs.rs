use super::*;
use weavon_ast::slicing::EditExt as _;

pub(super) fn callout_colors(kind: &CalloutKind) -> (Rgb, Rgb) {
    const BLUE: (Rgb, Rgb) = ([0.16, 0.45, 0.85], [0.93, 0.96, 1.0]);
    const GREEN: (Rgb, Rgb) = ([0.15, 0.58, 0.33], [0.93, 0.98, 0.94]);
    const AMBER: (Rgb, Rgb) = ([0.86, 0.58, 0.08], [1.0, 0.97, 0.9]);
    const RED: (Rgb, Rgb) = ([0.8, 0.2, 0.2], [1.0, 0.94, 0.94]);
    const PURPLE: (Rgb, Rgb) = ([0.5, 0.3, 0.8], [0.96, 0.94, 1.0]);
    const GRAY: (Rgb, Rgb) = ([0.5, 0.53, 0.58], [0.96, 0.96, 0.97]);
    match kind {
        CalloutKind::Note | CalloutKind::Info | CalloutKind::Todo | CalloutKind::Custom(_) => BLUE,
        CalloutKind::Tip | CalloutKind::Success => GREEN,
        CalloutKind::Warning | CalloutKind::Question => AMBER,
        CalloutKind::Danger | CalloutKind::Caution | CalloutKind::Failure | CalloutKind::Bug => RED,
        CalloutKind::Abstract | CalloutKind::Example | CalloutKind::Important => PURPLE,
        CalloutKind::Quote => GRAY,
    }
}

/// Resolves the generated content of a `::before` / `::after` rule to text
/// for `string-set: ... content(before|after)`.
fn resolve_pseudo_items(items: &[ContentItem], attr: &Attr) -> String {
    let mut out = String::new();
    for item in items {
        if out.len() >= MAX_GENERATED_TEXT_BYTES {
            break;
        }
        match item {
            ContentItem::Text(text) => push_bounded(&mut out, text, MAX_GENERATED_TEXT_BYTES),
            ContentItem::Attr(name) => {
                if let Some(value) = attribute_value(attr, name) {
                    push_bounded(&mut out, value, MAX_GENERATED_TEXT_BYTES);
                }
            }
            _ => {}
        }
    }
    out
}

pub(super) fn callout_for_attr(attr: &Attr) -> Option<Callout> {
    Callout::from_block(&Block::div(attr.clone(), Vec::new()))
}

/// Returns `true` when `block` is a `Div` with the `column` class.
pub(super) fn is_column_div(block: &Block) -> bool {
    matches!(block, Block::Div(b) if b.0.classes.iter().any(|class| class == "column"))
}

pub(super) fn parse_non_negative_points(value: &str) -> Option<f64> {
    parse_points(value).filter(|pts| pts.is_finite() && *pts >= 0.0)
}

fn div_attr_declarations(attr: &Attr) -> Vec<(String, String)> {
    let mut decls: Vec<(String, String)> = Vec::new();
    for (key, value) in &attr.attributes {
        let lower = key.to_ascii_lowercase();
        if lower == "style" {
            decls.extend(css::declarations(value));
        } else if lower == "dir" {
            decls.push(("direction".to_owned(), value.to_string()));
        } else if cold_tables::has_word(cold_tables::DIV_BOX_ATTRS, &lower) {
            decls.push((lower.into_string(), value.to_string()));
        }
    }
    decls
}

/// Resolves box, flexbox, pagination, and text styling for a `Div` by
/// starting from a stylesheet [`BoxRule`] and overlaying direct attributes
/// and inline `style="..."` declarations.
pub(super) fn div_style_with_base(
    rule: BoxRule,
    attr: &Attr,
    body_size: f64,
    parent_size: f64,
) -> DivStyle {
    div_style_resolved(rule, attr, body_size, parent_size, false).0
}

fn div_style_resolved(
    mut rule: BoxRule,
    attr: &Attr,
    body_size: f64,
    parent_size: f64,
    margin_uses_own_size: bool,
) -> (DivStyle, bool) {
    let decls = div_attr_declarations(attr);
    let mut attr_has_box = false;
    if !decls.is_empty() {
        let mut attr_rule = BoxRule::default();
        css::parse_box_declarations(&decls, &mut attr_rule);
        attr_has_box = attr_rule.has_visible_box();
        rule.merge(&attr_rule);
    }
    let own_size = rule
        .font_size
        .map_or(parent_size, |size| size.resolve(parent_size));
    let margin_base = if margin_uses_own_size {
        own_size
    } else {
        body_size
    };
    let gap = |gap: Option<css::Gap>| gap.map(|gap| gap.resolve(own_size, body_size));
    let style = DivStyle {
        fill: rule.fill.flatten(),
        inline_bg: None,
        borders: rule.resolved_borders(CODE_BORDER),
        border_radius: rule.border_radius.unwrap_or(0.0).clamp(0.0, 36.0),
        pad_top: rule.pad[0],
        pad_right: rule.pad[1],
        pad_bottom: rule.pad[2],
        pad_left: rule.pad[3],
        margin_top: rule.margin_top.map(|sz| sz.resolve(margin_base, body_size)),
        margin_bottom: rule
            .margin_bottom
            .map(|sz| sz.resolve(margin_base, body_size)),
        text: DivTextStyle::of(&rule),
        display: rule.display,
        flex_direction: rule.flex_direction.unwrap_or_default(),
        flex_wrap: rule.flex_wrap.unwrap_or_default(),
        columns: rule.columns.unwrap_or(1),
        balance: rule.balance.unwrap_or(true),
        column_rule: rule
            .column_rule
            .and_then(|edge| edge.resolved(rule.color.unwrap_or(TEXT))),
        column_gap: gap(rule.column_gap),
        row_gap: gap(rule.row_gap),
        justify_content: rule.justify_content.unwrap_or_default(),
        align_items: rule.align_items.unwrap_or_default(),
        flex_grow: rule.flex_grow.unwrap_or(0.0),
        flex_shrink: rule.flex_shrink.unwrap_or(1.0),
        flex_basis: rule.flex_basis,
        width: rule.width,
        min_width: rule.min_width,
        string_set: rule.string_set,
        direction: rule.direction,
        page: rule.page,
        orphans: rule.orphans,
        widows: rule.widows,
    };
    (style, attr_has_box)
}

impl<'d> Layout<'d, '_> {
    pub(super) fn push_ancestors(&mut self, attr: &Attr) -> Option<u32> {
        let parent = self.css_tree.node_for_attr(attr).or(self.inline_block);
        std::mem::replace(&mut self.inline_block, parent)
    }

    pub(super) fn pop_ancestors(&mut self, prev: Option<u32>) {
        self.inline_block = prev;
    }

    #[inline(never)]
    pub(super) fn resolve_div_style(&self, attr: &Attr) -> DivStyle {
        let base = self.resolve_element_box_rule("div", attr);
        let size = self.s.font_size;
        div_style_with_base(base, attr, size, self.inherited_font_size(size))
    }

    fn has_targeted_wrapper_box(&self, inner: &Block, attr: &Attr) -> bool {
        if let Some(node) = self.css_tree.node_for_block(inner) {
            self.s
                .sheet
                .has_targeted_box_in(&self.css_tree, node as usize)
        } else {
            let target = inline_element("p", attr);
            let chain = css_tree::CssChain::new(
                target,
                &self.inline_ancestors,
                self.inline_block,
                &self.css_tree,
            );
            self.s
                .sheet
                .has_targeted_box_in(&chain, chain.target_cursor())
        }
    }

    #[inline(never)]
    pub(super) fn resolve_wrapper_para_style(&self, attr: &Attr, inner: &Block) -> DivStyle {
        let base = self.paragraph_box_rule_for(inner, Some(attr));
        let size = self.s.font_size;
        let (mut style, attr_has_box) =
            div_style_resolved(base, attr, size, self.inherited_font_size(size), true);
        if style.has_box() && !attr_has_box && !self.has_targeted_wrapper_box(inner, attr) {
            style.inline_bg = style.fill.take();
            style.borders = [None; 4];
            style.border_radius = 0.0;
            style.pad_top = None;
            style.pad_right = None;
            style.pad_bottom = None;
            style.pad_left = None;
        }
        style
    }

    /// Applies a CSS `page` property. A name other than the name of the
    /// current page starts a new page with that name. Returns the name that
    /// [`Self::end_page_group`] restores after the box. A box that follows a
    /// box with the same name keeps the name that the first box restores.
    pub(super) fn start_page_group(
        &mut self,
        page: Option<&Option<String>>,
    ) -> Result<Option<Option<String>>> {
        let Some(Some(name)) = page else {
            return Ok(None);
        };
        let pending = self.page_after.take();
        let carried = pending.is_some();
        let before = pending.unwrap_or_else(|| self.page_names.name(self.page).map(str::to_owned));
        let switched = self.switch_page_name(Some(name))?;
        Ok((switched || carried).then_some(before))
    }

    /// Restores the page name of `before` from the next block on.
    pub(super) fn end_page_group(&mut self, before: Option<Option<String>>) {
        if before.is_some() {
            self.page_after = before;
        }
    }

    /// Starts `block` in the flow. Gives the page name that the last named box
    /// restores to the page of `block`, and takes a float out of the text. A
    /// block with a name of its own takes the restore with that name in
    /// [`Self::start_page_group`].
    pub(super) fn restore_page_name(&mut self, block: &'d Block) -> Result<()> {
        if !matches!(self.block_page_property(block), Some(Some(_)))
            && let Some(name) = self.page_after.take()
        {
            self.switch_page_name(name.as_deref())?;
        }
        self.take_float(block)
    }

    /// Moves the flow to a page with `name`. A page that has content ends
    /// first, because the size of a page cannot change below its content.
    /// The flow then moves to the top of the named page, so its size and
    /// top margin place the first line. Returns `false` when the name does
    /// not change, or when the flow is inside a frame that cannot end here.
    fn switch_page_name(&mut self, name: Option<&str>) -> Result<bool> {
        if self.page_names.name(self.page) == name || !self.frames.is_empty() {
            return Ok(false);
        }
        if !self.at_physical_page_top() {
            self.flush_floats()?;
            self.new_physical_page()?;
            self.pending_gap = 0.0;
            if !self.at_physical_page_top() {
                return Ok(false);
            }
        }
        let old_top = self.top();
        self.page_names.start(self.page, name);
        let dy = self.top() - old_top;
        self.y += dy;
        self.col_top += dy;
        self.page_top += dy;
        Ok(true)
    }

    pub(super) fn record_string_set(&mut self, name: &str, page: usize, value: &str, at_top: bool) {
        let pos = self
            .page_strings
            .binary_search_by(|(k, _)| k.as_str().cmp(name));
        if pos.is_err() && self.page_strings.len() >= MAX_PAGE_STRING_NAMES {
            return;
        }
        let mut clean = String::new();
        for word in value.split_whitespace() {
            if !clean.is_empty() {
                push_bounded(&mut clean, " ", MAX_GENERATED_TEXT_BYTES);
            }
            push_bounded(&mut clean, word, MAX_GENERATED_TEXT_BYTES);
            if clean.len() >= MAX_GENERATED_TEXT_BYTES {
                break;
            }
        }
        let entry = PageString {
            page,
            text: clean,
            at_top,
        };
        match pos {
            Ok(i) => {
                let entries = &mut self.page_strings[i].1;
                let at = entries.partition_point(|e| e.page <= page);
                entries.insert_at(at, entry);
            }
            Err(i) => self
                .page_strings
                .insert_at(i, (name.to_owned(), vec![entry])),
        }
    }

    /// Records each CSS `string-set` assignment of an element with tag `tag`,
    /// attributes `attr` and text content `text`.
    pub(super) fn record_string_sets(
        &mut self,
        sets: &[StringSet],
        page: usize,
        tag: &'static str,
        attr: &Attr,
        text: &str,
        at_top: bool,
    ) {
        for set in sets {
            let mut value = String::new();
            for piece in &set.pieces {
                if value.len() >= MAX_GENERATED_TEXT_BYTES {
                    break;
                }
                match piece {
                    StringPiece::Text(s) => {
                        push_bounded(&mut value, s, MAX_GENERATED_TEXT_BYTES);
                    }
                    StringPiece::Attr(name) => {
                        if let Some(attr_value) = attribute_value(attr, name) {
                            push_bounded(&mut value, attr_value, MAX_GENERATED_TEXT_BYTES);
                        }
                    }
                    StringPiece::ContentText => {
                        push_bounded(&mut value, text, MAX_GENERATED_TEXT_BYTES);
                    }
                    StringPiece::FirstLetter => {
                        if let Some(ch) = text.trim_start().chars().next() {
                            let mut buf = [0u8; 4];
                            push_bounded(
                                &mut value,
                                ch.encode_utf8(&mut buf),
                                MAX_GENERATED_TEXT_BYTES,
                            );
                        }
                    }
                    StringPiece::Before | StringPiece::After => {
                        let pos = if matches!(piece, StringPiece::Before) {
                            LinkPseudoPos::Before
                        } else {
                            LinkPseudoPos::After
                        };
                        let chain = css_tree::CssChain::new(
                            inline_element(tag, attr),
                            &[],
                            None,
                            &self.css_tree,
                        );
                        let items = match self.css_tree.node_for_attr(attr) {
                            Some(node) => self.s.sheet.pseudo_element_content(
                                pos,
                                &self.css_tree,
                                node as usize,
                            ),
                            None => self.s.sheet.pseudo_element_content(
                                pos,
                                &chain,
                                chain.target_cursor(),
                            ),
                        };
                        let pseudo = resolve_pseudo_items(items, attr);
                        push_bounded(&mut value, &pseudo, MAX_GENERATED_TEXT_BYTES);
                    }
                }
            }
            self.record_string_set(&set.name, page, &value, at_top);
        }
    }

    pub(super) fn resolve_string(
        &self,
        name: &str,
        policy: StringPolicy,
        page_index: usize,
    ) -> &str {
        let Ok(i) = self
            .page_strings
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
        else {
            return "";
        };
        let entries = &self.page_strings[i].1;
        let start = entries.partition_point(|e| e.page < page_index);
        let end = entries.partition_point(|e| e.page <= page_index);
        let carried = entries.get(..start).and_then(<[_]>::last);
        let current = entries.get(start..end).unwrap_or_default();
        let entry = match policy {
            StringPolicy::First => current.first().or(carried),
            StringPolicy::Last => current.last().or(carried),
            StringPolicy::FirstExcept if current.is_empty() => carried,
            StringPolicy::FirstExcept => None,
            StringPolicy::Start => current.iter().find(|entry| entry.at_top).or(carried),
        };
        entry.map_or("", |entry| entry.text.as_str())
    }

    pub(super) fn block_breaks(
        &self,
        block: &Block,
    ) -> (Option<BreakBefore>, Option<BreakInside>, Option<BreakAfter>) {
        let (before, inside, after) = self.css_block_breaks(block);
        let source = &self.s.source;
        let before = before.or(source.break_before(block).then_some(BreakBefore::Page));
        let Some(format) = source.block(block) else {
            return (before, inside, after);
        };
        let page_after = format.break_after.then_some(BreakAfter::Page);
        let keep_next = format.keep_next.then_some(BreakAfter::Avoid);
        let keep_lines = format.keep_lines.then_some(BreakInside::Avoid);
        (
            before,
            inside.or(keep_lines),
            after.or(page_after).or(keep_next),
        )
    }

    fn css_block_breaks(
        &self,
        block: &Block,
    ) -> (Option<BreakBefore>, Option<BreakInside>, Option<BreakAfter>) {
        if let Some((attr, inner, _)) = unwrap_wrapper_para(block) {
            let rule = self.paragraph_box_rule_for(inner, Some(attr));
            return (
                rule.break_before.or(self.s.sheet.para.break_before),
                rule.break_inside.or(self.s.sheet.para.break_inside),
                rule.break_after.or(self.s.sheet.para.break_after),
            );
        }
        let empty = Attr::default();
        let (tag, attr) = match block {
            Block::Div(b) => ("div", &b.0),
            Block::Figure(b) => ("figure", &b.0),
            Block::Table(table) => ("table", &table.attr),
            Block::CodeBlock(b) => ("pre", &b.0),
            Block::Header(b) => {
                let (level, attr, _) = &**b;
                let (idx, tag) = heading_tag(*level);
                let h = &self.s.headings[idx];
                let rule = self.resolve_element_box_rule(tag, attr);
                return (
                    rule.break_before.or(h.break_before),
                    rule.break_inside,
                    rule.break_after.or(h.break_after),
                );
            }
            Block::BlockQuote(_) => ("blockquote", &empty),
            Block::BulletList(_) => ("ul", &empty),
            Block::OrderedList(_) => ("ol", &empty),
            Block::Para(_) | Block::Plain(_) => {
                let rule = self.paragraph_box_rule(block);
                return (
                    rule.break_before.or(self.s.sheet.para.break_before),
                    rule.break_inside.or(self.s.sheet.para.break_inside),
                    rule.break_after.or(self.s.sheet.para.break_after),
                );
            }
            _ => return (None, None, None),
        };
        let rule = self.resolve_element_box_rule(tag, attr);
        (rule.break_before, rule.break_inside, rule.break_after)
    }

    pub(super) fn apply_break_before(&mut self, br: Option<BreakBefore>) -> Result<()> {
        let Some(br) = br.filter(|b| !matches!(b, BreakBefore::Auto | BreakBefore::Avoid)) else {
            return Ok(());
        };
        if !self.at_physical_page_top() {
            self.flush_floats()?;
            self.new_physical_page()?;
            self.pending_gap = 0.0;
        }
        let wrong_parity = match br {
            BreakBefore::Left => self.page_index().is_multiple_of(2),
            BreakBefore::Right => !self.page_index().is_multiple_of(2),
            _ => false,
        };
        if wrong_parity {
            self.new_physical_page()?;
            self.pending_gap = 0.0;
        }
        Ok(())
    }

    fn fresh_room(&self) -> f64 {
        let next_g = self.page_geom(self.page + 1);
        (next_g.height - next_g.top - next_g.bottom - 2.0 * self.reserved_bottom_pad()).max(1.0)
    }

    /// Returns `true` when the block at `idx` must stay with the next block,
    /// through `break-after: avoid` or a `break-before: avoid` on the next
    /// block.
    fn keeps_next(&self, blocks: &[Block], idx: usize) -> bool {
        let Some(block) = blocks.get(idx) else {
            return false;
        };
        let (_, _, after) = self.block_breaks(block);
        let next_before = self
            .next_in_text(blocks, idx)
            .and_then(|next| blocks.get(next))
            .and_then(|next| self.block_breaks(next).0);
        if after == Some(BreakAfter::Page)
            || matches!(
                next_before,
                Some(BreakBefore::Page | BreakBefore::Left | BreakBefore::Right)
            )
        {
            return false;
        }
        after == Some(BreakAfter::Avoid)
            || self
                .s
                .source
                .block(block)
                .is_some_and(|format| format.keep_next)
            || next_before == Some(BreakBefore::Avoid)
    }

    pub(super) fn kept_height(
        &mut self,
        blocks: &'d [Block],
        idx: usize,
        w: f64,
        depth: usize,
        after: f64,
    ) -> Result<f64> {
        let room = self.fresh_room();
        let (mut height, mut at) = (0.0, idx);
        while let Some(index) = self.next_in_text(blocks, at)
            && let Some(next) = blocks.get(index)
        {
            let format = blocks
                .get(at)
                .and_then(|block| self.s.source.block(block))
                .filter(|format| format.keep_next)
                .copied();
            let gap = format.map_or(after, |f| f.after);
            let chained = self.keeps_next(blocks, at)
                && self.keeps_next(blocks, index)
                && self.next_in_text(blocks, index).is_some();
            if !chained || height > room {
                let (first, _) = self.block_initial_fit_height(next, w, 0.0, depth)?;
                let (_, next_inside, next_after) = self.block_breaks(next);
                let joined =
                    self.joined_height(blocks, index, w, depth, (next_inside, next_after))?;
                let first = joined
                    .filter(|joined| *joined <= room)
                    .map_or(first, |joined| joined.max(first));
                return Ok(height + gap + first);
            }
            height += gap + self.measure_block_height(next, w, depth)?;
            at = index;
        }
        Ok(height)
    }

    /// The height that the block at `idx` keeps on one page, with the start of
    /// the block after it when the break rules join them.
    pub(super) fn joined_height(
        &mut self,
        blocks: &'d [Block],
        idx: usize,
        w: f64,
        depth: usize,
        (inside, after): (Option<BreakInside>, Option<BreakAfter>),
    ) -> Result<Option<f64>> {
        let next_before = self
            .next_in_text(blocks, idx)
            .and_then(|next| blocks.get(next))
            .and_then(|next| self.block_breaks(next).0);
        let next_avoids_before = next_before == Some(BreakBefore::Avoid);
        let next_forces_break = matches!(
            next_before,
            Some(BreakBefore::Page | BreakBefore::Left | BreakBefore::Right)
        );
        let with_next = after != Some(BreakAfter::Page)
            && !next_forces_break
            && (after == Some(BreakAfter::Avoid) || next_avoids_before)
            && self.next_in_text(blocks, idx).is_some();
        if inside != Some(BreakInside::Avoid) && !with_next {
            return Ok(None);
        }
        let Some(block) = blocks.get(idx) else {
            return Ok(None);
        };
        let (mut height, gap) = self.measure_block_height_with_gap(block, w, depth)?;
        if with_next {
            height += self.kept_height(blocks, idx, w, depth, gap)?;
        }
        Ok(Some(height))
    }

    /// The height that the first visible unit of `blocks` needs on one page.
    pub(super) fn first_unit_height(
        &mut self,
        blocks: &'d [Block],
        w: f64,
        depth: usize,
    ) -> Result<f64> {
        let room = self.fresh_room();
        for (idx, block) in blocks.iter().enumerate() {
            let (first, _) = self.block_initial_fit_height(block, w, 0.0, depth)?;
            if first > 0.0 {
                let (_, inside, after) = self.block_breaks(block);
                let joined = self.joined_height(blocks, idx, w, depth, (inside, after))?;
                return Ok(joined
                    .filter(|height| *height <= room)
                    .map_or(first, |h| h.max(first)));
            }
        }
        Ok(0.0)
    }

    /// Moves to a fresh page when `full_height` does not fit in the remaining
    /// space on the current page AND DOES fit on a fresh page. Blocks taller
    /// than a full page render normally without causing infinite page breaks.
    pub(super) fn ensure_keep_together(&mut self, full_height: f64) -> Result<()> {
        self.flush_gap();
        if self.at_fresh_top() || full_height <= 0.0 {
            return Ok(());
        }
        let avail = self.y - self.content_bottom();
        if full_height <= avail + 0.01 {
            return Ok(());
        }
        if full_height <= self.fresh_room() + 0.01 {
            self.ensure(full_height)?;
            self.pending_gap = 0.0;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn div(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let style = self.resolve_div_style(attr);
        if style.display == Some(Display::None) {
            return Ok(());
        }
        let pushed_dir = style.direction;
        if let Some(d) = pushed_dir {
            self.dir_stack.push(d);
        }
        let page_before = self.start_page_group(style.page.as_ref())?;
        let prev = self.push_ancestors(attr);
        let saved_orphans = self.inherited_orphans;
        let saved_widows = self.inherited_widows;
        if let Some(orphans) = style.orphans {
            self.inherited_orphans = Some(orphans);
        }
        if let Some(widows) = style.widows {
            self.inherited_widows = Some(widows);
        }
        let res = if let Some(callout) = callout_for_attr(attr) {
            self.callout(&callout, children, x, w, depth)
        } else if attr.classes.iter().any(|class| class == "columns")
            && (style.columns <= 1 || children.iter().any(is_column_div))
        {
            self.columns_div(attr, children, x, w, depth)
        } else if style.display == Some(Display::Flex) {
            self.flex_div(attr, &style, children, x, w, depth)
        } else {
            self.styled_div_with(attr, &style, children, x, w, depth, false)
                .map(|_| ())
        };
        self.inherited_orphans = saved_orphans;
        self.inherited_widows = saved_widows;
        self.pop_ancestors(prev);
        self.end_page_group(page_before);
        if pushed_dir.is_some() {
            self.dir_stack.pop();
        }
        res
    }

    #[inline(never)]
    pub(super) fn styled_div(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let style = self.resolve_div_style(attr);
        let pushed_dir = style.direction;
        if let Some(d) = pushed_dir {
            self.dir_stack.push(d);
        }
        let page_before = self.start_page_group(style.page.as_ref())?;
        let prev = self.push_ancestors(attr);
        let res = self.styled_div_with(attr, &style, children, x, w, depth, false);
        self.pop_ancestors(prev);
        self.end_page_group(page_before);
        if pushed_dir.is_some() {
            self.dir_stack.pop();
        }
        res.map(|_| ())
    }

    pub(super) fn push_div_mods(
        &mut self,
        attr: &Attr,
        style: &DivStyle,
        track_changes: bool,
    ) -> usize {
        let mut pushed = 0usize;
        if track_changes {
            if attr.classes.iter().any(|c| c == INSERTION_CLASS) {
                self.mods.push(Mod::Inserted);
                pushed += 1;
            } else if attr.classes.iter().any(|c| c == DELETION_CLASS) {
                self.mods.push(Mod::Deleted);
                pushed += 1;
            }
        }
        if style.text.has_any() {
            self.mods.push(Mod::Style(style.text.clone()));
            pushed += 1;
        }
        pushed
    }

    pub(super) fn open_div_box(
        &mut self,
        attr: &Attr,
        style: &DivStyle,
        x: f64,
        w: f64,
        min_height_override: Option<f64>,
        pushed: usize,
    ) -> Result<(f64, f64, bool)> {
        let (cx, cw, framed) = if style.has_box() {
            let (padding, cw) = style.content_padding(w);
            let min_height =
                min_height_override.unwrap_or_else(|| padding.vertical() + self.body_lh());
            if let Err(err) = self.begin_frame(
                FrameKind::Box {
                    fill: style.fill,
                    borders: style.borders,
                    pad_top: padding.top,
                    pad_bottom: padding.bottom,
                    radius: style.border_radius,
                },
                x,
                w,
                min_height,
            ) {
                self.mods.truncate(self.mods.len().saturating_sub(pushed));
                return Err(err);
            }
            (x + padding.left, cw, true)
        } else {
            (x, w, false)
        };
        let anchor_y = if framed {
            self.frames.last().map_or(self.y, |frame| frame.top)
        } else {
            self.y
        };
        let sx = self.shift_x(x);
        self.anchor_at(&attr.id, sx, anchor_y);
        Ok((cx, cw, framed))
    }

    pub(super) fn detach_outer_frames(&mut self) -> (FlowPos, Vec<Frame>, usize, f64) {
        let start_pos = self.flow_pos();
        let outer_frames = std::mem::take(&mut self.frames);
        let prev_frame_z = self.frame_z;
        let prev_outer_pad = self.outer_frame_pad;
        let detached_pad: f64 = outer_frames.iter().map(|f| f.kind.pad_top()).sum();
        self.frame_z += outer_frames.len();
        self.outer_frame_pad = prev_outer_pad + detached_pad;
        (start_pos, outer_frames, prev_frame_z, prev_outer_pad)
    }

    pub(super) fn restore_outer_frames(
        &mut self,
        outer_frames: Vec<Frame>,
        prev_frame_z: usize,
        prev_outer_pad: f64,
        start_pos: FlowPos,
        furthest: FlowPos,
    ) {
        self.record_column();
        self.frame_z = prev_frame_z;
        self.outer_frame_pad = prev_outer_pad;
        let restored =
            self.draw_outer_frames_across(outer_frames, prev_outer_pad, start_pos, furthest);
        self.switch_pos(furthest);
        self.frames = restored;
    }

    pub(super) fn close_div_frame(
        &mut self,
        start_page: usize,
        start_col: usize,
        defer_box_frame: bool,
        margin_bottom: Option<f64>,
    ) -> Option<Frame> {
        let mut deferred = None;
        self.pending_gap = 0.0;
        if let Some(frame) = self.frames.pop() {
            self.y -= frame.kind.pad_bottom();
            if defer_box_frame && self.page == start_page && self.col == start_col {
                deferred = Some(frame);
            } else {
                self.draw_frame(frame, frame.top, self.y);
            }
        }
        if !defer_box_frame {
            let gap = margin_bottom.unwrap_or_else(|| self.para_gap());
            self.gap(gap);
        }
        deferred
    }

    /// Renders a styled div, optionally returning its outer box `Frame`
    /// undrawn (when `defer_box_frame` is true and the div stayed on its
    /// starting page/column) so a stretched flex row can equalize heights.
    #[expect(
        clippy::too_many_arguments,
        reason = "styled div needs style, geometry, depth and optional deferred frame flag"
    )]
    #[inline(never)]
    pub(super) fn styled_div_with(
        &mut self,
        attr: &Attr,
        style: &DivStyle,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
        defer_box_frame: bool,
    ) -> Result<Option<Frame>> {
        if let Some(mt) = style.margin_top {
            self.gap(mt);
        }
        self.flush_gap();
        let multicol = !children.is_empty() && self.can_flow_columns(style, w);
        let pushed = self.push_div_mods(attr, style, true);
        if multicol && let Err(err) = self.ensure_section_start(style, children, w, depth + 1) {
            self.mods.truncate(self.mods.len().saturating_sub(pushed));
            return Err(err);
        }
        let start_page = self.page;
        let start_col = self.col;
        let (cx, cw, framed) = self.open_div_box(attr, style, x, w, None, pushed)?;
        if let Some(sets) = &style.string_set {
            let page = self.page_index();
            let at_top = self.at_physical_page_top();
            let text = stringify_blocks(children);
            self.record_string_sets(sets, page, "div", attr, &text, at_top);
        }
        let saved_orphans = self.inherited_orphans;
        let saved_widows = self.inherited_widows;
        if let Some(orphans) = style.orphans {
            self.inherited_orphans = Some(orphans);
        }
        if let Some(widows) = style.widows {
            self.inherited_widows = Some(widows);
        }
        let result = if multicol {
            self.flow_columns(style, children, cx, cw, depth + 1)
        } else {
            self.blocks(children, cx, cw, depth + 1)
        };
        self.inherited_orphans = saved_orphans;
        self.inherited_widows = saved_widows;
        let deferred = if framed {
            self.close_div_frame(start_page, start_col, defer_box_frame, style.margin_bottom)
        } else {
            if let Some(mb) = style.margin_bottom {
                self.gap(mb);
            }
            None
        };
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        result?;
        Ok(deferred)
    }

    #[inline(never)]
    pub(super) fn callout(
        &mut self,
        callout: &Callout,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.tagged("Div", |layout| {
            layout.callout_body(callout, children, x, w, depth)
        })
    }

    pub(super) fn callout_body(
        &mut self,
        callout: &Callout,
        children: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let (accent, tint) = callout_colors(&callout.kind);
        let size = self.s.font_size;
        let lh = self.body_lh();
        let pad = FrameKind::Callout { accent, fill: tint }.padding();
        self.begin_frame(
            FrameKind::Callout { accent, fill: tint },
            x,
            w,
            2.0 * pad + 2.0 * lh,
        )?;
        let anchor_y = self.frames.last().map_or(self.y, |frame| frame.top);
        let sx = self.shift_x(x);
        self.anchor_at(&callout.id, sx, anchor_y);
        let (cx, cw) = if w - 20.0 >= MIN_WIDTH {
            (x + 12.0, w - 20.0)
        } else {
            (x, w)
        };
        let title = callout
            .title
            .clone()
            .unwrap_or_else(|| text_owned(callout.kind.title()));
        let mut style = self.style(size);
        style.bold = true;
        style.color = accent;
        let mut pieces = Vec::new();
        self.words(&mut pieces, &title, &style)?;
        self.tagged("P", |layout| {
            layout.paragraph(&pieces, cx, cw, size, lh, Align::Left, size * 0.3)
        })?;
        self.blocks(children, cx, cw, depth + 1)?;
        self.end_frame();
        Ok(())
    }
}
