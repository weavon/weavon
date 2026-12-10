//! A compact CSS subset for the embedded engine, including CSS Paged Media
//! (`@page`, named pages with the `page` property, `:first` / `:left` /
//! `:right`, `:nth(An+B of <name>)`, margin boxes, `counter(page, style)` /
//! `counter(pages)`, `target-counter()`, `counter-reset: page`, `string-set`),
//! page-break controls, and Flexbox container/item layout rules.

use weavon_ast::SortCold as _;

use weavon_ast::Attr;
use weavon_core::shared::{str_from, str_range, str_to};
use weavon_font::{Direction, LineBreakStrictness, WordBreak};

use super::cjk::{
    EmphasisPosition, EmphasisStyle, TextAutospace, TextSpacingTrim, parse_emphasis_position,
    parse_emphasis_style, parse_line_break, parse_word_break,
};
use super::font::Rgb;
use super::hyphen::Hyphens;
use super::layout::Align;
use super::{PageSize, parse_points};

/// A font size: points, or a factor of the body size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Size {
    Points(f64),
    Relative(f64),
}

impl Size {
    pub(super) fn resolve(self, base: f64) -> f64 {
        match self {
            Size::Points(points) => points,
            Size::Relative(factor) => factor * base,
        }
    }
}

/// Page-break behavior before an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BreakBefore {
    Auto,
    Page,
    Left,
    Right,
}

/// Page-break behavior inside an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BreakInside {
    Auto,
    Avoid,
}

/// Page-break behavior after an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BreakAfter {
    Auto,
    Avoid,
    Page,
}

/// CSS `display` mode for block and inline elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Display {
    Block,
    Flex,
    None,
}

/// CSS `flex-direction`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FlexDirection {
    #[default]
    Row,
    Column,
}

/// CSS `flex-wrap`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FlexWrap {
    #[default]
    Nowrap,
    Wrap,
}

/// CSS `justify-content`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum JustifyContent {
    #[default]
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// CSS `align-items`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AlignItems {
    #[default]
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
}

/// CSS `flex-basis` or `width` specification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum FlexBasis {
    Auto,
    Points(f64),
    Percent(f64),
    Calc { percent: f64, offset_pt: f64 },
}

impl FlexBasis {
    /// Resolves this basis against a container width `container_w`, returning
    /// `None` for `auto`.
    pub(super) fn resolve(self, container_w: f64) -> Option<f64> {
        match self {
            FlexBasis::Auto => None,
            FlexBasis::Points(pt) => Some(pt.max(0.0)),
            FlexBasis::Percent(frac) => Some((container_w * frac).max(0.0)),
            FlexBasis::Calc { percent, offset_pt } => {
                Some((container_w * percent + offset_pt).max(0.0))
            }
        }
    }
}

/// The six standard CSS Paged Media margin-box positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum MarginBoxPos {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl MarginBoxPos {
    pub(super) fn index(self) -> usize {
        match self {
            MarginBoxPos::TopLeft => 0,
            MarginBoxPos::TopCenter => 1,
            MarginBoxPos::TopRight => 2,
            MarginBoxPos::BottomLeft => 3,
            MarginBoxPos::BottomCenter => 4,
            MarginBoxPos::BottomRight => 5,
        }
    }

    fn parse(at_rule: &str) -> Option<Self> {
        match at_rule.trim().to_ascii_lowercase().as_str() {
            "@top-left" => Some(MarginBoxPos::TopLeft),
            "@top-center" => Some(MarginBoxPos::TopCenter),
            "@top-right" => Some(MarginBoxPos::TopRight),
            "@bottom-left" => Some(MarginBoxPos::BottomLeft),
            "@bottom-center" => Some(MarginBoxPos::BottomCenter),
            "@bottom-right" => Some(MarginBoxPos::BottomRight),
            _ => None,
        }
    }
}

/// How `string(name, policy)` picks a value when set multiple times on a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StringPolicy {
    #[default]
    First,
    Last,
    Start,
}

/// The counter style of `counter(page, style)` and `target-counter(..., page, style)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum CounterStyle {
    #[default]
    Decimal,
    UpperRoman,
    LowerRoman,
    UpperAlpha,
    LowerAlpha,
}

impl CounterStyle {
    /// Parses a CSS `counter-style` name. `None` for names the engine does not format.
    pub(super) fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "decimal" => Some(CounterStyle::Decimal),
            "upper-roman" => Some(CounterStyle::UpperRoman),
            "lower-roman" => Some(CounterStyle::LowerRoman),
            "upper-alpha" | "upper-latin" => Some(CounterStyle::UpperAlpha),
            "lower-alpha" | "lower-latin" => Some(CounterStyle::LowerAlpha),
            _ => None,
        }
    }

    /// Formats a one-based counter value, e.g. `4` as `IV` in upper roman.
    pub(super) fn format(self, value: u64) -> String {
        match self {
            CounterStyle::Decimal => value.to_string(),
            CounterStyle::UpperRoman => roman(value).to_ascii_uppercase(),
            CounterStyle::LowerRoman => roman(value),
            CounterStyle::UpperAlpha => alpha(value).to_ascii_uppercase(),
            CounterStyle::LowerAlpha => alpha(value),
        }
    }
}

/// Formats a one-based value in the roman style. Values outside 1..=3999 use
/// the decimal form, as CSS counter styles do when the range does not cover them.
fn roman(value: u64) -> String {
    const NUMERALS: [(u64, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    if !(1..=3999).contains(&value) {
        return value.to_string();
    }
    let mut rest = value;
    let mut out = String::new();
    for (amount, numeral) in NUMERALS {
        while rest >= amount {
            out.push_str(numeral);
            rest -= amount;
        }
    }
    out
}

/// Formats a one-based value in the repeating alphabetic style: `1` is `a`,
/// `26` is `z`, `27` is `aa`.
fn alpha(value: u64) -> String {
    if value == 0 {
        return "0".to_owned();
    }
    let mut out = String::new();
    let mut n = value;
    while n > 0 {
        let digit = u32::try_from((n - 1) % 26).unwrap_or(0);
        out.push(char::from(b'a' + u8::try_from(digit).unwrap_or(0)));
        n = (n - 1) / 26;
    }
    out.chars().rev().collect()
}

/// The glyph that fills the gap before a table of contents page number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LeaderKind {
    /// `leader('.')` fills the gap with evenly spaced dots.
    Dots,
    /// `leader(" ")` fills the gap with spaces.
    Space,
}

/// One token in a CSS `content:` expression.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ContentItem {
    Text(String),
    CounterPage(CounterStyle),
    CounterPages,
    /// `counter(group-pages)`: the page count of the current named page
    /// group. This is a Weavon extension with no CSS specification.
    CounterGroupPages,
    StringRef(String, StringPolicy),
    TargetCounterPage(CounterStyle),
    Leader(LeaderKind),
}

/// Declarations of one `@top-*` / `@bottom-*` margin box.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct MarginBoxRule {
    /// `None` = inherit; `Some(None)` = `content: none`/`normal`;
    /// `Some(Some(items))` = explicit content list (empty list = `""`).
    pub(super) content: Option<Option<Vec<ContentItem>>>,
    pub(super) font_size: Option<Size>,
    pub(super) color: Option<Rgb>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) family: Option<FontFamily>,
    pub(super) text_align: Option<Align>,
    pub(super) border_top: Option<Option<(Rgb, f64)>>,
    pub(super) border_bottom: Option<Option<(Rgb, f64)>>,
}

impl MarginBoxRule {
    pub(super) fn merge(&mut self, other: &MarginBoxRule) {
        if other.content.is_some() {
            self.content = other.content.clone();
        }
        if other.font_size.is_some() {
            self.font_size = other.font_size;
        }
        if other.color.is_some() {
            self.color = other.color;
        }
        if other.bold.is_some() {
            self.bold = other.bold;
        }
        if other.italic.is_some() {
            self.italic = other.italic;
        }
        if other.family.is_some() {
            self.family.clone_from(&other.family);
        }
        if other.text_align.is_some() {
            self.text_align = other.text_align;
        }
        if other.border_top.is_some() {
            self.border_top = other.border_top;
        }
        if other.border_bottom.is_some() {
            self.border_bottom = other.border_bottom;
        }
    }
}

/// Declarations and margin boxes of one `@page` selector (`default`, `:first`,
/// `:left`, or `:right`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PageRule {
    pub(super) size: Option<PageSize>,
    pub(super) margin_top: Option<f64>,
    pub(super) margin_right: Option<f64>,
    pub(super) margin_bottom: Option<f64>,
    pub(super) margin_left: Option<f64>,
    /// The `counter-reset: page N` value, which restarts the page counter.
    pub(super) page_counter_start: Option<u64>,
    pub(super) boxes: [Option<MarginBoxRule>; 6],
}

impl PageRule {
    pub(super) fn merge(&mut self, other: &PageRule) {
        if other.size.is_some() {
            self.size = other.size;
        }
        if other.page_counter_start.is_some() {
            self.page_counter_start = other.page_counter_start;
        }
        if other.margin_top.is_some() {
            self.margin_top = other.margin_top;
        }
        if other.margin_right.is_some() {
            self.margin_right = other.margin_right;
        }
        if other.margin_bottom.is_some() {
            self.margin_bottom = other.margin_bottom;
        }
        if other.margin_left.is_some() {
            self.margin_left = other.margin_left;
        }
        for (dst, src) in self.boxes.iter_mut().zip(&other.boxes) {
            if let Some(src_box) = src {
                match dst {
                    Some(dst_box) => dst_box.merge(src_box),
                    None => *dst = Some(src_box.clone()),
                }
            }
        }
    }
}

/// Resolved page size and four-sided margins without margin-box rules.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PageDims {
    pub(super) size: Option<PageSize>,
    pub(super) margin_top: Option<f64>,
    pub(super) margin_right: Option<f64>,
    pub(super) margin_bottom: Option<f64>,
    pub(super) margin_left: Option<f64>,
}

/// The page rules of one named page group (`@page <name>` and its
/// `:first`, `:left`, `:right` and `:nth(1 of <name>)` variants).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct NamedPageRules {
    pub(super) base: PageRule,
    pub(super) first: PageRule,
    pub(super) left: PageRule,
    pub(super) right: PageRule,
    /// `@page :nth(An+B of <name>)`, merged over the other rules.
    pub(super) nth: Vec<(NthOf, PageRule)>,
}

/// The `An+B` of a `:nth(An+B of <name>)` page selector, applied to the
/// 1-based position of the page inside its named group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NthOf {
    pub(super) a: i64,
    pub(super) b: i64,
}

impl NthOf {
    fn matches(self, position: usize) -> bool {
        let (a, b) = (i128::from(self.a), i128::from(self.b));
        let diff = i128::try_from(position).unwrap_or(i128::MAX) - b;
        match a {
            0 => diff == 0,
            _ => diff % a == 0 && diff / a >= 0,
        }
    }
}

/// All `@page` pseudo-class rules in specificity order.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PageRules {
    pub(super) default: PageRule,
    pub(super) first: PageRule,
    pub(super) left: PageRule,
    pub(super) right: PageRule,
    /// Named page rules, sorted by name.
    pub(super) named: Vec<(String, NamedPageRules)>,
    /// `@page :nth(An+B of <name>)` rules, in source order.
    pub(super) nth: Vec<(NthOf, Option<String>, PageRule)>,
}

/// The named page group of one page: its name and 1-based position in the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PageGroup<'a> {
    pub(super) name: Option<&'a str>,
    pub(super) position: usize,
}

impl PageRules {
    /// Returns the rules of the named group `name`.
    pub(super) fn named_rule(&self, name: &str) -> Option<&NamedPageRules> {
        self.named
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
            .ok()
            .map(|i| &self.named[i].1)
    }

    /// The bucket that stores the rules of the named group `name`.
    pub(super) fn named_rule_mut(&mut self, name: &str) -> &mut NamedPageRules {
        match self.named.binary_search_by(|(k, _)| k.as_str().cmp(name)) {
            Ok(i) => &mut self.named[i].1,
            Err(i) => {
                self.named
                    .insert(i, (name.to_owned(), NamedPageRules::default()));
                &mut self.named[i].1
            }
        }
    }

    /// Resolves only page size and margins for 0-based `page_index` with zero
    /// heap allocations.
    pub(super) fn page_dims(&self, page_index: usize, group: PageGroup<'_>) -> PageDims {
        let parity = if page_index.is_multiple_of(2) {
            &self.right
        } else {
            &self.left
        };
        let first = (page_index == 0).then_some(&self.first);
        let named = group.name.and_then(|name| self.named_rule(name));
        let named_first = named.filter(|_| group.position == 1);
        let pick = |f: fn(&PageRule) -> Option<f64>| {
            named_first
                .and_then(|r| f(&r.first))
                .or_else(|| {
                    named.and_then(|r| {
                        f(if page_index.is_multiple_of(2) {
                            &r.right
                        } else {
                            &r.left
                        })
                    })
                })
                .or_else(|| named.and_then(|r| f(&r.base)))
                .or_else(|| first.and_then(f))
                .or_else(|| f(parity))
                .or_else(|| f(&self.default))
        };
        let size = named_first
            .and_then(|r| r.first.size)
            .or_else(|| {
                named.and_then(|r| {
                    if page_index.is_multiple_of(2) {
                        r.right.size
                    } else {
                        r.left.size
                    }
                })
            })
            .or_else(|| named.and_then(|r| r.base.size))
            .or_else(|| first.and_then(|r| r.size))
            .or(parity.size)
            .or(self.default.size);
        PageDims {
            size,
            margin_top: pick(|r| r.margin_top),
            margin_right: pick(|r| r.margin_right),
            margin_bottom: pick(|r| r.margin_bottom),
            margin_left: pick(|r| r.margin_left),
        }
    }

    /// Resolves the effective `@page` rule for 0-based `page_index`:
    /// `@page` < named rule < `@page :left` (even) / `@page :right` (odd) <
    /// `@page :first` < `:nth(An+B of <name>)`.
    pub(super) fn resolve(&self, page_index: usize, group: PageGroup<'_>) -> PageRule {
        let mut out = self.default.clone();
        if let Some(named) = group.name.and_then(|name| self.named_rule(name)) {
            out.merge(&named.base);
            if page_index.is_multiple_of(2) {
                out.merge(&named.right);
            } else {
                out.merge(&named.left);
            }
            if group.position == 1 {
                out.merge(&named.first);
            }
            for (nth, rule) in &named.nth {
                if nth.matches(group.position) {
                    out.merge(rule);
                }
            }
        }
        if page_index.is_multiple_of(2) {
            // 1-based page 1, 3, 5, ... are right-hand (recto) pages.
            out.merge(&self.right);
        } else {
            // 1-based page 2, 4, 6, ... are left-hand (verso) pages.
            out.merge(&self.left);
        }
        if page_index == 0 {
            out.merge(&self.first);
        }
        for (nth, name, rule) in &self.nth {
            if name.as_deref() == group.name && nth.matches(group.position) {
                out.merge(rule);
            }
        }
        out
    }
}

