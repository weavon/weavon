use super::box_rule::BorderEdge;
use super::notes::{Notes, has_var, set};
use super::*;

pub(super) fn apply_four_sides(
    name: &str,
    value: &str,
    prefix: &str,
    sides: &mut [Option<f64>; 4],
) -> Option<bool> {
    let rest = name.strip_prefix(prefix)?;
    if rest.is_empty() {
        return Some(if let Some(vals) = parse_padding_value(value) {
            *sides = vals.map(Some);
            true
        } else {
            false
        });
    }
    let idx = match rest {
        "-top" => 0,
        "-right" => 1,
        "-bottom" => 2,
        "-left" => 3,
        _ => return None,
    };
    Some(set(&mut sides[idx], parse_non_neg_pts(value)))
}

pub(super) fn parse_display(lower: &str) -> Option<Display> {
    match crate::cold_tables::word_index(crate::cold_tables::CSS_DISPLAY, lower)? {
        0 | 1 => Some(Display::Flex),
        2..=4 => Some(Display::Block),
        5 => Some(Display::None),
        _ => None,
    }
}

/// Parses a CSS or HTML `direction` value (`rtl` or `ltr`).
pub fn parse_direction(value: &str) -> Option<Direction> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("rtl") {
        Some(Direction::Rtl)
    } else if trimmed.eq_ignore_ascii_case("ltr") {
        Some(Direction::Ltr)
    } else {
        None
    }
}

/// Applies box, flex, visual, and break declarations into a [`BoxRule`].
pub(crate) fn parse_box_declarations(decls: &[(String, String)], out: &mut BoxRule) {
    let mut notes = Notes::silent();
    parse_box_declarations_with(decls, out, &mut notes, "");
}

