use std::collections::HashMap;

use weavon_archive::xml::XmlElement;

use crate::shield::color::{Rgb, parse_css};
use crate::shield::rules::{self, Rule};
use crate::shield::{ShieldSeverity, Sink, Site};

use super::package::{Package, leaves, macro_part, paragraph_text};

#[derive(Debug, Clone, Copy, Default)]
struct TextStyle {
    hidden: Option<bool>,
    tiny: Option<bool>,
    color: Option<Rgb>,
    background: Option<Rgb>,
}

impl TextStyle {
    fn over(self, base: TextStyle) -> TextStyle {
        TextStyle {
            hidden: self.hidden.or(base.hidden),
            tiny: self.tiny.or(base.tiny),
            color: self.color.or(base.color),
            background: self.background.or(base.background),
        }
    }

    fn read(style: &XmlElement) -> TextStyle {
        let mut out = TextStyle::default();
        for properties in style.elements() {
            let background = properties
                .attr_local("background-color")
                .filter(|value| *value != "transparent")
                .and_then(parse_css);
            out.background = out.background.or(background);
            if properties.name.local != "text-properties" {
                continue;
            }
            if let Some(display) = properties.attr_local("display") {
                out.hidden = Some(display == "none");
            }
            if let Some(size) = properties.attr_local("font-size") {
                out.tiny = Some(tiny(size));
            }
            if let Some(color) = properties.attr_local("color").and_then(parse_css) {
                out.color = Some(color);
            }
        }
        out
    }
}

fn tiny(size: &str) -> bool {
    let size = size.trim();
    let digits = size
        .find(|c: char| c.is_ascii_alphabetic() || c == '%')
        .unwrap_or(size.len());
    let Ok(value) = size.get(..digits).unwrap_or("").parse::<f32>() else {
        return false;
    };
    let limit = match size.get(digits..).unwrap_or("") {
        "pt" | "" => 1.5,
        "px" => 2.0,
        "mm" => 0.53,
        "cm" => 0.053,
        "in" => 0.021,
        "%" => 15.0,
        _ => return false,
    };
    value <= limit
}

#[derive(Default)]
struct Styles {
    styles: HashMap<String, (Option<String>, TextStyle)>,
    page: Option<Rgb>,
}

impl Styles {
    fn add(&mut self, root: &XmlElement) {
        for group in ["styles", "automatic-styles", "master-styles"] {
            for style in root.children_local(group).flat_map(XmlElement::elements) {
                if style.name.local == "page-layout"
                    && let Some(color) = style
                        .child_local("page-layout-properties")
                        .and_then(|properties| properties.attr_local("background-color"))
                        .and_then(parse_css)
                {
                    self.page = Some(color);
                }
                if let Some(name) = style.attr_local("name") {
                    let parent = style.attr_local("parent-style-name").map(str::to_owned);
                    self.styles
                        .insert(name.to_owned(), (parent, TextStyle::read(style)));
                }
            }
        }
    }

    fn resolve(&self, name: Option<&str>) -> TextStyle {
        let mut style = TextStyle::default();
        let mut next = name.map(str::to_owned);
        for _ in 0..8 {
            let Some((parent, own)) = next.as_deref().and_then(|name| self.styles.get(name)) else {
                break;
            };
            style = style.over(*own);
            next.clone_from(parent);
        }
        style
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    Visible,
    Hidden,
    HiddenPart,
}

struct Walker<'s, 'o> {
    sink: &'s mut Sink<'o>,
    site: Site,
    styles: &'s Styles,
    visible: String,
    hidden: String,
    hidden_part: String,
}

pub(super) fn scan(sink: &mut Sink<'_>, package: &mut Package<'_>) {
    let mut styles = Styles::default();
    for name in ["styles.xml", "content.xml"] {
        if package.has(name)
            && let Some(root) = package.xml(sink, name)
        {
            styles.add(&root);
        }
    }
    for name in ["content.xml", "styles.xml"] {
        if !package.has(name) {
            continue;
        }
        let Some(root) = package.xml(sink, name) else {
            continue;
        };
        let mut walker = Walker {
            sink: &mut *sink,
            site: Site::part(name),
            styles: &styles,
            visible: String::new(),
            hidden: String::new(),
            hidden_part: String::new(),
        };
        let base = TextStyle {
            background: styles.page,
            ..TextStyle::default()
        };
        for child in root
            .elements()
            .filter(|child| matches!(child.name.local.as_str(), "body" | "master-styles"))
        {
            walker.walk(child, base, Channel::Visible);
        }
        walker.flush();
    }
    if package.has("meta.xml")
        && let Some(root) = package.xml(sink, "meta.xml")
    {
        leaves(sink, &rules::OFFICE_META, &Site::part("meta.xml"), &root);
    }
    let names = package.names("", "");
    for name in names {
        if (name.starts_with("Basic/") || name.starts_with("Scripts/")) && !name.ends_with('/') {
            macro_part(sink, &name, "a macro or a script", ShieldSeverity::High);
        }
    }
}

impl Walker<'_, '_> {
    fn walk(&mut self, element: &XmlElement, style: TextStyle, channel: Channel) {
        for node in &element.children {
            match node {
                weavon_archive::xml::XmlNode::Text(text) => self.push(style, channel, text),
                weavon_archive::xml::XmlNode::Element(child) => self.element(child, style, channel),
            }
        }
    }

