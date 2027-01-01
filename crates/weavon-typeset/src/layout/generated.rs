//! Generated content of `::before` and `::after` pseudo-elements, and the
//! content that a list item's pseudo-elements add to its first and last
//! paragraph.

use super::*;

fn counter_lookup(counters: &[(String, i64)], name: &str) -> Option<i64> {
    counters
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| *value)
}

impl<'d> Layout<'d, '_> {
    /// Appends the generated content of `node`'s `pos` pseudo-element to
    /// `out`.
    pub(super) fn emit_node_pseudo(
        &mut self,
        node: Option<u32>,
        pos: LinkPseudoPos,
        base: &RunStyle,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        let Some(node) = node else {
            return Ok(());
        };
        let Some(resolved) = self.resolve_node_pseudo(node, pos) else {
            return Ok(());
        };
        let counters = self.css_tree.counters(node, pos).to_vec();
        let attr = self.css_tree.element_attr(node).clone();
        self.emit_resolved_pseudo(&resolved, &counters, &attr, base, out, measure, None)
    }

    /// Appends the generated content of an inline element's pseudo-element.
    pub(super) fn emit_inline_pseudo(
        &mut self,
        tag: &'static str,
        attr: &Attr,
        pos: LinkPseudoPos,
        base: &RunStyle,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        let Some(resolved) = self.resolve_inline_pseudo(tag, attr, pos) else {
            return Ok(());
        };
        self.emit_resolved_pseudo(&resolved, &[], attr, base, out, measure, None)
    }

    /// Returns `true` when `node` has a pseudo-element at `pos`.
    pub(super) fn has_node_pseudo(&self, node: Option<u32>, pos: LinkPseudoPos) -> bool {
        node.is_some_and(|node| self.resolve_node_pseudo(node, pos).is_some())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one pseudo-element needs its content, counters, owner, style and output"
    )]
    fn emit_resolved_pseudo(
        &mut self,
        resolved: &ResolvedPseudo,
        counters: &[(String, i64)],
        attr: &Attr,
        base: &RunStyle,
        out: &mut Vec<Piece>,
        _measure: bool,
        anchor_id: Option<&str>,
    ) -> Result<()> {
        if resolved.style.display == Some(Display::None) {
            return Ok(());
        }
        let text = self.pseudo_content_text(&resolved.content, counters, attr, anchor_id);
        if text.is_empty() {
            return Ok(());
        }
        let mut style = *base;
        self.apply_inline_box_style(&resolved.style, &mut style);
        let rule = &resolved.style;
        let border = rule.resolved_border(CODE_BORDER);
        if rule.pad.iter().any(Option::is_some) || border.is_some() || rule.border_radius.is_some()
        {
            style.code_box = Some(CodeBox {
                pad_x: rule.pad[3].or(rule.pad[1]).unwrap_or(1.5),
                pad_y: rule.pad[0].or(rule.pad[2]).unwrap_or(0.0),
                border,
                radius: rule.border_radius.unwrap_or(0.0),
            });
        }
        self.words(out, &text, &style)?;
        Ok(())
    }

    fn pseudo_content_text(
        &self,
        items: &[ContentItem],
        counters: &[(String, i64)],
        attr: &Attr,
        anchor_id: Option<&str>,
    ) -> String {
        let mut text = String::new();
        for item in items {
            if text.len() >= MAX_GENERATED_TEXT_BYTES {
                break;
            }
            match item {
                ContentItem::Text(s) => push_bounded(&mut text, s, MAX_GENERATED_TEXT_BYTES),
                ContentItem::CounterNamed(name, style) => {
                    let value = counter_lookup(counters, name).unwrap_or(0);
                    push_bounded(
                        &mut text,
                        &style.format_i64(value),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::Counters(name, separator, style) => {
                    let values: Vec<i64> = counters
                        .iter()
                        .filter(|(key, _)| key == name)
                        .map(|(_, value)| *value)
                        .collect();
                    let rendered = if values.is_empty() {
                        style.format_i64(0)
                    } else {
                        values
                            .iter()
                            .map(|value| style.format_i64(*value))
                            .collect::<Vec<_>>()
                            .join(separator)
                    };
                    push_bounded(&mut text, &rendered, MAX_GENERATED_TEXT_BYTES);
                }
                ContentItem::Attr(name) => {
                    if let Some(value) = attribute_value(attr, name) {
                        push_bounded(&mut text, value, MAX_GENERATED_TEXT_BYTES);
                    }
                }
                ContentItem::CounterPage(style) => {
                    let page = self.printed_page(self.page_index());
                    push_bounded(&mut text, &style.format(page), MAX_GENERATED_TEXT_BYTES);
                }
                ContentItem::CounterPages(style) => {
                    let total = self.known_page_count.max(self.pages.len()).max(1);
                    push_bounded(
                        &mut text,
                        &style.format(total as u64),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::CounterGroupPages(style) => {
                    let total = self.known_page_count.max(self.pages.len()).max(1);
                    let len = self
                        .page_names
                        .group_len(self.page_index(), total)
                        .unwrap_or(total);
                    push_bounded(
                        &mut text,
                        &style.format(len as u64),
                        MAX_GENERATED_TEXT_BYTES,
                    );
                }
                ContentItem::StringRef(name, policy) => {
                    let resolved = self.resolve_string(name, *policy, self.page_index());
                    push_bounded(&mut text, resolved, MAX_GENERATED_TEXT_BYTES);
                }
                ContentItem::TargetCounterPage(style) => {
                    if let Some(id) = anchor_id
                        && let Some(page) = self.anchor_page(id)
                    {
                        push_bounded(
                            &mut text,
                            &style.format(self.printed_page(page)),
                            MAX_GENERATED_TEXT_BYTES,
                        );
                    }
                }
                ContentItem::Leader(_) => {}
            }
        }
        text
    }

    /// Measures the height of one pseudo-element of a block at width `w`.
    #[expect(
        clippy::too_many_arguments,
        reason = "one pseudo-element needs its owner, style, width and line metrics"
    )]
    pub(super) fn pseudo_flow_height(
        &mut self,
        node: Option<u32>,
        pos: LinkPseudoPos,
        base: &RunStyle,
        w: f64,
        size: f64,
        lh: f64,
        align: Align,
    ) -> Result<f64> {
        let mut pieces = Vec::new();
        self.emit_node_pseudo(node, pos, base, &mut pieces, true)?;
        if pieces.is_empty() {
            return Ok(0.0);
        }
        let lines = self.wrap_prose(&pieces, w, size, align)?;
        Ok(lines
            .iter()
            .map(|line| {
                let (a, b) = line.line_vertical_extra(size, lh, &self.ts);
                lh + a.max(0.0) + b.max(0.0)
            })
            .sum())
    }

    /// Emits the `::before` and `::after` content of a list item's node.
    pub(super) fn li_pseudo_pieces(
        &mut self,
        li_node: Option<u32>,
        style: &RunStyle,
    ) -> Result<(Vec<Piece>, Vec<Piece>)> {
        let mut before = Vec::new();
        let mut after = Vec::new();
        self.emit_node_pseudo(li_node, LinkPseudoPos::Before, style, &mut before, false)?;
        self.emit_node_pseudo(li_node, LinkPseudoPos::After, style, &mut after, false)?;
        Ok((before, after))
    }

    /// Attaches generated pieces to the first and last paragraph of `item`.
    pub(super) fn set_item_pseudo(
        &mut self,
        item: &[Block],
        before: Vec<Piece>,
        after: Vec<Piece>,
    ) {
        if before.is_empty() && after.is_empty() {
            return;
        }
        if let Some(first) = item.first() {
            let entry = self.item_pseudo.entry(block_key(first)).or_default();
            let mut pieces = before;
            pieces.append(&mut entry.0);
            entry.0 = pieces;
        }
        if let Some(last) = item.last() {
            self.item_pseudo
                .entry(block_key(last))
                .or_default()
                .1
                .extend(after);
        }
    }

    /// Removes the generated pieces of `item`.
    pub(super) fn clear_item_pseudo(&mut self, item: &[Block]) {
        if let Some(first) = item.first() {
            self.item_pseudo.remove(&block_key(first));
        }
        if let Some(last) = item.last() {
            self.item_pseudo.remove(&block_key(last));
        }
    }

    /// Returns the generated pieces attached to `block`.
    pub(super) fn item_pseudo_for(&self, block: &Block) -> Option<(&[Piece], &[Piece])> {
        self.item_pseudo
            .get(&block_key(block))
            .map(|(before, after)| (before.as_slice(), after.as_slice()))
    }
}

fn block_key(block: &Block) -> usize {
    std::ptr::from_ref(block).addr()
}