/// The declarations of one body/paragraph/heading rule that the engine uses.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Rule {
    pub(super) font_size: Option<Size>,
    /// A multiple of the font size.
    pub(super) line_height: Option<f64>,
    pub(super) margin_top: Option<Size>,
    pub(super) margin_bottom: Option<Size>,
    pub(super) color: Option<Rgb>,
    pub(super) family: Option<FontFamily>,
    pub(super) columns: Option<usize>,
    pub(super) text_align: Option<Align>,
    pub(super) direction: Option<Direction>,
    pub(super) hyphens: Option<Hyphens>,
    pub(super) protrusion: Option<bool>,
    pub(super) expansion: Option<bool>,
    pub(super) text_autospace: Option<TextAutospace>,
    pub(super) text_spacing_trim: Option<TextSpacingTrim>,
    pub(super) line_break: Option<LineBreakStrictness>,
    pub(super) word_break: Option<WordBreak>,
    pub(super) text_indent: Option<Size>,
    pub(super) text_emphasis: Option<Option<EmphasisStyle>>,
    pub(super) break_before: Option<BreakBefore>,
    pub(super) break_inside: Option<BreakInside>,
    pub(super) break_after: Option<BreakAfter>,
    pub(super) string_set: Option<String>,
    pub(super) display: Option<Display>,
    /// The CSS `page` property, as in [`BoxRule::page`].
    pub(super) page: Option<Option<String>>,
}

const MAX_VERTICAL_SHIFT: f64 = 720.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum VerticalAlign {
    Baseline,
    Middle,
    Top,
    Bottom,
    TextTop,
    TextBottom,
    Length(f64),
    Em(f64),
    LineHeight(f64),
}

impl VerticalAlign {
    pub(super) fn parse(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        match value.as_str() {
            "baseline" => Some(VerticalAlign::Baseline),
            "middle" => Some(VerticalAlign::Middle),
            "top" => Some(VerticalAlign::Top),
            "bottom" => Some(VerticalAlign::Bottom),
            "text-top" => Some(VerticalAlign::TextTop),
            "text-bottom" => Some(VerticalAlign::TextBottom),
            _ => {
                if let Some(percent) = value.strip_suffix('%') {
                    let fraction = percent.trim().parse::<f64>().ok()? / 100.0;
                    return fraction
                        .is_finite()
                        .then_some(VerticalAlign::LineHeight(fraction));
                }
                if let Some(em) = value.strip_suffix("em") {
                    let factor = em.trim().parse::<f64>().ok()?;
                    return factor.is_finite().then_some(VerticalAlign::Em(factor));
                }
                if let Some(ex) = value.strip_suffix("ex") {
                    // The x-height is about half the font size without a
                    // font metric, so `ex` counts as `0.5em`.
                    let factor = ex.trim().parse::<f64>().ok()? * 0.5;
                    return factor.is_finite().then_some(VerticalAlign::Em(factor));
                }
                let points = parse_points(&value)?;
                points.is_finite().then_some(VerticalAlign::Length(points))
            }
        }
    }

    pub(super) fn shift(self, font_size: f64, line_height: f64) -> f64 {
        let shift = match self {
            VerticalAlign::Length(points) => points,
            VerticalAlign::Em(factor) => factor * font_size,
            VerticalAlign::LineHeight(fraction) => fraction * line_height,
            _ => 0.0,
        };
        shift.clamp(-MAX_VERTICAL_SHIFT, MAX_VERTICAL_SHIFT)
    }
}

/// Box, flexbox, visual, and pagination declarations for divs and block elements.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct BoxRule {
    pub(super) display: Option<Display>,
    pub(super) flex_direction: Option<FlexDirection>,
    pub(super) flex_wrap: Option<FlexWrap>,
    pub(super) column_gap: Option<f64>,
    pub(super) row_gap: Option<f64>,
    pub(super) justify_content: Option<JustifyContent>,
    pub(super) align_items: Option<AlignItems>,
    pub(super) flex_grow: Option<f64>,
    pub(super) flex_shrink: Option<f64>,
    pub(super) flex_basis: Option<FlexBasis>,
    pub(super) width: Option<FlexBasis>,
    pub(super) min_width: Option<f64>,
    pub(super) fill: Option<Option<Rgb>>,
    pub(super) border_style: Option<bool>,
    pub(super) border_color: Option<Option<Rgb>>,
    pub(super) border_width: Option<f64>,
    pub(super) border_radius: Option<f64>,
    pub(super) pad_y: Option<f64>,
    pub(super) pad_x: Option<f64>,
    pub(super) margin_top: Option<Size>,
    pub(super) margin_bottom: Option<Size>,
    pub(super) color: Option<Rgb>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) family: Option<FontFamily>,
    pub(super) vertical_align: Option<VerticalAlign>,
    pub(super) underline: bool,
    pub(super) strike: bool,
    pub(super) break_before: Option<BreakBefore>,
    pub(super) break_inside: Option<BreakInside>,
    pub(super) break_after: Option<BreakAfter>,
    pub(super) string_set: Option<String>,
    pub(super) direction: Option<Direction>,
    /// The CSS `page` property: the page name that starts inside this box.
    /// `None` inherits; `Some(None)` is `page: auto`.
    pub(super) page: Option<Option<String>>,
}

impl BoxRule {
    pub(super) fn merge(&mut self, other: &BoxRule) {
        macro_rules! opt {
            ($($field:ident),*) => {
                $(if other.$field.is_some() {
                    self.$field = other.$field.clone();
                })*
            };
        }
        opt!(
            display,
            flex_direction,
            flex_wrap,
            column_gap,
            row_gap,
            justify_content,
            align_items,
            flex_grow,
            flex_shrink,
            flex_basis,
            width,
            min_width,
            fill,
            border_style,
            border_color,
            border_width,
            border_radius,
            pad_y,
            pad_x,
            margin_top,
            margin_bottom,
            color,
            bold,
            italic,
            family,
            vertical_align,
            break_before,
            break_inside,
            break_after,
            string_set,
            direction,
            page
        );
        self.underline |= other.underline;
        self.strike |= other.strike;
    }

    /// Resolves `border-style`, `border-color`, and `border-width` into a
    /// stroke when a visible border is active.
    pub(super) fn resolved_border(&self, default_color: Rgb) -> Option<(Rgb, f64)> {
        if self.border_style == Some(false) || self.border_width == Some(0.0) {
            return None;
        }
        if self.border_style.is_none() && self.border_color.is_none() && self.border_width.is_none()
        {
            return None;
        }
        Some((
            self.border_color.flatten().unwrap_or(default_color),
            self.border_width.unwrap_or(0.75).clamp(0.25, 6.0),
        ))
    }

    fn is_empty(&self) -> bool {
        *self == BoxRule::default()
    }
}

/// A parsed selector targeting a block element or div.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BoxSelector {
    pub(super) ancestor_class: Option<String>,
    pub(super) tag: Option<String>,
    pub(super) class: Option<String>,
    pub(super) id: Option<String>,
}

impl BoxSelector {
    fn specificity(&self) -> (u8, u8, u8) {
        (
            u8::from(self.id.is_some()),
            u8::from(self.class.is_some()) + u8::from(self.ancestor_class.is_some()),
            u8::from(self.tag.is_some()),
        )
    }

    fn matches(&self, tag: &str, attr: &Attr, ancestor_classes: &[String]) -> bool {
        if let Some(req_tag) = &self.tag
            && !req_tag.eq_ignore_ascii_case(tag)
        {
            return false;
        }
        if let Some(req_id) = &self.id
            && attr.id.as_str() != req_id.as_str()
        {
            return false;
        }
        if let Some(req_class) = &self.class
            && !attr
                .classes
                .iter()
                .any(|c| c.as_str() == req_class.as_str())
        {
            return false;
        }
        if let Some(req_anc) = &self.ancestor_class
            && !ancestor_classes.iter().any(|c| c == req_anc)
        {
            return false;
        }
        true
    }
}

/// A stored box rule with its source order for specificity sorting.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct IndexedBoxRule {
    pub(super) selector: BoxSelector,
    pub(super) order: usize,
    pub(super) rule: BoxRule,
}

/// Pseudo-element position on links (`::before` or `::after`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LinkPseudoPos {
    Before,
    After,
}

/// A `::before` or `::after` rule matching internal/styled links, e.g.
/// `a.toc-link::after { content: " ... " target-counter(attr(href), page); }`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LinkPseudoRule {
    pub(super) pos: LinkPseudoPos,
    pub(super) ancestor_class: Option<String>,
    pub(super) ancestor_id: Option<String>,
    pub(super) link_class: Option<String>,
    pub(super) internal_only: bool,
    pub(super) content: Vec<ContentItem>,
    /// The first item of `content` when it is a `leader()`, which the layout
    /// draws as a stretched fill up to the page number.
    pub(super) leader: Option<LeaderKind>,
    pub(super) color: Option<Rgb>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) font_size: Option<Size>,
}

impl LinkPseudoRule {
    pub(super) fn matches(
        &self,
        pos: LinkPseudoPos,
        link_attr: &Attr,
        is_internal: bool,
        ancestor_classes: &[String],
        ancestor_ids: &[String],
    ) -> bool {
        if self.pos != pos {
            return false;
        }
        if (self.internal_only || self.uses_target_counter()) && !is_internal {
            return false;
        }
        if let Some(cls) = &self.link_class
            && !link_attr.classes.iter().any(|c| c.as_str() == cls.as_str())
        {
            return false;
        }
        if let Some(anc) = &self.ancestor_class
            && !ancestor_classes.iter().any(|c| c == anc)
        {
            return false;
        }
        if let Some(anc_id) = &self.ancestor_id
            && !ancestor_ids.iter().any(|id| id == anc_id)
        {
            return false;
        }
        true
    }

    pub(super) fn uses_target_counter(&self) -> bool {
        self.content
            .iter()
            .any(|item| matches!(item, ContentItem::TargetCounterPage(_)))
    }
}

/// The parsed style sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Sheet {
    pub(super) page_size: Option<PageSize>,
    /// The top margin of the default `@page` rule, in points.
    pub(super) margin: Option<f64>,
    pub(super) page: PageRules,
    pub(super) body: Rule,
    pub(super) para: Rule,
    pub(super) headings: [Rule; 6],
    pub(super) class_rules: Vec<(String, Vec<IndexedBoxRule>)>,
    pub(super) tag_rules: Vec<(String, Vec<IndexedBoxRule>)>,
    pub(super) id_rules: Vec<(String, Vec<IndexedBoxRule>)>,
    pub(super) link_pseudo: Vec<LinkPseudoRule>,
}

impl Sheet {
    /// The distinct family names that the `font-family` declarations of the
    /// sheet name, in first-seen order. A CSS generic family and a CSS-wide
    /// keyword name no installed font file and stay out.
    pub(super) fn font_family_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for family in [&self.body.family, &self.para.family]
            .into_iter()
            .chain(self.headings.iter().map(|rule| &rule.family))
            .chain(
                self.class_rules
                    .iter()
                    .chain(&self.tag_rules)
                    .chain(&self.id_rules)
                    .flat_map(|(_, rules)| rules.iter().map(|rule| &rule.rule.family)),
            )
            .flatten()
        {
            remember_family(family, &mut names, &mut seen);
        }
        for rule in [
            &self.page.default,
            &self.page.first,
            &self.page.left,
            &self.page.right,
        ]
        .into_iter()
        .chain(
            self.page
                .named
                .iter()
                .flat_map(|(_, named)| [&named.base, &named.first, &named.left, &named.right]),
        )
        .chain(self.page.nth.iter().map(|(_, _, rule)| rule))
        {
            for family in rule
                .boxes
                .iter()
                .flatten()
                .filter_map(|mbox| mbox.family.as_ref())
            {
                remember_family(family, &mut names, &mut seen);
            }
        }
        names
    }
}

/// Adds the family names of `family` to `names`, once. `seen` holds the
/// lowercase form of each name that `names` holds.
fn remember_family(
    family: &FontFamily,
    names: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) {
    for name in &family.names {
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty() || is_generic_family(name) {
            continue;
        }
        if seen.insert(key) {
            names.push(name.clone());
        }
    }
}

fn find_rules<'a>(
    map: &'a [(String, Vec<IndexedBoxRule>)],
    key: &str,
) -> Option<&'a [IndexedBoxRule]> {
    map.binary_search_by(|(k, _)| k.as_str().cmp(key))
        .ok()
        .map(|i| map[i].1.as_slice())
}

fn rules_bucket<'a>(
    map: &'a mut Vec<(String, Vec<IndexedBoxRule>)>,
    key: &str,
) -> &'a mut Vec<IndexedBoxRule> {
    match map.binary_search_by(|(k, _)| k.as_str().cmp(key)) {
        Ok(i) => &mut map[i].1,
        Err(i) => {
            map.insert(i, (key.to_owned(), Vec::new()));
            &mut map[i].1
        }
    }
}

impl Sheet {
    /// Resolves all matching stylesheet [`BoxRule`]s for an element of HTML
    /// tag `tag` with attributes `attr` inside `ancestor_classes`.
    pub(super) fn resolve_box(
        &self,
        tag: &str,
        attr: &Attr,
        ancestor_classes: &[String],
    ) -> BoxRule {
        let mut matched: Vec<&IndexedBoxRule> = Vec::new();
        if let Some(rules) = find_rules(&self.tag_rules, tag) {
            for entry in rules {
                if entry.selector.matches(tag, attr, ancestor_classes) {
                    matched.push(entry);
                }
            }
        }
        for class in &attr.classes {
            if let Some(rules) = find_rules(&self.class_rules, class.as_str()) {
                for entry in rules {
                    if entry.selector.matches(tag, attr, ancestor_classes) {
                        matched.push(entry);
                    }
                }
            }
        }
        if !attr.id.is_empty()
            && let Some(rules) = find_rules(&self.id_rules, attr.id.as_str())
        {
            for entry in rules {
                if entry.selector.matches(tag, attr, ancestor_classes) {
                    matched.push(entry);
                }
            }
        }
        matched.sort_cold_by_key(|entry| (entry.selector.specificity(), entry.order));
        let mut out = BoxRule::default();
        for entry in matched {
            out.merge(&entry.rule);
        }
        out
    }

    /// Returns `true` when any CSS rule uses `target-counter(...)`.
    pub(super) fn has_target_counters(&self) -> bool {
        self.link_pseudo
            .iter()
            .any(LinkPseudoRule::uses_target_counter)
    }

    fn insert_box_rule(&mut self, selector: BoxSelector, order: usize, rule: BoxRule) {
        let bucket = if let Some(class) = &selector.class {
            rules_bucket(&mut self.class_rules, class)
        } else if let Some(id) = &selector.id {
            rules_bucket(&mut self.id_rules, id)
        } else if let Some(tag) = &selector.tag {
            rules_bucket(&mut self.tag_rules, tag)
        } else {
            return;
        };
        if let Some(existing) = bucket.iter_mut().find(|e| e.selector == selector) {
            existing.rule.merge(&rule);
            existing.order = order;
        } else {
            bucket.push(IndexedBoxRule {
                selector,
                order,
                rule,
            });
        }
    }
}

/// The largest style sheet that the engine reads, in bytes. The rest of a
/// longer style sheet does not count.
const MAX_CSS_BYTES: usize = 1 << 20;
/// The largest number of top-level rules that the engine reads.
const MAX_RULES: usize = 8192;
/// The largest number of selectors that the engine reads in all rules.
const MAX_SELECTORS: usize = 16_384;
/// The largest number of declarations that the engine reads in one rule.
const MAX_DECLARATIONS: usize = 256;
/// The largest number of stored class/tag/id box rules.
const MAX_BOX_RULES: usize = 2048;
/// The largest number of stored link pseudo-element rules.
const MAX_LINK_PSEUDO_RULES: usize = 256;
/// The largest number of items in one CSS `content:` list.
const MAX_CONTENT_ITEMS: usize = 32;
/// The largest total UTF-8 byte length of literal text in one CSS `content:` list.
const MAX_CONTENT_TEXT_BYTES: usize = 512;
/// The largest byte length of a CSS `string()` / `string-set` identifier.
const MAX_STRING_NAME_BYTES: usize = 64;
/// Maximum allowed magnitude for `flex-grow` and `flex-shrink`.
const MAX_FLEX_FACTOR: f64 = 1.0e6;

