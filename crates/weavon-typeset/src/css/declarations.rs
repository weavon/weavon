use super::*;

/// Splits a declaration block on `;` while keeping strings and parenthesized
/// expressions intact.
pub(crate) fn declarations(body: &str) -> Vec<(String, String)> {
    declarations_with(body, &mut Notes::silent()).0
}

pub(super) fn declarations_with(body: &str, notes: &mut Notes) -> (Vec<(String, String)>, bool) {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() && out.len() < MAX_DECLARATIONS {
        let start = i;
        i = find_top_level(bytes, start, b';');
        let decl = str_range(body, start, i).trim();
        if let Some((name, value)) = decl.split_once(':') {
            let value = notes.declaration_value(value);
            let name = name.trim();
            let name = if name.starts_with("--") {
                name.to_owned()
            } else {
                name.to_ascii_lowercase()
            };
            out.push((name, value.to_owned()));
        } else if !decl.is_empty() {
            notes.rule(decl, "");
        }
        if i < bytes.len() && bytes[i] == b';' {
            i += 1;
        }
    }
    let mut truncated = false;
    if out.len() >= MAX_DECLARATIONS {
        let mut j = i;
        while j < bytes.len() && (bytes[j].is_ascii_whitespace() || bytes[j] == b';') {
            j += 1;
        }
        truncated = j < bytes.len();
    }
    (out, truncated)
}

/// Parses the top and bottom sizes of a `margin` shorthand.
pub(super) fn margin_ends<T: Copy>(
    value: &str,
    parse: fn(&str) -> Option<T>,
) -> (Option<T>, Option<T>) {
    let mut parts = value.split_whitespace();
    let first = parts.next();
    parts.next();
    let third = parts.next();
    let fourth = parts.next();
    let top = first.and_then(parse);
    let bottom = if third.is_some() && (fourth.is_none() || parts.next().is_none()) {
        third.and_then(parse)
    } else {
        top
    };
    (top, bottom)
}

pub(super) fn is_bold(weight: &str) -> Option<bool> {
    match weight {
        "bold" | "bolder" => Some(true),
        "normal" | "lighter" => Some(false),
        _ => weight
            .parse::<u32>()
            .ok()
            .filter(|v| (1..=1000).contains(v))
            .map(|v| v >= 600),
    }
}

pub(super) fn is_slanted(style: &str) -> Option<bool> {
    match style {
        "italic" | "oblique" => Some(true),
        "normal" => Some(false),
        _ => None,
    }
}

pub(super) fn column_count(value: &str) -> Option<usize> {
    value
        .split_whitespace()
        .find_map(|part| part.parse::<usize>().ok())
        .filter(|count| *count > 0)
        .map(|count| count.min(MAX_COLUMNS))
}

pub(super) fn column_ignored(value: &str) -> bool {
    let mut parts = value.split_whitespace();
    let valid = parts
        .next()
        .and_then(|part| part.parse::<usize>().ok())
        .is_some_and(|count| count > 0);
    !valid || parts.next().is_some()
}

