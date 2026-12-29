//! The bottom-up and top-down passes over lists of inlines and blocks.

use super::*;

impl Walk<'_> {
    /// One pass of a typewise walk over a list at `level`: first the children of
    /// each element, then the element callback, then `Inlines` or `Blocks`.
    pub(super) fn bottom_up(
        &self,
        pass: Pass,
        list: List,
        items: &[Node],
        level: usize,
    ) -> Peek<Option<Vec<Node>>> {
        let Walk { cx, filter, .. } = *self;
        let (element_pass, list_pass) = match list {
            List::Inlines => (Pass::InlineElements, Pass::InlineLists),
            List::Blocks => (Pass::BlockElements, Pass::BlockLists),
        };
        enter_level(cx, level)?;
        let mut edit = ListEdit::new(items);
        for (index, item) in items.iter().enumerate() {
            let walked = self.node(item, level + 1)?;
            let current = walked.as_ref().unwrap_or(item);
            if pass == element_pass
                && let Some(function) = filter.for_element(list, current)
                && let Some(new) = splice(cx, list, function, current)?.0
            {
                check_items_at(cx, &new, level)?;
                edit.changed(index).extend(new);
            } else {
                edit.put(index, item, walked);
            }
        }
        if pass == list_pass
            && let Some(function) = filter.for_list(list)
        {
            let current = edit.out.as_deref().unwrap_or(items);
            if let (Some(replaced), _) = apply_to_list(cx, list, function, current, level)? {
                return Ok(Some(replaced));
            }
        }
        Ok(edit.out)
    }

    /// A topdown walk over a list at `level`: `Inlines` or `Blocks`, then for
    /// each element its callback and the walk of its children.
    pub(super) fn top_down(
        &self,
        list: List,
        items: &[Node],
        level: usize,
    ) -> Peek<Option<Vec<Node>>> {
        let Walk { cx, filter, .. } = *self;
        enter_level(cx, level)?;
        let mut replaced_list: Option<Vec<Node>> = None;
        if let Some(function) = filter.for_list(list) {
            let (replaced, descend) = apply_to_list(cx, list, function, items, level)?;
            if !descend {
                return Ok(replaced);
            }
            replaced_list = replaced;
        }
        let active = replaced_list.as_deref().unwrap_or(items);
        let mut edit = ListEdit::new(active);
        for (index, item) in active.iter().enumerate() {
            let (spliced, descend) = match filter.for_element(list, item) {
                Some(function) => splice(cx, list, function, item)?,
                None => (None, true),
            };
            if let Some(mut new) = spliced {
                if descend {
                    for item in &mut new {
                        if let Some(changed) = self.node(item, level + 1)? {
                            *item = changed;
                        }
                    }
                }
                check_items_at(cx, &new, level)?;
                edit.changed(index).extend(new);
            } else {
                let walked = if descend {
                    self.node(item, level + 1)?
                } else {
                    None
                };
                if let Some(changed) = &walked {
                    check_height(cx, level, changed.stats())?;
                    cx.check_stats(changed.stats())?;
                }
                edit.put(index, item, walked);
            }
        }
        let out = edit.out;
        Ok(out.or(replaced_list))
    }
}