#[inline(never)]
pub(super) fn parse_box_declarations_with(
    decls: &[(String, String)],
    out: &mut BoxRule,
    notes: &mut Notes,
    label: &str,
) {
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        if notes.capturing() && has_var(value) {
            notes.value(label, name, value);
        }
        let ok = if let Some(ok) = apply_four_sides(name, value, "padding", &mut out.pad) {
            ok
        } else if name == "border"
            || (name.starts_with("border-") && name != "border-radius" && name != "border-collapse")
        {
            apply_border_property(name, value, &lower, &mut out.borders, notes, label);
            true
        } else {
            match CssProp::parse(name) {
                Some(
                    prop @ (CssProp::Display
                    | CssProp::FlexDirection
                    | CssProp::FlexWrap
                    | CssProp::FlexFlow
                    | CssProp::JustifyContent
                    | CssProp::AlignItems
                    | CssProp::AlignSelf
                    | CssProp::AlignContent
                    | CssProp::Order
                    | CssProp::Flex
                    | CssProp::FlexGrow
                    | CssProp::FlexShrink
                    | CssProp::FlexBasis),
                ) => apply_flex_property(prop, value, &lower, out),
                Some(CssProp::Direction) => set(&mut out.direction, parse_direction(value)),
                Some(CssProp::Page) => set(&mut out.page, parse_page_name(value)),
                Some(CssProp::Columns) => {
                    set_columns(value, &mut out.columns, &mut out.column_width)
                }
                Some(CssProp::ColumnCount) => set(&mut out.columns, parse_column_count(value)),
                Some(CssProp::ColumnWidth) => set(&mut out.column_width, parse_column_width(value)),
                Some(CssProp::ColumnSpan) => set(&mut out.column_span, parse_column_span(value)),
                Some(CssProp::BorderCollapse) => {
                    set(&mut out.border_collapse, parse_border_collapse(value))
                }
                Some(CssProp::ColumnFill) => set(&mut out.balance, column_fill(value)),
                Some(CssProp::ColumnRule) => set(&mut out.column_rule, border_edge(value)),
                Some(CssProp::Gap) => {
                    if let Some([row, column]) = Gap::parse_pair(value) {
                        out.row_gap = Some(row);
                        out.column_gap = Some(column);
                        true
                    } else {
                        false
                    }
                }
                Some(CssProp::ColumnGap) => set(&mut out.column_gap, Gap::parse(value)),
                Some(CssProp::RowGap) => set(&mut out.row_gap, Gap::parse(value)),
                Some(CssProp::Width) => set(&mut out.width, parse_flex_basis(value)),
                Some(CssProp::MinWidth) => set(&mut out.min_width, parse_non_neg_pts(value)),
                Some(CssProp::VerticalAlign) => {
                    set(&mut out.vertical_align, VerticalAlign::parse(value))
                }
                Some(CssProp::Background) => set(&mut out.fill, parse_background_shorthand(value)),
                Some(CssProp::BackgroundColor) => set(&mut out.fill, parse_background_color(value)),
                Some(CssProp::BorderRadius) => {
                    let pts = value.split_whitespace().next().and_then(parse_non_neg_pts);
                    set(&mut out.border_radius, pts.map(|v| v.clamp(0., 36.)))
                }
                Some(CssProp::Margin) => {
                    let (top, bottom) = margin_ends(value, Gap::parse);
                    set(&mut out.margin_top, top) & set(&mut out.margin_bottom, bottom)
                }
                Some(CssProp::MarginTop) => set(&mut out.margin_top, Gap::parse(value)),
                Some(CssProp::MarginBottom) => set(&mut out.margin_bottom, Gap::parse(value)),
                Some(CssProp::FontSize) => set(&mut out.font_size, size(value)),
                Some(CssProp::LineHeight) => set(&mut out.line_height, line_height(value)),
                Some(CssProp::TextAlign) => set(&mut out.text_align, Align::parse(value)),
                Some(CssProp::Color) => set(&mut out.color, parse_color(value)),
                Some(CssProp::FontWeight) => set(&mut out.bold, is_bold(&lower)),
                Some(CssProp::FontStyle) => set(&mut out.italic, is_slanted(&lower)),
                Some(CssProp::FontFamily) => set(&mut out.family, FontFamily::parse(value)),
                Some(CssProp::TextDecoration) => {
                    out.underline |= lower.contains("underline");
                    out.strike |= lower.contains("line-through");
                    true
                }
                Some(CssProp::BreakBefore) => set(&mut out.break_before, parse_break_before(value)),
                Some(CssProp::BreakInside) => set(&mut out.break_inside, parse_break_inside(value)),
                Some(CssProp::BreakAfter) => set(&mut out.break_after, parse_break_after(value)),
                Some(CssProp::Float) => set(&mut out.float, parse_page_float(&lower)),
                Some(CssProp::StringSet) => set(&mut out.string_set, parse_string_sets(value)),
                _ => {
                    notes.property(label, name, value);
                    true
                }
            }
        };
        if !ok {
            notes.value(label, name, value);
        }
    }
}