pub(super) fn column_fill(value: &str) -> Option<bool> {
    weavon_ast::match_name! { value.to_ascii_lowercase().as_str(),
        "balance" => Some(true),
        "auto" => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum CssProp {
    FontSize,
    LineHeight,
    Margin,
    MarginTop,
    MarginBottom,
    Color,
    FontFamily,
    FontWeight,
    FontStyle,
    TextAlign,
    Background,
    BackgroundColor,
    Width,
    Height,
    MinWidth,
    VerticalAlign,
    BorderRadius,
    Direction,
    Page,
    Columns,
    ColumnFill,
    ColumnRule,
    ColumnGap,
    RowGap,
    Gap,
    Display,
    FlexDirection,
    FlexWrap,
    FlexFlow,
    JustifyContent,
    AlignItems,
    Flex,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    TextDecoration,
    BreakBefore,
    BreakInside,
    BreakAfter,
    Float,
    StringSet,
    Hyphens,
    HangingPunctuation,
    TextAutospace,
    TextSpacingTrim,
    LineBreak,
    WordBreak,
    WritingMode,
    TextIndent,
    TextEmphasis,
    TextEmphasisStyle,
    TextEmphasisColor,
    TextEmphasisPosition,
    Microtype,
    Content,
    WhiteSpace,
    Overflow,
    TextOverflow,
}

impl CssProp {
    const ALL: [Self; 70] = [
        Self::FontSize,
        Self::LineHeight,
        Self::Margin,
        Self::MarginTop,
        Self::MarginBottom,
        Self::Color,
        Self::FontFamily,
        Self::FontWeight,
        Self::FontStyle,
        Self::TextAlign,
        Self::Background,
        Self::BackgroundColor,
        Self::Width,
        Self::Height,
        Self::MinWidth,
        Self::VerticalAlign,
        Self::BorderRadius,
        Self::Direction,
        Self::Page,
        Self::Columns,
        Self::Columns,
        Self::ColumnFill,
        Self::ColumnRule,
        Self::ColumnGap,
        Self::RowGap,
        Self::Gap,
        Self::Gap,
        Self::Display,
        Self::FlexDirection,
        Self::FlexWrap,
        Self::FlexFlow,
        Self::JustifyContent,
        Self::AlignItems,
        Self::Flex,
        Self::FlexGrow,
        Self::FlexShrink,
        Self::FlexBasis,
        Self::TextDecoration,
        Self::TextDecoration,
        Self::BreakBefore,
        Self::BreakBefore,
        Self::BreakInside,
        Self::BreakInside,
        Self::BreakAfter,
        Self::BreakAfter,
        Self::Float,
        Self::StringSet,
        Self::Hyphens,
        Self::Hyphens,
        Self::HangingPunctuation,
        Self::TextAutospace,
        Self::TextSpacingTrim,
        Self::LineBreak,
        Self::WordBreak,
        Self::WritingMode,
        Self::TextIndent,
        Self::TextEmphasis,
        Self::TextEmphasis,
        Self::TextEmphasisStyle,
        Self::TextEmphasisStyle,
        Self::TextEmphasisColor,
        Self::TextEmphasisColor,
        Self::TextEmphasisPosition,
        Self::TextEmphasisPosition,
        Self::Microtype,
        Self::Microtype,
        Self::Content,
        Self::WhiteSpace,
        Self::Overflow,
        Self::TextOverflow,
    ];

    pub(super) fn parse(name: &str) -> Option<Self> {
        crate::cold_tables::word_index(crate::cold_tables::CSS_PROPS, name)
            .and_then(|i| Self::ALL.get(i).copied())
    }
}

/// One deferred element declaration and the warning slot reserved for it.
pub(crate) struct PendingVar {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) slot: Option<WarningSlot>,
}

#[inline(never)]
pub(super) fn apply(
    rule: &mut Rule,
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
    paired: bool,
    pending: &mut Vec<PendingVar>,
) {
    apply_mode(rule, decls, notes, label, paired, true, pending);
}

pub(super) fn apply_resolved(rule: &mut Rule, decls: &[(String, String)]) {
    let mut notes = Notes::silent();
    let mut pending = Vec::new();
    apply_mode(rule, decls, &mut notes, "", false, false, &mut pending);
}

#[inline(never)]
pub(super) fn apply_mode(
    rule: &mut Rule,
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
    paired: bool,
    defer_vars: bool,
    pending: &mut Vec<PendingVar>,
) {
    for decl @ (name, value) in decls {
        if name.starts_with("--") && name.len() > 2 {
            box_rule::set_custom_prop(&mut rule.custom_props, name, value);
            continue;
        }
        if defer_vars && has_var(value) {
            box_rule::set_deferred(&mut rule.deferred, name, value);
            let slot = notes.reserve_value(label, name, value);
            pending.push(PendingVar {
                name: name.clone(),
                value: value.clone(),
                slot,
            });
            continue;
        }
        rule.deferred.retain(|decl| decl.name != *name);
        let ok = match CssProp::parse(name) {
            None if name == "counter-reset" || name == "counter-increment" => {
                if let Some(items) = box_declarations::parse_counter_list(
                    value,
                    usize::from(name == "counter-increment") as i64,
                ) {
                    if name == "counter-reset" {
                        rule.counter_reset = Some(items);
                    } else {
                        rule.counter_increment = Some(items);
                    }
                    true
                } else {
                    false
                }
            }

            Some(CssProp::FontSize) => set(&mut rule.font_size, size(value)),
            Some(CssProp::LineHeight) => set(&mut rule.line_height, line_height(value)),
            Some(CssProp::Margin) => {
                let (top, bottom) = margin_ends(value, size);
                set(&mut rule.margin_top, top) & set(&mut rule.margin_bottom, bottom)
            }
            Some(CssProp::MarginTop) => set(&mut rule.margin_top, size(value)),
            Some(CssProp::MarginBottom) => set(&mut rule.margin_bottom, size(value)),
            Some(CssProp::Color) => set(&mut rule.color, parse_color(value)),
            Some(CssProp::FontFamily) => set(&mut rule.family, FontFamily::parse(value)),
            Some(CssProp::Columns) => {
                set(&mut rule.columns, column_count(value)) && !column_ignored(value)
            }
            Some(CssProp::ColumnGap) => set(&mut rule.column_gap, Gap::parse(value)),
            Some(CssProp::Gap) => set(&mut rule.column_gap, Gap::parse_pair(value).map(|[_, c]| c)),
            Some(CssProp::ColumnFill) => set(&mut rule.balance, column_fill(value)),
            Some(CssProp::ColumnRule) => set(&mut rule.column_rule, border_edge(value)),
            Some(CssProp::TextAlign) => set(&mut rule.text_align, Align::parse(value)),
            Some(CssProp::Direction) => set(&mut rule.direction, parse_direction(value)),
            Some(CssProp::Hyphens) => set(&mut rule.hyphens, Hyphens::parse(value)),
            Some(CssProp::HangingPunctuation) => {
                set(&mut rule.protrusion, parse_hanging_punctuation(value))
            }
            Some(CssProp::TextAutospace) => {
                set(&mut rule.text_autospace, TextAutospace::parse(value))
            }
            Some(CssProp::TextSpacingTrim) => {
                set(&mut rule.text_spacing_trim, TextSpacingTrim::parse(value))
            }
            Some(CssProp::LineBreak) => set(&mut rule.line_break, parse_line_break(value)),
            Some(CssProp::WordBreak) => set(&mut rule.word_break, parse_word_break(value)),
            Some(CssProp::WritingMode) => set(&mut rule.vertical, parse_vertical(value)),
            Some(CssProp::TextIndent) => set(&mut rule.text_indent, size(value)),
            Some(CssProp::TextEmphasis) => {
                apply_emphasis_shorthand(&mut rule.text_emphasis, value);
                true
            }
            Some(CssProp::TextEmphasisStyle) => {
                apply_emphasis_style(&mut rule.text_emphasis, value);
                true
            }
            Some(CssProp::TextEmphasisColor) => {
                if let Some(col) = parse_color(value) {
                    if let Some(Some(em)) = rule.text_emphasis.as_mut() {
                        em.color = Some(col);
                    }
                    true
                } else {
                    false
                }
            }
            Some(CssProp::TextEmphasisPosition) => {
                if let Some(pos) = parse_emphasis_position(value) {
                    if let Some(Some(em)) = rule.text_emphasis.as_mut() {
                        em.position = pos;
                    }
                    true
                } else {
                    false
                }
            }
            Some(CssProp::Microtype) => {
                if let Some(enabled) = parse_bool_flag(value) {
                    rule.protrusion = Some(enabled);
                    rule.expansion = Some(enabled);
                    true
                } else {
                    false
                }
            }
            Some(CssProp::BreakBefore) => set(&mut rule.break_before, parse_break_before(value)),
            Some(CssProp::BreakInside) => set(&mut rule.break_inside, parse_break_inside(value)),
            Some(CssProp::BreakAfter) => set(&mut rule.break_after, parse_break_after(value)),
            Some(CssProp::StringSet) => set(&mut rule.string_set, parse_string_sets(value)),
            Some(CssProp::Page) => set(&mut rule.page, parse_page_name(value)),
            Some(CssProp::Display) => set(
                &mut rule.display,
                parse_display(&value.to_ascii_lowercase()),
            ),
            _ => {
                if paired && notes.capturing() {
                    parse_box_declarations_with(
                        std::slice::from_ref(decl),
                        &mut BoxRule::default(),
                        notes,
                        label,
                    );
                } else {
                    notes.property(label, name, value);
                }
                true
            }
        };
        if !ok {
            notes.value(label, name, value);
        }
    }
}