/// The `@page` selector of one rule in a selector list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PageTarget {
    /// `@page`, optionally with a page name (`@page cover`).
    Named(Option<String>),
    /// `@page :first`, `@page cover:first`, or the named variants.
    Pseudo(Option<String>, PagePseudo),
}

/// The pseudo-class of an `@page` selector.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PagePseudo {
    First,
    Left,
    Right,
    /// `:nth(An+B of <name>)`. The page groups syntax requires the name.
    Nth(NthOf, String),
}

/// Parsed target for a link pseudo-element selector.
struct LinkPseudoTarget {
    pos: LinkPseudoPos,
    ancestor_class: Option<String>,
    ancestor_id: Option<String>,
    link_class: Option<String>,
    internal_only: bool,
}

/// The rules of the sheet that one selector list sets.
#[derive(Default)]
struct Targets {
    pages: Vec<PageTarget>,
    body: bool,
    para: bool,
    headings: [bool; 6],
    box_selectors: Vec<BoxSelector>,
    link_pseudos: Vec<LinkPseudoTarget>,
}

impl Targets {
    fn any(&self) -> bool {
        !self.pages.is_empty()
            || self.body
            || self.para
            || self.headings.contains(&true)
            || !self.box_selectors.is_empty()
            || !self.link_pseudos.is_empty()
    }

    fn add(&mut self, selector: &str) {
        let selector = selector.trim();
        if selector.is_empty() {
            return;
        }
        if let Some(page) = parse_page_selector(selector) {
            if !self.pages.contains(&page) {
                self.pages.push(page);
            }
            return;
        }
        if let Some(lp) = parse_link_pseudo_selector(selector) {
            self.link_pseudos.push(lp);
            return;
        }
        if ["body", "html", ":root"]
            .iter()
            .any(|name| selector.eq_ignore_ascii_case(name))
        {
            self.body = true;
            return;
        }
        if selector.eq_ignore_ascii_case("p") {
            self.para = true;
            return;
        }
        if let [b'h' | b'H', digit @ b'1'..=b'6'] = selector.as_bytes()
            && let Some(slot) = self.headings.get_mut(usize::from(digit - b'1'))
        {
            *slot = true;
            return;
        }
        if let Some(bs) = parse_box_selector(selector)
            && !self.box_selectors.contains(&bs)
        {
            self.box_selectors.push(bs);
        }
    }
}

/// Parses a style sheet. Unknown rules and declarations do not count.
///
/// The work is linear in the size of the style sheet: each declaration
/// block is parsed once, and only when a selector of the rule is one that
/// the engine uses. [`MAX_CSS_BYTES`], [`MAX_RULES`], [`MAX_SELECTORS`],
/// [`MAX_DECLARATIONS`], [`MAX_BOX_RULES`] and [`MAX_LINK_PSEUDO_RULES`]
/// bound the input.
pub(super) fn parse_sheet(css: &str) -> Sheet {
    let mut sheet = Sheet::default();
    let mut cut = css.len().min(MAX_CSS_BYTES);
    while !css.is_char_boundary(cut) {
        cut -= 1;
    }
    let css = strip_comments(str_to(css, cut));
    let mut selector_budget = MAX_SELECTORS;
    let mut box_rule_count = 0usize;
    let mut order = 0usize;
    let mut rest = css.as_str();
    let mut rule_count = 0usize;

    while rule_count < MAX_RULES {
        let Some((selectors, body, after)) = next_block(rest) else {
            break;
        };
        rest = after;
        rule_count += 1;

        let mut targets = Targets::default();
        if !parse_page_prelude(selectors, &mut selector_budget, &mut targets) {
            for selector in selectors.split(',') {
                if selector_budget == 0 {
                    break;
                }
                selector_budget -= 1;
                targets.add(selector);
            }
        }
        if !targets.any() {
            if selector_budget == 0 {
                break;
            }
            continue;
        }

        if !targets.pages.is_empty() {
            let mut parsed = PageRule::default();
            parse_page_block(body, &mut parsed);
            for target in &targets.pages {
                match target {
                    PageTarget::Named(None) => sheet.page.default.merge(&parsed),
                    PageTarget::Named(Some(name)) => {
                        sheet.page.named_rule_mut(name).base.merge(&parsed);
                    }
                    PageTarget::Pseudo(name, pseudo) => {
                        let named = name.as_deref().map(|n| sheet.page.named_rule_mut(n));
                        match (named, pseudo) {
                            (None, PagePseudo::First) => sheet.page.first.merge(&parsed),
                            (None, PagePseudo::Left) => sheet.page.left.merge(&parsed),
                            (None, PagePseudo::Right) => sheet.page.right.merge(&parsed),
                            (None, PagePseudo::Nth(nth, of_name)) => {
                                sheet
                                    .page
                                    .nth
                                    .push((*nth, Some(of_name.clone()), parsed.clone()));
                            }
                            (Some(rules), PagePseudo::First) => rules.first.merge(&parsed),
                            (Some(rules), PagePseudo::Left) => rules.left.merge(&parsed),
                            (Some(rules), PagePseudo::Right) => rules.right.merge(&parsed),
                            (Some(rules), PagePseudo::Nth(nth, _)) => {
                                rules.nth.push((*nth, parsed.clone()));
                            }
                        }
                    }
                }
            }
        }

        let need_decls = targets.body
            || targets.para
            || targets.headings.contains(&true)
            || !targets.box_selectors.is_empty()
            || !targets.link_pseudos.is_empty();
        if need_decls {
            let decls = declarations(body);
            if targets.body {
                apply(&mut sheet.body, &decls);
            }
            if targets.para {
                apply(&mut sheet.para, &decls);
            }
            for (rule, set) in sheet.headings.iter_mut().zip(targets.headings) {
                if set {
                    apply(rule, &decls);
                }
            }
            if !targets.box_selectors.is_empty() && box_rule_count < MAX_BOX_RULES {
                let mut box_rule = BoxRule::default();
                parse_box_declarations(&decls, &mut box_rule);
                if !box_rule.is_empty() {
                    for selector in targets.box_selectors {
                        if box_rule_count >= MAX_BOX_RULES {
                            break;
                        }
                        order += 1;
                        box_rule_count += 1;
                        sheet.insert_box_rule(selector, order, box_rule.clone());
                    }
                }
            }
            if !targets.link_pseudos.is_empty()
                && sheet.link_pseudo.len() < MAX_LINK_PSEUDO_RULES
                && let Some(lp_style) = parse_link_pseudo_body(&decls)
            {
                for target in targets.link_pseudos {
                    if sheet.link_pseudo.len() >= MAX_LINK_PSEUDO_RULES {
                        break;
                    }
                    sheet.link_pseudo.push(LinkPseudoRule {
                        pos: target.pos,
                        ancestor_class: target.ancestor_class,
                        ancestor_id: target.ancestor_id,
                        link_class: target.link_class,
                        internal_only: target.internal_only,
                        leader: match lp_style.content.first() {
                            Some(ContentItem::Leader(kind)) => Some(*kind),
                            _ => None,
                        },
                        content: lp_style.content.clone(),
                        color: lp_style.color,
                        bold: lp_style.bold,
                        italic: lp_style.italic,
                        font_size: lp_style.font_size,
                    });
                }
            }
        }

        if selector_budget == 0 {
            break;
        }
    }

    sheet.page_size = sheet.page.default.size;
    sheet.margin = sheet.page.default.margin_top;
    sheet
}

/// Strips `/* ... */` comments while preserving string literals (`"..."` and `'...'`).
fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let bytes = css.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                out.push('\\');
                i += 1;
                let ch = str_from(css, i).chars().next().unwrap_or('\0');
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
            let ch = str_from(css, i).chars().next().unwrap_or('\0');
            out.push(ch);
            if b == q {
                quote = None;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && bytes.get(i..i + 2) != Some(b"*/") {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                break;
            }
            continue;
        }
        let ch = str_from(css, i).chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Scans the next top-level `prelude { body }` block, handling nested `{ ... }`
/// blocks and quoted strings.
fn next_block(css: &str) -> Option<(&str, &str, &str)> {
    let bytes = css.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    let mut open = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'{' => {
                open = Some(i);
                i += 1;
                break;
            }
            _ => {}
        }
        i += 1;
    }
    let open = open?;
    let mut depth = 1usize;
    let mut close = bytes.len();
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    close = i;
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let prelude = str_to(css, open);
    let body = str_range(css, open + 1, close);
    let after = if close < bytes.len() {
        str_from(css, close + 1)
    } else {
        ""
    };
    Some((prelude, body, after))
}

/// Strips an ASCII case-insensitive `@page` prefix without slicing mid-UTF-8.
fn strip_at_page_prefix(s: &str) -> Option<&str> {
    let (head, rest) = s.split_at_checked(5)?;
    if !head.eq_ignore_ascii_case("@page") {
        return None;
    }
    match rest.as_bytes().first() {
        None | Some(b' ' | b'\t' | b'\n' | b'\r' | b':' | b',') => Some(rest),
        Some(_) => None,
    }
}

/// Splits `s` into its leading CSS identifier and the rest.
fn split_css_ident(s: &str) -> (&str, &str) {
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(s.len());
    (str_to(s, end), str_from(s, end))
}

/// Parses `:first`, `:left`, `:right`, or `:nth(An+B of <name>)`.
fn parse_page_pseudo(rest: &str) -> Option<PagePseudo> {
    if rest.eq_ignore_ascii_case(":first") {
        Some(PagePseudo::First)
    } else if rest.eq_ignore_ascii_case(":left") {
        Some(PagePseudo::Left)
    } else if rest.eq_ignore_ascii_case(":right") {
        Some(PagePseudo::Right)
    } else {
        let (head, args) = rest.split_at_checked(5)?;
        if !head.eq_ignore_ascii_case(":nth(") {
            return None;
        }
        let inner = args.strip_suffix(')')?;
        let (an_plus_b, of_name) = split_nth_of(inner)?;
        let (a, b) = parse_an_plus_b(an_plus_b)?;
        Some(PagePseudo::Nth(NthOf { a, b }, of_name?))
    }
}

/// Splits the inside of `:nth(...)` into `An+B` and the optional `of <name>`.
fn split_nth_of(inner: &str) -> Option<(&str, Option<String>)> {
    let lower = inner.to_ascii_lowercase();
    let Some(at) = lower.find(" of ") else {
        return Some((inner.trim(), None));
    };
    let an_plus_b = inner.get(..at)?.trim();
    let name = inner.get(at + 4..)?.trim();
    if !is_css_ident(name) || name.len() > MAX_STRING_NAME_BYTES {
        return None;
    }
    Some((an_plus_b, Some(name.to_owned())))
}

/// Parses a CSS `An+B` microsyntax expression, e.g. `1`, `odd`, `2n+1`,
/// `-n+3`, `n`, `3n`.
fn parse_an_plus_b(expr: &str) -> Option<(i64, i64)> {
    let compact: String = expr
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match compact.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        "" => return None,
        _ => {}
    }
    let Some(n_at) = compact.find('n') else {
        return Some((0, compact.parse().ok()?));
    };
    let a = match &compact[..n_at] {
        "" | "+" => 1,
        "-" => -1,
        digits => digits.parse().ok()?,
    };
    let tail = &compact[n_at + 1..];
    let b = if tail.is_empty() {
        0
    } else {
        tail.parse().ok()?
    };
    Some((a, b))
}

fn parse_page_pseudo_target(name: Option<String>, pseudo: &str) -> Option<PageTarget> {
    let rest = pseudo.trim();
    if rest.is_empty() {
        return Some(PageTarget::Named(name));
    }
    if !rest.starts_with(':') {
        return None;
    }
    Some(PageTarget::Pseudo(name, parse_page_pseudo(rest)?))
}

/// Parses the part of an `@page` selector after the `@page` keyword: an
/// optional page name and an optional pseudo-class.
fn parse_page_selector_body(rest: &str) -> Option<PageTarget> {
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(PageTarget::Named(None));
    }
    if rest.starts_with(':') {
        return parse_page_pseudo_target(None, rest);
    }
    let (name, after) = split_css_ident(rest);
    if !is_css_ident(name) || name.len() > MAX_STRING_NAME_BYTES {
        return None;
    }
    parse_page_pseudo_target(Some(name.to_owned()), after)
}

/// Parses an `@page` rule prelude, supporting comma-separated pseudo-class
/// lists like `@page :left, :right` and `@page :left, @page :right`.
fn parse_page_prelude(prelude: &str, selector_budget: &mut usize, targets: &mut Targets) -> bool {
    let trimmed = prelude.trim();
    if strip_at_page_prefix(trimmed).is_none() {
        return false;
    }
    for part in trimmed.split(',') {
        if *selector_budget == 0 {
            break;
        }
        *selector_budget -= 1;
        let part = part.trim();
        let rest = strip_at_page_prefix(part).unwrap_or(part);
        if let Some(page) = parse_page_selector_body(rest)
            && !targets.pages.contains(&page)
        {
            targets.pages.push(page);
        }
    }
    true
}

fn parse_page_selector(selector: &str) -> Option<PageTarget> {
    let rest = strip_at_page_prefix(selector.trim())?;
    parse_page_selector_body(rest)
}

/// Parses the CSS `page` property: `auto` or a page name.
fn parse_page_name(value: &str) -> Option<Option<String>> {
    let name = value.trim();
    if name.eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    if is_css_ident(name) && name.len() <= MAX_STRING_NAME_BYTES {
        return Some(Some(name.to_owned()));
    }
    None
}

/// Parses declarations and nested margin-box rules inside an `@page` block.
fn parse_page_block(body: &str, rule: &mut PageRule) {
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut count = 0usize;
    while i < bytes.len() && count < MAX_DECLARATIONS {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b';') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        count += 1;
        if bytes.get(i) == Some(&b'@') {
            // Nested margin-box at-rule, e.g. `@top-left { ... }`.
            let Some((at_name, box_body, after)) = next_block(str_from(body, i)) else {
                break;
            };
            if let Some(pos) = MarginBoxPos::parse(at_name) {
                let decls = declarations(box_body);
                let mut mbox = MarginBoxRule::default();
                apply_margin_box(&mut mbox, &decls);
                match &mut rule.boxes[pos.index()] {
                    Some(existing) => existing.merge(&mbox),
                    slot @ None => *slot = Some(mbox),
                }
            }
            i = body.len() - after.len();
            continue;
        }
        // Scan one declaration up to `;` or nested `@` or end, respecting quotes.
        let start = i;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b';' {
                break;
            }
            i += 1;
        }
        let decl = str_range(body, start, i);
        if let Some((name, value)) = decl.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim().trim_end_matches("!important").trim();
            match name.as_str() {
                "size" => rule.size = parse_page_size(value).or(rule.size),
                "margin" => {
                    if let Some((t, r, b, l)) = parse_four_margins(value) {
                        rule.margin_top = Some(t);
                        rule.margin_right = Some(r);
                        rule.margin_bottom = Some(b);
                        rule.margin_left = Some(l);
                    }
                }
                "margin-top" => {
                    rule.margin_top = parse_non_neg_pts(value).or(rule.margin_top);
                }
                "margin-right" => {
                    rule.margin_right = parse_non_neg_pts(value).or(rule.margin_right);
                }
                "margin-bottom" => {
                    rule.margin_bottom = parse_non_neg_pts(value).or(rule.margin_bottom);
                }
                "margin-left" => {
                    rule.margin_left = parse_non_neg_pts(value).or(rule.margin_left);
                }
                "counter-reset" => {
                    rule.page_counter_start =
                        parse_page_counter_reset(value).or(rule.page_counter_start);
                }
                _ => {}
            }
        }
        if i < bytes.len() && bytes[i] == b';' {
            i += 1;
        }
    }
}

