use super::box_rule::BorderEdge;
use super::notes::{Notes, assign, has_var};
use super::*;

/// Parses a CSS or HTML `direction` value (`rtl` or `ltr`).
pub fn parse_direction(value: &str) -> Option<Direction> {
    match value.trim().to_ascii_lowercase().as_str() {
        "rtl" => Some(Direction::Rtl),
        "ltr" => Some(Direction::Ltr),
        _ => None,
    }
}

/// Applies box, flex, visual, and break declarations into a [`BoxRule`].
pub(crate) fn parse_box_declarations(decls: &[(String, String)], out: &mut BoxRule) {
    let mut notes = Notes::silent();
    parse_box_declarations_with(decls, out, &mut notes, "");
}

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
        weavon_ast::match_name! { name.as_str(),
            "display" | "flex-direction" | "flex-wrap" | "flex-flow" | "justify-content"
            | "align-items" | "flex" | "flex-grow" | "flex-shrink" | "flex-basis" => {
                apply_flex_property(name, value, &lower, out, notes, label);
            },
            "direction" => assign(
                notes,
                label,
                name,
                value,
                &mut out.direction,
                parse_direction(value),
            ),
            "page" => assign(notes, label, name, value, &mut out.page, parse_page_name(value)),
            "columns" | "column-count" => {
                assign(notes, label, name, value, &mut out.columns, column_count(value));
                if column_ignored(value) {
                    notes.value(label, name, value);
                }
            },
            "column-fill" => assign(notes, label, name, value, &mut out.balance, column_fill(value)),
            "column-rule" => assign(
                notes,
                label,
                name,
                value,
                &mut out.column_rule,
                border_edge(value),
            ),
            "gap" | "grid-gap" => {
                if let Some([row, column]) = Gap::parse_pair(value) {
                    out.row_gap = Some(row);
                    out.column_gap = Some(column);
                } else {
                    notes.value(label, name, value);
                }
            },
            "column-gap" => assign(notes, label, name, value, &mut out.column_gap, Gap::parse(value)),
            "row-gap" => assign(notes, label, name, value, &mut out.row_gap, Gap::parse(value)),
            "width" => {
                if let Some(basis) = parse_flex_basis(value) {
                    out.width = Some(basis);
                } else {
                    notes.value(label, name, value);
                }
            },
            "min-width" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.min_width = Some(pts);
                } else {
                    notes.value(label, name, value);
                }
            },
            "vertical-align" => assign(
                notes,
                label,
                name,
                value,
                &mut out.vertical_align,
                VerticalAlign::parse(value),
            ),
            "background" => {
                if let Some(color) = parse_background_shorthand(value) {
                    out.fill = Some(color);
                } else {
                    notes.value(label, name, value);
                }
            },
            "background-color" => {
                if let Some(color) = parse_background_color(value) {
                    out.fill = Some(color);
                } else {
                    notes.value(label, name, value);
                }
            },
            "border" | "border-color" | "border-width" | "border-style" | "border-radius"
            | "border-top" | "border-right" | "border-bottom" | "border-left" | "border-top-color"
            | "border-right-color" | "border-bottom-color" | "border-left-color"
            | "border-top-width" | "border-right-width" | "border-bottom-width"
            | "border-left-width" | "border-top-style" | "border-right-style"
            | "border-bottom-style" | "border-left-style" => {
                apply_border_property(name, value, &lower, out, notes, label);
            },
            "padding" => {
                if let Some([top, right, bottom, left]) = parse_padding_value(value) {
                    out.pad_top = Some(top);
                    out.pad_right = Some(right);
                    out.pad_bottom = Some(bottom);
                    out.pad_left = Some(left);
                } else {
                    notes.value(label, name, value);
                }
            },
            "padding-top" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.pad_top = Some(pts);
                } else {
                    notes.value(label, name, value);
                }
            },
            "padding-bottom" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.pad_bottom = Some(pts);
                } else {
                    notes.value(label, name, value);
                }
            },
            "padding-left" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.pad_left = Some(pts);
                } else {
                    notes.value(label, name, value);
                }
            },
            "padding-right" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.pad_right = Some(pts);
                } else {
                    notes.value(label, name, value);
                }
            },
            "margin" => {
                let (top, bottom) = margin_ends(value);
                assign(notes, label, name, value, &mut out.margin_top, top);
                assign(notes, label, name, value, &mut out.margin_bottom, bottom);
            },
            "margin-top" => assign(notes, label, name, value, &mut out.margin_top, size(value)),
            "margin-bottom" => assign(notes, label, name, value, &mut out.margin_bottom, size(value)),
            "font-size" => assign(notes, label, name, value, &mut out.font_size, size(value)),
            "line-height" => assign(notes, label, name, value, &mut out.line_height, line_height(value)),
            "text-align" => assign(notes, label, name, value, &mut out.text_align, Align::parse(value)),
            "color" => assign(notes, label, name, value, &mut out.color, parse_color(value)),
            "font-weight" => assign(notes, label, name, value, &mut out.bold, is_bold(&lower)),
            "font-style" => assign(notes, label, name, value, &mut out.italic, is_slanted(&lower)),
            "font-family" => assign(
                notes,
                label,
                name,
                value,
                &mut out.family,
                FontFamily::parse(value),
            ),
            "text-decoration" | "text-decoration-line" => {
                out.underline |= lower.contains("underline");
                out.strike |= lower.contains("line-through");
            },
            "break-before" | "page-break-before" => assign(
                notes,
                label,
                name,
                value,
                &mut out.break_before,
                parse_break_before(value),
            ),
            "break-inside" | "page-break-inside" => assign(
                notes,
                label,
                name,
                value,
                &mut out.break_inside,
                parse_break_inside(value),
            ),
            "break-after" | "page-break-after" => assign(
                notes,
                label,
                name,
                value,
                &mut out.break_after,
                parse_break_after(value),
            ),
            "float" => assign(notes, label, name, value, &mut out.float, parse_page_float(&lower)),
            "string-set" => assign(
                notes,
                label,
                name,
                value,
                &mut out.string_set,
                parse_string_set(value),
            ),
            _ => notes.property(label, name, value),
        }
    }
}

