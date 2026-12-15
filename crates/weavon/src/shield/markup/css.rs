use std::collections::{HashMap, HashSet};

use crate::shield::color::{Rgb, Shade, parse_css, without_important};

/// The properties that can hide text or change its color.
const PROPERTIES: &[&str] = &[
    "display",
    "visibility",
    "opacity",
    "font-size",
    "width",
    "height",
    "max-width",
    "max-height",
    "overflow",
    "position",
    "left",
    "top",
    "right",
    "margin-left",
    "text-indent",
    "transform",
    "scale",
    "clip-path",
    "clip",
    "color",
    "background-color",
    "background-image",
    "background",
];

#[derive(Debug, Clone, Default)]
pub(crate) struct Style {
    declarations: Vec<(&'static str, String)>,
}

impl Style {
    fn parse(body: &str) -> Style {
        let mut style = Style::default();
        style.add(body);
        style
    }

    pub(crate) fn add(&mut self, body: &str) {
        for declaration in strip_comments(body).split(';') {
            if let Some((property, value)) = declaration.split_once(':') {
                let property = property.trim().to_ascii_lowercase();
                if let Some(&known) = PROPERTIES.iter().find(|&&known| known == property) {
                    let value = value.to_ascii_lowercase();
                    self.set(known, without_important(&value).to_owned());
                }
            }
        }
    }

    fn set(&mut self, property: &'static str, value: String) {
        self.declarations.retain(|(known, _)| *known != property);
        self.declarations.push((property, value));
    }

    fn merge(&mut self, other: &Style) {
        for (property, value) in &other.declarations {
            self.set(property, value.clone());
        }
    }

    fn get(&self, property: &str) -> Option<&str> {
        self.declarations
            .iter()
            .rev()
            .find(|(known, _)| *known == property)
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn hides(&self) -> Option<&'static str> {
        if self
            .get("display")
            .is_some_and(|value| value.starts_with("none"))
        {
            return Some("display none");
        }
        if self
            .get("visibility")
            .is_some_and(|value| matches!(value, "hidden" | "collapse"))
        {
            return Some("visibility hidden");
        }
        if self
            .get("opacity")
            .and_then(fraction)
            .is_some_and(|value| value <= 0.05)
        {
            return Some("zero opacity");
        }
        if self.get("font-size").is_some_and(is_tiny_size) {
            return Some("a font size near zero");
        }
        let tiny = |property: &str| {
            self.get(property)
                .and_then(pixels)
                .is_some_and(|px| px <= 1.0)
        };
        let clipped = self
            .get("overflow")
            .is_some_and(|value| matches!(value, "hidden" | "clip"));
        if (tiny("width") && tiny("height"))
            || (clipped
                && (tiny("height") || tiny("width") || tiny("max-height") || tiny("max-width")))
        {
            return Some("a box with no size");
        }
        let positioned = self
            .get("position")
            .is_some_and(|value| matches!(value, "absolute" | "fixed"));
        let far = |property: &str| {
            self.get(property)
                .and_then(pixels)
                .is_some_and(|px| px <= -1000.0)
        };
        if positioned && (far("left") || far("top") || far("right") || far("margin-left")) {
            return Some("a position outside the page");
        }
        if self
            .get("text-indent")
            .and_then(pixels)
            .is_some_and(|px| px <= -999.0)
        {
            return Some("a text indent outside the page");
        }
        if self.get("transform").is_some_and(transform_hides)
            || self.get("scale").is_some_and(|value| {
                value
                    .split_whitespace()
                    .take(2)
                    .any(|factor| fraction(factor).is_some_and(|factor| factor.abs() <= 0.05))
            })
        {
            return Some("a transform that removes the text");
        }
        if self.get("clip-path").is_some_and(|value| {
            value.contains("inset(50%")
                || value.contains("inset(100%")
                || value.contains("circle(0")
        }) || self.get("clip").is_some_and(|value| {
            let clip = value
                .replace("px", "")
                .replace(|c: char| c.is_whitespace() || c == ',', "");
            clip.starts_with("rect(0000") || clip.starts_with("rect(1111")
        }) {
            return Some("a clip that removes the text");
        }
        None
    }

    pub(crate) fn color(&self) -> Option<Rgb> {
        self.get("color").and_then(parse_css)
    }