#[inline(never)]
fn apply_flex_property(prop: CssProp, value: &str, lower: &str, out: &mut BoxRule) -> bool {
    match prop {
        CssProp::Display => set(&mut out.display, parse_display(lower)),
        CssProp::FlexDirection => set(
            &mut out.flex_direction,
            match lower {
                "row" => Some(FlexDirection::Row),
                "row-reverse" => Some(FlexDirection::RowReverse),
                "column" => Some(FlexDirection::Column),
                "column-reverse" => Some(FlexDirection::ColumnReverse),
                _ => None,
            },
        ),
        CssProp::FlexWrap => set(
            &mut out.flex_wrap,
            match lower {
                "wrap" => Some(FlexWrap::Wrap),
                "nowrap" => Some(FlexWrap::Nowrap),
                _ => None,
            },
        ),
        CssProp::FlexFlow => {
            let mut ok = !lower.trim().is_empty();
            for tok in lower.split_whitespace() {
                match tok {
                    "row" => out.flex_direction = Some(FlexDirection::Row),
                    "row-reverse" => out.flex_direction = Some(FlexDirection::RowReverse),
                    "column" => out.flex_direction = Some(FlexDirection::Column),
                    "column-reverse" => out.flex_direction = Some(FlexDirection::ColumnReverse),
                    "wrap" => out.flex_wrap = Some(FlexWrap::Wrap),
                    "nowrap" => out.flex_wrap = Some(FlexWrap::Nowrap),
                    _ => ok = false,
                }
            }
            ok
        }
        CssProp::JustifyContent => {
            const ALL: [JustifyContent; 10] = [
                JustifyContent::FlexStart,
                JustifyContent::FlexStart,
                JustifyContent::FlexStart,
                JustifyContent::Center,
                JustifyContent::FlexEnd,
                JustifyContent::FlexEnd,
                JustifyContent::FlexEnd,
                JustifyContent::SpaceBetween,
                JustifyContent::SpaceAround,
                JustifyContent::SpaceEvenly,
            ];
            set(
                &mut out.justify_content,
                crate::cold_tables::word_index(crate::cold_tables::CSS_FLEX_JUSTIFY, lower)
                    .and_then(|i| ALL.get(i).copied()),
            )
        }
        CssProp::AlignItems => set(&mut out.align_items, flex_align_item(lower)),
        CssProp::AlignSelf => set(&mut out.align_self, parse_align_self(lower)),
        CssProp::AlignContent => set(&mut out.align_content, parse_align_content(lower)),
        CssProp::Order => set(&mut out.order, parse_order(value)),
        CssProp::Flex => apply_flex_shorthand(value, out),
        CssProp::FlexGrow => set(&mut out.flex_grow, flex_factor(lower)),
        CssProp::FlexShrink => set(&mut out.flex_shrink, flex_factor(lower)),
        CssProp::FlexBasis => set(&mut out.flex_basis, parse_flex_basis(value)),
        _ => true,
    }
}

fn flex_factor(value: &str) -> Option<f64> {
    let factor: f64 = value.parse().ok()?;
    (factor.is_finite() && factor >= 0.0).then(|| factor.min(MAX_FLEX_FACTOR))
}

pub(super) fn border_edge(value: &str) -> Option<BorderEdge> {
    let parsed = parse_border_value(value)?;
    let (color, width) = parsed.unwrap_or((None, 0.75));
    Some(BorderEdge {
        style: Some(parsed.is_some()),
        color: Some(color),
        width: Some(width),
    })
}

#[inline(never)]
pub(super) fn apply_border_property(
    property: &str,
    value: &str,
    lower: &str,
    borders: &mut [BorderEdge; 4],
    notes: &mut Notes,
    label: &str,
) {
    let name = property.strip_prefix("border").unwrap_or_default();
    let of_side = ["-top", "-right", "-bottom", "-left"]
        .iter()
        .zip(borders.iter_mut())
        .find_map(|(side, edge)| Some((name.strip_prefix(side)?, edge)));
    let (part, edges) = match of_side {
        Some((part, edge)) => (part, std::slice::from_mut(edge)),
        None => (name, &mut borders[..]),
    };
    let mut change = BorderEdge::default();
    weavon_ast::match_name! { part,
        "" => {
            let Some(border) = border_edge(value) else {
                notes.value(label, property, value);
                return;
            };
            change = border;
        },
        "-color" => {
            change.color = parse_color(value).map(Some);
            if change.color.is_none() {
                notes.value(label, property, value);
            }
        },
        "-width" => {
            let widths = if edges.len() == 1 {
                parse_non_neg_pts(value).map(|width| [width; 4])
            } else {
                parse_four_values(value, parse_non_neg_pts)
            };
            if widths.is_none() {
                notes.value(label, property, value);
            }
            for (edge, width) in edges.iter_mut().zip(widths.into_iter().flatten()) {
                edge.width = Some(if width == 0.0 {
                    0.0
                } else {
                    width.clamp(0.25, 6.0)
                });
            }
        },
        "-style" => {
            change.style = if matches!(lower, "none" | "hidden") {
                Some(false)
            } else {
                crate::cold_tables::has_word(crate::cold_tables::CSS_BORDER_STYLES, lower)
                    .then_some(true)
            };
            if change.style.is_none() {
                notes.value(label, property, value);
            }
        },
        _ => {
            notes.property(label, property, value);
        },
    }
    for edge in edges {
        edge.merge(&change);
    }
}