fn apply_margin_box(mbox: &mut MarginBoxRule, decls: &[(String, String)]) {
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        match name.as_str() {
            "content" => {
                if let Some(parsed) = parse_content(value) {
                    mbox.content = Some(parsed);
                }
            }
            "font-size" => mbox.font_size = size(value).or(mbox.font_size),
            "color" => mbox.color = parse_color(value).or(mbox.color),
            "font-weight" => {
                mbox.bold = Some(
                    matches!(lower.as_str(), "bold" | "bolder")
                        || lower.parse::<u32>().is_ok_and(|w| w >= 600),
                );
            }
            "font-style" => mbox.italic = Some(lower == "italic" || lower == "oblique"),
            "font-family" => mbox.family = FontFamily::parse(value).or(mbox.family.take()),
            "text-align" => mbox.text_align = Align::parse(value).or(mbox.text_align),
            "border-top" => {
                if let Some(parsed) = parse_border_value(value) {
                    mbox.border_top =
                        Some(parsed.map(|(c, w)| (c.unwrap_or([0.78, 0.80, 0.84]), w)));
                }
            }
            "border-bottom" => {
                if let Some(parsed) = parse_border_value(value) {
                    mbox.border_bottom =
                        Some(parsed.map(|(c, w)| (c.unwrap_or([0.78, 0.80, 0.84]), w)));
                }
            }
            _ => {}
        }
    }
}

/// Parses a CSS `@page { size: ... }` value, supporting paper names with
/// optional `landscape`/`portrait` orientation and two whitespace-separated
/// lengths (e.g. `6in 9in`).
pub(super) fn parse_page_size(value: &str) -> Option<PageSize> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(direct) = PageSize::parse(trimmed) {
        return Some(direct);
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if let [t0, t1] = tokens.as_slice() {
        let a = t0.to_ascii_lowercase();
        let b = t1.to_ascii_lowercase();
        let orient = |name: &str, mode: &str| -> Option<PageSize> {
            let base = PageSize::parse(name)?;
            let (w, h) = base.dimensions();
            match mode {
                "landscape" => Some(PageSize::Custom {
                    width_pt: w.max(h),
                    height_pt: w.min(h),
                }),
                "portrait" => Some(PageSize::Custom {
                    width_pt: w.min(h),
                    height_pt: w.max(h),
                }),
                _ => None,
            }
        };
        if let Some(ps) = orient(&a, &b).or_else(|| orient(&b, &a)) {
            return Some(ps);
        }
        // Two whitespace-separated lengths: e.g. `210mm 297mm` or `6in 9in`.
        let w = parse_points(t0).filter(|p| *p > 0.0)?;
        let h = parse_points(t1).filter(|p| *p > 0.0)?;
        return Some(PageSize::Custom {
            width_pt: w,
            height_pt: h,
        });
    }
    None
}

/// Parses `counter-reset: page N` (or `counter-reset: none`). The value is
/// the 1-based number of the page that the reset applies to.
fn parse_page_counter_reset(value: &str) -> Option<u64> {
    let mut tokens = value.split_whitespace();
    let name = tokens.next()?;
    if name.eq_ignore_ascii_case("none") {
        return None;
    }
    if !name.eq_ignore_ascii_case("page") {
        return None;
    }
    let value = tokens.next()?;
    if tokens.next().is_some() {
        return None;
    }
    value.parse::<u64>().ok()
}

fn parse_non_neg_pts(value: &str) -> Option<f64> {
    parse_points(value).filter(|p| p.is_finite() && *p >= 0.0)
}

fn parse_four_margins(value: &str) -> Option<(f64, f64, f64, f64)> {
    let mut parts = [0.0f64; 5];
    let mut n = 0usize;
    for tok in value.split_whitespace() {
        if n == 5 {
            return None;
        }
        parts[n] = parse_non_neg_pts(tok)?;
        n += 1;
    }
    match &parts[..n] {
        [a] => Some((*a, *a, *a, *a)),
        [v, h] => Some((*v, *h, *v, *h)),
        [t, h, b] => Some((*t, *h, *b, *h)),
        [t, r, b, l] => Some((*t, *r, *b, *l)),
        _ => None,
    }
}

/// Truncates `text` to at most `max_bytes` UTF-8 bytes on a char boundary.
fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    str_to(text, cut)
}

/// Splits `args` on top-level commas (outside nested parentheses and quotes).
fn split_top_level_commas(args: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = args.as_bytes();
    let mut i = 0;
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(str_range(args, start, i));
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(str_from(args, start));
    out
}

/// Parses the argument of `leader()` as a single quoted string. A dot string
/// fills with dots and a space string fills with spaces. Every other value,
/// including an empty string, is unsupported.
fn parse_leader(args: &str) -> Option<LeaderKind> {
    let trimmed = args.trim();
    let quote = trimmed.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let (text, end) = parse_css_string(trimmed, 0)?;
    if end != trimmed.len() {
        return None;
    }
    match text.as_str() {
        "." => Some(LeaderKind::Dots),
        " " => Some(LeaderKind::Space),
        _ => None,
    }
}

/// Parses `target-counter(attr(href [url]), page [, style])`. Returns the
/// counter style, or `None` when the expression is not one the engine uses.
fn parse_target_counter_page(args: &str) -> Option<CounterStyle> {
    let parts = split_top_level_commas(args);
    let (Some(&p0), Some(&p1)) = (parts.first(), parts.get(1)) else {
        return None;
    };
    if parts.len() > 3 {
        return None;
    }
    let url_arg = p0.trim();
    let (attr_head, attr_rest) = url_arg.split_at_checked(5)?;
    let attr_inner = attr_rest.strip_suffix(')')?;
    if !attr_head.eq_ignore_ascii_case("attr(") {
        return None;
    }
    let attr_tokens: Vec<&str> = attr_inner.split_whitespace().collect();
    let valid_href = match attr_tokens.as_slice() {
        [name] => name.eq_ignore_ascii_case("href"),
        [name, kind] => name.eq_ignore_ascii_case("href") && kind.eq_ignore_ascii_case("url"),
        _ => false,
    };
    if !valid_href {
        return None;
    }
    if !p1.trim().eq_ignore_ascii_case("page") {
        return None;
    }
    match parts.get(2) {
        Some(style) if is_css_ident(style.trim()) => {
            Some(CounterStyle::parse(style).unwrap_or_default())
        }
        Some(_) => None,
        None => Some(CounterStyle::Decimal),
    }
}

/// Parses a CSS `content:` value into `Some(None)` for `none`/`normal`, or
/// `Some(Some(items))` for quoted strings, `counter(page)`, `counter(pages)`,
/// `counter(group-pages)`, `string(...)`, `target-counter(attr(href), page)`,
/// and `leader('.')` / `leader(" ")`.
pub(super) fn parse_content(value: &str) -> Option<Option<Vec<ContentItem>>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("normal") {
        return Some(None);
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    let mut items = Vec::new();
    let mut total_text_bytes = 0usize;
    let mut parsed_any = false;
    while i < bytes.len() && items.len() < MAX_CONTENT_ITEMS {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let (text, next_i) = parse_css_string(trimmed, i)?;
            parsed_any = true;
            if !text.is_empty() && total_text_bytes < MAX_CONTENT_TEXT_BYTES {
                let remaining = MAX_CONTENT_TEXT_BYTES - total_text_bytes;
                let clipped = truncate_utf8(&text, remaining);
                if !clipped.is_empty() {
                    total_text_bytes += clipped.len();
                    items.push(ContentItem::Text(clipped.to_owned()));
                }
            }
            i = next_i;
            continue;
        }
        // Function call token like `counter(...)`, `string(...)`, `target-counter(...)`.
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_')
        {
            i += 1;
        }
        let func = str_range(trimmed, start, i);
        if bytes.get(i) == Some(&b'(') {
            let (args, next_i) = scan_parens(trimmed, i)?;
            i = next_i;
            match func.to_ascii_lowercase().as_str() {
                "counter" => {
                    let parts = split_top_level_commas(args);
                    let first = parts.first().map_or("", |p| p.trim());
                    let style = parts
                        .get(1)
                        .and_then(|s| CounterStyle::parse(s))
                        .unwrap_or_default();
                    if first.eq_ignore_ascii_case("page") {
                        items.push(ContentItem::CounterPage(style));
                        parsed_any = true;
                    } else if first.eq_ignore_ascii_case("pages") {
                        items.push(ContentItem::CounterPages);
                        parsed_any = true;
                    } else if first.eq_ignore_ascii_case("group-pages") {
                        items.push(ContentItem::CounterGroupPages);
                        parsed_any = true;
                    }
                }
                "string" => {
                    let mut parts = args.split(',');
                    let name = parts.next().unwrap_or("").trim();
                    if !name.is_empty() && name.len() <= MAX_STRING_NAME_BYTES && is_css_ident(name)
                    {
                        let policy = match parts
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase()
                            .as_str()
                        {
                            "last" => StringPolicy::Last,
                            "start" => StringPolicy::Start,
                            _ => StringPolicy::First,
                        };
                        items.push(ContentItem::StringRef(name.to_owned(), policy));
                        parsed_any = true;
                    }
                }
                "target-counter" => {
                    if let Some(style) = parse_target_counter_page(args) {
                        items.push(ContentItem::TargetCounterPage(style));
                        parsed_any = true;
                    }
                }
                "leader" => {
                    if let Some(kind) = parse_leader(args) {
                        items.push(ContentItem::Leader(kind));
                        parsed_any = true;
                    }
                }
                _ => {}
            }
            continue;
        }
        // Unknown bare token: advance to next whitespace to avoid stalling.
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    parsed_any.then_some(Some(items))
}