    pub(crate) fn background(&self) -> Option<Shade> {
        if let Some(value) = self.get("background-color")
            && let Some(color) = parse_css(value)
        {
            return (color.alpha > 0.0).then_some(Shade::Known(color));
        }
        let image = self
            .get("background-image")
            .filter(|value| *value != "none");
        if image.is_some() {
            return Some(Shade::Unknown);
        }
        let shorthand = self.get("background")?;
        if shorthand.contains("url(") || shorthand.contains("gradient(") {
            return Some(Shade::Unknown);
        }
        shorthand
            .split_whitespace()
            .find_map(parse_css)
            .filter(|color| color.alpha > 0.0)
            .map(Shade::Known)
    }
}

fn number(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok()
}

/// Reads a number, or a percentage divided by one hundred, as a fraction.
fn fraction(value: &str) -> Option<f32> {
    let value = value.trim();
    match value.strip_suffix('%') {
        Some(percent) => number(percent).map(|percent| percent / 100.0),
        None => number(value),
    }
}

/// The size of one unit in CSS pixels (CSS Values 4, clause 6), with
/// 16 pixels for `em` and a viewport 1000 pixels wide.
const UNITS: &[(&str, f32)] = &[
    ("px", 1.0),
    ("rem", 16.0),
    ("em", 16.0),
    ("pt", 96.0 / 72.0),
    ("pc", 16.0),
    ("in", 96.0),
    ("cm", 96.0 / 2.54),
    ("mm", 96.0 / 25.4),
    ("q", 96.0 / 101.6),
    ("ch", 8.0),
    ("ex", 8.0),
    ("vw", 10.0),
    ("vh", 10.0),
    ("vmin", 10.0),
    ("vmax", 10.0),
];

fn pixels(value: &str) -> Option<f32> {
    let value = value.trim();
    UNITS
        .iter()
        .find_map(|&(unit, size)| {
            let amount = value.strip_suffix(unit)?;
            let shorter = UNITS
                .iter()
                .any(|&(other, _)| other.len() > unit.len() && value.ends_with(other));
            (!shorter).then(|| number(amount).map(|amount| amount * size))?
        })
        .or_else(|| number(value).filter(|&n| n == 0.0))
}

fn is_tiny_size(value: &str) -> bool {
    let value = value.trim();
    match value.strip_suffix('%') {
        Some(percent) => number(percent).is_some_and(|percent| percent <= 10.0),
        None => pixels(value).is_some_and(|px| px <= 2.4),
    }
}

/// Reads each function of a `transform` value and returns `true` when one
/// scales the text to almost nothing or moves it far off the page.
fn transform_hides(value: &str) -> bool {
    if value.contains("-9999") {
        return true;
    }
    let mut rest = value;
    while let Some(open) = rest.find('(') {
        let name = rest
            .get(..open)
            .unwrap_or("")
            .rsplit(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap_or("");
        let after = rest.get(open + 1..).unwrap_or("");
        let close = after.find(')').unwrap_or(after.len());
        let arguments: Vec<&str> = after
            .get(..close)
            .unwrap_or("")
            .split([',', ' '])
            .filter(|argument| !argument.is_empty())
            .collect();
        rest = after.get(close..).unwrap_or("");
        let factor = |index: usize| arguments.get(index).copied().and_then(fraction);
        let tiny = |factor: Option<f32>| factor.is_some_and(|factor| factor.abs() <= 0.05);
        let hides = match name {
            "scale" | "scale3d" => tiny(factor(0)) || tiny(factor(1)),
            "scalex" | "scaley" => tiny(factor(0)),
            "matrix" => {
                let length = |a: Option<f32>, b: Option<f32>| {
                    Some((a? * a? + b? * b?).sqrt()).filter(|length| *length <= 0.05)
                };
                length(factor(0), factor(1)).is_some() || length(factor(2), factor(3)).is_some()
            }
            "translate" | "translatex" | "translatey" | "translate3d" => arguments
                .iter()
                .filter_map(|argument| pixels(argument))
                .any(|px| px <= -1000.0),
            _ => false,
        };
        if hides {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone)]
enum Test {
    Present,
    Equals(String),
    Word(String),
    Prefix(String),
    Suffix(String),
    Contains(String),
    Dash(String),
}

impl Test {
    fn accepts(&self, value: &str) -> bool {
        let value = value.to_ascii_lowercase();
        match self {
            Test::Present => true,
            Test::Equals(want) => value == *want,
            Test::Word(want) => value.split_whitespace().any(|word| word == want),
            Test::Prefix(want) => value.starts_with(want.as_str()),
            Test::Suffix(want) => value.ends_with(want.as_str()),
            Test::Contains(want) => value.contains(want.as_str()),
            Test::Dash(want) => {
                value == *want
                    || value
                        .strip_prefix(want.as_str())
                        .is_some_and(|rest| rest.starts_with('-'))
            }
        }
    }
}

/// One compound selector, the last one of a complex selector. A
/// pseudo-class, such as `:not(.z)` or `:hover`, can match, so the scan
/// keeps the rule as if the pseudo-class matched.
#[derive(Debug, Clone, Default)]
struct Selector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attributes: Vec<(String, Test)>,
}

impl Selector {
    fn keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        keys.extend(self.id.iter().map(|id| format!("#{id}")));
        keys.extend(self.classes.iter().map(|class| format!(".{class}")));
        keys.extend(self.attributes.iter().map(|(name, _)| format!("[{name}")));
        keys.extend(self.tag.iter().map(|tag| format!("<{tag}")));
        keys
    }

    fn matches(&self, element: &Element<'_>) -> bool {
        self.tag.as_deref().is_none_or(|want| want == element.tag)
            && self
                .id
                .as_deref()
                .is_none_or(|want| Some(want) == element.id)
            && self
                .classes
                .iter()
                .all(|want| element.classes.contains(want.as_str()))
            && self.attributes.iter().all(|(name, test)| {
                element
                    .attributes
                    .iter()
                    .any(|(known, value)| known == name && test.accepts(value))
            })
    }
}

/// The parts of an element that a selector reads. Attribute names are in
/// lowercase and values have their character references decoded.
pub(crate) struct Element<'e> {
    pub(crate) tag: &'e str,
    pub(crate) id: Option<&'e str>,
    pub(crate) classes: &'e HashSet<&'e str>,
    pub(crate) attributes: &'e [(&'e str, &'e str)],
}

