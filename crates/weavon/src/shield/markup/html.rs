use crate::shield::color::{Rgb, Shade};
use crate::shield::rules::{self, Rule};
use crate::shield::{Sink, Site};

use super::css::Sheet;
use super::{check_url, decode_entities};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Html,
    Markdown,
}

enum Token<'t> {
    Comment {
        start: usize,
        end: usize,
        body: &'t str,
    },
    Start(Tag<'t>),
    End {
        name: String,
    },
    Text {
        start: usize,
        raw: &'t str,
    },
}

struct Tag<'t> {
    name: String,
    start: usize,
    end: usize,
    attributes: Vec<Attribute<'t>>,
}

struct Attribute<'t> {
    name: String,
    value: &'t str,
    start: usize,
}

impl Tag<'_> {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value)
    }
}

const VOID: &[&str] = &[
    "base", "link", "meta", "img", "embed", "source", "track", "area", "param", "input", "col",
    "br", "wbr", "hr",
];
const RAW_TEXT: &[&str] = &["script", "style", "textarea", "title", "xmp"];
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "td",
    "th",
    "tr",
    "table",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "aside",
    "blockquote",
    "pre",
    "br",
    "hr",
    "dd",
    "dt",
    "dl",
    "figure",
    "figcaption",
    "main",
    "form",
    "body",
    "html",
    "head",
    "option",
    "caption",
    "summary",
    "details",
    "address",
    "fieldset",
    "legend",
];
const TEXT_ATTRIBUTES: &[&str] = &[
    "title",
    "alt",
    "aria-label",
    "aria-description",
    "aria-roledescription",
    "aria-placeholder",
    "placeholder",
    "summary",
    "label",
    "longdesc",
    "srcdoc",
];
const URL_ATTRIBUTES: &[&str] = &[
    "href",
    "src",
    "action",
    "formaction",
    "data",
    "xlink:href",
    "poster",
    "background",
];

struct Tokens<'t> {
    text: &'t str,
    at: usize,
    raw_until: Option<String>,
}

impl<'t> Tokens<'t> {
    fn find_from(&self, from: usize, needle: &str) -> Option<usize> {
        self.text
            .get(from..)?
            .find(needle)
            .map(|offset| from + offset)
    }

    fn find_ci(&self, from: usize, needle: &str) -> Option<usize> {
        let rest = self.text.get(from..)?;
        let lower = rest.to_ascii_lowercase();
        lower.find(needle).map(|offset| from + offset)
    }
}

impl<'t> Iterator for Tokens<'t> {
    type Item = Token<'t>;

    fn next(&mut self) -> Option<Token<'t>> {
        let text = self.text;
        let start = self.at;
        if start >= text.len() {
            return None;
        }
        if let Some(name) = self.raw_until.take() {
            let end = self
                .find_ci(start, &format!("</{name}"))
                .unwrap_or(text.len());
            self.at = end;
            return Some(Token::Text {
                start,
                raw: text.get(start..end).unwrap_or(""),
            });
        }
        let rest = text.get(start..)?;
        if !rest.starts_with('<') {
            let end = self.find_from(start, "<").unwrap_or(text.len());
            self.at = end;
            return Some(Token::Text {
                start,
                raw: text.get(start..end).unwrap_or(""),
            });
        }
        if rest.starts_with("<!--") {
            let body_start = start + 4;
            let (body_end, end) = match self.find_from(body_start, "-->") {
                Some(close) => (close, close + 3),
                None => (text.len(), text.len()),
            };
            self.at = end;
            return Some(Token::Comment {
                start,
                end,
                body: text.get(body_start..body_end).unwrap_or(""),
            });
        }
        if rest.starts_with("<![CDATA[") {
            let body_start = start + 9;
            let (body_end, end) = match self.find_from(body_start, "]]>") {
                Some(close) => (close, close + 3),
                None => (text.len(), text.len()),
            };
            self.at = end;
            return Some(Token::Text {
                start: body_start,
                raw: text.get(body_start..body_end).unwrap_or(""),
            });
        }
        let second = rest.as_bytes().get(1).copied().unwrap_or(b' ');
        if second == b'!' || second == b'?' {
            self.at = self
                .find_from(start, ">")
                .map_or(text.len(), |close| close + 1);
            return self.next();
        }
        if second == b'/' && rest.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic) {
            let close = self.find_from(start, ">").unwrap_or(text.len());
            let name = tag_name(text.get(start + 2..close).unwrap_or(""));
            self.at = (close + 1).min(text.len());
            return Some(Token::End { name });
        }
        if !second.is_ascii_alphabetic() {
            let end = self.find_from(start + 1, "<").unwrap_or(text.len());
            self.at = end;
            return Some(Token::Text {
                start,
                raw: text.get(start..end).unwrap_or(""),
            });
        }
        let tag = parse_tag(text, start);
        self.at = tag.end;
        if RAW_TEXT.contains(&tag.name.as_str()) {
            self.raw_until = Some(tag.name.clone());
        }
        Some(Token::Start(tag))
    }
}

