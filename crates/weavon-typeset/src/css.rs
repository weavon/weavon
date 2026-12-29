//! A compact CSS subset for the layout, including CSS Paged Media
//! (`@page`, named pages with the `page` property, `:first` / `:left` /
//! `:right`, `:nth(An+B of <name>)`, margin boxes, `counter(page, style)` /
//! `counter(pages)`, `target-counter()`, `counter-reset: page`, `string-set`),
//! page-break controls, and Flexbox container/item layout rules.

use weavon_ast::SortCold as _;
use weavon_ast::slicing::EditExt as _;

use weavon_ast::Attr;
use weavon_core::shared::{str_from, str_range, str_to};
use weavon_font::{Direction, LineBreakStrictness, WordBreak};

use super::cjk::{
    EmphasisPosition, EmphasisStyle, TextAutospace, TextSpacingTrim, parse_emphasis_position,
    parse_emphasis_style, parse_line_break, parse_vertical, parse_word_break,
};
use super::font::Rgb;
use super::hyphen::Hyphens;
use super::layout::Align;
use super::page_size::{PageSize, parse_points};

mod box_declarations;
mod box_rule;
mod color;
mod families;
mod inline_style;
mod notes;
mod page_at_rule;
mod page_rules;
mod selectors;
mod tokens;

pub use notes::CssWarning;
use notes::{Notes, assign, has_var};

pub(crate) use box_declarations::parse_box_declarations;
use box_declarations::parse_box_declarations_with;
#[cfg(test)]
pub(crate) use box_declarations::parse_padding_value;
use box_declarations::{
    border_edge, parse_border_value, parse_break_after, parse_break_before, parse_break_inside,
    parse_hanging_punctuation,
};
pub use box_declarations::{parse_bool_flag, parse_direction};
pub use box_rule::Rule;
pub(crate) use box_rule::{
    BoxRule, BoxSelector, IndexedBoxRule, LinkPseudoPos, LinkPseudoRule, StringSet, VerticalAlign,
};
pub(crate) use color::parse_color;
use color::{parse_background_color, parse_background_shorthand};
pub use families::family_names;
pub(crate) use inline_style::{FamilyName, FontFamily, GenericFamily, inline_style};
use inline_style::{apply_emphasis_shorthand, apply_emphasis_style, line_height, size};
#[cfg(test)]
use page_at_rule::parse_an_plus_b;
pub(crate) use page_at_rule::parse_content;
#[cfg(test)]
pub(crate) use page_at_rule::parse_page_size;
use page_at_rule::{
    parse_non_neg_pts, parse_page_block, parse_page_name, parse_page_prelude, parse_page_selector,
    parse_string_set,
};
pub use page_rules::MarginBoxRule;
pub use page_rules::PageRule;
pub use page_rules::PageRules;
pub(crate) use page_rules::{
    ContentItem, CounterStyle, LeaderKind, MarginBoxPos, NthOf, PageGroup, StringPolicy,
};
use selectors::{parse_box_selector, parse_link_pseudo_body, parse_link_pseudo_selector};
pub(crate) use tokens::split_tokens;
use tokens::{
    find_top_level, is_css_ident, next_block, parse_css_string, scan_parens, skip_string,
    split_top_level_commas, strip_comments, truncate_utf8,
};

/// A font size: points, or a factor of the body size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    /// A size in points.
    Points(f64),
    /// A factor of the base size.
    Relative(f64),
}

impl Size {
    /// Returns the size in points for a base size.
    pub fn resolve(self, base: f64) -> f64 {
        match self {
            Size::Points(points) => points,
            Size::Relative(factor) => factor * base,
        }
    }
}

/// A `row-gap` or `column-gap` length. The `rem` unit follows the font size of
/// the page, and the other relative units follow the font size of the box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Gap {
    Box(Size),
    Root(Size),
}