impl Element<'_> {
    fn keys(&self) -> impl Iterator<Item = String> + '_ {
        self.id
            .iter()
            .map(|id| format!("#{id}"))
            .chain(self.classes.iter().map(|class| format!(".{class}")))
            .chain(self.attributes.iter().map(|(name, _)| format!("[{name}")))
            .chain(std::iter::once(format!("<{}", self.tag)))
    }
}

#[derive(Debug, Clone)]
struct CssRule {
    selector: Selector,
    style: Style,
}

const MAX_AT_RULE_DEPTH: usize = 16;

/// The rules of the style sheets of a document. Each rule is in one bucket
/// of `index`, under one key that its selector needs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sheet {
    rules: Vec<CssRule>,
    index: HashMap<String, Vec<usize>>,
    any: Vec<usize>,
    pub(crate) incomplete: bool,
}

impl Sheet {
    pub(crate) fn add(&mut self, css: &str) {
        self.add_rules(&strip_comments(css), 0);
    }

    fn add_rules(&mut self, css: &str, depth: usize) {
        let mut rest = css;
        while let Some(open) = rest.find('{') {
            let prelude = rest.get(..open).unwrap_or("").trim();
            let Some(close) = matching_brace(rest, open) else {
                break;
            };
            let body = rest.get(open + 1..close).unwrap_or("");
            rest = rest.get(close + 1..).unwrap_or("");
            let prelude = prelude.rsplit([';', '}']).next().unwrap_or(prelude).trim();
            if let Some(at_rule) = prelude.strip_prefix('@') {
                if !groups_rules(at_rule) {
                    continue;
                }
                if depth < MAX_AT_RULE_DEPTH {
                    self.add_rules(body, depth + 1);
                } else {
                    self.incomplete = true;
                }
                continue;
            }
            let style = Style::parse(body);
            if style.declarations.is_empty() {
                continue;
            }
            for selector in split_selectors(prelude) {
                if let Some(selector) = compound(selector) {
                    self.push(CssRule {
                        selector,
                        style: style.clone(),
                    });
                }
            }
        }
    }

    fn push(&mut self, rule: CssRule) {
        let position = self.rules.len();
        let key = rule
            .selector
            .keys()
            .into_iter()
            .min_by_key(|key| self.index.get(key).map_or(0, Vec::len));
        match key {
            Some(key) => self.index.entry(key).or_default().push(position),
            None => self.any.push(position),
        }
        self.rules.push(rule);
    }