pub(super) fn parse_four_values(value: &str, parse: fn(&str) -> Option<f64>) -> Option<[f64; 4]> {
    let mut tokens = value.split_whitespace();
    let first = parse(tokens.next()?)?;
    let second = match tokens.next() {
        Some(token) => parse(token)?,
        None => return Some([first, first, first, first]),
    };
    let third = match tokens.next() {
        Some(token) => parse(token)?,
        None => return Some([first, second, first, second]),
    };
    let fourth = match tokens.next() {
        Some(token) => parse(token)?,
        None => return Some([first, second, third, second]),
    };
    if tokens.next().is_some() {
        return None;
    }
    Some([first, second, third, fourth])
}

pub(super) fn apply_flex_shorthand(value: &str, out: &mut BoxRule) -> bool {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    let keyword = weavon_ast::match_name! { lower.as_str(),
        "none" => Some((0.0, 0.0)),
        "auto" => Some((1.0, 1.0)),
        "initial" => Some((0.0, 1.0)),
        _ => None,
    };
    let (grow, shrink, basis) = if let Some((grow, shrink)) = keyword {
        (grow, shrink, FlexBasis::Auto)
    } else {
        let mut nums = Vec::new();
        let mut basis: Option<FlexBasis> = None;
        for tok in split_tokens(trimmed) {
            if nums.len() < 2
                && let Some(n) = flex_factor(tok)
            {
                nums.push(n);
            } else if let Some(b) = parse_flex_basis(tok) {
                basis = Some(b);
            }
        }
        if nums.is_empty() && basis.is_none() {
            return false;
        }
        (
            nums.first().copied().unwrap_or(1.0),
            nums.get(1).copied().unwrap_or(1.0),
            basis.unwrap_or(FlexBasis::Percent(0.0)),
        )
    };
    out.flex_grow = Some(grow);
    out.flex_shrink = Some(shrink);
    out.flex_basis = Some(basis);
    true
}

/// Parses `auto`, `<length>`, `<percent>`, or `calc(<percent> +/- <length>)`.
pub(crate) fn parse_flex_basis(value: &str) -> Option<FlexBasis> {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower == "auto" {
        return Some(FlexBasis::Auto);
    }
    if let Some(inner) = lower
        .strip_prefix("calc(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_calc_basis(inner);
    }
    if let Some(pct) = lower.strip_suffix('%') {
        let p: f64 = pct.trim().parse().ok()?;
        return (p.is_finite() && p >= 0.0).then_some(FlexBasis::Percent(p / 100.0));
    }
    parse_non_neg_pts(&lower).map(FlexBasis::Points)
}

pub(super) fn parse_calc_basis(inner: &str) -> Option<FlexBasis> {
    let tokens: Vec<&str> = inner.split_whitespace().collect();
    let [t0, t1, t2] = tokens.as_slice() else {
        return None;
    };
    let sign = match *t1 {
        "+" => 1.0,
        "-" => -1.0,
        _ => return None,
    };
    let pct = t0
        .strip_suffix('%')?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)?;
    let offset = parse_non_neg_pts(t2)?;
    Some(FlexBasis::Calc {
        percent: pct / 100.0,
        offset_pt: sign * offset,
    })
}