fn apply_flex_property(
    name: &str,
    value: &str,
    lower: &str,
    out: &mut BoxRule,
    notes: &mut Notes,
    label: &str,
) {
    weavon_ast::match_name! { name,
        "display" => weavon_ast::match_name! { lower,
            "flex" | "inline-flex" => out.display = Some(Display::Flex),
            "block" | "inline" | "inline-block" => out.display = Some(Display::Block),
            "none" => out.display = Some(Display::None),
            _ => notes.value(label, name, value),
        },
        "flex-direction" => match lower {
            "row" => out.flex_direction = Some(FlexDirection::Row),
            "column" => out.flex_direction = Some(FlexDirection::Column),
            _ => notes.value(label, name, value),
        },
        "flex-wrap" => match lower {
            "wrap" => out.flex_wrap = Some(FlexWrap::Wrap),
            "nowrap" => out.flex_wrap = Some(FlexWrap::Nowrap),
            _ => notes.value(label, name, value),
        },
        "flex-flow" => {
            if lower.trim().is_empty() {
                notes.value(label, name, value);
            }
            for tok in lower.split_whitespace() {
                weavon_ast::match_name! { tok,
                    "row" => out.flex_direction = Some(FlexDirection::Row),
                    "column" => out.flex_direction = Some(FlexDirection::Column),
                    "wrap" => out.flex_wrap = Some(FlexWrap::Wrap),
                    "nowrap" => out.flex_wrap = Some(FlexWrap::Nowrap),
                    _ => notes.value(label, name, value),
                }
            }
        },
        "justify-content" => weavon_ast::match_name! { lower,
            "flex-start" | "start" | "left" => {
                out.justify_content = Some(JustifyContent::FlexStart);
            },
            "center" => out.justify_content = Some(JustifyContent::Center),
            "flex-end" | "end" | "right" => {
                out.justify_content = Some(JustifyContent::FlexEnd);
            },
            "space-between" => out.justify_content = Some(JustifyContent::SpaceBetween),
            "space-around" => out.justify_content = Some(JustifyContent::SpaceAround),
            "space-evenly" => out.justify_content = Some(JustifyContent::SpaceEvenly),
            _ => notes.value(label, name, value),
        },
        "align-items" => weavon_ast::match_name! { lower,
            "stretch" => out.align_items = Some(AlignItems::Stretch),
            "flex-start" | "start" => out.align_items = Some(AlignItems::FlexStart),
            "flex-end" | "end" => out.align_items = Some(AlignItems::FlexEnd),
            "center" => out.align_items = Some(AlignItems::Center),
            _ => notes.value(label, name, value),
        },
        "flex" => {
            if !apply_flex_shorthand(value, out) {
                notes.value(label, name, value);
            }
        },
        "flex-grow" => assign(
            notes,
            label,
            name,
            value,
            &mut out.flex_grow,
            flex_factor(lower),
        ),
        "flex-shrink" => assign(
            notes,
            label,
            name,
            value,
            &mut out.flex_shrink,
            flex_factor(lower),
        ),
        "flex-basis" => {
            if let Some(basis) = parse_flex_basis(value) {
                out.flex_basis = Some(basis);
            } else {
                notes.value(label, name, value);
            }
        },
        _ => {}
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

fn apply_border_property(
    property: &str,
    value: &str,
    lower: &str,
    out: &mut BoxRule,
    notes: &mut Notes,
    label: &str,
) {
    let name = property.strip_prefix("border").unwrap_or_default();
    let of_side = ["-top", "-right", "-bottom", "-left"]
        .iter()
        .zip(&mut out.borders)
        .find_map(|(side, edge)| Some((name.strip_prefix(side)?, edge)));
    let (part, edges) = match of_side {
        Some((part, edge)) => (part, std::slice::from_mut(edge)),
        None => (name, &mut out.borders[..]),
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
                weavon_ast::is_name!(
                    lower,
                    "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset"
                        | "outset"
                )
                .then_some(true)
            };
            if change.style.is_none() {
                notes.value(label, property, value);
            }
        },
        "-radius" => {
            if let Some(pts) = value.split_whitespace().next().and_then(parse_non_neg_pts) {
                out.border_radius = Some(pts.clamp(0.0, 36.0));
            } else {
                notes.value(label, property, value);
            }
            return;
        },
        _ => {
            notes.property(label, property, value);
        },
    }
    for edge in edges {
        edge.merge(&change);
    }
}

