use super::*;

/// The declarations of one body/paragraph/heading rule that the engine uses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    /// The font size.
    pub font_size: Option<Size>,
    /// A multiple of the font size.
    pub line_height: Option<f64>,
    pub(crate) margin_top: Option<Size>,
    pub(crate) margin_bottom: Option<Size>,
    pub(crate) color: Option<Rgb>,
    pub(crate) family: Option<FontFamily>,
    /// The number of body columns.
    pub columns: Option<usize>,
    pub(crate) balance: Option<bool>,
    pub(crate) column_rule: Option<BorderEdge>,
    pub(crate) column_gap: Option<Gap>,
    pub(crate) text_align: Option<Align>,
    /// The base direction of the text.
    pub direction: Option<Direction>,
    pub(crate) hyphens: Option<Hyphens>,
    pub(crate) protrusion: Option<bool>,
    pub(crate) expansion: Option<bool>,
    pub(crate) text_autospace: Option<TextAutospace>,
    pub(crate) text_spacing_trim: Option<TextSpacingTrim>,
    pub(crate) line_break: Option<LineBreakStrictness>,
    pub(crate) word_break: Option<WordBreak>,
    pub(crate) vertical: Option<bool>,
    pub(crate) text_indent: Option<Size>,
    pub(crate) text_emphasis: Option<Option<EmphasisStyle>>,
    pub(crate) break_before: Option<BreakBefore>,
    pub(crate) break_inside: Option<BreakInside>,
    pub(crate) break_after: Option<BreakAfter>,
    pub(crate) string_set: Option<Vec<StringSet>>,
    pub(crate) display: Option<Display>,
    /// The CSS `page` property, as in [`BoxRule::page`].
    pub(crate) page: Option<Option<String>>,
}

/// One piece of the value of a CSS `string-set` assignment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StringPiece {
    /// A quoted literal string.
    Text(String),
    /// `attr(name)`: the attribute value of the element.
    Attr(String),
    /// `content(text)`: the text of the element.
    ContentText,
    /// `content(before)`: the text of the element's `::before` content.
    Before,
    /// `content(after)`: the text of the element's `::after` content.
    After,
    /// `content(first-letter)`: the first letter of the element's text.
    FirstLetter,
}

/// One CSS `string-set` assignment: the string name and its content list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StringSet {
    pub(crate) name: String,
    pub(crate) pieces: Vec<StringPiece>,
}

pub(super) const MAX_VERTICAL_SHIFT: f64 = 720.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum VerticalAlign {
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
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        weavon_ast::match_name! { value.as_str(),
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

    pub(crate) fn shift(self, font_size: f64, line_height: f64) -> f64 {
        let shift = match self {
            VerticalAlign::Length(points) => points,
            VerticalAlign::Em(factor) => factor * font_size,
            VerticalAlign::LineHeight(fraction) => fraction * line_height,
            _ => 0.0,
        };
        shift.clamp(-MAX_VERTICAL_SHIFT, MAX_VERTICAL_SHIFT)
    }
}

/// The border declarations of one side of a box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BorderEdge {
    /// `Some(true)` when a style is visible, `Some(false)` for `none`.
    pub(crate) style: Option<bool>,
    pub(crate) color: Option<Option<Rgb>>,
    pub(crate) width: Option<f64>,
}

impl BorderEdge {
    pub(super) fn merge(&mut self, other: &Self) {
        if other.style.is_some() {
            self.style = other.style;
        }
        if other.color.is_some() {
            self.color = other.color;
        }
        if other.width.is_some() {
            self.width = other.width;
        }
    }

    fn is_empty(&self) -> bool {
        self.style.is_none() && self.color.is_none() && self.width.is_none()
    }

    pub(crate) fn resolved(&self, default_color: Rgb) -> Option<(Rgb, f64)> {
        if self.style == Some(false) || self.width == Some(0.0) {
            return None;
        }
        if self.is_empty() {
            return None;
        }
        Some((
            self.color.flatten().unwrap_or(default_color),
            self.width.unwrap_or(0.75).clamp(0.25, 6.0),
        ))
    }
}

/// Box, flexbox, visual, and pagination declarations for divs and block elements.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BoxRule {
    pub(crate) display: Option<Display>,
    pub(crate) flex_direction: Option<FlexDirection>,
    pub(crate) flex_wrap: Option<FlexWrap>,
    pub(crate) columns: Option<usize>,
    pub(crate) balance: Option<bool>,
    pub(crate) column_rule: Option<BorderEdge>,
    pub(crate) column_gap: Option<Gap>,
    pub(crate) row_gap: Option<Gap>,
    pub(crate) justify_content: Option<JustifyContent>,
    pub(crate) align_items: Option<AlignItems>,
    pub(crate) flex_grow: Option<f64>,
    pub(crate) flex_shrink: Option<f64>,
    pub(crate) flex_basis: Option<FlexBasis>,
    pub(crate) width: Option<FlexBasis>,
    pub(crate) min_width: Option<f64>,
    pub(crate) fill: Option<Option<Rgb>>,
    pub(crate) borders: [BorderEdge; 4],
    pub(crate) border_radius: Option<f64>,
    pub(crate) pad_top: Option<f64>,
    pub(crate) pad_right: Option<f64>,
    pub(crate) pad_bottom: Option<f64>,
    pub(crate) pad_left: Option<f64>,
    pub(crate) margin_top: Option<Size>,
    pub(crate) margin_bottom: Option<Size>,
    pub(crate) font_size: Option<Size>,
    pub(crate) line_height: Option<f64>,
    pub(crate) text_align: Option<Align>,
    pub(crate) color: Option<Rgb>,
    pub(crate) bold: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) family: Option<FontFamily>,
    pub(crate) vertical_align: Option<VerticalAlign>,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) break_before: Option<BreakBefore>,
    pub(crate) break_inside: Option<BreakInside>,
    pub(crate) break_after: Option<BreakAfter>,
    pub(crate) float: Option<PageFloat>,
    pub(crate) string_set: Option<Vec<StringSet>>,
    pub(crate) direction: Option<Direction>,
    /// The CSS `page` property: the page name that starts inside this box.
    /// `None` inherits; `Some(None)` is `page: auto`.
    pub(crate) page: Option<Option<String>>,
}

