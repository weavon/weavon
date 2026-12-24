//! The bottom-up and top-down passes over lists of inlines and blocks.

use super::*;

/// One pass of a typewise walk over a list at `level`: first the children of
/// each element, then the element callback, then `Inlines` or `Blocks`.
pub(super) fn bottom_up<T: Item>(
    cx: &Cx,
    filter: &Filter,
    pass: Pass,
    items: &[T],
    level: usize,
) -> Peek<Option<Vec<T>>> {
    enter_level(cx, level)?;
    let mut edit = ListEdit::new(items);
    for (index, item) in items.iter().enumerate() {
        let walked = item.walk_children(
            cx,
            level + 1,
            &mut |c, l| bottom_up(cx, filter, pass, c, l),
            &mut |c, l| bottom_up(cx, filter, pass, c, l),
        )?;
        let current = walked.as_ref().unwrap_or(item);
        if pass == T::ELEMENT_PASS
            && let Some(function) = current.function(filter)
            && let Some(new) = splice(cx, function, current)?.0
        {
            check_items_at(cx, &new, level)?;
            edit.changed(index).extend(new);
        } else {
            edit.put(index, item, walked);
        }
    }
    if pass == T::LIST_PASS
        && let Some(function) = filter.function(T::LIST)
    {
        let list = edit.out.as_deref().unwrap_or(items);
        if let (Some(replaced), _) = apply_to_list(cx, function, list, level)? {
            return Ok(Some(replaced));
        }
    }
    Ok(edit.out)
}

/// A topdown walk over a list at `level`: `Inlines` or `Blocks`, then for
/// each element its callback and the walk of its children.
pub(super) fn top_down<T: Item>(
    cx: &Cx,
    filter: &Filter,
    items: &[T],
    level: usize,
) -> Peek<Option<Vec<T>>> {
    enter_level(cx, level)?;
    let mut replaced_list: Option<Vec<T>> = None;
    if let Some(function) = filter.function(T::LIST) {
        let (replaced, descend) = apply_to_list(cx, function, items, level)?;
        if !descend {
            return Ok(replaced);
        }
        replaced_list = replaced;
    }
    let active = replaced_list.as_deref().unwrap_or(items);
    let walk_children = |item: &T| {
        item.walk_children(
            cx,
            level + 1,
            &mut |c, l| top_down(cx, filter, c, l),
            &mut |c, l| top_down(cx, filter, c, l),
        )
    };
    let mut edit = ListEdit::new(active);
    for (index, item) in active.iter().enumerate() {
        let (spliced, descend) = match item.function(filter) {
            Some(function) => splice(cx, function, item)?,
            None => (None, true),
        };
        if let Some(mut new) = spliced {
            if descend {
                for item in &mut new {
                    if let Some(changed) = walk_children(item)? {
                        *item = changed;
                    }
                }
            }
            check_items_at(cx, &new, level)?;
            edit.changed(index).extend(new);
        } else {
            let walked = if descend { walk_children(item)? } else { None };
            if let Some(changed) = &walked {
                check_item_at(cx, changed.item_stats(), level)?;
            }
            edit.put(index, item, walked);
        }
    }
    let out = edit.out;
    Ok(out.or(replaced_list))
}