    /// Returns the style that the rules give the element, in the order of
    /// the rules. Each rule that the scan tests takes one step of `budget`.
    /// When the budget is empty, or the element has more candidate rules
    /// than the budget, the scan stops and returns `None`.
    pub(crate) fn style_of(&self, element: &Element<'_>, budget: &mut usize) -> Option<Style> {
        let mut candidates: Vec<usize> = self.any.clone();
        for key in element.keys() {
            if let Some(bucket) = self.index.get(&key) {
                if candidates.len() + bucket.len() > *budget {
                    return None;
                }
                candidates.extend_from_slice(bucket);
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        let mut style = Style::default();
        for position in candidates {
            *budget = budget.checked_sub(1)?;
            if let Some(rule) = self.rules.get(position)
                && rule.selector.matches(element)
            {
                style.merge(&rule.style);
            }
        }
        Some(style)
    }
}

/// Returns `true` for an at-rule whose block holds style rules that apply
/// on a screen, for example `@media screen` or `@supports`.
fn groups_rules(at_rule: &str) -> bool {
    let lower = at_rule.to_ascii_lowercase();
    let name_end = lower
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(lower.len());
    let (name, condition) = lower.split_at(name_end);
    let condition = condition.trim();
    match name {
        "media" => {
            let print = condition.starts_with("print") || condition.starts_with("only print");
            !print || condition.contains(',')
        }
        "supports" | "layer" | "container" | "scope" | "document" | "starting-style" => true,
        _ => false,
    }
}

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(rest.get(..start).unwrap_or(""));
        rest = match rest.get(start + 2..).and_then(|after| after.find("*/")) {
            Some(end) => rest.get(start + 2 + end + 2..).unwrap_or(""),
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Splits a selector list at each comma outside brackets and parentheses.
fn split_selectors(list: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, c) in list.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(list.get(start..index).unwrap_or(""));
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(list.get(start..).unwrap_or(""));
    parts
}

/// Returns the last compound selector of a complex selector, after the
/// last combinator outside brackets and parentheses.
fn last_compound(selector: &str) -> &str {
    let mut depth = 0usize;
    let mut start = 0;
    for (index, c) in selector.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            c if depth == 0 && (c.is_whitespace() || matches!(c, '>' | '+' | '~')) => {
                start = index + c.len_utf8();
            }
            _ => {}
        }
    }
    selector.get(start..).unwrap_or("")
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

fn compound(selector: &str) -> Option<Selector> {
    let text = last_compound(selector.trim());
    if text.is_empty() {
        return None;
    }
    let mut rule = Selector::default();
    let name_end = text
        .find(|c: char| !(is_name_char(c) || c == '*'))
        .unwrap_or(text.len());
    let tag = text.get(..name_end).unwrap_or("");
    if !tag.is_empty() && tag != "*" {
        rule.tag = Some(tag.to_ascii_lowercase());
    }
    let mut rest = text.get(name_end..).unwrap_or("");
    while let Some(kind) = rest.chars().next() {
        let after = rest.get(kind.len_utf8()..).unwrap_or("");
        match kind {
            '.' | '#' => {
                let end = after
                    .find(|c: char| !is_name_char(c))
                    .unwrap_or(after.len());
                let name = after.get(..end).unwrap_or("").to_owned();
                if kind == '#' {
                    rule.id = Some(name);
                } else {
                    rule.classes.push(name);
                }
                rest = after.get(end..).unwrap_or("");
            }
            '[' => {
                let end = after.find(']').unwrap_or(after.len());
                rule.attributes
                    .push(attribute_test(after.get(..end).unwrap_or("")));
                rest = after.get(end + 1..).unwrap_or("");
            }
            ':' => {
                let element = after.starts_with(':');
                let name_text = after.trim_start_matches(':');
                let end = name_text
                    .find(|c: char| !is_name_char(c))
                    .unwrap_or(name_text.len());
                let name = name_text.get(..end).unwrap_or("").to_ascii_lowercase();
                let generated = matches!(
                    name.as_str(),
                    "before" | "after" | "marker" | "placeholder" | "selection" | "backdrop"
                );
                if generated && (element || matches!(name.as_str(), "before" | "after")) {
                    return None;
                }
                rest = skip_arguments(name_text.get(end..).unwrap_or(""));
            }
            _ => return None,
        }
    }
    Some(rule)
}

fn skip_arguments(text: &str) -> &str {
    if !text.starts_with('(') {
        return text;
    }
    let mut depth = 0usize;
    for (index, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return text.get(index + 1..).unwrap_or("");
                }
            }
            _ => {}
        }
    }
    ""
}

fn attribute_test(inner: &str) -> (String, Test) {
    let inner = inner.trim();
    let Some(equals) = inner.find('=') else {
        return (inner.to_ascii_lowercase(), Test::Present);
    };
    let (left, right) = inner.split_at(equals);
    let operator = left
        .chars()
        .last()
        .filter(|c| matches!(c, '~' | '^' | '$' | '*' | '|'));
    let name = left
        .get(..left.len() - operator.map_or(0, char::len_utf8))
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let value = right.get(1..).unwrap_or("").trim();
    let value = value
        .strip_suffix(" i")
        .or_else(|| value.strip_suffix(" s"))
        .unwrap_or(value)
        .trim()
        .trim_matches(['"', '\''])
        .to_ascii_lowercase();
    let test = match operator {
        Some('~') => Test::Word(value),
        Some('^') => Test::Prefix(value),
        Some('$') => Test::Suffix(value),
        Some('*') => Test::Contains(value),
        Some('|') => Test::Dash(value),
        _ => Test::Equals(value),
    };
    (name, test)
}