/// Calls the macro `$use` with the name of each optional field of [`BoxRule`].
macro_rules! with_optional_fields {
    ($use:ident) => {
        $use!(
            display,
            flex_direction,
            flex_wrap,
            columns,
            balance,
            column_rule,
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
            border_radius,
            pad_top,
            pad_right,
            pad_bottom,
            pad_left,
            margin_top,
            margin_bottom,
            font_size,
            line_height,
            text_align,
            color,
            bold,
            italic,
            family,
            vertical_align,
            break_before,
            break_inside,
            break_after,
            float,
            string_set,
            direction,
            page
        )
    };
}

impl BoxRule {
    pub(crate) fn merge(&mut self, other: &BoxRule) {
        macro_rules! opt {
            ($($field:ident),*) => {
                $(if other.$field.is_some() {
                    self.$field = other.$field.clone();
                })*
            };
        }
        with_optional_fields!(opt);
        for (dst, src) in self.borders.iter_mut().zip(&other.borders) {
            dst.merge(src);
        }
        self.underline |= other.underline;
        self.strike |= other.strike;
    }

    /// Resolves the border of each side (`top`, `right`, `bottom`, `left`)
    /// into a stroke when that side is visible.
    pub(crate) fn resolved_borders(&self, default_color: Rgb) -> [Option<(Rgb, f64)>; 4] {
        std::array::from_fn(|side| self.borders[side].resolved(default_color))
    }

    pub(crate) fn has_border(&self) -> bool {
        self.borders.iter().any(|edge| !edge.is_empty())
    }

    /// Resolves a uniform border on all four sides, or `None` when the sides
    /// differ or no side is visible.
    pub(crate) fn resolved_border(&self, default_color: Rgb) -> Option<(Rgb, f64)> {
        let borders = self.resolved_borders(default_color);
        let first = borders[0];
        if borders.iter().all(|border| *border == first) {
            first
        } else {
            None
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        macro_rules! none {
            ($($field:ident),*) => { true $(&& self.$field.is_none())* };
        }
        with_optional_fields!(none)
            && self.borders.iter().all(BorderEdge::is_empty)
            && !self.underline
            && !self.strike
    }

    #[inline(never)]
    pub(crate) fn of_style(style: &str) -> Self {
        let mut rule = Self::default();
        parse_box_declarations(&declarations(style), &mut rule);
        rule
    }
}

/// A parsed selector targeting a block element or div.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BoxSelector {
    pub(crate) ancestor_class: Option<String>,
    pub(crate) tag: Option<String>,
    pub(crate) class: Option<String>,
    pub(crate) id: Option<String>,
}

impl BoxSelector {
    pub(super) fn specificity(&self) -> (u8, u8, u8) {
        (
            u8::from(self.id.is_some()),
            u8::from(self.class.is_some()) + u8::from(self.ancestor_class.is_some()),
            u8::from(self.tag.is_some()),
        )
    }

    pub(super) fn matches(&self, tag: &str, attr: &Attr, ancestor_classes: &[String]) -> bool {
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
pub(crate) struct IndexedBoxRule {
    pub(crate) selector: BoxSelector,
    pub(crate) order: usize,
    pub(crate) rule: BoxRule,
}

/// Pseudo-element position on links (`::before` or `::after`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkPseudoPos {
    Before,
    After,
}

/// A `::before` or `::after` rule matching internal/styled links, e.g.
/// `a.toc-link::after { content: " ... " target-counter(attr(href), page); }`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkPseudoRule {
    pub(crate) target: LinkPseudoTarget,
    pub(crate) content: Vec<ContentItem>,
    /// The first item of `content` when it is a `leader()`, which the layout
    /// draws as a stretched fill up to the page number.
    pub(crate) leader: Option<LeaderKind>,
    pub(crate) color: Option<Rgb>,
    pub(crate) bold: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) font_size: Option<Size>,
}

impl LinkPseudoRule {
    pub(crate) fn matches(
        &self,
        pos: LinkPseudoPos,
        link_attr: &Attr,
        is_internal: bool,
        ancestor_classes: &[String],
        ancestor_ids: &[String],
    ) -> bool {
        let target = &self.target;
        if target.pos != pos {
            return false;
        }
        if (target.internal_only || self.uses_target_counter()) && !is_internal {
            return false;
        }
        if let Some(cls) = &target.link_class
            && !link_attr.classes.iter().any(|c| c.as_str() == cls.as_str())
        {
            return false;
        }
        if let Some(anc) = &target.ancestor_class
            && !ancestor_classes.iter().any(|c| c == anc)
        {
            return false;
        }
        if let Some(anc_id) = &target.ancestor_id
            && !ancestor_ids.iter().any(|id| id == anc_id)
        {
            return false;
        }
        true
    }

    pub(crate) fn uses_target_counter(&self) -> bool {
        self.content
            .iter()
            .any(|item| matches!(item, ContentItem::TargetCounterPage(_)))
    }
}
