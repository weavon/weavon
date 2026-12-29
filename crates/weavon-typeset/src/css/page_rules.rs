use super::*;

/// The sixteen CSS Paged Media margin-box positions. The six standard
/// boxes keep the indices 0 to 5 so the boxes of existing rules stay in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MarginBoxPos {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    TopLeftCorner,
    TopRightCorner,
    BottomLeftCorner,
    BottomRightCorner,
    LeftTop,
    LeftMiddle,
    LeftBottom,
    RightTop,
    RightMiddle,
    RightBottom,
}

/// The number of page-margin boxes.
pub(crate) const MARGIN_BOX_COUNT: usize = 16;

impl MarginBoxPos {
    pub(crate) const ALL: [MarginBoxPos; MARGIN_BOX_COUNT] = [
        MarginBoxPos::TopLeft,
        MarginBoxPos::TopCenter,
        MarginBoxPos::TopRight,
        MarginBoxPos::BottomLeft,
        MarginBoxPos::BottomCenter,
        MarginBoxPos::BottomRight,
        MarginBoxPos::TopLeftCorner,
        MarginBoxPos::TopRightCorner,
        MarginBoxPos::BottomLeftCorner,
        MarginBoxPos::BottomRightCorner,
        MarginBoxPos::LeftTop,
        MarginBoxPos::LeftMiddle,
        MarginBoxPos::LeftBottom,
        MarginBoxPos::RightTop,
        MarginBoxPos::RightMiddle,
        MarginBoxPos::RightBottom,
    ];

    pub(crate) fn index(self) -> usize {
        match self {
            MarginBoxPos::TopLeft => 0,
            MarginBoxPos::TopCenter => 1,
            MarginBoxPos::TopRight => 2,
            MarginBoxPos::BottomLeft => 3,
            MarginBoxPos::BottomCenter => 4,
            MarginBoxPos::BottomRight => 5,
            MarginBoxPos::TopLeftCorner => 6,
            MarginBoxPos::TopRightCorner => 7,
            MarginBoxPos::BottomLeftCorner => 8,
            MarginBoxPos::BottomRightCorner => 9,
            MarginBoxPos::LeftTop => 10,
            MarginBoxPos::LeftMiddle => 11,
            MarginBoxPos::LeftBottom => 12,
            MarginBoxPos::RightTop => 13,
            MarginBoxPos::RightMiddle => 14,
            MarginBoxPos::RightBottom => 15,
        }
    }

    pub(super) fn parse(at_rule: &str) -> Option<Self> {
        weavon_ast::match_name! { at_rule.trim().to_ascii_lowercase().as_str(),
            "@top-left" => Some(MarginBoxPos::TopLeft),
            "@top-center" => Some(MarginBoxPos::TopCenter),
            "@top-right" => Some(MarginBoxPos::TopRight),
            "@bottom-left" => Some(MarginBoxPos::BottomLeft),
            "@bottom-center" => Some(MarginBoxPos::BottomCenter),
            "@bottom-right" => Some(MarginBoxPos::BottomRight),
            "@top-left-corner" => Some(MarginBoxPos::TopLeftCorner),
            "@top-right-corner" => Some(MarginBoxPos::TopRightCorner),
            "@bottom-left-corner" => Some(MarginBoxPos::BottomLeftCorner),
            "@bottom-right-corner" => Some(MarginBoxPos::BottomRightCorner),
            "@left-top" => Some(MarginBoxPos::LeftTop),
            "@left-middle" => Some(MarginBoxPos::LeftMiddle),
            "@left-bottom" => Some(MarginBoxPos::LeftBottom),
            "@right-top" => Some(MarginBoxPos::RightTop),
            "@right-middle" => Some(MarginBoxPos::RightMiddle),
            "@right-bottom" => Some(MarginBoxPos::RightBottom),
            _ => None,
        }
    }
}

/// The vertical alignment of the content of a margin box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MarginVAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

impl MarginVAlign {
    pub(super) fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
            "top" | "text-top" => Some(MarginVAlign::Top),
            "middle" => Some(MarginVAlign::Middle),
            "bottom" | "text-bottom" | "baseline" => Some(MarginVAlign::Bottom),
            _ => None,
        }
    }
}

