use super::*;

pub(super) fn parse_column_width(value: &str) -> Option<Size> {
    let lower = value.trim().to_ascii_lowercase();
    if lower == "auto" {
        return Some(Size::Points(0.0));
    }
    if lower.ends_with('%') {
        return None;
    }
    match size(&lower)? {
        Size::Points(points) if points > 0.0 => Some(Size::Points(points)),
        Size::Relative(factor) if factor > 0.0 => Some(Size::Relative(factor)),
        _ => None,
    }
}

pub(super) fn parse_column_count(value: &str) -> Option<usize> {
    let count: usize = value.trim().parse().ok()?;
    (count > 0).then(|| count.min(MAX_COLUMNS))
}

/// Parses `columns: <column-width> || <column-count>`.
fn parse_columns(value: &str) -> Option<(Option<usize>, Option<Size>)> {
    let mut count = None;
    let mut width = None;
    let mut any = false;
    for part in value.split_whitespace() {
        if part.parse::<usize>().is_ok() {
            if count.is_some() {
                return None;
            }
            count = Some(parse_column_count(part)?);
            any = true;
        } else {
            let w = parse_column_width(part)?;
            if width.is_some() {
                return None;
            }
            width = Some(w);
            any = true;
        }
    }
    any.then_some((count, width))
}

pub(super) fn set_columns(
    value: &str,
    count: &mut Option<usize>,
    width: &mut Option<Size>,
) -> bool {
    let Some((new_count, new_width)) = parse_columns(value) else {
        return false;
    };
    *count = new_count;
    *width = new_width;
    true
}

pub(super) fn parse_column_span(value: &str) -> Option<bool> {
    weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
        "all" => Some(true),
        "none" => Some(false),
        _ => None,
    }
}

pub(super) fn parse_border_collapse(value: &str) -> Option<bool> {
    weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
        "collapse" => Some(true),
        "separate" => Some(false),
        _ => None,
    }
}

pub(super) fn parse_order(value: &str) -> Option<i32> {
    let order: i64 = value.trim().parse().ok()?;
    Some(order.clamp(-1_000_000, 1_000_000) as i32)
}

pub(super) fn parse_align_self(value: &str) -> Option<Option<AlignItems>> {
    let lower = value.trim().to_ascii_lowercase();
    if lower == "auto" {
        return Some(None);
    }
    flex_align_item(&lower).map(Some)
}

pub(super) fn flex_align_item(lower: &str) -> Option<AlignItems> {
    const ALL: [AlignItems; 6] = [
        AlignItems::Stretch,
        AlignItems::FlexStart,
        AlignItems::FlexStart,
        AlignItems::FlexEnd,
        AlignItems::FlexEnd,
        AlignItems::Center,
    ];
    crate::cold_tables::word_index(crate::cold_tables::CSS_FLEX_ALIGN, lower)
        .and_then(|i| ALL.get(i).copied())
}

pub(super) fn parse_align_content(value: &str) -> Option<AlignContent> {
    let lower = value.trim().to_ascii_lowercase();
    const ALL: [AlignContent; 9] = [
        AlignContent::Stretch,
        AlignContent::FlexStart,
        AlignContent::FlexStart,
        AlignContent::FlexEnd,
        AlignContent::FlexEnd,
        AlignContent::Center,
        AlignContent::SpaceBetween,
        AlignContent::SpaceAround,
        AlignContent::SpaceEvenly,
    ];
    crate::cold_tables::word_index(crate::cold_tables::CSS_ALIGN_CONTENT, &lower)
        .and_then(|i| ALL.get(i).copied())
}
