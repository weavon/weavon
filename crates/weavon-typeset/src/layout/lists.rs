use weavon_scene::LabelSuffix;

use super::*;

pub(super) fn indent(x: f64, w: f64, by: f64) -> (f64, f64) {
    if w - by < MIN_WIDTH {
        (x, w)
    } else {
        (x + by, w - by)
    }
}

/// Like [`ordered_markers`], with a CSS `list-style-type` that replaces the
/// source style, or suppresses the markers for `none`.
pub(super) fn ordered_markers_with(
    attributes: &ListAttributes,
    count: usize,
    css: Option<ListStyleType>,
) -> Vec<String> {
    let style = match css {
        Some(ListStyleType::None) => return vec![String::new(); count],
        Some(ListStyleType::Decimal) => Some(ListNumberStyle::Decimal),
        Some(ListStyleType::LowerAlpha) => Some(ListNumberStyle::LowerAlpha),
        Some(ListStyleType::UpperAlpha) => Some(ListNumberStyle::UpperAlpha),
        Some(ListStyleType::LowerRoman) => Some(ListNumberStyle::LowerRoman),
        Some(ListStyleType::UpperRoman) => Some(ListNumberStyle::UpperRoman),
        _ => None,
    };
    (0..count)
        .map(|index| {
            let number = attributes.start.saturating_add(index as i64);
            let effective = style.unwrap_or(attributes.style);
            let label = match effective {
                ListNumberStyle::LowerAlpha => alpha(number).to_lowercase(),
                ListNumberStyle::UpperAlpha => alpha(number),
                ListNumberStyle::LowerRoman => roman(number).to_lowercase(),
                ListNumberStyle::UpperRoman => roman(number),
                ListNumberStyle::DefaultStyle
                | ListNumberStyle::Example
                | ListNumberStyle::Decimal => number.to_string(),
            };
            match attributes.delim {
                ListNumberDelim::OneParen => cat2(&label, ")"),
                ListNumberDelim::TwoParens => cat3("(", &label, ")"),
                ListNumberDelim::Period | ListNumberDelim::DefaultDelim => cat2(&label, "."),
            }
        })
        .collect()
}

/// The marker of a bullet list item for a CSS `list-style-type`, or the
/// nested bullet for depth when the sheet gives no type.
pub(super) fn bullet_marker(css: Option<ListStyleType>, depth: usize) -> &'static str {
    match css {
        Some(ListStyleType::None) => "",
        Some(ListStyleType::Disc) => "\u{2022}",
        Some(ListStyleType::Circle) => "\u{25E6}",
        Some(ListStyleType::Square) => "\u{25AA}",
        _ if depth.is_multiple_of(2) => "\u{2022}",
        _ => "\u{2013}",
    }
}

pub(super) fn alpha(number: i64) -> String {
    if number < 1 {
        return number.to_string();
    }
    css::alpha(number as u64).to_ascii_uppercase()
}

pub(super) fn roman(number: i64) -> String {
    if !(1..4000).contains(&number) {
        return number.to_string();
    }
    css::roman(number as u64).to_ascii_uppercase()
}

/// Checks whether a bullet-list item starts with a task checkbox
/// (`☐`, `☑`, or `☒`) followed by end-of-text or a space.
///
/// Returns the checkbox kind, any remaining text of the first `Str` after
/// trimming one leading space, the remaining inlines of the first block, and
/// whether that block is `Block::Plain`.
pub(super) fn split_task_item(item: &[Block]) -> Option<(Checkbox, &str, &[Inline], bool)> {
    let (inlines, is_plain) = match item.first()? {
        Block::Plain(inlines) => (inlines.as_slice(), true),
        Block::Para(inlines) => (inlines.as_slice(), false),
        _ => return None,
    };
    let Inline::Str(first) = inlines.first()? else {
        return None;
    };
    let mut chars = first.chars();
    let checkbox = Checkbox::from_char(chars.next()?)?;
    let rest_str = chars.as_str();
    if rest_str.is_empty() {
        let rest_inlines = match inlines.get(1) {
            None => inlines.get(1..).unwrap_or(&[]),
            Some(Inline::Space | Inline::SoftBreak) => inlines.get(2..).unwrap_or(&[]),
            Some(_) => return None,
        };
        Some((checkbox, "", rest_inlines, is_plain))
    } else if let Some(after_space) = rest_str.strip_prefix(' ') {
        Some((
            checkbox,
            after_space,
            inlines.get(1..).unwrap_or(&[]),
            is_plain,
        ))
    } else {
        None
    }
}

