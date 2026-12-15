use crate::shield::color::{Rgb, Shade, parse_css};

#[derive(Debug, Clone, Default)]
pub(crate) struct Style {
    declarations: Vec<(String, String)>,
}

impl Style {
    pub(crate) fn add(&mut self, body: &str) {
        for declaration in body.split(';') {
            if let Some((property, value)) = declaration.split_once(':') {
                let property = property.trim().to_ascii_lowercase();
                let value = value
                    .trim()
                    .trim_end_matches("!important")
                    .trim()
                    .to_ascii_lowercase();
                if !property.is_empty() {
                    self.declarations.retain(|(known, _)| *known != property);
                    self.declarations.push((property, value));
                }
            }
        }
    }

    fn get(&self, property: &str) -> Option<&str> {
        self.declarations
            .iter()
            .rev()
            .find(|(known, _)| known == property)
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
            .and_then(|value| number(value.trim_end_matches('%')))
            .is_some_and(|value| value <= 0.05)
        {
            return Some("zero opacity");
        }
        if self.get("font-size").is_some_and(is_tiny_size) {
            return Some("a font size near zero");
        }
        let tiny = |property: &str| {
            self.get(property)
                .is_some_and(|value| length_at_most(value, 1.0))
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
        if self.get("transform").is_some_and(|value| {
            value.contains("scale(0)") || value.contains("scale(0,") || value.contains("-9999")
        }) {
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

fn pixels(value: &str) -> Option<f32> {
    let value = value.trim();
    match value.strip_suffix("px") {
        Some(number_text) => number(number_text),
        None => number(value).filter(|&n| n == 0.0),
    }
}

fn length_at_most(value: &str, limit: f32) -> bool {
    pixels(value).is_some_and(|px| px <= limit)
}

fn is_tiny_size(value: &str) -> bool {
    let value = value.trim();
    let at_most = |suffix: &str, limit: f32| {
        value
            .strip_suffix(suffix)
            .and_then(number)
            .is_some_and(|n| n <= limit)
    };
    number(value).is_some_and(|n| n == 0.0)
        || TINY_SIZES
            .iter()
            .any(|&(unit, limit)| !(unit == "em" && value.ends_with("rem")) && at_most(unit, limit))
}

const TINY_SIZES: &[(&str, f32)] = &[
    ("px", 2.0),
    ("pt", 1.5),
    ("em", 0.15),
    ("rem", 0.15),
    ("%", 10.0),
    ("vw", 0.1),
];

#[derive(Debug, Clone)]
struct CssRule {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    body: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Sheet {
    rules: Vec<CssRule>,
}

impl Sheet {
    pub(crate) fn add(&mut self, css: &str) {
        let css = strip_comments(css);
        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let selectors = rest.get(..open).unwrap_or("").trim();
            let Some(close) = matching_brace(rest, open) else {
                break;
            };
            let body = rest.get(open + 1..close).unwrap_or("");
            rest = rest.get(close + 1..).unwrap_or("");
            let selectors = selectors
                .rsplit([';', '}'])
                .next()
                .unwrap_or(selectors)
                .trim();
            if selectors.starts_with('@') {
                continue;
            }
            for selector in selectors.split(',') {
                if let Some(rule) = compound(selector, body) {
                    self.rules.push(rule);
                }
            }
        }
    }

    pub(crate) fn style_of(&self, tag: &str, id: Option<&str>, classes: &[&str]) -> Style {
        let mut style = Style::default();
        for rule in &self.rules {
            let matches = rule.tag.as_deref().is_none_or(|want| want == tag)
                && rule.id.as_deref().is_none_or(|want| Some(want) == id)
                && rule
                    .classes
                    .iter()
                    .all(|want| classes.contains(&want.as_str()));
            if matches {
                style.add(&rule.body);
            }
        }
        style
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

fn compound(selector: &str, body: &str) -> Option<CssRule> {
    let last = selector
        .split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
        .rfind(|part| !part.is_empty())?;
    if last.contains([':', '[']) {
        return None;
    }
    let mut rule = CssRule {
        tag: None,
        id: None,
        classes: Vec::new(),
        body: body.to_owned(),
    };
    let mut rest = last;
    let name_end = rest.find(['.', '#']).unwrap_or(rest.len());
    let tag = rest.get(..name_end).unwrap_or("");
    if !tag.is_empty() && tag != "*" {
        rule.tag = Some(tag.to_ascii_lowercase());
    }
    rest = rest.get(name_end..).unwrap_or("");
    while let Some(kind) = rest.chars().next() {
        let after = rest.get(1..).unwrap_or("");
        let end = after.find(['.', '#']).unwrap_or(after.len());
        let name = after.get(..end).unwrap_or("").to_owned();
        if kind == '#' {
            rule.id = Some(name);
        } else {
            rule.classes.push(name);
        }
        rest = after.get(end..).unwrap_or("");
    }
    Some(rule)
}