fn parse_four_values(value: &str, parse: impl Fn(&str) -> Option<f64>) -> Option<[f64; 4]> {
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
    weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
        "auto" => Some(BreakBefore::Auto),
        "page" | "always" => Some(BreakBefore::Page),
        "left" | "verso" => Some(BreakBefore::Left),
        "right" | "recto" => Some(BreakBefore::Right),
        _ => None,
    }
}

pub(super) fn parse_break_inside(value: &str) -> Option<BreakInside> {
    weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
        "auto" => Some(BreakInside::Auto),
        "avoid" | "avoid-page" => Some(BreakInside::Avoid),
        _ => None,
    }
}

pub(super) fn parse_break_after(value: &str) -> Option<BreakAfter> {
    weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
        "auto" => Some(BreakAfter::Auto),
        "avoid" | "avoid-page" => Some(BreakAfter::Avoid),
        "page" | "always" => Some(BreakAfter::Page),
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
        if weavon_ast::is_name!(
            lower_tok.as_str(),
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset"
        ) {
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
    if lower == "none" || lower == "false" || lower == "off" {
        return Some(false);
    }
    if lower.split_whitespace().any(|tok| {
        weavon_ast::is_name!(
            tok,
            "first" | "last" | "force-end" | "allow-end" | "auto" | "true" | "on"
        )
    }) {
        return Some(true);
    }
    None
}

/// Reads a flag such as `true`, `on` or `none`. Returns `None` for other text.
pub fn parse_bool_flag(value: &str) -> Option<bool> {
    weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
        "true" | "yes" | "on" | "1" | "auto" => Some(true),
        "false" | "no" | "off" | "0" | "none" => Some(false),
        _ => None,
    }
}