fn tag_name(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_' | '.'))
        .collect::<String>()
        .to_ascii_lowercase()
}

fn parse_tag(text: &str, start: usize) -> Tag<'_> {
    let bytes = text.as_bytes();
    let name = tag_name(text.get(start + 1..).unwrap_or(""));
    let mut at = start + 1 + name.len();
    let mut attributes = Vec::new();
    loop {
        while bytes
            .get(at)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'/')
        {
            at += 1;
        }
        match bytes.get(at) {
            None => break,
            Some(b'>') => {
                at += 1;
                break;
            }
            Some(_) => {}
        }
        let name_start = at;
        while bytes
            .get(at)
            .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'/'))
        {
            at += 1;
        }
        let attribute_name = text.get(name_start..at).unwrap_or("").to_ascii_lowercase();
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let mut value = ("", at);
        if bytes.get(at) == Some(&b'=') {
            at += 1;
            while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            match bytes.get(at) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let value_start = at + 1;
                    let value_end = bytes
                        .get(value_start..)
                        .and_then(|rest| rest.iter().position(|&b| b == quote))
                        .map_or(text.len(), |offset| value_start + offset);
                    value = (text.get(value_start..value_end).unwrap_or(""), value_start);
                    at = (value_end + 1).min(text.len());
                }
                _ => {
                    let value_start = at;
                    while bytes
                        .get(at)
                        .is_some_and(|b| !b.is_ascii_whitespace() && *b != b'>')
                    {
                        at += 1;
                    }
                    value = (text.get(value_start..at).unwrap_or(""), value_start);
                }
            }
        }
        if attribute_name.is_empty() {
            at += 1;
            continue;
        }
        attributes.push(Attribute {
            name: attribute_name,
            value: value.0,
            start: value.1,
        });
    }
    Tag {
        name,
        start,
        end: at.min(text.len()),
        attributes,
    }
}

struct Frame {
    name: String,
    background: Option<Shade>,
    color: Option<Rgb>,
}

struct Hidden {
    depth: usize,
    start: usize,
    end: usize,
    text: String,
}

#[derive(Default)]
struct Block {
    start: Option<usize>,
    end: usize,
    text: String,
}

struct Walker<'s, 'o, 'b> {
    sink: &'s mut Sink<'o>,
    base: &'b Site,
    mode: Mode,
    sheet: Sheet,
    stack: Vec<Frame>,
    hidden: Option<Hidden>,
    block: Block,
}

pub(crate) fn scan(sink: &mut Sink<'_>, text: &str, mode: Mode, sheet: &Sheet, base: &Site) {
    let mut own = sheet.clone();
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(open) = lower.get(from..).and_then(|rest| rest.find("<style")) {
        let body_start = lower
            .get(from + open..)
            .and_then(|rest| rest.find('>'))
            .map_or(text.len(), |offset| from + open + offset + 1);
        let body_end = lower
            .get(body_start..)
            .and_then(|rest| rest.find("</style"))
            .map_or(text.len(), |offset| body_start + offset);
        own.add(text.get(body_start..body_end).unwrap_or(""));
        from = body_end;
    }
    let mut walker = Walker {
        sink,
        base,
        mode,
        sheet: own,
        stack: Vec::new(),
        hidden: None,
        block: Block::default(),
    };
    let tokens = Tokens {
        text,
        at: 0,
        raw_until: None,
    };
    for token in tokens {
        walker.token(token);
    }
    walker.close_hidden();
    walker.flush();
}