/// CSS `white-space` for a margin box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WhiteSpace {
    #[default]
    Normal,
    Nowrap,
    Pre,
    PreWrap,
    PreLine,
}

impl WhiteSpace {
    pub(super) fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
            "normal" => Some(WhiteSpace::Normal),
            "nowrap" => Some(WhiteSpace::Nowrap),
            "pre" => Some(WhiteSpace::Pre),
            "pre-wrap" => Some(WhiteSpace::PreWrap),
            "pre-line" => Some(WhiteSpace::PreLine),
            _ => None,
        }
    }

    /// `true` when runs of spaces are preserved.
    pub(crate) fn preserves_spaces(self) -> bool {
        matches!(self, WhiteSpace::Pre | WhiteSpace::PreWrap)
    }
}

/// CSS `overflow` for a margin box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Overflow {
    #[default]
    Visible,
    Hidden,
    Clip,
}

impl Overflow {
    pub(super) fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
            "visible" => Some(Overflow::Visible),
            "hidden" | "scroll" | "auto" => Some(Overflow::Hidden),
            "clip" => Some(Overflow::Clip),
            _ => None,
        }
    }
}

/// CSS `text-overflow` for a margin box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TextOverflow {
    #[default]
    Clip,
    Ellipsis,
}

impl TextOverflow {
    pub(super) fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
            "clip" => Some(TextOverflow::Clip),
            "ellipsis" => Some(TextOverflow::Ellipsis),
            _ => None,
        }
    }
}

/// How `string(name, policy)` picks a value when set multiple times on a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StringPolicy {
    #[default]
    First,
    Last,
    Start,
    /// The value of the pages before, and nothing on a page that sets one.
    FirstExcept,
}

/// The counter style of `counter(page, style)` and `target-counter(..., page, style)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CounterStyle {
    #[default]
    Decimal,
    UpperRoman,
    LowerRoman,
    UpperAlpha,
    LowerAlpha,
}

impl CounterStyle {
    /// Parses a CSS `counter-style` name. `None` for names the engine does not format.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        weavon_ast::match_name! { name.trim().to_ascii_lowercase().as_str(),
            "decimal" => Some(CounterStyle::Decimal),
            "upper-roman" => Some(CounterStyle::UpperRoman),
            "lower-roman" => Some(CounterStyle::LowerRoman),
            "upper-alpha" | "upper-latin" => Some(CounterStyle::UpperAlpha),
            "lower-alpha" | "lower-latin" => Some(CounterStyle::LowerAlpha),
            _ => None,
        }
    }

    /// Formats a signed counter value. A negative value keeps a minus sign
    /// and formats its magnitude.
    pub(crate) fn format_signed(self, value: i64) -> String {
        if value < 0 {
            format!("-{}", self.format(value.unsigned_abs()))
        } else {
            self.format(value.unsigned_abs())
        }
    }

    /// Formats a one-based counter value, e.g. `4` as `IV` in upper roman.
    pub(crate) fn format(self, value: u64) -> String {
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
pub(super) fn roman(value: u64) -> String {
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
pub(super) fn alpha(value: u64) -> String {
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
pub(crate) enum LeaderKind {
    /// `leader('.')` fills the gap with evenly spaced dots.
    Dots,
    /// `leader(" ")` fills the gap with spaces.
    Space,
}

/// One token in a CSS `content:` expression.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ContentItem {
    Text(String),
    CounterPage(CounterStyle),
    CounterPages,
    /// `counter(group-pages)`: the page count of the current named page
    /// group. This is a Weavon extension with no CSS specification.
    CounterGroupPages,
    /// `counter(name)`: a named page counter from `@page` `counter-reset` and
    /// `counter-increment` declarations.
    CounterNamed(String, CounterStyle),
    StringRef(String, StringPolicy),
    /// `attr(name)`: an attribute of the originating element. A margin box has
    /// no origin, so it prints nothing there.
    Attr(String),
    TargetCounterPage(CounterStyle),
    Leader(LeaderKind),
}

/// Declarations of one page-margin box (`@top-left`, `@top-left-corner`,
/// `@left-top`, and the other page regions).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarginBoxRule {
    /// `None` = inherit; `Some(None)` = `content: none`/`normal`;
    /// `Some(Some(items))` = explicit content list (empty list = `""`).
    pub(crate) content: Option<Option<Vec<ContentItem>>>,
    pub(crate) font_size: Option<Size>,
    pub(crate) color: Option<Rgb>,
    pub(crate) bold: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) family: Option<FontFamily>,
    pub(crate) text_align: Option<Align>,
    pub(crate) width: Option<FlexBasis>,
    pub(crate) height: Option<FlexBasis>,
    pub(crate) vertical_align: Option<MarginVAlign>,
    pub(crate) pad_top: Option<f64>,
    pub(crate) pad_right: Option<f64>,
    pub(crate) pad_bottom: Option<f64>,
    pub(crate) pad_left: Option<f64>,
    pub(crate) margin_top: Option<f64>,
    pub(crate) margin_right: Option<f64>,
    pub(crate) margin_bottom: Option<f64>,
    pub(crate) margin_left: Option<f64>,
    pub(crate) line_height: Option<f64>,
    pub(crate) white_space: Option<WhiteSpace>,
    pub(crate) overflow: Option<Overflow>,
    pub(crate) text_overflow: Option<TextOverflow>,
    pub(crate) fill: Option<Option<Rgb>>,
    /// The top, right, bottom and left borders.
    pub(crate) borders: [BorderEdge; 4],
}

