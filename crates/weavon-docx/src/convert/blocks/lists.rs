use std::collections::HashMap;

use super::*;
use weavon_core::shared::{IntoText, text_from};

impl<'a, 'b> Converter<'a, 'b> {
    #[inline]
    pub(in crate::convert) fn para_list_info<'s, 'p>(
        &'s self,
        p: &'p ParsedPara,
    ) -> Option<(&'p str, i64, ResolvedListItem<'s>)> {
        if p.style_names.is_heading() {
            return None;
        }
        let num_pr = p.props.num_pr.as_ref()?;
        let resolved = self.numbering.resolve_full(
            &num_pr.num_id,
            num_pr.ilvl,
            self.context.compat_mode().is_native(),
        )?;
        Some((num_pr.num_id.as_str(), num_pr.ilvl, resolved))
    }

    pub(super) fn consume_list<'s>(
        &'s self,
        items: &mut [BodyItem],
        start_idx: usize,
        root: ListRoot<'_, 's>,
        counters: &mut ListCounters,
        list_depth: usize,
    ) -> Result<(Block, usize)> {
        let max_depth = self.context.limits.max_nesting_depth;
        if list_depth >= max_depth {
            return Err(Error::Parse(
                weavon_ast::join_text!(
                    "DOCX list nesting exceeded limit of ",
                    max_depth,
                    " levels"
                )
                .into_text(),
            )
            .into());
        }
        let ListRoot {
            num_id: root_num_id,
            ilvl: root_ilvl,
            resolved: root_resolved,
        } = root;
        let mut list_items: Vec<Vec<Block>> = Vec::new();
        let mut idx = start_idx;
        let root_kind = root_resolved.kind;
        let abstract_id = root_resolved.abstract_id;
        let effective_start = list_start_number(&root_resolved, root_ilvl, counters);

        let mut item_count = 0i64;
        // The left indent of the paragraph of the open item: its direct
        // indent, else the indent of its list level, else the indent of its
        // style. `None` (no indent) does not match an explicit zero.
        let mut item_indent = None;
        while idx < items.len() {
            let BodyItem::Para(p) = &mut items[idx] else {
                break;
            };
            let list_info = if idx == start_idx {
                Some((root_num_id, root_ilvl, root_resolved))
            } else {
                self.para_list_info(p)
            };
            if let Some((num_id, ilvl, resolved)) = list_info {
                let kind = resolved.kind;
                if ilvl < root_ilvl {
                    break;
                }
                if ilvl == root_ilvl {
                    let compatible = match (&root_kind, &kind) {
                        (ListKind::Bullet { checkbox: c1 }, ListKind::Bullet { checkbox: c2 }) => {
                            num_id == root_num_id || (c1.is_some() && c2.is_some())
                        }
                        (
                            ListKind::Ordered {
                                style: s1,
                                delim: d1,
                                ..
                            },
                            ListKind::Ordered {
                                style: s2,
                                delim: d2,
                                ..
                            },
                        ) => s1 == s2 && d1 == d2 && resolved.abstract_id == abstract_id,
                        _ => false,
                    };
                    if !compatible && idx > start_idx {
                        break;
                    }
                    counters.reset_deeper(root_ilvl);
                    list_items.push(self.list_item_entry(p, kind));
                    item_indent = p
                        .props
                        .direct_indent_left
                        .or(resolved.indent)
                        .or(p.props.indent_left);
                    item_count += 1;
                    idx += 1;
                } else {
                    let nested_num_id = text_from(num_id);
                    let nested_root = ListRoot {
                        num_id: &nested_num_id,
                        ilvl,
                        resolved,
                    };
                    let (nested, next_idx) =
                        self.consume_list(items, idx, nested_root, counters, list_depth + 1)?;
                    if let Some(last) = list_items.last_mut() {
                        last.push(nested);
                    } else {
                        list_items.push(vec![nested]);
                    }
                    idx = next_idx;
                }
            } else if !self.empty_paragraphs()
                && !p.rule
                && !p.has_extra_blocks()
                && !p.is_bibl_start
                && !is_source_code_style(&p.style_names)
                && p.inlines
                    .iter()
                    .all(|inline| is_space(inline) || matches!(inline, Inline::LineBreak))
            {
                idx += 1;
            } else if !p.inlines.is_empty()
                && is_list_continuation(p, root_ilvl, item_indent)
                && let Some(last) = list_items.last_mut()
            {
                // Continuation block inside a list item (deleted bullet,
                // dummy bullet, or follow-up whose direct or style indent is
                // the indent of the open item: an outer level takes the
                // indent of its own item).
                let open = OpenItem {
                    root_ilvl,
                    indent: item_indent,
                };
                if is_source_code_style(&p.style_names) && !p.style_names.is_blockquote() {
                    idx = self.emit_source_code_with(items, idx, Some(open), last);
                } else if p.style_names.is_blockquote() {
                    idx = self.emit_blockquote_with(items, idx, Some(open), last).0;
                } else {
                    continue_with_para(p, last);
                    idx += 1;
                }
            } else {
                break;
            }
        }

        let block = match root_kind {
            ListKind::Bullet { .. } => Block::BulletList(list_items),
            ListKind::Ordered { style, delim, .. } => {
                if item_count > 0 {
                    counters.record(
                        root_ilvl,
                        text_from(abstract_id),
                        effective_start + item_count - 1,
                    );
                }
                Block::ordered_list(
                    ListAttributes {
                        start: effective_start,
                        style,
                        delim,
                    },
                    list_items,
                )
            }
        };
        Ok((block, idx))
    }

    fn list_item_entry(&self, p: &mut ParsedPara, kind: ListKind) -> Vec<Block> {
        let mut inlines = std::mem::take(&mut p.inlines);
        if let ListKind::Bullet {
            checkbox: Some(box_sym),
        } = kind
        {
            let mut prefixed = vec![Inline::Str(box_sym.into_text()), Inline::Space];
            prefixed.extend(inlines);
            inlines = prefixed;
        }
        if !p.holds_moved_text {
            trim_para_edges_in_place(&mut inlines);
        }
        let mut entry = Vec::new();
        if !inlines.is_empty() || self.empty_paragraphs() {
            let block = if is_compact_style(&p.style_names) {
                Block::Plain(inlines)
            } else {
                Block::Para(inlines)
            };
            entry.push(match definition_class(&p.style_names) {
                Some(class) => definition_div(class, block),
                None => block,
            });
        }
        if p.rule {
            entry.push(Block::HorizontalRule);
        }
        entry.extend(p.take_extra_blocks());
        entry
    }
}