impl Walker<'_, '_, '_> {
    fn token(&mut self, token: Token<'_>) {
        match token {
            Token::Comment { start, end, body } => {
                let rule = match self.mode {
                    Mode::Html => &rules::HTML_COMMENT,
                    Mode::Markdown => &rules::MD_HIDDEN,
                };
                self.check_hidden(rule, start, end, body);
            }
            Token::Text { start, raw } => self.text(start, raw),
            Token::End { name } => self.end(&name),
            Token::Start(tag) => self.start(&tag),
        }
    }

    fn check_hidden(&mut self, rule: &'static Rule, start: usize, end: usize, raw: &str) {
        let site = self.base.sub(start, end);
        let decoded = decode_entities(raw);
        if decoded != raw {
            self.sink.unicode_decoded(&site, &decoded);
        }
        self.sink.hidden_text(rule, &site, &decoded);
    }

    fn text(&mut self, start: usize, raw: &str) {
        let parent = self.stack.last().map(|frame| frame.name.as_str());
        match parent {
            Some("script" | "style" | "xmp") => {
                self.check_hidden(&rules::HTML_HIDDEN, start, start + raw.len(), raw);
                return;
            }
            Some("title") => {
                self.check_hidden(&rules::HTML_META, start, start + raw.len(), raw);
                return;
            }
            _ => {}
        }
        let decoded = decode_entities(raw);
        if let Some(hidden) = &mut self.hidden {
            hidden.text.push_str(&decoded);
            hidden.end = start + raw.len();
            return;
        }
        if decoded != raw {
            let site = self.base.sub(start, start + raw.len());
            self.sink.unicode_decoded(&site, &decoded);
        }
        if self.mode == Mode::Markdown {
            let mut offset = start;
            for line in raw.split_inclusive('\n') {
                if line.trim().is_empty() {
                    self.flush();
                } else {
                    self.push_visible(offset, offset + line.len(), &decode_entities(line));
                }
                offset += line.len();
            }
        } else {
            self.push_visible(start, start + raw.len(), &decoded);
        }
    }

    fn push_visible(&mut self, start: usize, end: usize, text: &str) {
        if self.block.start.is_none() {
            self.block.start = Some(start);
        }
        self.block.end = end;
        self.block.text.push_str(text);
    }

    fn flush(&mut self) {
        let block = std::mem::take(&mut self.block);
        if let Some(start) = block.start
            && block.text.chars().any(char::is_alphanumeric)
        {
            self.sink
                .visible_text(&self.base.sub(start, block.end), &block.text);
        }
    }

    fn close_hidden(&mut self) {
        if let Some(hidden) = self.hidden.take() {
            self.sink.hidden_text(
                &rules::HTML_HIDDEN,
                &self.base.sub(hidden.start, hidden.end),
                &hidden.text,
            );
        }
    }

    fn end(&mut self, name: &str) {
        let Some(position) = self.stack.iter().rposition(|frame| frame.name == name) else {
            return;
        };
        self.stack.truncate(position);
        if self
            .hidden
            .as_ref()
            .is_some_and(|hidden| hidden.depth >= position)
        {
            self.close_hidden();
        }
        if BLOCKS.contains(&name) {
            self.flush();
        }
    }

    fn background(&self) -> Option<Rgb> {
        self.stack
            .iter()
            .rev()
            .find_map(|frame| frame.background)
            .map_or(Some(Rgb::WHITE), Shade::known)
    }

    fn start(&mut self, tag: &Tag<'_>) {
        if BLOCKS.contains(&tag.name.as_str()) {
            self.flush();
        }
        self.attributes(tag);
        if VOID.contains(&tag.name.as_str()) {
            return;
        }
        let classes: Vec<&str> = tag
            .attribute("class")
            .map(|value| value.split_whitespace().collect())
            .unwrap_or_default();
        let mut style = self
            .sheet
            .style_of(&tag.name, tag.attribute("id"), &classes);
        if let Some(inline) = tag.attribute("style") {
            style.add(&decode_entities(inline));
        }
        let background = style.background();
        let color = style.color();
        let frame = Frame {
            name: tag.name.clone(),
            background,
            color,
        };
        self.stack.push(frame);
        if self.hidden.is_some() {
            return;
        }
        let text_color = self
            .stack
            .iter()
            .rev()
            .find_map(|frame| frame.color)
            .unwrap_or(Rgb::new(0.0, 0.0, 0.0));
        let hidden_by_color = (color.is_some() || background.is_some())
            && self
                .background()
                .is_some_and(|background| text_color.hides_on(background));
        let hidden_by_markup = tag.attribute("hidden").is_some()
            || tag
                .attribute("aria-hidden")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"))
            || matches!(tag.name.as_str(), "template" | "noscript");
        if style.hides().is_some() || hidden_by_color || hidden_by_markup {
            self.flush();
            self.hidden = Some(Hidden {
                depth: self.stack.len() - 1,
                start: tag.start,
                end: tag.end,
                text: String::new(),
            });
        }
    }

    fn attributes(&mut self, tag: &Tag<'_>) {
        let hidden_input = tag.name == "input"
            && tag
                .attribute("type")
                .is_some_and(|kind| kind.eq_ignore_ascii_case("hidden"));
        for attribute in &tag.attributes {
            let name = attribute.name.as_str();
            let site = self
                .base
                .sub(attribute.start, attribute.start + attribute.value.len());
            let rule = if tag.name == "meta" && name == "content" {
                Some(&rules::HTML_META)
            } else if TEXT_ATTRIBUTES.contains(&name)
                || name.starts_with("data-")
                || (hidden_input && name == "value")
            {
                Some(&rules::HTML_ATTR)
            } else {
                None
            };
            if let Some(rule) = rule {
                let value = decode_entities(attribute.value);
                if value != attribute.value {
                    self.sink.unicode_decoded(&site, &value);
                }
                self.sink.hidden_text(rule, &site, &value);
            }
            if URL_ATTRIBUTES.contains(&name) {
                self.url(tag, name, &site, &decode_entities(attribute.value));
            }
        }
    }

    fn url(&mut self, tag: &Tag<'_>, name: &str, site: &Site, url: &str) {
        let loads = matches!(
            (tag.name.as_str(), name),
            (
                "img" | "image" | "video" | "audio" | "source" | "iframe" | "embed" | "input",
                "src"
            ) | ("link" | "image", "href")
                | (_, "background" | "poster")
        );
        let owner = format!("{name} attribute of a {} element", tag.name);
        check_url(self.sink, site, url, &owner, loads);
    }
}