impl<'d> Layout<'d, '_> {
    /// Returns the CSS `list-style-type` of a list node.
    #[inline(never)]
    pub(super) fn node_list_style(&self, node: Option<u32>) -> Option<ListStyleType> {
        let rule = node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        rule.list_style
    }

    pub(super) fn list(
        &mut self,
        items: &'d [Vec<Block>],
        entries: Vec<(ListBody<'d>, MarkerKind)>,
        x: f64,
        w: f64,
        depth: usize,
        list_node: Option<u32>,
    ) -> Result<()> {
        let list_rule = list_node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let list_text = DivTextStyle::of(&list_rule);
        let list_pushed = if list_text.has_any() {
            self.mods.push(Mod::Style(list_text));
            1
        } else {
            0
        };
        let list_size = self.inherited_font_size(self.s.font_size);
        let mut base_style = self.style(list_size);
        self.apply_box_text(&list_rule, &mut base_style);
        let base_id = self.ts.intern(&base_style)?;
        let marker_size = self.ts.style(base_id).font_size();
        let widest = entries
            .iter()
            .map(|(_, marker)| match marker {
                MarkerKind::Text(text) => self.ts.measure(text, base_id),
                MarkerKind::Checkbox(_) => Checkbox::advance(marker_size),
            })
            .fold(0.0, f64::max);
        let gutter = if list_rule.list_style == Some(ListStyleType::None) {
            list_rule.pad[3].unwrap_or(0.0)
        } else {
            (widest + 8.0).max(18.0)
        };
        // A Word list item draws at its own indent, which counts from the
        // margin, so the list adds no gutter.
        let word = items
            .iter()
            .filter_map(|item| item.first())
            .any(|first| self.s.source.block(first).is_some());
        let stacked_marker = !word && w - gutter < MIN_LIST_BODY_WIDTH;
        let list_dir = self
            .effective_dir()
            .unwrap_or_else(|| list_blocks_direction(items));
        let rtl_list = list_dir == Direction::Rtl;
        let (cx, cw) = if stacked_marker || word {
            (x, w)
        } else if rtl_list {
            (x, w - gutter)
        } else {
            (x + gutter, w - gutter)
        };
        let tight = items
            .iter()
            .all(|item| !matches!(item.first(), Some(Block::Para(_))));
        let item_gap = if word {
            0.0
        } else if tight {
            self.s.font_size * 0.25
        } else {
            self.para_gap()
        };
        self.list_depth += 1;
        self.tags.begin("L");
        for (item, (body, marker)) in items.iter().zip(entries) {
            let li_node = self.css_tree.node_for_item(item);
            let li_rule = li_node
                .map(|node| self.resolve_node_rule(node))
                .unwrap_or_default();
            if li_rule.display == Some(Display::None) {
                continue;
            }
            let li_text = DivTextStyle::of(&li_rule);
            let li_pushed = if li_text.has_any() {
                self.mods.push(Mod::Style(li_text));
                1
            } else {
                0
            };
            let item_size = self.inherited_font_size(self.s.font_size);
            let mut style = self.style(item_size);
            self.apply_box_text(&li_rule, &mut style);
            let id = self.ts.intern(&style)?;
            let (pseudo_before, pseudo_after) = self.li_pseudo_pieces(li_node, &style)?;
            self.ctx.check_deadline()?;
            let list_item = self.tags.begin("LI");
            let lbl_elem = self.tags.create("Lbl", list_item);
            let (kind, style, pos) = if stacked_marker {
                let (body_h, body_break) =
                    self.list_body_fit_height(&body, &style, id, cw, depth)?;
                self.flush_gap();
                if body_break && !self.at_top() {
                    self.new_page()?;
                    self.pending_gap = 0.0;
                } else {
                    self.ensure(self.body_lh() + body_h + 0.05)?;
                }
                let pos = if rtl_list {
                    MarkerPos::RightAligned {
                        right: x + w,
                        min_x: x,
                    }
                } else {
                    MarkerPos::LeftAligned { x, max_w: w }
                };
                (marker, id, pos)
            } else if let ListBody::Blocks([first, ..]) = body
                && let Some(mut format) = self.s.source.block(first).copied()
            {
                let style = self.para_style(format.size, Some(format));
                let kind = match (self.s.source.label(first), marker) {
                    (Some(label), MarkerKind::Text(_)) => MarkerKind::Text(label.text.clone()),
                    (_, marker) => marker,
                };
                let (text_x, _) = self.source_frame(Some(&mut format), x, w);
                let pos = MarkerPos::LeftAligned {
                    x: text_x + format.first_line,
                    max_w: w,
                };
                (kind, self.ts.intern(&style)?, pos)
            } else {
                let pos = if rtl_list {
                    MarkerPos::LeftAligned {
                        x: x + cw + 6.0,
                        max_w: (gutter - 6.0).max(1.0),
                    }
                } else {
                    MarkerPos::RightAligned {
                        right: cx - 6.0,
                        min_x: x,
                    }
                };
                (marker, id, pos)
            };
            self.marker = Some(Marker {
                kind,
                style,
                pos,
                elem: lbl_elem,
                dir: list_dir,
            });
            if stacked_marker {
                self.place_marker()?;
                self.y -= self.body_lh();
            }
            self.set_item_pseudo(item, pseudo_before, pseudo_after);
            let body_result = self.tagged("LBody", |layout| match body {
                ListBody::Blocks(blocks) => layout.blocks(blocks, cx, cw, depth + 1),
                ListBody::Task {
                    rest_str,
                    rest_inlines,
                    is_plain,
                    tail,
                } => {
                    if !rest_str.is_empty() || !rest_inlines.is_empty() {
                        layout.task_first_block(
                            rest_str,
                            rest_inlines,
                            is_plain,
                            cx,
                            cw,
                            depth + 1,
                        )?;
                    }
                    layout.blocks(tail, cx, cw, depth + 1)
                }
            });
            self.clear_item_pseudo(item);
            body_result?;
            if self.marker.is_some() {
                self.place_marker()?;
                self.y -= self.body_lh();
            }
            self.tags.end();
            self.gap(item_gap);
            if li_pushed > 0 {
                self.mods
                    .truncate(self.mods.len().saturating_sub(li_pushed));
            }
        }
        self.tags.end();
        if list_pushed > 0 {
            self.mods
                .truncate(self.mods.len().saturating_sub(list_pushed));
        }
        self.list_depth -= 1;
        if !word {
            let gap = self.para_gap();
            self.gap(gap);
        }
        Ok(())
    }

    fn list_body_fit_height(
        &mut self,
        body: &ListBody<'d>,
        style: &RunStyle,
        id: StyleId,
        cw: f64,
        depth: usize,
    ) -> Result<(f64, bool)> {
        match body {
            ListBody::Blocks(blocks) => match blocks.first() {
                Some(first) => self.block_initial_fit_height(first, cw, 0.0, depth + 1),
                None => Ok((0.0, false)),
            },
            ListBody::Task {
                rest_str,
                rest_inlines,
                tail,
                ..
            } => {
                if !rest_str.is_empty() || !rest_inlines.is_empty() {
                    Ok((
                        self.task_first_fit_height(rest_str, rest_inlines, style, id, cw, 0.0)?,
                        false,
                    ))
                } else {
                    match tail.first() {
                        Some(first) => self.block_initial_fit_height(first, cw, 0.0, depth + 1),
                        None => Ok((0.0, false)),
                    }
                }
            }
        }
    }

    /// Moves the first line of the Word list paragraph `block` with the
    /// format `format` after its label. A tab after the label goes to the
    /// indent when the label ends before it, else to the next default tab
    /// stop.
    #[inline(never)]
    pub(super) fn label_indent(
        &mut self,
        format: Option<&mut BlockFormat>,
        block: &Block,
        style: &RunStyle,
    ) -> Result<()> {
        let (Some(format), Some(label)) = (format, self.s.source.label(block)) else {
            return Ok(());
        };
        let id = self.ts.intern(style)?;
        let end = format.first_line + self.ts.measure(&label.text, id);
        let tab = self.s.source.tab;
        format.first_line = match label.suffix {
            LabelSuffix::Space => end + self.ts.measure(" ", id),
            LabelSuffix::Nothing => end,
            _ if end < 0.0 => 0.0,
            _ => (((format.start + end) / tab).floor() + 1.0) * tab - format.start,
        };
        Ok(())
    }

    pub(super) fn task_first_block(
        &mut self,
        rest_str: &str,
        rest_inlines: &'d [Inline],
        is_plain: bool,
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.ctx.check_deadline()?;
        let (size, lh, align) = self.paragraph_metrics(None);
        if let Some(margin_top) = self.s.sheet.para.margin_top {
            self.gap(margin_top.resolve(size));
        }
        let gap = self.s.sheet.para.margin_bottom.map_or(
            if is_plain {
                size * 0.25
            } else {
                self.para_gap()
            },
            |margin| margin.resolve(size),
        );
        if depth > self.max_depth {
            let style = self.style(size);
            let mut pieces = Vec::new();
            if !rest_str.is_empty() {
                self.words(&mut pieces, rest_str, &style)?;
            }
            let text = stringify(rest_inlines);
            if !text.is_empty() {
                self.words(&mut pieces, &text, &style)?;
            }
            return self.tagged("P", |layout| {
                layout.paragraph(&pieces, x, w, size, lh, align, gap)
            });
        }
        if rest_str.is_empty()
            && let Some((attr, alt, target)) = single_image(rest_inlines)
            && self.figure_image(attr, alt, target, "", (x, w), depth)?
        {
            self.gap(gap);
            return Ok(());
        }
        let style = self.style(size);
        self.tagged("P", |layout| {
            let mut pieces = Vec::new();
            if !rest_str.is_empty() {
                layout.words(&mut pieces, rest_str, &style)?;
            }
            layout.inlines(rest_inlines, &style, 0, &mut pieces)?;
            layout.paragraph(&pieces, x, w, size, lh, align, gap)
        })
    }
}