pub(super) struct ListRoot<'n, 's> {
    pub(super) num_id: &'n str,
    pub(super) ilvl: i64,
    pub(super) resolved: ResolvedListItem<'s>,
}

#[derive(Default)]
struct LevelCounters {
    index: HashMap<Text, usize>,
    values: Vec<i64>,
}

#[derive(Default)]
pub(in crate::convert) struct ListCounters {
    levels: Vec<(i64, LevelCounters)>,
}

impl ListCounters {
    pub(in crate::convert) fn reset_deeper(&mut self, level: i64) {
        while self.levels.last().is_some_and(|(n, _)| *n > level) {
            self.levels.pop();
        }
    }

    pub(in crate::convert) fn previous(&self, level: i64, id: &str) -> Option<i64> {
        let index = self.levels.binary_search_by_key(&level, |&(n, _)| n).ok()?;
        let counters = &self.levels.at(index).1;
        let &slot = counters.index.get(id)?;
        counters.values.get(slot).copied()
    }

    pub(in crate::convert) fn record(&mut self, level: i64, id: Text, value: i64) {
        let index = match self.levels.binary_search_by_key(&level, |&(n, _)| n) {
            Ok(index) => index,
            Err(index) => {
                self.levels
                    .insert_at(index, (level, LevelCounters::default()));
                index
            }
        };
        let counters = &mut self.levels.at_mut(index).1;
        if let Some(&slot) = counters.index.get(id.as_str()) {
            if let Some(existing) = counters.values.get_mut(slot) {
                *existing = value;
            }
        } else {
            let slot = counters.values.len();
            counters.values.push(value);
            counters.index.insert(id, slot);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct OpenItem {
    pub(super) root_ilvl: i64,
    pub(super) indent: Option<i64>,
}

fn list_start_number(resolved: &ResolvedListItem<'_>, ilvl: i64, counters: &ListCounters) -> i64 {
    match &resolved.kind {
        ListKind::Ordered { start, .. } => {
            if resolved.has_start_override {
                *start
            } else if let Some(prev) = counters.previous(ilvl, resolved.abstract_id) {
                prev + 1
            } else {
                *start
            }
        }
        ListKind::Bullet { .. } => 1,
    }
}

pub(super) fn is_list_continuation(
    p: &ParsedPara,
    root_ilvl: i64,
    item_indent: Option<i64>,
) -> bool {
    !p.style_names.is_heading()
        && (p
            .props
            .num_pr
            .as_ref()
            .is_some_and(|np| np.num_id == "0" || np.ilvl >= root_ilvl)
            || (p.props.indent_left.is_some() && p.props.indent_left == item_indent))
}

fn continue_with_para(p: &mut ParsedPara, last: &mut Vec<Block>) {
    let mut inlines = std::mem::take(&mut p.inlines);
    trim_para_edges_in_place(&mut inlines);
    let cont = if is_compact_style(&p.style_names) {
        Block::Plain(inlines)
    } else {
        Block::Para(inlines)
    };
    let cont = match definition_class(&p.style_names) {
        Some(class) => definition_div(class, cont),
        None => cont,
    };
    let rule = p.rule;
    let extra = p.take_extra_blocks();
    last.push(cont);
    if rule {
        last.push(Block::HorizontalRule);
    }
    last.extend(extra);
}

#[cfg(test)]
mod tests {
    use super::ListCounters;

    #[test]
    fn a_parent_resets_only_deeper_list_counters() {
        let mut counters = ListCounters::default();
        counters.record(i64::MAX, "child".into(), 3);
        counters.record(0, "first".into(), 4);
        counters.record(0, "second".into(), 7);
        counters.record(0, "first".into(), 5);
        counters.reset_deeper(i64::MAX);
        assert_eq!(counters.previous(i64::MAX, "child"), Some(3));

        counters.reset_deeper(0);
        assert_eq!(counters.previous(i64::MAX, "child"), None);
        assert_eq!(counters.previous(0, "first"), Some(5));
        assert_eq!(counters.previous(0, "second"), Some(7));
    }

    #[test]
    fn list_counters_track_many_abstract_ids_and_overwrites() {
        let mut counters = ListCounters::default();
        for i in 0..256i64 {
            let id = format!("abs-{i}").into();
            counters.record(0, id, i * 2);
        }
        for i in (0..256i64).step_by(3) {
            let id = format!("abs-{i}").into();
            counters.record(0, id, i * 10 + 1);
        }
        for i in 0..256i64 {
            let id = format!("abs-{i}");
            let expected = if i % 3 == 0 { i * 10 + 1 } else { i * 2 };
            assert_eq!(counters.previous(0, &id), Some(expected));
        }
        assert_eq!(counters.previous(0, "absent"), None);
    }
}
