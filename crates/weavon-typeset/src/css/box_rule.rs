use super::box_declarations::parse_box_declarations_resolved;
use super::*;

/// `list-style-type`: the marker of a list item, or `None` for no marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListStyleType {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

impl ListStyleType {
    pub(super) fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
            "none" => Some(ListStyleType::None),
            "disc" => Some(ListStyleType::Disc),
            "circle" => Some(ListStyleType::Circle),
            "square" => Some(ListStyleType::Square),
            "decimal" => Some(ListStyleType::Decimal),
            "lower-alpha" | "lower-latin" => Some(ListStyleType::LowerAlpha),
            "upper-alpha" | "upper-latin" => Some(ListStyleType::UpperAlpha),
            "lower-roman" => Some(ListStyleType::LowerRoman),
            "upper-roman" => Some(ListStyleType::UpperRoman),
            _ => None,
        }
    }
}

/// One declaration whose value contains `var()` and is parsed after the
/// custom properties of the element are known.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeferredDecl {
    pub(crate) name: String,
    pub(crate) value: String,
}

/// The declarations of one body/paragraph/heading rule that the engine uses.
#[derive(Clone, Debug, PartialEq)]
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
    /// `counter-reset` declarations: name and value, with an empty list for
    /// `none`.
    pub(crate) counter_reset: Option<Vec<(String, i64)>>,
    /// `counter-increment` declarations: name and amount.
    pub(crate) counter_increment: Option<Vec<(String, i64)>>,
    /// `--name` declarations in source order.
    pub(crate) custom_props: Vec<(String, String)>,
    /// Declarations whose value uses `var()`.
    pub(crate) deferred: Vec<DeferredDecl>,
}

impl Default for Rule {
    #[inline(never)]
    fn default() -> Self {
        Self {
            font_size: None,
            line_height: None,
            margin_top: None,
            margin_bottom: None,
            color: None,
            family: None,
            columns: None,
            balance: None,
            column_rule: None,
            column_gap: None,
            text_align: None,
            direction: None,
            hyphens: None,
            protrusion: None,
            expansion: None,
            text_autospace: None,
            text_spacing_trim: None,
            line_break: None,
            word_break: None,
            vertical: None,
            text_indent: None,
            text_emphasis: None,
            break_before: None,
            break_inside: None,
            break_after: None,
            string_set: None,
            display: None,
            page: None,
            counter_reset: None,
            counter_increment: None,
            custom_props: Vec::new(),
            deferred: Vec::new(),
        }
    }
}

impl Rule {
    /// Resolves the declarations that use `var()` with `env`.
    pub(crate) fn resolve_deferred(&mut self, env: &VarMap) -> Vec<DeferredDecl> {
        if self.deferred.is_empty() {
            return Vec::new();
        }
        let deferred = std::mem::take(&mut self.deferred);
        let mut decls = Vec::with_capacity(deferred.len());
        let mut unresolved = Vec::new();
        for decl in deferred {
            if let Some(value) = vars::resolve_value(&decl.value, env) {
                decls.push((decl.name, value));
            } else {
                unresolved.push(decl);
            }
        }
        if !decls.is_empty() {
            apply_resolved(self, &decls);
        }
        unresolved
    }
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
    pub(crate) pad: [Option<f64>; 4],
    pub(crate) margin_top: Option<Gap>,
    pub(crate) margin_bottom: Option<Gap>,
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
    pub(crate) list_style: Option<ListStyleType>,
    pub(crate) counter_reset: Option<Vec<(String, i64)>>,
    pub(crate) counter_increment: Option<Vec<(String, i64)>>,
    pub(crate) custom_props: Vec<(String, String)>,
    pub(crate) deferred: Vec<DeferredDecl>,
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
            page,
            list_style,
            counter_reset,
            counter_increment
        )
    };
}

#[inline(never)]
pub(super) fn merge_borders(dst: &mut [BorderEdge; 4], src: &[BorderEdge; 4]) {
    for (d, s) in dst.iter_mut().zip(src) {
        d.merge(s);
    }
}

#[inline(never)]
pub(super) fn resolved_borders(
    borders: &[BorderEdge; 4],
    default_color: Rgb,
) -> [Option<(Rgb, f64)>; 4] {
    std::array::from_fn(|side| borders[side].resolved(default_color))
}