impl Gap {
    fn parse(value: &str) -> Option<Self> {
        let size = size(value)?;
        let root = value.trim().to_ascii_lowercase().ends_with("rem");
        Some(if root {
            Self::Root(size)
        } else {
            Self::Box(size)
        })
    }

    /// Parses the row gap and the column gap of a `gap` shorthand.
    fn parse_pair(value: &str) -> Option<[Self; 2]> {
        let mut parts = value.split_whitespace();
        let row = Self::parse(parts.next()?)?;
        let column = parts.next().map_or(Some(row), Self::parse)?;
        parts.next().is_none().then_some([row, column])
    }

    pub(crate) fn resolve(self, box_size: f64, root_size: f64) -> f64 {
        match self {
            Self::Box(size) => size.resolve(box_size),
            Self::Root(size) => size.resolve(root_size),
        }
    }
}

/// Page-break behavior before an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BreakBefore {
    Auto,
    Page,
    Left,
    Right,
}

/// Page-break behavior inside an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BreakInside {
    Auto,
    Avoid,
}

/// Page-break behavior after an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BreakAfter {
    Auto,
    Avoid,
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageFloat {
    None,
    Top,
    Bottom,
}

/// CSS `display` mode for block and inline elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    Block,
    Flex,
    None,
}

/// CSS `flex-direction`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FlexDirection {
    #[default]
    Row,
    Column,
}

/// CSS `flex-wrap`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FlexWrap {
    #[default]
    Nowrap,
    Wrap,
}

/// CSS `justify-content`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum JustifyContent {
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
pub(crate) enum AlignItems {
    #[default]
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
}

/// CSS `flex-basis` or `width` specification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FlexBasis {
    Auto,
    Points(f64),
    Percent(f64),
    Calc { percent: f64, offset_pt: f64 },
}

impl FlexBasis {
    /// Resolves this basis against a container width `container_w`, returning
    /// `None` for `auto`.
    pub(crate) fn resolve(self, container_w: f64) -> Option<f64> {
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

/// The parsed style sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    /// The page size of the default `@page` rule.
    pub page_size: Option<PageSize>,
    /// The top margin of the default `@page` rule, in points.
    pub(crate) margin: Option<f64>,
    /// The `@page` rules.
    pub page: PageRules,
    /// The `body` rule.
    pub body: Rule,
    /// The `p` rule.
    pub para: Rule,
    pub(crate) headings: [Rule; 6],
    pub(crate) class_rules: Vec<(String, Vec<IndexedBoxRule>)>,
    pub(crate) tag_rules: Vec<(String, Vec<IndexedBoxRule>)>,
    pub(crate) id_rules: Vec<(String, Vec<IndexedBoxRule>)>,
    pub(crate) link_pseudo: Vec<LinkPseudoRule>,
}

impl Sheet {
    /// The distinct family names that the `font-family` declarations of the
    /// sheet name, in first-seen order. A generic family or a CSS-wide
    /// keyword names no installed font file and stays out.
    pub(crate) fn font_family_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut add = |family: &Option<FontFamily>| {
            if let Some(family) = family {
                remember_family(family, &mut names, &mut seen);
            }
        };
        add(&self.body.family);
        add(&self.para.family);
        for rule in &self.headings {
            add(&rule.family);
        }
        for (_, rules) in [&self.class_rules, &self.tag_rules, &self.id_rules]
            .into_iter()
            .flatten()
        {
            for rule in rules {
                add(&rule.rule.family);
            }
        }
        let mut add_boxes = |rules: &[&PageRule]| {
            for rule in rules {
                for mbox in rule.boxes.iter().flatten() {
                    add(&mbox.family);
                }
            }
        };
        let page = &self.page;
        add_boxes(&[&page.default, &page.first, &page.left, &page.right]);
        for (_, named) in &page.named {
            add_boxes(&[&named.base, &named.first, &named.left, &named.right]);
        }
        for (_, _, rule) in &page.nth {
            add_boxes(&[rule]);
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
    for name in family.literals() {
        if seen.insert(name.to_ascii_lowercase()) {
            names.push(name.to_owned());
        }
    }
}

fn find_rules<'a>(map: &'a [(String, Vec<IndexedBoxRule>)], key: &str) -> &'a [IndexedBoxRule] {
    map.binary_search_by(|(k, _)| k.as_str().cmp(key))
        .map_or(&[], |i| map[i].1.as_slice())
}