    fn element(&mut self, element: &XmlElement, style: TextStyle, channel: Channel) {
        let own = element
            .attr_local("style-name")
            .map_or(TextStyle::default(), |name| self.styles.resolve(Some(name)));
        let style = own.over(style);
        let local = element.name.local.as_str();
        match local {
            "automatic-styles" | "styles" | "font-face-decls" | "scripts" | "forms" => {}
            "annotation" | "tracked-changes" => {
                let text = paragraph_text(element);
                self.check(&rules::OFFICE_COMMENT, &text);
            }
            "title" | "desc" => self.check(&rules::OFFICE_ATTR, &element.all_text()),
            "hidden-text" | "hidden-paragraph" => {
                if let Some(text) = element.attr_local("string-value") {
                    self.check(&rules::OFFICE_HIDDEN, text);
                }
                self.walk(element, style, Channel::Hidden);
            }
            "s" => {
                let count = element
                    .attr_local("c")
                    .and_then(|count| count.parse().ok())
                    .unwrap_or(1usize);
                self.push(style, channel, &" ".repeat(count.min(64)));
            }
            "tab" => self.push(style, channel, "\t"),
            "line-break" => self.push(style, channel, "\n"),
            _ => {
                let hidden_section = element
                    .attr_local("display")
                    .is_some_and(|display| display == "none")
                    || element
                        .attr_local("visibility")
                        .is_some_and(|value| matches!(value, "collapse" | "filter" | "hidden"));
                let channel = if hidden_section {
                    Channel::HiddenPart
                } else {
                    channel
                };
                self.walk(element, style, channel);
                if matches!(local, "p" | "h") {
                    self.push(style, channel, "\n");
                    if channel == Channel::Visible {
                        self.flush();
                    }
                }
            }
        }
    }

    fn check(&mut self, rule: &'static Rule, text: &str) {
        if text.chars().any(char::is_alphanumeric) {
            self.sink.hidden(rule, &self.site, text);
        }
    }

    fn push(&mut self, style: TextStyle, channel: Channel, text: &str) {
        let blends = style
            .color
            .is_some_and(|color| color.hides_on(style.background.unwrap_or(Rgb::WHITE)));
        let channel = match channel {
            Channel::Visible
                if style.hidden == Some(true) || style.tiny == Some(true) || blends =>
            {
                Channel::Hidden
            }
            channel => channel,
        };
        let target = match channel {
            Channel::Visible => &mut self.visible,
            Channel::Hidden => &mut self.hidden,
            Channel::HiddenPart => &mut self.hidden_part,
        };
        target.push_str(text);
    }

    fn flush(&mut self) {
        let visible = std::mem::take(&mut self.visible);
        if visible.chars().any(char::is_alphanumeric) {
            self.sink.visible(&self.site, &visible);
        }
        let hidden = std::mem::take(&mut self.hidden);
        self.check(&rules::OFFICE_HIDDEN, &hidden);
        let hidden_part = std::mem::take(&mut self.hidden_part);
        self.check(&rules::OFFICE_HIDDEN_PART, &hidden_part);
    }
}