#[inline(never)]
pub(super) fn merge_opt_f64(dst: &mut [Option<f64>], src: &[Option<f64>]) {
    for (d, &s) in dst.iter_mut().zip(src) {
        if s.is_some() {
            *d = s;
        }
    }
}

impl BoxRule {
    #[inline(never)]
    pub(crate) fn merge(&mut self, other: &BoxRule) {
        macro_rules! opt {
            ($($field:ident),*) => {
                $(if other.$field.is_some() {
                    self.$field = other.$field.clone();
                })*
            };
        }
        with_optional_fields!(opt);
        merge_opt_f64(&mut self.pad, &other.pad);
        merge_borders(&mut self.borders, &other.borders);
        self.underline |= other.underline;
        self.strike |= other.strike;
        for (name, value) in &other.custom_props {
            set_custom_prop(&mut self.custom_props, name, value);
        }
        for decl in &other.deferred {
            set_deferred(&mut self.deferred, &decl.name, &decl.value);
        }
    }

    /// Resolves the declarations that use `var()` with `env` and parses them.
    pub(crate) fn resolve_deferred(&mut self, env: &[(String, Option<String>)]) {
        if self.deferred.is_empty() {
            return;
        }
        let deferred = std::mem::take(&mut self.deferred);
        let mut decls = Vec::with_capacity(deferred.len());
        for decl in deferred {
            if let Some(value) = vars::resolve_value(&decl.value, env) {
                decls.push((decl.name, value));
            }
        }
        if !decls.is_empty() {
            parse_box_declarations_resolved(&decls, self);
        }
    }

    /// Resolves the border of each side (`top`, `right`, `bottom`, `left`)
    /// into a stroke when that side is visible.
    pub(crate) fn resolved_borders(&self, default_color: Rgb) -> [Option<(Rgb, f64)>; 4] {
        resolved_borders(&self.borders, default_color)
    }

    pub(crate) fn has_border(&self) -> bool {
        self.borders.iter().any(|edge| !edge.is_empty())
    }

    pub(crate) fn has_visible_box(&self) -> bool {
        self.fill.flatten().is_some()
            || self.resolved_borders([0.0; 3]).iter().any(Option::is_some)
            || self.pad.into_iter().flatten().any(|pad| pad > 0.0)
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
            && self.pad.iter().all(Option::is_none)
            && self.borders.iter().all(BorderEdge::is_empty)
            && !self.underline
            && !self.strike
            && self.custom_props.is_empty()
            && self.deferred.is_empty()
    }

    #[inline(never)]
    pub(crate) fn of_style(style: &str) -> Self {
        let mut rule = Self::default();
        parse_box_declarations(&declarations(style), &mut rule);
        rule
    }
}

/// The combinator between two compounds of a selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Combinator {
    /// Any ancestor.
    Descendant,
    /// The immediate parent (`>`).
    Child,
}

/// A structural pseudo-class on one compound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PseudoClass {
    First,
    Last,
    /// `:nth-child(An+B)` with `a` and `b` of `An+B`.
    Nth {
        a: i64,
        b: i64,
    },
}

/// One compound selector: a type selector or `*`, any number of classes, an
/// id and structural pseudo-classes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Compound {
    /// The lowercase type name, or `None` for any type.
    pub(crate) tag: Option<String>,
    pub(crate) classes: Vec<String>,
    pub(crate) id: Option<String>,
    pub(crate) pseudos: Vec<PseudoClass>,
}

/// One compound of a complex selector and the combinator to the part before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectorPart {
    pub(crate) compound: Compound,
    /// `None` for the first compound of a selector.
    pub(crate) combinator: Option<Combinator>,
}

/// A parsed complex selector targeting an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BoxSelector {
    pub(crate) parts: Vec<SelectorPart>,
}

/// The tag, attributes and sibling position of one element on a chain.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ElementData<A = Attr> {
    pub(crate) tag: &'static str,
    pub(crate) attr: A,
    pub(crate) index: u32,
    pub(crate) siblings: u32,
}

impl<A> ElementData<A> {
    pub(crate) fn new(tag: &'static str, attr: A, index: u32, siblings: u32) -> Self {
        Self {
            tag,
            attr,
            index,
            siblings,
        }
    }
}

impl ElementData {
    pub(crate) fn borrowed(&self) -> ElementData<&Attr> {
        ElementData::new(self.tag, &self.attr, self.index, self.siblings)
    }
}