impl MarginBoxRule {
    pub(crate) fn merge(&mut self, other: &MarginBoxRule) {
        if other.content.is_some() {
            self.content = other.content.clone();
        }
        macro_rules! opt {
            ($($field:ident),*) => {
                $(if other.$field.is_some() {
                    self.$field = other.$field;
                })*
            };
        }
        opt!(
            font_size,
            color,
            bold,
            italic,
            text_align,
            width,
            height,
            vertical_align,
            pad_top,
            pad_right,
            pad_bottom,
            pad_left,
            margin_top,
            margin_right,
            margin_bottom,
            margin_left,
            line_height,
            white_space,
            overflow,
            text_overflow,
            fill
        );
        if other.family.is_some() {
            self.family.clone_from(&other.family);
        }
        for (dst, src) in self.borders.iter_mut().zip(&other.borders) {
            dst.merge(src);
        }
    }

    /// Resolves the four borders into strokes, in top, right, bottom, left order.
    pub(crate) fn resolved_borders(&self, default_color: Rgb) -> [Option<(Rgb, f64)>; 4] {
        std::array::from_fn(|side| self.borders[side].resolved(default_color))
    }
}

/// Declarations and margin boxes of one `@page` selector (`default`, `:first`,
/// `:left`, `:right`, `:blank`, or a page name).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageRule {
    /// The page size.
    pub size: Option<PageSize>,
    /// The top margin, in points.
    pub margin_top: Option<f64>,
    /// The right margin, in points.
    pub margin_right: Option<f64>,
    /// The bottom margin, in points.
    pub margin_bottom: Option<f64>,
    /// The left margin, in points.
    pub margin_left: Option<f64>,
    /// The page background: `Some(None)` clears it.
    pub(crate) fill: Option<Option<Rgb>>,
    /// The top, right, bottom and left page borders.
    pub(crate) borders: [BorderEdge; 4],
    /// The page padding, in points.
    pub(crate) pad_top: Option<f64>,
    pub(crate) pad_right: Option<f64>,
    pub(crate) pad_bottom: Option<f64>,
    pub(crate) pad_left: Option<f64>,
    /// The `counter-reset: page N` value, which restarts the page counter.
    pub(crate) page_counter_start: Option<u64>,
    /// `counter-reset: name N` declarations for page counters other than `page`.
    pub(crate) counter_resets: Vec<(String, i64)>,
    /// `counter-increment: name N` declarations for page counters.
    pub(crate) counter_increments: Vec<(String, i64)>,
    /// The sixteen page-margin boxes, in the order of `MarginBoxPos::ALL`.
    pub boxes: [Option<MarginBoxRule>; MARGIN_BOX_COUNT],
}