fn parse_css_string(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    let quote = *bytes.get(start)?;
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == quote {
            return Some((out, i + 1));
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 1;
            let esc = bytes[i];
            match esc {
                b'n' | b'r' => {
                    out.push(' ');
                    i += 1;
                }
                b't' => {
                    out.push(' ');
                    i += 1;
                }
                b'"' | b'\'' | b'\\' => {
                    out.push(esc as char);
                    i += 1;
                }
                c if c.is_ascii_hexdigit() => {
                    let hex_start = i;
                    while i < bytes.len() && i - hex_start < 6 && bytes[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                    if let Ok(code) = u32::from_str_radix(str_range(s, hex_start, i), 16)
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(if ch == '\n' || ch == '\r' { ' ' } else { ch });
                    }
                    if bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                        i += 1;
                    }
                }
                _ => {
                    let ch = str_from(s, i).chars().next().unwrap_or('\0');
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
            continue;
        }
        let ch = str_from(s, i).chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    Some((out, i))
}

fn scan_parens(s: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 1usize;
    let mut i = open + 1;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((str_range(s, open + 1, i), i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Splits a declaration block on `;` while keeping strings and parenthesized
/// expressions intact.
pub(super) fn declarations(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() && out.len() < MAX_DECLARATIONS {
        let start = i;
        let mut quote: Option<u8> = None;
        let mut parens = 0usize;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' => parens += 1,
                b')' => parens = parens.saturating_sub(1),
                b';' if parens == 0 => break,
                _ => {}
            }
            i += 1;
        }
        let decl = str_range(body, start, i);
        if let Some((name, value)) = decl.split_once(':') {
            let value = value.trim().trim_end_matches("!important").trim();
            out.push((name.trim().to_ascii_lowercase(), value.to_owned()));
        }
        if i < bytes.len() && bytes[i] == b';' {
            i += 1;
        }
    }
    out
}

fn apply(rule: &mut Rule, decls: &[(String, String)]) {
    for (name, value) in decls {
        match name.as_str() {
            "font-size" => rule.font_size = size(value).or(rule.font_size),
            "line-height" => {
                rule.line_height = line_height(value).or(rule.line_height);
            }
            "margin" => {
                let parts: Vec<&str> = value.split_whitespace().collect();
                let top = parts.first().copied().and_then(size);
                let bottom = match parts.len() {
                    3 | 4 => parts.get(2).copied().and_then(size),
                    _ => top,
                };
                rule.margin_top = top.or(rule.margin_top);
                rule.margin_bottom = bottom.or(rule.margin_bottom);
            }
            "margin-top" => rule.margin_top = size(value).or(rule.margin_top),
            "margin-bottom" => rule.margin_bottom = size(value).or(rule.margin_bottom),
            "color" => rule.color = parse_color(value).or(rule.color),
            "font-family" => rule.family = FontFamily::parse(value).or(rule.family.take()),
            "columns" | "column-count" => {
                rule.columns = value
                    .split_whitespace()
                    .find_map(|part| part.parse::<usize>().ok())
                    .map(|count| count.clamp(1, 2))
                    .or(rule.columns);
            }
            "text-align" => {
                rule.text_align = Align::parse(value).or(rule.text_align);
            }
            "direction" => {
                rule.direction = parse_direction(value).or(rule.direction);
            }
            "hyphens" | "-webkit-hyphens" => {
                rule.hyphens = Hyphens::parse(value).or(rule.hyphens);
            }
            "hanging-punctuation" => {
                rule.protrusion = parse_hanging_punctuation(value).or(rule.protrusion);
            }
            "text-autospace" => {
                rule.text_autospace = TextAutospace::parse(value).or(rule.text_autospace);
            }
            "text-spacing-trim" => {
                rule.text_spacing_trim = TextSpacingTrim::parse(value).or(rule.text_spacing_trim);
            }
            "line-break" => {
                rule.line_break = parse_line_break(value).or(rule.line_break);
            }
            "word-break" => {
                rule.word_break = parse_word_break(value).or(rule.word_break);
            }
            "text-indent" => {
                rule.text_indent = size(value).or(rule.text_indent);
            }
            "text-emphasis" | "-webkit-text-emphasis" => {
                apply_emphasis_shorthand(&mut rule.text_emphasis, value);
            }
            "text-emphasis-style" | "-webkit-text-emphasis-style" => {
                apply_emphasis_style(&mut rule.text_emphasis, value);
            }
            "text-emphasis-color" | "-webkit-text-emphasis-color" => {
                if let Some(col) = parse_color(value)
                    && let Some(Some(em)) = rule.text_emphasis.as_mut()
                {
                    em.color = Some(col);
                }
            }
            "text-emphasis-position" | "-webkit-text-emphasis-position" => {
                if let Some(pos) = parse_emphasis_position(value)
                    && let Some(Some(em)) = rule.text_emphasis.as_mut()
                {
                    em.position = pos;
                }
            }
            "microtype" | "-weavon-microtype" => {
                if let Some(enabled) = parse_bool_flag(value) {
                    rule.protrusion = Some(enabled);
                    rule.expansion = Some(enabled);
                }
            }
            "break-before" | "page-break-before" => {
                rule.break_before = parse_break_before(value).or(rule.break_before);
            }
            "break-inside" | "page-break-inside" => {
                rule.break_inside = parse_break_inside(value).or(rule.break_inside);
            }
            "break-after" | "page-break-after" => {
                rule.break_after = parse_break_after(value).or(rule.break_after);
            }
            "string-set" => {
                rule.string_set = parse_string_set(value).or_else(|| rule.string_set.clone());
            }
            "page" => rule.page = parse_page_name(value).or_else(|| rule.page.clone()),
            "display" => match value.to_ascii_lowercase().as_str() {
                "none" => rule.display = Some(Display::None),
                "flex" | "inline-flex" => rule.display = Some(Display::Flex),
                "block" | "inline" | "inline-block" => rule.display = Some(Display::Block),
                _ => {}
            },
            _ => {}
        }
    }
}

/// Parses a CSS or HTML `direction` value (`rtl` or `ltr`).
pub(super) fn parse_direction(value: &str) -> Option<Direction> {
    match value.trim().to_ascii_lowercase().as_str() {
        "rtl" => Some(Direction::Rtl),
        "ltr" => Some(Direction::Ltr),
        _ => None,
    }
}

/// Applies box, flex, visual, and break declarations into a [`BoxRule`].
pub(super) fn parse_box_declarations(decls: &[(String, String)], out: &mut BoxRule) {
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        match name.as_str() {
            "display" => match lower.as_str() {
                "flex" | "inline-flex" => out.display = Some(Display::Flex),
                "block" | "inline" | "inline-block" => out.display = Some(Display::Block),
                "none" => out.display = Some(Display::None),
                _ => {}
            },
            "flex-direction" => match lower.as_str() {
                "row" => out.flex_direction = Some(FlexDirection::Row),
                "column" => out.flex_direction = Some(FlexDirection::Column),
                _ => {}
            },
            "direction" => {
                out.direction = parse_direction(value).or(out.direction);
            }
            "page" => out.page = parse_page_name(value).or_else(|| out.page.clone()),
            "flex-wrap" => match lower.as_str() {
                "wrap" => out.flex_wrap = Some(FlexWrap::Wrap),
                "nowrap" => out.flex_wrap = Some(FlexWrap::Nowrap),
                _ => {}
            },
            "flex-flow" => {
                for tok in lower.split_whitespace() {
                    match tok {
                        "row" => out.flex_direction = Some(FlexDirection::Row),
                        "column" => out.flex_direction = Some(FlexDirection::Column),
                        "wrap" => out.flex_wrap = Some(FlexWrap::Wrap),
                        "nowrap" => out.flex_wrap = Some(FlexWrap::Nowrap),
                        _ => {}
                    }
                }
            }
            "gap" | "grid-gap" => {
                let parts: Vec<f64> = value
                    .split_whitespace()
                    .take(2)
                    .filter_map(parse_non_neg_pts)
                    .collect();
                match parts[..] {
                    [both] => {
                        out.row_gap = Some(both);
                        out.column_gap = Some(both);
                    }
                    [row, col] => {
                        out.row_gap = Some(row);
                        out.column_gap = Some(col);
                    }
                    _ => {}
                }
            }
            "column-gap" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.column_gap = Some(pts);
                }
            }
            "row-gap" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.row_gap = Some(pts);
                }
            }
            "justify-content" => match lower.as_str() {
                "flex-start" | "start" | "left" => {
                    out.justify_content = Some(JustifyContent::FlexStart);
                }
                "center" => out.justify_content = Some(JustifyContent::Center),
                "flex-end" | "end" | "right" => {
                    out.justify_content = Some(JustifyContent::FlexEnd);
                }
                "space-between" => out.justify_content = Some(JustifyContent::SpaceBetween),
                "space-around" => out.justify_content = Some(JustifyContent::SpaceAround),
                "space-evenly" => out.justify_content = Some(JustifyContent::SpaceEvenly),
                _ => {}
            },
            "align-items" => match lower.as_str() {
                "stretch" => out.align_items = Some(AlignItems::Stretch),
                "flex-start" | "start" => out.align_items = Some(AlignItems::FlexStart),
                "flex-end" | "end" => out.align_items = Some(AlignItems::FlexEnd),
                "center" => out.align_items = Some(AlignItems::Center),
                _ => {}
            },
            "flex" => apply_flex_shorthand(value, out),
            "flex-grow" => {
                if let Ok(v) = lower.parse::<f64>()
                    && v.is_finite()
                    && v >= 0.0
                {
                    out.flex_grow = Some(v.clamp(0.0, MAX_FLEX_FACTOR));
                }
            }
            "flex-shrink" => {
                if let Ok(v) = lower.parse::<f64>()
                    && v.is_finite()
                    && v >= 0.0
                {
                    out.flex_shrink = Some(v.clamp(0.0, MAX_FLEX_FACTOR));
                }
            }
            "flex-basis" => {
                if let Some(basis) = parse_flex_basis(value) {
                    out.flex_basis = Some(basis);
                }
            }
            "width" => {
                if let Some(basis) = parse_flex_basis(value) {
                    out.width = Some(basis);
                }
            }
            "min-width" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.min_width = Some(pts);
                }
            }
            "vertical-align" => {
                out.vertical_align = VerticalAlign::parse(value).or(out.vertical_align);
            }
            "background" => {
                if let Some(color) = parse_background_shorthand(value) {
                    out.fill = Some(color);
                }
            }
            "background-color" => {
                if let Some(color) = parse_background_color(value) {
                    out.fill = Some(color);
                }
            }
            "border" => {
                if let Some(parsed) = parse_border_value(value) {
                    match parsed {
                        Some((color, width)) => {
                            out.border_style = Some(true);
                            out.border_color = Some(color);
                            out.border_width = Some(width);
                        }
                        None => {
                            out.border_style = Some(false);
                            out.border_color = Some(None);
                            out.border_width = Some(0.75);
                        }
                    }
                }
            }
            "border-color" => {
                if let Some(color) = parse_color(value) {
                    out.border_color = Some(Some(color));
                }
            }
            "border-width" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.border_width = Some(if pts == 0.0 {
                        0.0
                    } else {
                        pts.clamp(0.25, 6.0)
                    });
                }
            }
            "border-style" => {
                if matches!(lower.as_str(), "none" | "hidden") {
                    out.border_style = Some(false);
                } else if matches!(
                    lower.as_str(),
                    "solid"
                        | "dashed"
                        | "dotted"
                        | "double"
                        | "groove"
                        | "ridge"
                        | "inset"
                        | "outset"
                ) {
                    out.border_style = Some(true);
                }
            }
            "border-radius" => {
                if let Some(pts) = value.split_whitespace().next().and_then(parse_non_neg_pts) {
                    out.border_radius = Some(pts.clamp(0.0, 36.0));
                }
            }
            "padding" => {
                if let Some((py, px)) = parse_padding_value(value) {
                    out.pad_y = Some(py);
                    out.pad_x = Some(px);
                }
            }
            "padding-top" | "padding-bottom" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.pad_y = Some(pts);
                }
            }
            "padding-left" | "padding-right" => {
                if let Some(pts) = parse_non_neg_pts(value) {
                    out.pad_x = Some(pts);
                }
            }
            "margin" => {
                let parts: Vec<&str> = value.split_whitespace().collect();
                let top = parts.first().copied().and_then(size);
                let bottom = match parts.len() {
                    3 | 4 => parts.get(2).copied().and_then(size),
                    _ => top,
                };
                out.margin_top = top.or(out.margin_top);
                out.margin_bottom = bottom.or(out.margin_bottom);
            }
            "margin-top" => out.margin_top = size(value).or(out.margin_top),
            "margin-bottom" => out.margin_bottom = size(value).or(out.margin_bottom),
            "color" => out.color = parse_color(value).or(out.color),
            "font-weight" => {
                out.bold = Some(
                    matches!(lower.as_str(), "bold" | "bolder")
                        || lower.parse::<u32>().is_ok_and(|weight| weight >= 600),
                );
            }
            "font-style" => out.italic = Some(lower == "italic" || lower == "oblique"),
            "font-family" => out.family = FontFamily::parse(value).or(out.family.take()),
            "text-decoration" | "text-decoration-line" => {
                out.underline |= lower.contains("underline");
                out.strike |= lower.contains("line-through");
            }
            "break-before" | "page-break-before" => {
                out.break_before = parse_break_before(value).or(out.break_before);
            }
            "break-inside" | "page-break-inside" => {
                out.break_inside = parse_break_inside(value).or(out.break_inside);
            }
            "break-after" | "page-break-after" => {
                out.break_after = parse_break_after(value).or(out.break_after);
            }
            "string-set" => {
                out.string_set = parse_string_set(value).or_else(|| out.string_set.clone());
            }
            _ => {}
        }
    }
}

fn apply_flex_shorthand(value: &str, out: &mut BoxRule) {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "none" => {
            out.flex_grow = Some(0.0);
            out.flex_shrink = Some(0.0);
            out.flex_basis = Some(FlexBasis::Auto);
            return;
        }
        "auto" => {
            out.flex_grow = Some(1.0);
            out.flex_shrink = Some(1.0);
            out.flex_basis = Some(FlexBasis::Auto);
            return;
        }
        "initial" => {
            out.flex_grow = Some(0.0);
            out.flex_shrink = Some(1.0);
            out.flex_basis = Some(FlexBasis::Auto);
            return;
        }
        _ => {}
    }
    let tokens = split_tokens(trimmed);
    let mut nums = Vec::new();
    let mut basis: Option<FlexBasis> = None;
    for tok in tokens {
        if let Ok(n) = tok.parse::<f64>()
            && n.is_finite()
            && n >= 0.0
            && nums.len() < 2
        {
            nums.push(n.clamp(0.0, MAX_FLEX_FACTOR));
        } else if let Some(b) = parse_flex_basis(tok) {
            basis = Some(b);
        }
    }
    match (nums.as_slice(), basis) {
        ([grow], None) => {
            out.flex_grow = Some(*grow);
            out.flex_shrink = Some(1.0);
            out.flex_basis = Some(FlexBasis::Percent(0.0));
        }
        ([grow], Some(b)) => {
            out.flex_grow = Some(*grow);
            out.flex_shrink = Some(1.0);
            out.flex_basis = Some(b);
        }
        ([grow, shrink], None) => {
            out.flex_grow = Some(*grow);
            out.flex_shrink = Some(*shrink);
            out.flex_basis = Some(FlexBasis::Percent(0.0));
        }
        ([grow, shrink], Some(b)) => {
            out.flex_grow = Some(*grow);
            out.flex_shrink = Some(*shrink);
            out.flex_basis = Some(b);
        }
        ([], Some(b)) => {
            out.flex_grow = Some(1.0);
            out.flex_shrink = Some(1.0);
            out.flex_basis = Some(b);
        }
        _ => {}
    }
}

/// Parses `auto`, `<length>`, `<percent>`, or `calc(<percent> +/- <length>)`.
pub(super) fn parse_flex_basis(value: &str) -> Option<FlexBasis> {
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

fn parse_calc_basis(inner: &str) -> Option<FlexBasis> {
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

fn parse_break_before(value: &str) -> Option<BreakBefore> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(BreakBefore::Auto),
        "page" | "always" => Some(BreakBefore::Page),
        "left" => Some(BreakBefore::Left),
        "right" => Some(BreakBefore::Right),
        _ => None,
    }
}

fn parse_break_inside(value: &str) -> Option<BreakInside> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(BreakInside::Auto),
        "avoid" | "avoid-page" => Some(BreakInside::Avoid),
        _ => None,
    }
}

fn parse_break_after(value: &str) -> Option<BreakAfter> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(BreakAfter::Auto),
        "avoid" | "avoid-page" => Some(BreakAfter::Avoid),
        "page" | "always" => Some(BreakAfter::Page),
        _ => None,
    }
}

fn parse_string_set(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let name = parts.next()?;
    let rest = parts.next().unwrap_or("");
    if name.len() <= MAX_STRING_NAME_BYTES
        && is_css_ident(name)
        && rest.to_ascii_lowercase().starts_with("content(")
    {
        Some(name.to_owned())
    } else {
        None
    }
}

fn is_css_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Parses a block-element / class / id / simple descendant selector.
fn parse_box_selector(selector: &str) -> Option<BoxSelector> {
    let s = selector.trim();
    if s.is_empty() || s.contains(':') || s.contains('[') || s.contains('@') {
        return None;
    }
    // Split on combinators (`>` or whitespace), keeping at most 2 compound parts.
    let parts: Vec<&str> = s
        .split(|c: char| c.is_ascii_whitespace() || c == '>')
        .filter(|part| !part.is_empty())
        .collect();
    let (ancestor_class, target) = match parts.as_slice() {
        [single] => (None, *single),
        [anc, target] => {
            let anc_cls = parse_simple_class_only(anc)?;
            (Some(anc_cls), *target)
        }
        _ => return None,
    };
    let (tag, class, id) = parse_compound_selector(target)?;
    if tag.is_none() && class.is_none() && id.is_none() {
        return None;
    }
    Some(BoxSelector {
        ancestor_class,
        tag,
        class,
        id,
    })
}

fn parse_simple_class_only(compound: &str) -> Option<String> {
    let (_, class, _) = parse_compound_selector(compound)?;
    class
}

fn parse_compound_selector(
    compound: &str,
) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let mut tag = None;
    let mut class = None;
    let mut id = None;
    let mut rest = compound.trim();
    if rest.is_empty() {
        return None;
    }
    if !rest.starts_with('.') && !rest.starts_with('#') {
        let end = rest.find(['.', '#']).unwrap_or(rest.len());
        let t = str_to(rest, end);
        if !is_css_ident(t) {
            return None;
        }
        tag = Some(t.to_ascii_lowercase());
        rest = str_from(rest, end);
    }
    while let Some(&kind) = rest.as_bytes().first() {
        let after = str_from(rest, 1);
        let end = after.find(['.', '#']).unwrap_or(after.len());
        let name = str_to(after, end);
        if !is_css_ident(name) {
            return None;
        }
        match kind {
            b'.' => {
                if class.is_some() {
                    return None;
                }
                class = Some(name.to_owned());
            }
            b'#' => {
                if id.is_some() {
                    return None;
                }
                id = Some(name.to_owned());
            }
            _ => return None,
        }
        rest = str_from(after, end);
    }
    Some((tag, class, id))
}

/// Parses link pseudo-element selectors like:
/// `a::after`, `a.toc-link::after`, `.toc a::after`, `a[href^="#"]::after`,
/// `.toc a[href^="#"]::after`, `#toc a::after`, `.toc-link::after`.
fn parse_link_pseudo_selector(selector: &str) -> Option<LinkPseudoTarget> {
    let s = selector.trim();
    let (head, pos) = if let Some(h) = s
        .strip_suffix("::after")
        .or_else(|| s.strip_suffix(":after"))
    {
        (h.trim(), LinkPseudoPos::After)
    } else {
        let h = s
            .strip_suffix("::before")
            .or_else(|| s.strip_suffix(":before"))?;
        (h.trim(), LinkPseudoPos::Before)
    };
    if head.is_empty() {
        return None;
    }
    let parts: Vec<&str> = head
        .split(|c: char| c.is_ascii_whitespace() || c == '>')
        .filter(|part| !part.is_empty())
        .collect();
    let (ancestor, target) = match parts.as_slice() {
        [single] => (None, *single),
        [anc, target] => (Some(*anc), *target),
        _ => return None,
    };
    let mut ancestor_class = None;
    let mut ancestor_id = None;
    if let Some(anc) = ancestor {
        let (_, cls, id) = parse_compound_selector(anc)?;
        if cls.is_none() && id.is_none() {
            return None;
        }
        ancestor_class = cls;
        ancestor_id = id;
    }
    // Check optional `[href^="#"]` or `[href^='#']` attribute matcher on target.
    let (target_base, internal_only) = if let Some((before, attr_part)) = target.split_once('[') {
        let inside = attr_part.strip_suffix(']')?.trim();
        let compact: String = inside.chars().filter(|c| !c.is_whitespace()).collect();
        let internal = compact.eq_ignore_ascii_case("href^=\"#\"")
            || compact.eq_ignore_ascii_case("href^='#'")
            || compact.eq_ignore_ascii_case("href^=#");
        if !internal {
            return None;
        }
        (before, true)
    } else {
        (target, false)
    };
    let (tag, link_class, link_id) = parse_compound_selector(target_base)?;
    if link_id.is_some() {
        return None;
    }
    if let Some(t) = &tag
        && !t.eq_ignore_ascii_case("a")
    {
        return None;
    }
    // Either explicitly targets `a` or targets a class (e.g. `.toc-link::after`).
    if tag.is_none() && link_class.is_none() {
        return None;
    }
    Some(LinkPseudoTarget {
        pos,
        ancestor_class,
        ancestor_id,
        link_class,
        internal_only,
    })
}