fn parse_page_float(lower: &str) -> Option<PageFloat> {
    match lower {
        "none" => Some(PageFloat::None),
        "top" => Some(PageFloat::Top),
        "bottom" => Some(PageFloat::Bottom),
        _ => None,
    }
}

pub(super) fn parse_break_before(value: &str) -> Option<BreakBefore> {
    match crate::cold_tables::trimmed_word_index(crate::cold_tables::CSS_BREAK, value)? {
        0 => Some(BreakBefore::Auto),
        1 | 2 => Some(BreakBefore::Page),
        3 | 4 => Some(BreakBefore::Left),
        5 | 6 => Some(BreakBefore::Right),
        _ => None,
    }
}

pub(super) fn parse_break_inside(value: &str) -> Option<BreakInside> {
    match crate::cold_tables::trimmed_word_index(crate::cold_tables::CSS_BREAK, value)? {
        0 => Some(BreakInside::Auto),
        7 | 8 => Some(BreakInside::Avoid),
        _ => None,
    }
}

pub(super) fn parse_break_after(value: &str) -> Option<BreakAfter> {
    match crate::cold_tables::trimmed_word_index(crate::cold_tables::CSS_BREAK, value)? {
        0 => Some(BreakAfter::Auto),
        1 | 2 => Some(BreakAfter::Page),
        7 | 8 => Some(BreakAfter::Avoid),
        _ => None,
    }
}

pub(super) fn parse_border_value(value: &str) -> Option<Option<(Option<Rgb>, f64)>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if weavon_ast::is_name!(lower.as_str(), "none" | "hidden" | "false") {
        return Some(None);
    }
    if matches!(lower.as_str(), "true" | "yes") {
        return Some(Some((None, 0.75)));
    }
    let mut width: Option<f64> = None;
    let mut color: Option<Rgb> = None;
    let mut saw_style = false;
    for tok in split_tokens(trimmed) {
        let lower_tok = tok.to_ascii_lowercase();
        if matches!(lower_tok.as_str(), "none" | "hidden") {
            return Some(None);
        }
        if crate::cold_tables::has_word(crate::cold_tables::CSS_BORDER_STYLES, &lower_tok) {
            saw_style = true;
            continue;
        }
        weavon_ast::match_name! { lower_tok.as_str(),
            "thin" => {
                width = Some(0.5);
                continue;
            },
            "medium" => {
                width = Some(1.0);
                continue;
            },
            "thick" => {
                width = Some(2.0);
                continue;
            },
            _ => {}
        }
        if let Some(pts) = parse_non_neg_pts(tok) {
            width = Some(pts);
            continue;
        }
        if let Some(rgb) = parse_color(tok) {
            color = Some(rgb);
        }
    }
    if width == Some(0.0) {
        return Some(None);
    }
    if width.is_none() && color.is_none() && !saw_style {
        return None;
    }
    let w = width.unwrap_or(0.75).clamp(0.25, 6.0);
    Some(Some((color, w)))
}

pub(crate) fn parse_padding_value(value: &str) -> Option<[f64; 4]> {
    parse_four_values(value, parse_non_neg_pts)
}

pub(super) fn parse_hanging_punctuation(value: &str) -> Option<bool> {
    let lower = value.trim().to_ascii_lowercase();
    if matches!(
        crate::cold_tables::word_index(crate::cold_tables::CSS_HANGING_PUNCT, &lower),
        Some(0..=2)
    ) {
        return Some(false);
    }
    lower
        .split_whitespace()
        .any(|tok| {
            matches!(
                crate::cold_tables::word_index(crate::cold_tables::CSS_HANGING_PUNCT, tok),
                Some(3..)
            )
        })
        .then_some(true)
}

/// Reads a flag such as `true`, `on` or `none`. Returns `None` for other text.
pub fn parse_bool_flag(value: &str) -> Option<bool> {
    crate::cold_tables::trimmed_word_index(crate::cold_tables::CSS_BOOL_FLAG, value).map(|i| i < 5)
}