impl PageRule {
    pub(crate) fn merge(&mut self, other: &PageRule) {
        if other.size.is_some() {
            self.size = other.size;
        }
        if other.page_counter_start.is_some() {
            self.page_counter_start = other.page_counter_start;
        }
        if !other.counter_resets.is_empty() {
            self.counter_resets.clone_from(&other.counter_resets);
        }
        if !other.counter_increments.is_empty() {
            self.counter_increments
                .clone_from(&other.counter_increments);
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
        if other.fill.is_some() {
            self.fill = other.fill;
        }
        for (dst, src) in self.borders.iter_mut().zip(&other.borders) {
            dst.merge(src);
        }
        if other.pad_top.is_some() {
            self.pad_top = other.pad_top;
        }
        if other.pad_right.is_some() {
            self.pad_right = other.pad_right;
        }
        if other.pad_bottom.is_some() {
            self.pad_bottom = other.pad_bottom;
        }
        if other.pad_left.is_some() {
            self.pad_left = other.pad_left;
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

    /// Resolves the four borders into strokes, in top, right, bottom, left order.
    pub(crate) fn resolved_borders(&self, default_color: Rgb) -> [Option<(Rgb, f64)>; 4] {
        std::array::from_fn(|side| self.borders[side].resolved(default_color))
    }
}

/// Resolved page size, margins, border widths and padding without margin-box
/// rules.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PageDims {
    pub(crate) size: Option<PageSize>,
    pub(crate) margin_top: Option<f64>,
    pub(crate) margin_right: Option<f64>,
    pub(crate) margin_bottom: Option<f64>,
    pub(crate) margin_left: Option<f64>,
    /// The top, right, bottom and left border widths, in points.
    pub(crate) border: [f64; 4],
    /// The top, right, bottom and left padding, in points.
    pub(crate) pad: [f64; 4],
}

/// The page rules of one named page group (`@page <name>` and its
/// `:first`, `:left`, `:right` and `:nth(1 of <name>)` variants).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NamedPageRules {
    pub(crate) base: PageRule,
    pub(crate) first: PageRule,
    pub(crate) left: PageRule,
    pub(crate) right: PageRule,
    pub(crate) blank: PageRule,
    /// `@page :nth(An+B of <name>)`, merged over the other rules.
    pub(crate) nth: Vec<(NthOf, PageRule)>,
}

/// The `An+B` of a `:nth(An+B of <name>)` page selector, applied to the
/// 1-based position of the page inside its named group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NthOf {
    pub(crate) a: i64,
    pub(crate) b: i64,
}

impl NthOf {
    pub(super) fn matches(self, position: usize) -> bool {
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
pub struct PageRules {
    /// The `@page` rule without a selector.
    pub default: PageRule,
    pub(crate) first: PageRule,
    pub(crate) left: PageRule,
    pub(crate) right: PageRule,
    pub(crate) blank: PageRule,
    /// Named page rules, sorted by name.
    pub(crate) named: Vec<(String, NamedPageRules)>,
    /// `@page :nth(An+B)` and `@page :nth(An+B of <name>)` rules, in source
    /// order. A rule without a name matches the document page position.
    pub(crate) nth: Vec<(NthOf, Option<String>, PageRule)>,
}

/// The named page group of one page: its name, 1-based position in the group
/// and whether the page is blank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PageGroup<'a> {
    pub(crate) name: Option<&'a str>,
    pub(crate) position: usize,
    pub(crate) blank: bool,
}

impl PageRules {
    /// Returns the rules of the named group `name`.
    pub(crate) fn named_rule(&self, name: &str) -> Option<&NamedPageRules> {
        self.named
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
            .ok()
            .map(|i| &self.named[i].1)
    }

    /// The bucket that stores the rules of the named group `name`.
    pub(crate) fn named_rule_mut(&mut self, name: &str) -> &mut NamedPageRules {
        match self.named.binary_search_by(|(k, _)| k.as_str().cmp(name)) {
            Ok(i) => &mut self.named[i].1,
            Err(i) => {
                self.named
                    .insert(i, (name.to_owned(), NamedPageRules::default()));
                &mut self.named[i].1
            }
        }
    }