fn rules_bucket<'a>(
    map: &'a mut Vec<(String, Vec<IndexedBoxRule>)>,
    key: &str,
) -> &'a mut Vec<IndexedBoxRule> {
    match map.binary_search_by(|(k, _)| k.as_str().cmp(key)) {
        Ok(i) => &mut map[i].1,
        Err(i) => {
            map.insert_at(i, (key.to_owned(), Vec::new()));
            &mut map[i].1
        }
    }
}

impl Sheet {
    /// Resolves all matching stylesheet [`BoxRule`]s for an element of HTML
    /// tag `tag` with attributes `attr` inside `ancestor_classes`.
    pub(crate) fn resolve_box<'a>(
        &'a self,
        tag: &str,
        attr: &Attr,
        ancestor_classes: &[String],
    ) -> BoxRule {
        let mut matched: Vec<&IndexedBoxRule> = Vec::new();
        let mut add = |rules: &'a [IndexedBoxRule]| {
            for entry in rules {
                if entry.selector.matches(tag, attr, ancestor_classes) {
                    matched.push(entry);
                }
            }
        };
        add(find_rules(&self.tag_rules, tag));
        for class in &attr.classes {
            add(find_rules(&self.class_rules, class.as_str()));
        }
        if !attr.id.is_empty() {
            add(find_rules(&self.id_rules, attr.id.as_str()));
        }
        matched.sort_cold_by_key(|entry| (entry.selector.specificity(), entry.order));
        let mut out = BoxRule::default();
        for entry in matched {
            out.merge(&entry.rule);
        }
        out
    }

    /// Returns `true` when any CSS rule uses `target-counter(...)`.
    pub(crate) fn has_target_counters(&self) -> bool {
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
/// The largest UTF-8 byte length of the literal value of `string-set`.
const MAX_STRING_SET_LITERAL_BYTES: usize = 512;
/// The most columns of a page or a section.
pub(crate) const MAX_COLUMNS: usize = 6;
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
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkPseudoTarget {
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

    fn add(&mut self, selector: &str) -> bool {
        let selector = selector.trim();
        if selector.is_empty() {
            return false;
        }
        if let Some(page) = parse_page_selector(selector) {
            if !self.pages.contains(&page) {
                self.pages.push(page);
            }
            return true;
        }
        if let Some(lp) = parse_link_pseudo_selector(selector) {
            self.link_pseudos.push(lp);
            return true;
        }
        if ["body", "html", ":root"]
            .iter()
            .any(|name| selector.eq_ignore_ascii_case(name))
        {
            self.body = true;
            return true;
        }
        if selector.eq_ignore_ascii_case("p") {
            self.para = true;
            return true;
        }
        if let [b'h' | b'H', digit @ b'1'..=b'6'] = selector.as_bytes()
            && let Some(slot) = self.headings.get_mut(usize::from(digit - b'1'))
        {
            *slot = true;
            return true;
        }
        if let Some(bs) = parse_box_selector(selector) {
            if !self.box_selectors.contains(&bs) {
                self.box_selectors.push(bs);
            }
            return true;
        }
        false
    }
}

/// Parses a style sheet. Unknown rules and declarations do not count.
///
/// The work is linear in the size of the style sheet: each declaration
/// block is parsed once, and only when a selector of the rule is one that
/// the engine uses. Fixed limits bound the input.
pub fn parse_sheet(css: &str) -> Sheet {
    parse(css, Notes::silent()).0
}

/// Parses a style sheet and lists the rules and declarations that it ignores.
pub fn parse_sheet_with_warnings(css: &str) -> (Sheet, Vec<CssWarning>) {
    parse(css, Notes::new())
}

fn parse(css: &str, mut notes: Notes) -> (Sheet, Vec<CssWarning>) {
    let mut sheet = Sheet::default();
    if css.len() > MAX_CSS_BYTES {
        notes.limit("style sheet byte");
    }
    let css = strip_comments(truncate_utf8(css, MAX_CSS_BYTES));
    let mut selector_budget = MAX_SELECTORS;
    let mut box_rule_count = 0usize;
    let mut order = 0usize;
    let mut rest = css.as_str();
    let mut rule_count = 0usize;

    while rule_count < MAX_RULES {
        let Some((selectors, body, after)) = next_block(rest) else {
            if !rest.trim().is_empty() {
                notes.rule(rest, "");
            }
            break;
        };
        rest = after;
        rule_count += 1;
        let rule_label = selectors.trim();

        let mut targets = Targets::default();
        if !parse_page_prelude(
            selectors,
            &mut selector_budget,
            &mut targets,
            &mut notes,
            body,
        ) {
            for selector in selectors.split(',') {
                if selector_budget == 0 {
                    notes.limit("selector");
                    break;
                }
                selector_budget -= 1;
                if !targets.add(selector) {
                    notes.rule(selector, body);
                }
            }
        }
        if !targets.any() {
            if selector_budget == 0 {
                if next_block(rest).is_some() {
                    notes.limit("selector");
                }
                break;
            }
            continue;
        }

        if !targets.pages.is_empty() {
            let mut parsed = PageRule::default();
            parse_page_block(body, &mut parsed, &mut notes, rule_label);
            for target in &targets.pages {
                let page = &mut sheet.page;
                let slot = match target {
                    PageTarget::Named(None) => &mut page.default,
                    PageTarget::Named(Some(name)) => &mut page.named_rule_mut(name).base,
                    PageTarget::Pseudo(None, PagePseudo::First) => &mut page.first,
                    PageTarget::Pseudo(None, PagePseudo::Left) => &mut page.left,
                    PageTarget::Pseudo(None, PagePseudo::Right) => &mut page.right,
                    PageTarget::Pseudo(None, PagePseudo::Nth(nth, of_name)) => {
                        page.nth.push((*nth, Some(of_name.clone()), parsed.clone()));
                        continue;
                    }
                    PageTarget::Pseudo(Some(name), pseudo) => {
                        let named = page.named_rule_mut(name);
                        match pseudo {
                            PagePseudo::First => &mut named.first,
                            PagePseudo::Left => &mut named.left,
                            PagePseudo::Right => &mut named.right,
                            PagePseudo::Nth(nth, _) => {
                                named.nth.push((*nth, parsed.clone()));
                                continue;
                            }
                        }
                    }
                };
                slot.merge(&parsed);
            }
        }

        let need_decls = targets.body
            || targets.para
            || targets.headings.contains(&true)
            || !targets.box_selectors.is_empty()
            || !targets.link_pseudos.is_empty();
        if need_decls {
            let (decls, truncated) = declarations_with(body, &mut notes);
            if truncated {
                notes.limit("declaration");
            }
            if targets.body {
                apply(&mut sheet.body, &decls, &mut notes, rule_label);
            }
            if targets.para {
                apply(&mut sheet.para, &decls, &mut notes, rule_label);
            }
            for (rule, set) in sheet.headings.iter_mut().zip(targets.headings) {
                if set {
                    apply(rule, &decls, &mut notes, rule_label);
                }
            }
            if !targets.box_selectors.is_empty() {
                if box_rule_count >= MAX_BOX_RULES {
                    notes.limit("box rule");
                } else {
                    let mut box_rule = BoxRule::default();
                    parse_box_declarations_with(&decls, &mut box_rule, &mut notes, rule_label);
                    if !box_rule.is_empty() {
                        for selector in targets.box_selectors {
                            if box_rule_count >= MAX_BOX_RULES {
                                notes.limit("box rule");
                                break;
                            }
                            order += 1;
                            box_rule_count += 1;
                            sheet.insert_box_rule(selector, order, box_rule.clone());
                        }
                    }
                }
            }
            if !targets.link_pseudos.is_empty() {
                if sheet.link_pseudo.len() >= MAX_LINK_PSEUDO_RULES {
                    notes.limit("link pseudoelement rule");
                } else if let Some(lp_style) =
                    parse_link_pseudo_body(&decls, &mut notes, rule_label)
                {
                    for target in targets.link_pseudos {
                        if sheet.link_pseudo.len() >= MAX_LINK_PSEUDO_RULES {
                            notes.limit("link pseudoelement rule");
                            break;
                        }
                        sheet.link_pseudo.push(LinkPseudoRule {
                            target,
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
        }

        if selector_budget == 0 {
            if next_block(rest).is_some() {
                notes.limit("selector");
            }
            break;
        }
    }

    if rule_count >= MAX_RULES && next_block(rest).is_some() {
        notes.limit("rule");
    }

    sheet.page_size = sheet.page.default.size;
    sheet.margin = sheet.page.default.margin_top;
    (sheet, notes.warnings())
}

/// Splits a declaration block on `;` while keeping strings and parenthesized
/// expressions intact.
pub(crate) fn declarations(body: &str) -> Vec<(String, String)> {
    declarations_with(body, &mut Notes::silent()).0
}

fn declarations_with(body: &str, notes: &mut Notes) -> (Vec<(String, String)>, bool) {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() && out.len() < MAX_DECLARATIONS {
        let start = i;
        i = find_top_level(bytes, start, b';');
        let decl = str_range(body, start, i).trim();
        if let Some((name, value)) = decl.split_once(':') {
            let value = value.trim().trim_end_matches("!important").trim();
            out.push((name.trim().to_ascii_lowercase(), value.to_owned()));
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
fn margin_ends(value: &str) -> (Option<Size>, Option<Size>) {
    let parts: Vec<&str> = value.split_whitespace().collect();
    let top = parts.first().copied().and_then(size);
    let bottom = match parts.len() {
        3 | 4 => parts.get(2).copied().and_then(size),
        _ => top,
    };
    (top, bottom)
}

fn is_bold(weight: &str) -> Option<bool> {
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

fn is_slanted(style: &str) -> Option<bool> {
    match style {
        "italic" | "oblique" => Some(true),
        "normal" => Some(false),
        _ => None,
    }
}

fn column_count(value: &str) -> Option<usize> {
    value
        .split_whitespace()
        .find_map(|part| part.parse::<usize>().ok())
        .filter(|count| *count > 0)
        .map(|count| count.min(MAX_COLUMNS))
}

fn column_ignored(value: &str) -> bool {
    let mut parts = value.split_whitespace();
    let valid = parts
        .next()
        .and_then(|part| part.parse::<usize>().ok())
        .is_some_and(|count| count > 0);
    !valid || parts.next().is_some()
}

fn column_fill(value: &str) -> Option<bool> {
    weavon_ast::match_name! { value.to_ascii_lowercase().as_str(),
        "balance" => Some(true),
        "auto" => Some(false),
        _ => None,
    }
}

fn apply(rule: &mut Rule, decls: &[(String, String)], notes: &mut Notes, label: &str) {
    for (name, value) in decls {
        if notes.capturing() && has_var(value) {
            notes.value(label, name, value);
        }
        weavon_ast::match_name! { name.as_str(),
            "font-size" => assign(notes, label, name, value, &mut rule.font_size, size(value)),
            "line-height" => {
                assign(notes, label, name, value, &mut rule.line_height, line_height(value));
            },
            "margin" => {
                let (top, bottom) = margin_ends(value);
                assign(notes, label, name, value, &mut rule.margin_top, top);
                assign(notes, label, name, value, &mut rule.margin_bottom, bottom);
            },
            "margin-top" => assign(notes, label, name, value, &mut rule.margin_top, size(value)),
            "margin-bottom" => assign(notes, label, name, value, &mut rule.margin_bottom, size(value)),
            "color" => assign(notes, label, name, value, &mut rule.color, parse_color(value)),
            "font-family" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.family,
                FontFamily::parse(value),
            ),
            "columns" | "column-count" => {
                assign(notes, label, name, value, &mut rule.columns, column_count(value));
                if column_ignored(value) {
                    notes.value(label, name, value);
                }
            },
            "column-gap" => assign(notes, label, name, value, &mut rule.column_gap, Gap::parse(value)),
            "gap" | "grid-gap" => {
                if let Some([_, column]) = Gap::parse_pair(value) {
                    rule.column_gap = Some(column);
                } else {
                    notes.value(label, name, value);
                }
            },
            "column-fill" => assign(notes, label, name, value, &mut rule.balance, column_fill(value)),
            "column-rule" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.column_rule,
                border_edge(value),
            ),
            "text-align" => assign(notes, label, name, value, &mut rule.text_align, Align::parse(value)),
            "direction" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.direction,
                parse_direction(value),
            ),
            "hyphens" | "-webkit-hyphens" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.hyphens,
                Hyphens::parse(value),
            ),
            "hanging-punctuation" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.protrusion,
                parse_hanging_punctuation(value),
            ),
            "text-autospace" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.text_autospace,
                TextAutospace::parse(value),
            ),
            "text-spacing-trim" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.text_spacing_trim,
                TextSpacingTrim::parse(value),
            ),
            "line-break" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.line_break,
                parse_line_break(value),
            ),
            "word-break" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.word_break,
                parse_word_break(value),
            ),
            "writing-mode" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.vertical,
                parse_vertical(value),
            ),
            "text-indent" => assign(notes, label, name, value, &mut rule.text_indent, size(value)),
            "text-emphasis" | "-webkit-text-emphasis" => {
                apply_emphasis_shorthand(&mut rule.text_emphasis, value);
            },
            "text-emphasis-style" | "-webkit-text-emphasis-style" => {
                apply_emphasis_style(&mut rule.text_emphasis, value);
            },
            "text-emphasis-color" | "-webkit-text-emphasis-color" => {
                if let Some(col) = parse_color(value) {
                    if let Some(Some(em)) = rule.text_emphasis.as_mut() {
                        em.color = Some(col);
                    }
                } else {
                    notes.value(label, name, value);
                }
            },
            "text-emphasis-position" | "-webkit-text-emphasis-position" => {
                if let Some(pos) = parse_emphasis_position(value) {
                    if let Some(Some(em)) = rule.text_emphasis.as_mut() {
                        em.position = pos;
                    }
                } else {
                    notes.value(label, name, value);
                }
            },
            "microtype" | "-weavon-microtype" => {
                if let Some(enabled) = parse_bool_flag(value) {
                    rule.protrusion = Some(enabled);
                    rule.expansion = Some(enabled);
                } else {
                    notes.value(label, name, value);
                }
            },
            "break-before" | "page-break-before" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.break_before,
                parse_break_before(value),
            ),
            "break-inside" | "page-break-inside" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.break_inside,
                parse_break_inside(value),
            ),
            "break-after" | "page-break-after" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.break_after,
                parse_break_after(value),
            ),
            "string-set" => assign(
                notes,
                label,
                name,
                value,
                &mut rule.string_set,
                parse_string_set(value),
            ),
            "page" => assign(notes, label, name, value, &mut rule.page, parse_page_name(value)),
            "display" => weavon_ast::match_name! { value.to_ascii_lowercase().as_str(),
                "none" => rule.display = Some(Display::None),
                "flex" | "inline-flex" => rule.display = Some(Display::Flex),
                "block" | "inline" | "inline-block" => rule.display = Some(Display::Block),
                _ => notes.value(label, name, value),
            },
            _ => notes.property(label, name, value),
        }
    }
}

#[cfg(test)]
mod tests;