/// The ancestor chain that selector matching walks from a target element.
pub(crate) trait ElementChain {
    fn element(&self, node: usize) -> ElementData<&Attr>;
    fn parent(&self, node: usize) -> Option<usize>;
}

/// The most ancestor steps that selector matching walks.
const MAX_CHAIN_DEPTH: usize = 1024;

impl BoxSelector {
    pub(super) fn specificity(&self) -> (u16, u16, u16) {
        let mut ids = 0u16;
        let mut classes = 0u16;
        let mut tags = 0u16;
        for part in &self.parts {
            let compound = &part.compound;
            ids = ids.saturating_add(u16::from(compound.id.is_some()));
            classes = classes
                .saturating_add(u16::try_from(compound.classes.len()).unwrap_or(u16::MAX))
                .saturating_add(u16::try_from(compound.pseudos.len()).unwrap_or(u16::MAX));
            tags = tags.saturating_add(u16::from(compound.tag.is_some()));
        }
        (ids, classes, tags)
    }

    pub(crate) fn matches(&self, chain: &dyn ElementChain, node: usize) -> bool {
        let mut pending = 1u32 << (self.parts.len() - 1);
        let mut current = Some(node);
        // Each bit is a compound that can match this ancestor. A descendant
        // combinator can skip the ancestor even when it also matches here.
        for _ in 0..MAX_CHAIN_DEPTH {
            let Some(at) = current else { break };
            let element = chain.element(at);
            let mut next = 0;
            while pending != 0 {
                let index = pending.trailing_zeros() as usize;
                pending &= pending - 1;
                if self
                    .parts
                    .get(index + 1)
                    .is_some_and(|child| child.combinator == Some(Combinator::Descendant))
                {
                    next |= 1 << index;
                }
                if compound_matches(&self.parts[index].compound, &element) {
                    if index == 0 {
                        return true;
                    }
                    next |= 1 << (index - 1);
                }
            }
            if next == 0 {
                break;
            }
            pending = next;
            current = chain.parent(at);
        }
        false
    }
}

fn compound_matches(compound: &Compound, element: &ElementData<&Attr>) -> bool {
    if let Some(req_tag) = &compound.tag
        && !req_tag.eq_ignore_ascii_case(element.tag)
    {
        return false;
    }
    if let Some(req_id) = &compound.id
        && element.attr.id.as_str() != req_id.as_str()
    {
        return false;
    }
    for req_class in &compound.classes {
        if !element
            .attr
            .classes
            .iter()
            .any(|class| class.as_str() == req_class.as_str())
        {
            return false;
        }
    }
    for pseudo in &compound.pseudos {
        let matched = match *pseudo {
            PseudoClass::First => element.index == 1,
            PseudoClass::Last => element.siblings > 0 && element.index == element.siblings,
            PseudoClass::Nth { a, b } => {
                element.index != 0 && super::NthOf { a, b }.matches(element.index as usize)
            }
        };
        if !matched {
            return false;
        }
    }
    true
}

/// A stored box rule with its source order for specificity sorting.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IndexedBoxRule {
    pub(crate) selector: BoxSelector,
    pub(crate) order: usize,
    pub(crate) rule: std::sync::Arc<BoxRule>,
}

/// The most custom properties or deferred declarations one rule keeps.
const MAX_CUSTOM_PROPS: usize = 256;

/// Adds or replaces a custom property declaration.
pub(crate) fn set_custom_prop(props: &mut Vec<(String, String)>, name: &str, value: &str) {
    if let Some(entry) = props.iter_mut().find(|(key, _)| key == name) {
        entry.1 = value.to_owned();
    } else if props.len() < MAX_CUSTOM_PROPS {
        props.push((name.to_owned(), value.to_owned()));
    }
}

/// Adds or replaces a deferred declaration of `name`.
pub(crate) fn set_deferred(deferred: &mut Vec<DeferredDecl>, name: &str, value: &str) {
    if let Some(entry) = deferred.iter_mut().find(|decl| decl.name == name) {
        entry.value = value.to_owned();
    } else if deferred.len() < MAX_CUSTOM_PROPS {
        deferred.push(DeferredDecl {
            name: name.to_owned(),
            value: value.to_owned(),
        });
    }
}

/// Pseudo-element position on links (`::before` or `::after`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkPseudoPos {
    Before,
    After,
}