struct LinkPseudoBody {
    content: Vec<ContentItem>,
    color: Option<Rgb>,
    bold: Option<bool>,
    italic: Option<bool>,
    font_size: Option<Size>,
}

fn parse_link_pseudo_body(decls: &[(String, String)]) -> Option<LinkPseudoBody> {
    let mut content: Option<Vec<ContentItem>> = None;
    let mut color = None;
    let mut bold = None;
    let mut italic = None;
    let mut font_size = None;
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        match name.as_str() {
            "content" => {
                if let Some(Some(items)) = parse_content(value) {
                    content = Some(items);
                }
            }
            "color" => color = parse_color(value).or(color),
            "font-weight" => {
                bold = Some(
                    matches!(lower.as_str(), "bold" | "bolder")
                        || lower.parse::<u32>().is_ok_and(|w| w >= 600),
                );
            }
            "font-style" => italic = Some(lower == "italic" || lower == "oblique"),
            "font-size" => font_size = size(value).or(font_size),
            _ => {}
        }
    }
    let content = content.filter(|items| !items.is_empty())?;
    Some(LinkPseudoBody {
        content,
        color,
        bold,
        italic,
        font_size,
    })
}

pub(super) fn split_tokens(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    for (idx, c) in value.char_indices() {
        match c {
            '(' => {
                if start.is_none() {
                    start = Some(idx);
                }
                depth += 1;
            }
            ')' => {
                if start.is_none() {
                    start = Some(idx);
                }
                depth = depth.saturating_sub(1);
            }
            c if c.is_ascii_whitespace() && depth == 0 => {
                if let Some(from) = start.take() {
                    out.push(str_range(value, from, idx));
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(idx);
                }
            }
        }
    }
    if let Some(from) = start {
        out.push(str_from(value, from));
    }
    out
}

fn parse_border_value(value: &str) -> Option<Option<(Option<Rgb>, f64)>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "none" | "hidden" | "false") {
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
        if matches!(
            lower_tok.as_str(),
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset"
        ) {
            saw_style = true;
            continue;
        }
        match lower_tok.as_str() {
            "thin" => {
                width = Some(0.5);
                continue;
            }
            "medium" => {
                width = Some(1.0);
                continue;
            }
            "thick" => {
                width = Some(2.0);
                continue;
            }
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

pub(super) fn parse_padding_value(value: &str) -> Option<(f64, f64)> {
    let tokens = split_tokens(value);
    if tokens.is_empty() || tokens.len() > 4 {
        return None;
    }
    let parts: Vec<f64> = tokens
        .into_iter()
        .map(parse_non_neg_pts)
        .collect::<Option<_>>()?;
    match parts[..] {
        [all] => Some((all, all)),
        [vert, horiz] => Some((vert, horiz)),
        [top, horiz, bottom] => Some(((top + bottom) / 2.0, horiz)),
        [top, right, bottom, left] => Some(((top + bottom) / 2.0, (left + right) / 2.0)),
        _ => None,
    }
}

fn parse_hanging_punctuation(value: &str) -> Option<bool> {
    let lower = value.trim().to_ascii_lowercase();
    if lower == "none" || lower == "false" || lower == "off" {
        return Some(false);
    }
    if lower.split_whitespace().any(|tok| {
        matches!(
            tok,
            "first" | "last" | "force-end" | "allow-end" | "auto" | "true" | "on"
        )
    }) {
        return Some(true);
    }
    None
}

pub(super) fn parse_bool_flag(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" | "auto" => Some(true),
        "false" | "no" | "off" | "0" | "none" => Some(false),
        _ => None,
    }
}

/// Reads a length or a relative size: `12pt`, `1.5em`, `120%`.
fn size(value: &str) -> Option<Size> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(number) = value
        .strip_suffix("rem")
        .or_else(|| value.strip_suffix("em"))
        .or_else(|| value.strip_suffix("ic"))
    {
        return number
            .trim()
            .parse()
            .ok()
            .filter(|f: &f64| f.is_finite() && *f >= 0.0)
            .map(Size::Relative);
    }
    if let Some(number) = value.strip_suffix('%') {
        return number
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite() && *f >= 0.0)
            .map(|f| Size::Relative(f / 100.0));
    }
    parse_points(&value)
        .filter(|points| *points >= 0.0)
        .map(Size::Points)
}

fn line_height(value: &str) -> Option<f64> {
    match size(value) {
        Some(Size::Relative(factor)) => Some(factor),
        Some(Size::Points(_)) if value.trim().chars().all(|c| c.is_ascii_digit() || c == '.') => {
            value.trim().parse().ok()
        }
        _ => None,
    }
}

fn is_mono(family: &str) -> bool {
    let family = family.to_ascii_lowercase();
    ["mono", "courier", "consol", "menlo", "code"]
        .iter()
        .any(|word| family.contains(word))
}

/// Returns `true` when `name` is a CSS generic family, the short alias
/// `sans` or `mono`, or a CSS-wide keyword. None of these names an
/// installed font file.
pub(super) fn is_generic_family(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "serif"
            | "sans-serif"
            | "sans"
            | "monospace"
            | "mono"
            | "cursive"
            | "fantasy"
            | "system-ui"
            | "ui-serif"
            | "ui-sans-serif"
            | "ui-monospace"
            | "ui-rounded"
            | "math"
            | "emoji"
            | "fangsong"
            | "inherit"
            | "initial"
            | "unset"
            | "revert"
            | "revert-layer"
    )
}

/// The longest `font-family` list the parser keeps, in names.
const MAX_FONT_FAMILIES: usize = 16;

/// The longest `font-family` list the parser keeps, in bytes.
const MAX_FONT_FAMILY_BYTES: usize = 512;

/// A parsed CSS `font-family` list.
///
/// The list keeps the family names in CSS order, without quotes, and a mono
/// flag that selects the bundled monospaced face. A value with no family
/// name is not a declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct FontFamily {
    /// The family names, in CSS order, without quotes or surrounding spaces.
    pub(super) names: Vec<String>,
    /// `true` when the list asks for a monospaced face.
    pub(super) mono: bool,
}

impl FontFamily {
    /// Parses a `font-family` value. Returns `None` when the value holds no
    /// family name.
    pub(super) fn parse(value: &str) -> Option<Self> {
        let mut names = Vec::new();
        let mut total = 0usize;
        let bytes = value.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() && names.len() < MAX_FONT_FAMILIES {
            while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let name = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let (text, next) = parse_css_string(value, i)?;
                i = next;
                text
            } else {
                let start = i;
                while i < bytes.len() && bytes[i] != b',' {
                    i += 1;
                }
                str_range(value, start, i).trim().to_owned()
            };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            total += name.len();
            if total > MAX_FONT_FAMILY_BYTES {
                break;
            }
            names.push(name.to_owned());
        }
        if names.is_empty() {
            return None;
        }
        let mono = names.iter().any(|name| is_mono(name));
        Some(FontFamily { names, mono })
    }
}

/// The styles of a `style` attribute.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct InlineStyle {
    pub(super) color: Option<Rgb>,
    pub(super) background: Option<Rgb>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) family: Option<FontFamily>,
    pub(super) underline: bool,
    pub(super) strike: bool,
    pub(super) emphasis: Option<Option<EmphasisStyle>>,
    pub(super) text_align: Option<Align>,
}