    /// Gives `apply` each rule that selects 0-based `page_index`, from the
    /// weakest to the strongest: `@page`, then `:left` or `:right`, then
    /// `:blank`, then `:first`, then the rules of the page name in the same
    /// order, then `:nth(An+B of <name>)` and `:nth(An+B)`.
    fn cascade<'a>(
        &'a self,
        page_index: usize,
        group: PageGroup<'_>,
        mut apply: impl FnMut(&'a PageRule),
    ) {
        // 1-based page 1, 3, 5, ... are right-hand (recto) pages.
        let right_hand = page_index.is_multiple_of(2);
        let named = group.name.and_then(|name| self.named_rule(name));
        apply(&self.default);
        apply(if right_hand { &self.right } else { &self.left });
        if group.blank {
            apply(&self.blank);
        }
        if page_index == 0 {
            apply(&self.first);
        }
        if let Some(named) = named {
            apply(&named.base);
            apply(if right_hand {
                &named.right
            } else {
                &named.left
            });
            if group.blank {
                apply(&named.blank);
            }
            if group.position == 1 {
                apply(&named.first);
            }
            for (nth, rule) in &named.nth {
                if nth.matches(group.position) {
                    apply(rule);
                }
            }
        }
        for (nth, name, rule) in &self.nth {
            let matches = match name {
                Some(name) => group.name == Some(name.as_str()) && nth.matches(group.position),
                None => nth.matches(page_index + 1),
            };
            if matches {
                apply(rule);
            }
        }
    }

    /// Resolves only the page size, margins, border widths and padding of
    /// 0-based `page_index`, without a heap allocation for the boxes.
    pub(crate) fn page_dims(&self, page_index: usize, group: PageGroup<'_>) -> PageDims {
        let mut out = PageDims::default();
        let mut edges = [BorderEdge::default(); 4];
        let mut pad = [None; 4];
        self.cascade(page_index, group, |rule| {
            out.size = rule.size.or(out.size);
            out.margin_top = rule.margin_top.or(out.margin_top);
            out.margin_right = rule.margin_right.or(out.margin_right);
            out.margin_bottom = rule.margin_bottom.or(out.margin_bottom);
            out.margin_left = rule.margin_left.or(out.margin_left);
            for (dst, src) in edges.iter_mut().zip(&rule.borders) {
                dst.merge(src);
            }
            for (slot, value) in
                pad.iter_mut()
                    .zip([rule.pad_top, rule.pad_right, rule.pad_bottom, rule.pad_left])
            {
                if value.is_some() {
                    *slot = value;
                }
            }
        });
        out.border = std::array::from_fn(|side| {
            edges[side]
                .resolved(PAGE_BORDER_COLOR)
                .map_or(0.0, |(_, width)| width)
        });
        out.pad = std::array::from_fn(|side| pad[side].unwrap_or(0.0));
        out
    }

    /// Resolves the counter declarations of 0-based `page_index`: the page
    /// counter start, if any, and the `counter-reset` and `counter-increment`
    /// lists of the strongest matching rule. Returns the page counter start.
    pub(crate) fn page_counters(
        &self,
        page_index: usize,
        group: PageGroup<'_>,
        resets: &mut Vec<(String, i64)>,
        increments: &mut Vec<(String, i64)>,
    ) -> Option<u64> {
        let mut start = None;
        resets.clear();
        increments.clear();
        self.cascade(page_index, group, |rule| {
            if rule.page_counter_start.is_some() {
                start = rule.page_counter_start;
            }
            if !rule.counter_resets.is_empty() {
                resets.clear();
                resets.extend(rule.counter_resets.iter().cloned());
            }
            if !rule.counter_increments.is_empty() {
                increments.clear();
                increments.extend(rule.counter_increments.iter().cloned());
            }
        });
        start
    }

    /// Resolves the effective `@page` rule for 0-based `page_index`.
    pub(crate) fn resolve(&self, page_index: usize, group: PageGroup<'_>) -> PageRule {
        let mut out = PageRule::default();
        self.cascade(page_index, group, |rule| out.merge(rule));
        out
    }
}

/// The default color of a page border, the CSS `currentColor`.
const PAGE_BORDER_COLOR: Rgb = [0.0, 0.0, 0.0];