/// Parses a `style` attribute.
pub(super) fn inline_style(style: &str) -> InlineStyle {
    let mut out = InlineStyle::default();
    let mut pending_em_color: Option<Rgb> = None;
    let mut pending_em_pos: Option<EmphasisPosition> = None;
    for (name, value) in declarations(style) {
        let lower = value.to_ascii_lowercase();
        match name.as_str() {
            "text-align" => {
                if let Some(a) = Align::parse(&value) {
                    out.text_align = Some(a);
                }
            }
            "color" => {
                if let Some(color) = parse_color(&value) {
                    out.color = Some(color);
                }
            }
            "background" => {
                if let Some(color) = parse_background_shorthand(&value) {
                    out.background = color;
                }
            }
            "background-color" => {
                if let Some(color) = parse_background_color(&value) {
                    out.background = color;
                }
            }
            "font-weight" => {
                out.bold = Some(
                    matches!(lower.as_str(), "bold" | "bolder")
                        || lower.parse::<u32>().is_ok_and(|weight| weight >= 600),
                );
            }
            "font-style" => out.italic = Some(lower == "italic" || lower == "oblique"),
            "font-family" => out.family = FontFamily::parse(&value).or(out.family.take()),
            "text-decoration" | "text-decoration-line" => {
                out.underline |= lower.contains("underline");
                out.strike |= lower.contains("line-through");
            }
            "text-emphasis" | "-webkit-text-emphasis" => {
                apply_emphasis_shorthand(&mut out.emphasis, &value);
            }
            "text-emphasis-style" | "-webkit-text-emphasis-style" => {
                apply_emphasis_style(&mut out.emphasis, &value);
            }
            "text-emphasis-color" | "-webkit-text-emphasis-color" => {
                if let Some(col) = parse_color(&value) {
                    pending_em_color = Some(col);
                    if let Some(Some(em)) = out.emphasis.as_mut() {
                        em.color = Some(col);
                    }
                }
            }
            "text-emphasis-position" | "-webkit-text-emphasis-position" => {
                if let Some(pos) = parse_emphasis_position(&value) {
                    pending_em_pos = Some(pos);
                    if let Some(Some(em)) = out.emphasis.as_mut() {
                        em.position = pos;
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(Some(em)) = out.emphasis.as_mut() {
        if em.color.is_none() {
            em.color = pending_em_color;
        }
        if let Some(pos) = pending_em_pos {
            em.position = pos;
        }
    }
    out
}

fn apply_emphasis_style(slot: &mut Option<Option<EmphasisStyle>>, value: &str) {
    if let Some(parsed) = parse_emphasis_style(value) {
        match parsed {
            None => *slot = Some(None),
            Some((shape, fill)) => {
                let prev = slot.flatten();
                *slot = Some(Some(EmphasisStyle {
                    shape,
                    fill,
                    position: prev.map_or(EmphasisPosition::Over, |e| e.position),
                    color: prev.and_then(|e| e.color),
                }));
            }
        }
    }
}

fn apply_emphasis_shorthand(slot: &mut Option<Option<EmphasisStyle>>, value: &str) {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        *slot = Some(None);
        return;
    }
    if let Some(parsed) = parse_emphasis_style(trimmed) {
        match parsed {
            None => *slot = Some(None),
            Some((shape, fill)) => {
                let prev = slot.flatten();
                *slot = Some(Some(EmphasisStyle {
                    shape,
                    fill,
                    position: prev.map_or(EmphasisPosition::Over, |e| e.position),
                    color: prev.and_then(|e| e.color),
                }));
            }
        }
        return;
    }
    // Shorthand mixing style tokens and an optional color token (e.g. `filled dot #c00`).
    let mut style_tokens = Vec::new();
    let mut color = None;
    for tok in trimmed.split_whitespace() {
        if color.is_none()
            && parse_emphasis_style(tok).is_none()
            && let Some(col) = parse_color(tok)
        {
            color = Some(col);
            continue;
        }
        style_tokens.push(tok);
    }
    let joined = style_tokens.join(" ");
    if let Some(Some((shape, fill))) = parse_emphasis_style(&joined) {
        let prev = slot.flatten();
        *slot = Some(Some(EmphasisStyle {
            shape,
            fill,
            position: prev.map_or(EmphasisPosition::Over, |e| e.position),
            color: color.or_else(|| prev.and_then(|e| e.color)),
        }));
    } else if let Some(col) = color
        && let Some(Some(em)) = slot.as_mut()
    {
        em.color = Some(col);
    }
}

/// Parses `background-color` (`transparent` clears the fill; invalid or
/// multi-token values return `None` so earlier declarations remain intact).
fn parse_background_color(value: &str) -> Option<Option<Rgb>> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("transparent") {
        return Some(None);
    }
    parse_color(trimmed).map(Some)
}

fn is_bg_position_token(lower: &str) -> bool {
    if matches!(lower, "left" | "right" | "top" | "bottom" | "center") {
        return true;
    }
    if let Some(pct) = lower.strip_suffix('%') {
        return pct.parse::<f64>().is_ok_and(f64::is_finite);
    }
    parse_non_neg_pts(lower.strip_prefix('-').unwrap_or(lower)).is_some()
}

fn is_bg_size_token(lower: &str) -> bool {
    if matches!(lower, "cover" | "contain" | "auto") {
        return true;
    }
    if let Some(pct) = lower.strip_suffix('%') {
        return pct
            .parse::<f64>()
            .is_ok_and(|value| value.is_finite() && value >= 0.0);
    }
    parse_non_neg_pts(lower).is_some()
}

fn is_bg_image_fn(lower: &str) -> bool {
    if let Some((name, _)) = lower.split_once('(')
        && lower.ends_with(')')
    {
        return matches!(
            name,
            "url"
                | "image-set"
                | "linear-gradient"
                | "radial-gradient"
                | "conic-gradient"
                | "repeating-linear-gradient"
                | "repeating-radial-gradient"
                | "repeating-conic-gradient"
        );
    }
    false
}

fn is_background_shorthand_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if is_bg_image_fn(&lower) {
        return true;
    }
    if matches!(
        lower.as_str(),
        "none"
            | "no-repeat"
            | "repeat"
            | "repeat-x"
            | "repeat-y"
            | "space"
            | "round"
            | "scroll"
            | "fixed"
            | "local"
            | "border-box"
            | "padding-box"
            | "content-box"
    ) || is_bg_position_token(&lower)
        || is_bg_size_token(&lower)
    {
        return true;
    }
    if let Some((pos, size)) = lower.split_once('/') {
        return !size.contains('/') && is_bg_position_token(pos) && is_bg_size_token(size);
    }
    false
}

/// Parses a `background` shorthand declaration, rejecting declarations with
/// unknown tokens, malformed `/` position-size separators, or duplicate colors.
fn parse_background_shorthand(value: &str) -> Option<Option<Rgb>> {
    let tokens = split_tokens(value);
    if tokens.is_empty() {
        return None;
    }
    let mut color: Option<Option<Rgb>> = None;
    let mut saw_slash = false;
    for (i, &tok) in tokens.iter().enumerate() {
        if tok == "/" {
            if saw_slash || i == 0 || i + 1 >= tokens.len() {
                return None;
            }
            let prev = tokens[i - 1].to_ascii_lowercase();
            let next = tokens[i + 1].to_ascii_lowercase();
            if !is_bg_position_token(&prev) || !is_bg_size_token(&next) {
                return None;
            }
            saw_slash = true;
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        if !is_bg_image_fn(&lower) && lower.contains('/') {
            if saw_slash {
                return None;
            }
            saw_slash = true;
        }
        if let Some(parsed) = parse_background_color(tok) {
            if color.is_some() {
                return None;
            }
            color = Some(parsed);
        } else if !is_background_shorthand_token(tok) {
            return None;
        }
    }
    Some(color.flatten())
}

/// Parses a finite numeric or percentage CSS color channel with no embedded
/// whitespace.
fn parse_finite_channel(part: &str) -> Option<f64> {
    if part.is_empty() || part.chars().any(char::is_whitespace) {
        return None;
    }
    let parsed = match part.strip_suffix('%') {
        Some(percent) => percent.parse::<f64>().ok()? / 100.0,
        None => part.parse::<f64>().ok()? / 255.0,
    };
    parsed.is_finite().then_some(parsed)
}

/// Parses a CSS color: `#rgb`, `#rrggbb`, `rgb(r, g, b)` or a common name.
/// Rejects malformed `rgb`/`rgba` channel syntax and non-finite components.
pub(super) fn parse_color(value: &str) -> Option<Rgb> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(hex) = value.strip_prefix('#') {
        let mut digits = [0.0f64; 8];
        let mut n = 0usize;
        for c in hex.chars() {
            if n == 8 {
                return None;
            }
            digits[n] = f64::from(c.to_digit(16)?);
            n += 1;
        }
        return match &digits[..n] {
            [r, g, b] | [r, g, b, _] => Some([r / 15.0, g / 15.0, b / 15.0]),
            [r1, r2, g1, g2, b1, b2] | [r1, r2, g1, g2, b1, b2, _, _] => Some([
                (r1 * 16.0 + r2) / 255.0,
                (g1 * 16.0 + g2) / 255.0,
                (b1 * 16.0 + b2) / 255.0,
            ]),
            _ => None,
        };
    }
    if let Some(inner) = value
        .strip_prefix("rgba(")
        .or_else(|| value.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut parts = [0.0f64; 3];
        if inner.contains(',') {
            if inner.contains('/') {
                return None;
            }
            let mut it = inner.split(',').map(str::trim);
            for slot in &mut parts {
                *slot = parse_finite_channel(it.next()?)?;
            }
            if let Some(alpha) = it.next() {
                parse_finite_channel(alpha)?;
            }
            if it.next().is_some() {
                return None;
            }
        } else {
            let mut slash = inner.split('/');
            let rgb_part = slash.next()?.trim();
            let alpha_part = slash.next().map(str::trim);
            if slash.next().is_some() {
                return None;
            }
            let mut it = rgb_part.split_ascii_whitespace();
            for slot in &mut parts {
                *slot = parse_finite_channel(it.next()?)?;
            }
            if it.next().is_some() {
                return None;
            }
            if let Some(alpha) = alpha_part {
                parse_finite_channel(alpha)?;
            }
        }
        let [r, g, b] = parts;
        return Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]);
    }
    let rgb = match value.as_str() {
        "black" => [0u8, 0, 0],
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "orange" => [255, 165, 0],
        "purple" => [128, 0, 128],
        "gray" | "grey" => [128, 128, 128],
        "silver" => [192, 192, 192],
        "maroon" => [128, 0, 0],
        "navy" => [0, 0, 128],
        "teal" => [0, 128, 128],
        "olive" => [128, 128, 0],
        "lime" => [0, 255, 0],
        "aqua" | "cyan" => [0, 255, 255],
        "fuchsia" | "magenta" => [255, 0, 255],
        "pink" => [255, 192, 203],
        "brown" => [165, 42, 42],
        _ => return None,
    };
    Some([
        f64::from(rgb[0]) / 255.0,
        f64::from(rgb[1]) / 255.0,
        f64::from(rgb[2]) / 255.0,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page group of a page in a document without named pages.
    fn unnamed() -> PageGroup<'static> {
        PageGroup {
            name: None,
            position: 1,
        }
    }

    #[test]
    fn parses_vertical_align_units() {
        let shift = |value: &str| VerticalAlign::parse(value).map(|align| align.shift(10.0, 14.0));
        assert_eq!(shift("baseline"), Some(0.0));
        assert_eq!(shift("middle"), Some(0.0));
        assert_eq!(shift("-6pt"), Some(-6.0));
        assert_eq!(shift("-0.2em"), Some(-2.0));
        assert_eq!(shift("1.5em"), Some(15.0));
        assert_eq!(shift("2ex"), Some(10.0));
        assert_eq!(shift("50%"), Some(7.0));
        assert_eq!(shift("-25%"), Some(-3.5));
        assert_eq!(shift("2vw"), None);
        assert_eq!(shift("em"), None);
    }

    #[test]
    fn parses_the_page_body_and_heading_rules() {
        let sheet = parse_sheet(
            "/* x */ @page { size: A4; margin: 2cm 1cm } body { font-size: 12pt; line-height: 1.5; columns: 2; color: #333 }\nh1, h2 { font-size: 2em; color: rgb(255, 0, 0); margin: 10pt 0 4pt }",
        );
        assert_eq!(sheet.page_size, Some(PageSize::A4));
        assert!((sheet.margin.unwrap_or(0.0) - 56.69).abs() < 0.01);
        assert!((sheet.page.default.margin_left.unwrap_or(0.0) - 28.35).abs() < 0.01);
        assert_eq!(sheet.body.font_size, Some(Size::Points(12.0)));
        assert_eq!(sheet.body.line_height, Some(1.5));
        assert_eq!(sheet.body.columns, Some(2));
        assert_eq!(sheet.headings[1].font_size, Some(Size::Relative(2.0)));
        assert_eq!(sheet.headings[0].color, Some([1.0, 0.0, 0.0]));
        assert_eq!(sheet.headings[0].margin_bottom, Some(Size::Points(4.0)));
    }

    #[test]
    fn parses_page_pseudo_classes_and_margin_boxes() {
        let css = r#"
            @page {
                size: A4;
                margin: 72pt 54pt;
                @top-left { content: "Handbook"; font-size: 9pt; color: #555; border-bottom: 0.5pt solid #ccc; }
                @bottom-center { content: "Page " counter(page) " of " counter(pages); font-style: italic; }
            }
            @page :first {
                margin-top: 108pt;
                @top-left { content: none; }
                @bottom-center { content: ""; }
            }
            @page :left {
                margin: 72pt 54pt 72pt 90pt;
                @top-left { content: counter(page); }
                @top-right { content: string(chapter, first); }
            }
            @page :right {
                margin: 72pt 90pt 72pt 54pt;
                @top-left { content: string(chapter); }
                @top-right { content: counter(page); font-weight: bold; }
            }
        "#;
        let sheet = parse_sheet(css);
        // Page 0 (1st page, odd -> :right then :first overrides)
        let p0 = sheet.page.resolve(0, unnamed());
        assert_eq!(p0.margin_top, Some(108.0));
        assert_eq!(p0.margin_left, Some(54.0));
        assert_eq!(p0.margin_right, Some(90.0));
        assert_eq!(
            p0.boxes[MarginBoxPos::TopLeft.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(None)
        );
        assert_eq!(
            p0.boxes[MarginBoxPos::BottomCenter.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(Some(vec![]))
        );

        // Page 1 (2nd page, even -> :left)
        let p1 = sheet.page.resolve(1, unnamed());
        assert_eq!(p1.margin_left, Some(90.0));
        assert_eq!(p1.margin_right, Some(54.0));
        assert_eq!(
            p1.boxes[MarginBoxPos::TopLeft.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(Some(vec![ContentItem::CounterPage(CounterStyle::Decimal)]))
        );
        assert_eq!(
            p1.boxes[MarginBoxPos::TopRight.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(Some(vec![ContentItem::StringRef(
                "chapter".into(),
                StringPolicy::First
            )]))
        );
        assert_eq!(
            p1.boxes[MarginBoxPos::BottomCenter.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(Some(vec![
                ContentItem::Text("Page ".into()),
                ContentItem::CounterPage(CounterStyle::Decimal),
                ContentItem::Text(" of ".into()),
                ContentItem::CounterPages,
            ]))
        );

        // Page 2 (3rd page, odd -> :right)
        let p2 = sheet.page.resolve(2, unnamed());
        assert_eq!(p2.margin_left, Some(54.0));
        assert_eq!(p2.margin_right, Some(90.0));
        assert_eq!(
            p2.boxes[MarginBoxPos::TopRight.index()]
                .as_ref()
                .and_then(|b| b.bold),
            Some(true)
        );
    }

    #[test]
    fn parses_target_counter_break_and_flex_rules() {
        let css = r##"
            .toc a::after, a.toc-link::after {
                content: " ... " target-counter(attr(href url), page);
                color: #444;
            }
            a[href^="#"]::after {
                content: " (p. " target-counter(attr(href), page) ")";
            }
            .grid {
                display: flex;
                flex-direction: row;
                flex-wrap: wrap;
                gap: 10pt 12pt;
                justify-content: space-between;
                align-items: stretch;
            }
            .card {
                flex: 0 0 calc(50% - 6pt);
                padding: 8pt 10pt;
                border: 1pt solid #999;
                border-radius: 4pt;
                background: #f5f5f5;
                break-inside: avoid;
            }
            h1 {
                break-before: page;
                break-after: avoid;
                string-set: chapter content(text);
            }
        "##;
        let sheet = parse_sheet(css);
        assert!(sheet.has_target_counters());
        assert_eq!(sheet.link_pseudo.len(), 3);
        assert_eq!(sheet.headings[0].break_before, Some(BreakBefore::Page));
        assert_eq!(sheet.headings[0].break_after, Some(BreakAfter::Avoid));
        assert_eq!(sheet.headings[0].string_set.as_deref(), Some("chapter"));

        let grid_attr = Attr::new("", vec!["grid".into()], vec![]);
        let grid = sheet.resolve_box("div", &grid_attr, &[]);
        assert_eq!(grid.display, Some(Display::Flex));
        assert_eq!(grid.flex_direction, Some(FlexDirection::Row));
        assert_eq!(grid.flex_wrap, Some(FlexWrap::Wrap));
        assert_eq!(grid.row_gap, Some(10.0));
        assert_eq!(grid.column_gap, Some(12.0));
        assert_eq!(grid.justify_content, Some(JustifyContent::SpaceBetween));
        assert_eq!(grid.align_items, Some(AlignItems::Stretch));

        let card_attr = Attr::new("", vec!["card".into()], vec![]);
        let card = sheet.resolve_box("div", &card_attr, &["grid".into()]);
        assert_eq!(card.flex_grow, Some(0.0));
        assert_eq!(card.flex_shrink, Some(0.0));
        assert_eq!(
            card.flex_basis,
            Some(FlexBasis::Calc {
                percent: 0.5,
                offset_pt: -6.0
            })
        );
        assert_eq!(card.border_radius, Some(4.0));
        assert_eq!(card.break_inside, Some(BreakInside::Avoid));
    }

    #[test]
    fn parses_page_size_landscape_and_two_lengths() {
        assert_eq!(
            parse_page_size("A4 landscape"),
            Some(PageSize::Custom {
                width_pt: 841.89,
                height_pt: 595.28,
            })
        );
        assert_eq!(
            parse_page_size("6in 9in"),
            Some(PageSize::Custom {
                width_pt: 432.0,
                height_pt: 648.0,
            })
        );
    }

    #[test]
    fn hostile_selector_lists_stay_linear() {
        // 100 000 selectors on one long declaration block.
        let selectors = vec!["p.x"; 100_000].join(",");
        let body = "color: red;".repeat(20_000);
        let css = format!("{selectors}, h2 {{ {body} font-size: 3em }} h3 {{ color: blue }}");
        let started = std::time::Instant::now();
        let sheet = parse_sheet(&css);
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(started.elapsed() < std::time::Duration::from_secs(2));
        }
        // The selector budget ends the sheet before `h2`.
        assert_eq!(sheet.headings[1], Rule::default());
        assert_eq!(sheet.headings[2], Rule::default());

        // Many unknown rules with large blocks are skipped without parsing.
        let rule = format!("div {{ {} }}", "margin: 1pt;".repeat(100));
        let css = format!("{}h1, H1, h1 {{ font-size: 20pt }}", rule.repeat(800));
        let sheet = parse_sheet(&css);
        assert_eq!(sheet.headings[0].font_size, Some(Size::Points(20.0)));
        assert_eq!(sheet.body, Rule::default());
    }

    #[test]
    fn the_style_sheet_size_is_bounded() {
        let mut css = " ".repeat(MAX_CSS_BYTES - 4);
        css.push_str("é body { color: red }");
        assert_eq!(parse_sheet(&css).body.color, None);
        let rules = "x { color: red } ".repeat(MAX_RULES);
        let sheet = parse_sheet(&format!("{rules}body {{ color: red }}"));
        assert_eq!(sheet.body.color, None);
        let declarations = "color: red;".repeat(MAX_DECLARATIONS);
        let sheet = parse_sheet(&format!("body {{ {declarations} line-height: 2 }}"));
        assert_eq!(sheet.body.line_height, None);
        assert_eq!(sheet.body.color, Some([1.0, 0.0, 0.0]));
    }

    #[test]
    fn parses_inline_styles_and_colors() {
        let style = inline_style(
            "color: navy; background-color: #ff0; font-weight: 700; font-style: italic; text-decoration: underline line-through",
        );
        assert_eq!(style.color, Some([0.0, 0.0, 128.0 / 255.0]));
        assert_eq!(style.background, Some([1.0, 1.0, 0.0]));
        assert_eq!(style.bold, Some(true));
        assert_eq!(style.italic, Some(true));
        assert!(style.underline && style.strike);
        assert_eq!(parse_color("nonsense"), None);
    }

    #[test]
    fn parses_typography_rules_for_body_paragraphs_and_headings() {
        let sheet = parse_sheet(
            "body { text-align: justify; hyphens: auto; microtype: on } \
             p { hyphens: manual; hanging-punctuation: none } \
             h1 { text-align: center }",
        );
        assert_eq!(sheet.body.text_align, Some(Align::Justify));
        assert_eq!(sheet.body.hyphens, Some(Hyphens::Auto));
        assert_eq!(sheet.body.protrusion, Some(true));
        assert_eq!(sheet.body.expansion, Some(true));
        assert_eq!(sheet.para.hyphens, Some(Hyphens::Manual));
        assert_eq!(sheet.para.protrusion, Some(false));
        assert_eq!(sheet.headings[0].text_align, Some(Align::Center));
    }

    #[test]
    fn parses_named_page_rules_and_the_page_property() {
        let css = r#"
            @page { @bottom-center { content: counter(page); } }
            @page cover { @bottom-center { content: none; } }
            @page toc { margin-top: 90pt; @bottom-center { content: counter(page, upper-roman); } }
            @page body:first { counter-reset: page 1; }
            @page :nth(1 of toc) { counter-reset: page 1; }
            .cover { page: cover; }
            .toc { page: toc; }
        "#;
        let sheet = parse_sheet(css);
        // `@page body:first` names a group that has no `@page body` rule.
        assert_eq!(sheet.page.named.len(), 3);

        let toc = PageGroup {
            name: Some("toc"),
            position: 1,
        };
        let rule = sheet.page.resolve(1, toc);
        assert_eq!(rule.margin_top, Some(90.0));
        assert_eq!(rule.page_counter_start, Some(1));
        assert_eq!(
            rule.boxes[MarginBoxPos::BottomCenter.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(Some(vec![ContentItem::CounterPage(
                CounterStyle::UpperRoman
            )]))
        );
        assert_eq!(sheet.page.page_dims(1, toc).margin_top, Some(90.0));

        let cover = PageGroup {
            name: Some("cover"),
            position: 1,
        };
        let rule = sheet.page.resolve(0, cover);
        assert_eq!(
            rule.boxes[MarginBoxPos::BottomCenter.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(None)
        );
        // The default rule still applies where the named rule says nothing.
        assert_eq!(sheet.page.resolve(0, cover).margin_top, None);

        let body = PageGroup {
            name: Some("body"),
            position: 1,
        };
        assert_eq!(sheet.page.resolve(2, body).page_counter_start, Some(1));
        let body_later = PageGroup {
            name: Some("body"),
            position: 2,
        };
        assert_eq!(sheet.page.resolve(3, body_later).page_counter_start, None);

        let cover_attr = Attr::new("", vec!["cover".into()], vec![]);
        assert_eq!(
            sheet.resolve_box("div", &cover_attr, &[]).page,
            Some(Some("cover".into()))
        );
        let toc_attr = Attr::new("", vec!["toc".into()], vec![]);
        assert_eq!(
            sheet.resolve_box("div", &toc_attr, &[]).page,
            Some(Some("toc".into()))
        );
        let auto = Attr::new("", vec![], vec![("style".into(), "page: auto".into())]);
        let mut rule = BoxRule::default();
        parse_box_declarations(&declarations("page: auto"), &mut rule);
        assert_eq!(rule.page, Some(None));
        assert_eq!(sheet.resolve_box("div", &auto, &[]).page, None);
    }

    #[test]
    fn parses_page_group_selectors() {
        assert_eq!(
            parse_page_selector("@page :nth(1 of toc)"),
            Some(PageTarget::Pseudo(
                None,
                PagePseudo::Nth(NthOf { a: 0, b: 1 }, "toc".into())
            ))
        );
        assert_eq!(
            parse_page_selector("@page toc:nth(2n+1 of toc)"),
            Some(PageTarget::Pseudo(
                Some("toc".into()),
                PagePseudo::Nth(NthOf { a: 2, b: 1 }, "toc".into())
            ))
        );
        assert_eq!(
            parse_page_selector("@page cover:first"),
            Some(PageTarget::Pseudo(Some("cover".into()), PagePseudo::First))
        );
        assert_eq!(
            parse_page_selector("@page body"),
            Some(PageTarget::Named(Some("body".into())))
        );
        assert_eq!(
            parse_page_selector("@page :left"),
            Some(PageTarget::Pseudo(None, PagePseudo::Left))
        );
        assert_eq!(parse_page_selector("@page :nth(1)"), None);
        assert_eq!(parse_page_selector("@page :nth(1 of)"), None);
        assert_eq!(parse_page_selector("@page :nth(x of toc)"), None);

        assert_eq!(parse_an_plus_b("odd"), Some((2, 1)));
        assert_eq!(parse_an_plus_b("even"), Some((2, 0)));
        assert_eq!(parse_an_plus_b(" 2n + 1 "), Some((2, 1)));
        assert_eq!(parse_an_plus_b("-n+3"), Some((-1, 3)));
        assert_eq!(parse_an_plus_b("n"), Some((1, 0)));
        assert_eq!(parse_an_plus_b("3n"), Some((3, 0)));
        assert_eq!(parse_an_plus_b("4"), Some((0, 4)));
        assert_eq!(parse_an_plus_b("4n-"), None);

        assert!(NthOf { a: 0, b: 1 }.matches(1));
        assert!(!NthOf { a: 0, b: 1 }.matches(2));
        assert!(NthOf { a: 2, b: 1 }.matches(3));
        assert!(!NthOf { a: 2, b: 1 }.matches(4));
        assert!(NthOf { a: -1, b: 3 }.matches(2));
        for (a, b) in [
            (-1, i64::MIN),
            (1, i64::MIN),
            (i64::MIN, i64::MIN),
            (-1, i64::MAX),
        ] {
            let _ = NthOf { a, b }.matches(1);
        }
        assert!(NthOf { a: 1, b: i64::MIN }.matches(1));
        assert!(!NthOf { a: -1, b: i64::MIN }.matches(1));
        assert!(!NthOf { a: -1, b: 3 }.matches(4));
    }

    #[test]
    fn formats_counter_styles() {
        assert_eq!(CounterStyle::Decimal.format(4), "4");
        assert_eq!(CounterStyle::UpperRoman.format(4), "IV");
        assert_eq!(CounterStyle::LowerRoman.format(1994), "mcmxciv");
        assert_eq!(CounterStyle::UpperAlpha.format(1), "A");
        assert_eq!(CounterStyle::LowerAlpha.format(26), "z");
        assert_eq!(CounterStyle::LowerAlpha.format(27), "aa");
        assert_eq!(CounterStyle::UpperRoman.format(0), "0");
        assert_eq!(CounterStyle::UpperRoman.format(4000), "4000");

        assert_eq!(
            parse_content("counter(page, upper-roman)"),
            Some(Some(vec![ContentItem::CounterPage(
                CounterStyle::UpperRoman
            )]))
        );
        assert_eq!(
            parse_content("counter(page, lower-alpha)"),
            Some(Some(vec![ContentItem::CounterPage(
                CounterStyle::LowerAlpha
            )]))
        );
        // An unknown style falls back to decimal.
        assert_eq!(
            parse_content("counter(page, cjk-ideographic)"),
            Some(Some(vec![ContentItem::CounterPage(CounterStyle::Decimal)]))
        );
        assert_eq!(
            parse_content("counter(pages, upper-roman)"),
            Some(Some(vec![ContentItem::CounterPages]))
        );
        assert_eq!(
            parse_content("counter(group-pages)"),
            Some(Some(vec![ContentItem::CounterGroupPages]))
        );
        assert_eq!(
            parse_content("target-counter(attr(href), page, upper-roman)"),
            Some(Some(vec![ContentItem::TargetCounterPage(
                CounterStyle::UpperRoman
            )]))
        );
        assert_eq!(
            parse_content("target-counter(attr(href), page, bogus-style)"),
            Some(Some(vec![ContentItem::TargetCounterPage(
                CounterStyle::Decimal
            )]))
        );
        assert_eq!(
            parse_content("target-counter(attr(href), page, bo gus)"),
            None
        );
    }

    #[test]
    fn unicode_selector_never_panics_on_page_prefix_check() {
        let sheet = parse_sheet(".abcé { color: red } @page { margin: 36pt }");
        assert_eq!(sheet.page.default.margin_top, Some(36.0));
        // Also test multi-byte characters right around byte index 5.
        let _ = parse_sheet("aé { color: blue } .abcé, #xyzé, @pägé { margin: 10pt }");
        assert_eq!(parse_page_selector(".abcé"), None);
    }

    #[test]
    fn parses_comma_separated_page_pseudo_class_lists() {
        let sheet = parse_sheet(
            "@page :left, :right { margin-top: 80pt; @top-center { content: \"Running\"; } } \
             @page :first { margin-top: 120pt; }",
        );
        assert_eq!(sheet.page.page_dims(0, unnamed()).margin_top, Some(120.0));
        assert_eq!(sheet.page.page_dims(1, unnamed()).margin_top, Some(80.0));
        assert_eq!(sheet.page.page_dims(2, unnamed()).margin_top, Some(80.0));
        assert_eq!(
            sheet.page.page_dims(0, unnamed()).size,
            sheet.page.resolve(0, unnamed()).size
        );
        assert_eq!(
            sheet.page.resolve(1, unnamed()).boxes[MarginBoxPos::TopCenter.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(Some(vec![ContentItem::Text("Running".into())]))
        );
        assert_eq!(
            sheet.page.resolve(2, unnamed()).boxes[MarginBoxPos::TopCenter.index()]
                .as_ref()
                .and_then(|b| b.content.clone()),
            Some(Some(vec![ContentItem::Text("Running".into())]))
        );
    }

    #[test]
    fn parses_target_counter_strictly() {
        assert_eq!(
            parse_content("target-counter(attr(href), page)"),
            Some(Some(vec![ContentItem::TargetCounterPage(
                CounterStyle::Decimal
            )]))
        );
        assert_eq!(
            parse_content("target-counter(attr(href url), page)"),
            Some(Some(vec![ContentItem::TargetCounterPage(
                CounterStyle::Decimal
            )]))
        );
        assert_eq!(
            parse_content("target-counter( attr( href  url ) , PAGE , decimal )"),
            Some(Some(vec![ContentItem::TargetCounterPage(
                CounterStyle::Decimal
            )]))
        );
        // Reject substring false positives and unsupported counters/attributes.
        assert_eq!(parse_content("target-counter(attr(data-href), page)"), None);
        assert_eq!(parse_content("target-counter(attr(href), pages)"), None);
        assert_eq!(parse_content("target-counter(attr(href), mypage)"), None);
        assert_eq!(parse_content("target-counter(foo attr(href), page)"), None);
        assert_eq!(
            parse_content("target-counter(attr(href), page, decimal, extra)"),
            None
        );
    }

    #[test]
    fn parses_leader_before_target_counter() {
        assert_eq!(
            parse_content("leader('.') target-counter(attr(href), page)"),
            Some(Some(vec![
                ContentItem::Leader(LeaderKind::Dots),
                ContentItem::TargetCounterPage(CounterStyle::Decimal),
            ]))
        );
        assert_eq!(
            parse_content("leader(\".\") target-counter(attr(href), page)"),
            Some(Some(vec![
                ContentItem::Leader(LeaderKind::Dots),
                ContentItem::TargetCounterPage(CounterStyle::Decimal),
            ]))
        );
        assert_eq!(
            parse_content("leader(\" \") target-counter(attr(href), page)"),
            Some(Some(vec![
                ContentItem::Leader(LeaderKind::Space),
                ContentItem::TargetCounterPage(CounterStyle::Decimal),
            ]))
        );
        // An unsupported leader value yields no item, like other unparsed functions.
        assert_eq!(
            parse_content("leader('*') target-counter(attr(href), page)"),
            Some(Some(vec![ContentItem::TargetCounterPage(
                CounterStyle::Decimal
            )]))
        );
        assert_eq!(parse_content("leader('*')"), None);
        assert_eq!(parse_content("leader('..')"), None);
        assert_eq!(parse_content("leader('')"), None);
        assert_eq!(parse_content("leader(.)"), None);
    }

    #[test]
    fn link_pseudo_rule_records_a_leading_leader() {
        let sheet = parse_sheet(
            ".toc a::after { content: leader('.') target-counter(attr(href), page); } \
             a.plain::after { content: ' ' target-counter(attr(href), page); }",
        );
        assert_eq!(sheet.link_pseudo.len(), 2);
        assert_eq!(sheet.link_pseudo[0].leader, Some(LeaderKind::Dots));
        assert_eq!(sheet.link_pseudo[1].leader, None);
    }

    #[test]
    fn caps_generated_content_items_and_text_length_and_flex_factors() {
        let long_str = format!("\"{}\"", "é".repeat(1000));
        let Some(Some(items)) = parse_content(&long_str) else {
            panic!("expected parsed content");
        };
        assert_eq!(items.len(), 1);
        let ContentItem::Text(text) = &items[0] else {
            panic!("expected text item");
        };
        assert!(text.len() <= MAX_CONTENT_TEXT_BYTES);

        let many = "counter(page) ".repeat(MAX_CONTENT_ITEMS + 20);
        let Some(Some(many_items)) = parse_content(&many) else {
            panic!("expected parsed items");
        };
        assert_eq!(many_items.len(), MAX_CONTENT_ITEMS);

        let sheet = parse_sheet(".huge { flex-grow: 1e300; flex-shrink: 1e300; }");
        let huge = sheet.resolve_box("div", &Attr::new("", vec!["huge".into()], vec![]), &[]);
        assert_eq!(huge.flex_grow, Some(MAX_FLEX_FACTOR));
        assert_eq!(huge.flex_shrink, Some(MAX_FLEX_FACTOR));
    }

    #[test]
    fn inline_style_preserves_valid_colors_when_later_declaration_is_invalid() {
        let style = inline_style(
            "color: red; color: bogus; background-color: #00ff00; background-color: nope",
        );
        assert_eq!(style.color, parse_color("red"));
        assert_eq!(style.background, parse_color("#00ff00"));

        let bg_shorthand = inline_style("background: blue; background: invalid");
        assert_eq!(bg_shorthand.background, parse_color("blue"));

        let bg_transparent =
            inline_style("background-color: #00ff00; background-color: transparent");
        assert_eq!(bg_transparent.background, None);

        let bg_multi_invalid =
            inline_style("background-color: #00ff00; background-color: red bogus");
        assert_eq!(bg_multi_invalid.background, parse_color("#00ff00"));

        let shorthand_multi_invalid = inline_style("background: #00ff00; background: red bogus");
        assert_eq!(shorthand_multi_invalid.background, parse_color("#00ff00"));

        let shorthand_transparent = inline_style("background: #00ff00; background: transparent");
        assert_eq!(shorthand_transparent.background, None);

        let trailing_slash = inline_style("background-color: lime; background: center /");
        assert_eq!(trailing_slash.background, parse_color("lime"));

        let leading_slash = inline_style("background-color: lime; background: / cover");
        assert_eq!(leading_slash.background, parse_color("lime"));

        let valid_slash_url = inline_style(
            "background-color: lime; background: url(https://example.com/a.png) center / cover red",
        );
        assert_eq!(valid_slash_url.background, parse_color("red"));
    }

    #[test]
    fn box_border_style_cascade_preserves_earlier_color_and_width() {
        let sheet = parse_sheet(
            "div { border: 2pt solid red; background-color: yellow; } \
             .box { border-style: solid; } \
             .clear { background-color: transparent; } \
             .badbg { background: center /; } \
             .noborder { border-style: none; }",
        );
        let default_color = [0.78, 0.80, 0.84];
        let box_rule = sheet.resolve_box("div", &Attr::new("", vec!["box".into()], vec![]), &[]);
        assert_eq!(
            box_rule.resolved_border(default_color),
            Some(([1.0, 0.0, 0.0], 2.0))
        );
        assert_eq!(box_rule.fill, Some(parse_color("yellow")));

        let bad_bg = sheet.resolve_box("div", &Attr::new("", vec!["badbg".into()], vec![]), &[]);
        assert_eq!(bad_bg.fill, Some(parse_color("yellow")));

        let clear_rule =
            sheet.resolve_box("div", &Attr::new("", vec!["clear".into()], vec![]), &[]);
        assert_eq!(clear_rule.fill, Some(None));

        let no_border =
            sheet.resolve_box("div", &Attr::new("", vec!["noborder".into()], vec![]), &[]);
        assert_eq!(no_border.resolved_border(default_color), None);
    }

    #[test]
    fn collects_the_distinct_font_family_names_of_the_sheet() {
        let sheet = parse_sheet(
            "body { font-family: \"Body Face\", serif } \
             p { font-family: Para Face } \
             h1 { font-family: BODY FACE } \
             .note { font-family: Note Face } \
             @page { @top-left { font-family: Head Face } }",
        );
        assert_eq!(
            sheet.font_family_names(),
            ["Body Face", "Para Face", "Note Face", "Head Face"]
        );
        assert!(is_generic_family("sans-serif"));
        assert!(is_generic_family("inherit"));
        assert!(!is_generic_family("Body Face"));
    }
}
