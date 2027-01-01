//! Makes the body of each page of a native book valid XHTML for EPUB.
//!
//! The HTML writer gives the HTML of a web page, and a document can hold raw
//! HTML of any quality. This pass reads the tags of a page once and writes
//! each element, attribute, identifier and link in a form that EPUB permits.
//! The last step, [`Conform::resolve`], needs the identifiers of all pages.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use weavon_archive::gather::Put as _;

use weavon_core::shared::{Quotes, escape_html_into};
use weavon_core::{Context, LogMessage};
use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, BorrowedTokens, tokenize_borrowed};

use super::elements::{
    GLOBAL, Rule, TEXT, base_rule, ends_and_limits, global_epub3, has_word, implied_child,
    is_block, is_text_element, is_void, refuses_block, rule, text_look,
};
use super::figure::missing_images_with_equal_caption;
use super::metadata::language_tag;
use super::page::{Link, Page, attribute, identifier};
use crate::path;

/// The limits for raw HTML. Web browsers have the same limit for the depth.
pub(super) const MAX_DEPTH: usize = 512;
const MAX_ATTRIBUTES: usize = 256;

#[derive(Default)]
pub(super) struct Content {
    pub images: usize,
    pub undescribed_images: usize,
    pub audio: bool,
    pub video: bool,
    pub script: bool,
    pub animation: bool,
    pub math: bool,
    pub headings: bool,
    pub skipped_level: bool,
}

pub(super) struct Conform {
    pub modern: bool,
    pub media: HashSet<String>,
    /// The key `PATH#ID` for each identifier of each page, the key `PATH` for
    /// each page, and the key `#ID` with the first page that has it.
    pub targets: HashMap<String, String>,
    pub content: Content,
}

type Attributes<'a> = &'a [BorrowedAttr<'a>];

#[derive(Clone, Copy)]
struct Numbering<'a> {
    next: u64,
    style: &'a str,
}

/// An open element. The pass writes its start tag with the first content, so
/// that the content can still change the element.
#[derive(Clone, Copy, Default)]
struct Element<'a> {
    source: &'a str,
    output: Option<&'a str>,
    own: &'static str,
    look: &'static str,
    attributes: Attributes<'a>,
    leading_space: &'a str,
    written: bool,
    foreign: bool,
    stands_for_image: bool,
    number: Option<Numbering<'a>>,
}

impl Conform {
    pub(super) fn page(&mut self, page: &mut Page) {
        self.targets.insert(page.path.clone(), String::new());
        let source = std::mem::take(&mut page.text);
        let Some((mut head, body, tail)) = split_body(&source) else {
            page.text = source;
            return;
        };
        (page.math, page.svg, page.script) = (false, false, false);
        let mut tokens = tokenize_borrowed(body);
        lowercase_names(&mut tokens);
        let equal =
            missing_images_with_equal_caption(&tokens, self.modern, |url| !self.has_media(url));
        let mut writer = Writer {
            conform: self,
            page,
            open: Vec::new(),
            hidden_from: None,
            styles: String::new(),
            pending_label: String::new(),
            has_loose_content: false,
            last_level: 0,
        };
        let mut previous = None;
        for (index, token) in tokens.tokens.iter().enumerate() {
            match &token.kind {
                BorrowedTokenKind::Open(name, attributes) => {
                    let empty = is_empty_element(&tokens, index);
                    writer.start(
                        name,
                        tokens.attrs(*attributes),
                        empty,
                        equal.contains(&index),
                    );
                    previous = empty.then_some(token.bytes);
                }
                BorrowedTokenKind::Close(_) if previous == Some(token.bytes) => {}
                BorrowedTokenKind::Close(name) => writer.end(name),
                BorrowedTokenKind::Text(text) => writer.text(text),
                BorrowedTokenKind::Comment(text) => writer.comment(text),
            }
        }
        writer.close_to(0);
        let (styles, loose) = (writer.styles, writer.has_loose_content);
        self.content.script |= page.script;
        self.content.math |= page.math;

        let body = std::mem::take(&mut page.text);
        if !styles.is_empty()
            && let Some((start, end)) = head.split_once("</head>")
        {
            weavon_data::push2(&mut page.text, start, "  <style type=\"text/css\">");
            escape_html_into(&styles, Quotes::None, &mut page.text);
            page.text.push_str("</style>\n</head>");
            head = end;
        }
        // The body of an EPUB 2 page needs one or more block elements.
        let (open, close) = if !self.modern && (loose || body.trim().is_empty()) {
            ("\n<div>", "</div>\n")
        } else {
            ("", "")
        };
        weavon_data::push2(&mut page.text, head, open);
        page.body = page.text.len();
        weavon_data::push3(&mut page.text, &body, close, tail);
    }

    fn has_media(&self, url: &str) -> bool {
        self.media.contains(url.trim_start_matches("../"))
    }

    /// Corrects or removes each link to a place that the book does not have.
    pub(super) fn resolve(&self, page: &mut Page, context: &mut Context) {
        let text = std::mem::take(&mut page.text);
        let mut rest = 0;
        for link in &page.links {
            let mut target = weavon_data::concat2(&link.page, &link.fragment);
            if self.targets.contains_key(&target) {
                continue;
            }
            let start = page.body + link.start;
            page.text
                .push_str(text.get(rest..start).unwrap_or_default());
            rest = page.body + link.end;
            let owner = self.targets.get(&link.fragment);
            if let Some(owner) = owner.filter(|_| link.page == page.path) {
                target = path::relative(&page.path, owner) + &link.fragment;
                attribute(&mut page.text, link.name, &target);
                continue;
            }
            if link.name == "xlink:href" {
                // A link of SVG needs a target.
                attribute(&mut page.text, link.name, path::basename(&page.path));
            }
            context.report(LogMessage::CouldNotFetchResource(
                target.into(),
                "The book has no such page or identifier. The text has no link.".into(),
            ));
        }
        page.text.push_str(text.get(rest..).unwrap_or_default());
    }
}

/// Tells whether the token at `index` is both the start and the end of an element.
pub(super) fn is_empty_element(tokens: &BorrowedTokens<'_>, index: usize) -> bool {
    match tokens.tokens.get(index..) {
        Some([start, end, ..]) => {
            start.bytes == end.bytes && matches!(end.kind, BorrowedTokenKind::Close(_))
        }
        _ => false,
    }
}

pub(super) fn split_body(page: &str) -> Option<(&str, &str, &str)> {
    let (_, body) = page.split_once("<body")?;
    let (_, body) = body.split_once('>')?;
    let head = page.get(..page.len() - body.len())?;
    let (body, tail) = body.split_at_checked(body.rfind("</body>")?)?;
    Some((head, body, tail))
}

/// HTML permits capital letters in names, and XHTML does not. SVG and MathML
/// have names with capital letters.
pub(super) fn lowercase_names(tokens: &mut BorrowedTokens<'_>) {
    let lower = |name: &mut Cow<'_, str>| {
        if name.bytes().any(|c| c.is_ascii_uppercase()) {
            name.to_mut().make_ascii_lowercase();
        }
    };
    let mut foreign_depth = 0usize;
    let mut all = std::mem::take(&mut tokens.tokens);
    for token in &mut all {
        let (name, attributes) = match &mut token.kind {
            BorrowedTokenKind::Open(name, attributes) => (name, Some(*attributes)),
            BorrowedTokenKind::Close(name) => (name, None),
            _ => continue,
        };
        let root = ["svg", "math"]
            .iter()
            .any(|root| name.eq_ignore_ascii_case(root));
        if root {
            foreign_depth = match attributes {
                Some(_) => foreign_depth.saturating_add(1),
                None => foreign_depth.saturating_sub(1),
            };
            lower(name);
        }
        if foreign_depth > 0 {
            continue;
        }
        lower(name);
        if let Some(attributes) = attributes {
            for (key, _) in tokens.attrs_mut(attributes) {
                lower(key);
            }
        }
    }
    tokens.tokens = all;
}

struct Writer<'a, 'b> {
    conform: &'b mut Conform,
    page: &'b mut Page,
    open: Vec<Element<'a>>,
    hidden_from: Option<usize>,
    styles: String,
    pending_label: String,
    has_loose_content: bool,
    last_level: u8,
}

impl<'a> Writer<'a, '_> {
    fn text(&mut self, text: &'a str) {
        if self.hidden_from.is_some() {
            if self.open.last().is_some_and(|open| open.source == "style") {
                self.styles.push_str(text);
            }
            return;
        }
        if !text.trim().is_empty() {
            self.begin(TEXT);
            self.write_label();
        } else if let Some(open) = self.open.last_mut().filter(|open| !open.written) {
            open.leading_space = text;
            return;
        }
        escape_html_into(text, Quotes::None, &mut self.page.text);
    }

    fn write_label(&mut self) {
        self.page.text.push_str(&self.pending_label);
        self.pending_label.clear();
    }

    /// Returns the name of the parent element in the output, and whether its
    /// start tag is in the output.
    fn parent(&self) -> (&'a str, bool) {
        self.open
            .iter()
            .rev()
            .find_map(|open| Some((open.output?, open.written)))
            .unwrap_or_default()
    }

    fn inside_link(&self) -> bool {
        self.open.iter().any(|open| open.source == "a")
    }

    fn begin(&mut self, name: &str) {
        let modern = self.conform.modern;
        while let Some(child) = implied_child(self.parent().0, name, modern) {
            self.open.push(Element {
                source: child,
                output: Some(child),
                ..Element::default()
            });
        }
        let (parent, written) = self.parent();
        self.has_loose_content |= parent.is_empty() && !is_block(name);
        self.write_open();
        if parent == "details" && !written && name != "summary" {
            self.page.text.push_str("<summary>Details</summary>");
        }
    }

    fn write_open(&mut self) {
        let written = self.open.iter().rposition(|open| open.written);
        let mut index = written.map_or(0, |last| last + 1);
        while let Some(open) = self.open.get_mut(index) {
            let element = *open;
            (open.written, open.leading_space) = (true, "");
            if let Some(output) = element.output {
                weavon_data::push2(&mut self.page.text, "<", output);
                self.attributes(element);
                self.page.text.push('>');
            }
            self.page.text.push_str(element.leading_space);
            index += 1;
        }
    }

    /// Prepares the open elements for a block element. A text element cannot
    /// hold one, so it ends and a `div` with the same look starts.
    fn begin_block(&mut self) {
        let modern = self.conform.modern;
        let mut first = self.open.len();
        for index in (0..self.open.len()).rev() {
            match self.open.get(index).and_then(|open| open.output) {
                None => {}
                Some("a" | "ins" | "del") if modern => {}
                Some("a") => {
                    self.close_to(index);
                    first = index;
                }
                Some(name) if is_text_element(name) => first = index,
                Some(_) => break,
            }
        }
        for open in self.open.iter_mut().skip(first).rev() {
            if let Some(name) = open.output {
                if open.written {
                    weavon_data::push3(&mut self.page.text, "</", name, ">");
                }
                if is_text_element(name) {
                    if open.look.is_empty() {
                        open.look = text_look(name);
                    }
                    open.output = Some("div");
                }
            }
            open.written = false;
        }
    }

    fn comment(&mut self, text: &str) {
        if self.hidden_from.is_none() {
            self.write_open();
            // XML permits no `--` in a comment.
            let text = text.replace("--", "- -").replace("--", "- -");
            let end = if text.ends_with('-') { " -->" } else { "-->" };
            weavon_data::push3(&mut self.page.text, "<!--", &text, end);
        }
    }

    fn end(&mut self, name: &str) {
        if let Some(index) = self.open.iter().rposition(|open| open.source == name) {
            self.close_to(index);
        }
    }

    fn close_to(&mut self, length: usize) {
        while self.open.len() > length {
            self.complete();
            let closed = self.open.pop().unwrap_or_default();
            if closed.source == "li" {
                self.pending_label.clear();
            }
            if let Some(name) = closed.output {
                weavon_data::push3(&mut self.page.text, "</", name, ">");
            }
            if self.hidden_from == Some(self.open.len()) {
                self.hidden_from = None;
            }
        }
    }

    /// Writes an element without content in a form that EPUB permits.
    fn complete(&mut self) {
        let Some(open) = self.open.last_mut().filter(|open| !open.written) else {
            return;
        };
        let mut content = "";
        match open.output {
            Some("details") => return self.begin(TEXT),
            _ if self.conform.modern => {}
            Some("tr") => content = "<td></td>",
            Some("thead" | "tbody") => content = "<tr><td></td></tr>",
            Some("ul" | "ol" | "dl" | "table" | "blockquote") => open.output = Some("div"),
            _ => {}
        }
        self.write_open();
        self.page.text.push_str(content);
    }

    fn start(
        &mut self,
        name: &'a str,
        attributes: Attributes<'a>,
        empty: bool,
        has_equal_caption: bool,
    ) {
        let is_declaration = !name.starts_with(|c: char| c.is_ascii_alphabetic());
        if is_declaration || self.open.len() >= MAX_DEPTH {
            return;
        }
        let mut open = Element {
            source: name,
            attributes: attributes.get(..MAX_ATTRIBUTES).unwrap_or(attributes),
            stands_for_image: name != "img" && has_equal_caption,
            ..Element::default()
        };
        let empty = empty || is_void(name);
        if self.hidden_from.is_some() {
            if !empty {
                self.open.push(open);
            }
            return;
        }
        let modern = self.conform.modern;
        let inside = self.open.last().is_some_and(|open| open.foreign);
        if inside || name == "svg" || (name == "math" && modern) {
            return self.foreign(open, empty, !inside);
        }
        let block = is_block(name);
        let (targets, limits) = ends_and_limits(name, block);
        if !targets.is_empty() {
            let ended = self
                .open
                .iter()
                .rposition(|open| has_word(targets, open.source) || has_word(limits, open.source));
            if let Some(index) = ended
                && self
                    .open
                    .get(index)
                    .is_some_and(|open| has_word(targets, open.source))
            {
                self.close_to(index);
            }
        }
        let base = base_rule(name, modern);
        if !matches!(base, Rule::Unwrap | Rule::Skip) {
            if block {
                self.begin_block();
            }
            self.begin(name);
        }
        match self.rule(name, base, block) {
            Rule::Keep(own) => (open.output, open.own) = (Some(name), own),
            Rule::Rename(name, look) => (open.output, open.look) = (Some(name), look),
            Rule::Unwrap => {}
            Rule::Skip => {
                if name == "iframe" {
                    self.frame(attributes);
                }
                if !empty {
                    self.hidden_from = Some(self.open.len());
                    self.open.push(open);
                }
                return;
            }
        }
        self.html(open, empty, has_equal_caption);
    }

    fn rule(&self, name: &str, base: Rule, block: bool) -> Rule {
        let mut parents = self.open.iter().rev().map(|open| open.source);
        let parent = match (parents.next(), parents.next()) {
            (Some("div"), Some("dl")) => "dl",
            (parent, _) => parent.unwrap_or_default(),
        };
        if name == "a" && self.inside_link() {
            return Rule::Unwrap;
        }
        let rule = rule(name, parent, base);
        let block = match rule {
            Rule::Keep(_) => block,
            Rule::Rename(output, _) => is_block(output),
            Rule::Unwrap | Rule::Skip => return rule,
        };
        if block && refuses_block(self.parent().0, name) {
            return Rule::Rename("span", "display: block");
        }
        rule
    }

    fn html(&mut self, mut open: Element<'a>, empty: bool, has_equal_caption: bool) {
        let modern = self.conform.modern;
        let attributes = open.attributes;
        let missing = find(attributes, "src").is_none_or(|url| self.resource(url).is_none());
        weavon_ast::match_name! { open.source,
            "img" => {
                if missing {
                    if !has_equal_caption {
                        self.text(find(attributes, "alt").unwrap_or_default());
                    }
                    return;
                }
                self.write_label();
                self.count_image(attributes);
            },
            "embed" | "source" => {
                if missing {
                    return;
                }
            },
            "input" => {
                if !modern && find(attributes, "type") == Some("checkbox") {
                    let checked = find(attributes, "checked").is_some();
                    self.text(if checked { "\u{2611} " } else { "\u{2610} " });
                }
            },
            "audio" => self.conform.content.audio = true,
            "video" => self.conform.content.video = true,
            "script" => self.page.script = true,
            "ol" => {
                if !modern
                    && let Some(next) = find(attributes, "start").and_then(weavon_data::parse_u64)
                    && next != 1
                {
                    let style = find(attributes, "type").or_else(|| find(attributes, "style"));
                    let style = style.unwrap_or_default();
                    open.number = Some(Numbering { next, style });
                    open.look = "list-style-type: none";
                }
            },
            "li" => {
                if let Some(list) = self.open.last_mut().and_then(|list| list.number.as_mut()) {
                    self.pending_label = list_label(list.next, list.style);
                    list.next = list.next.saturating_add(1);
                }
            },
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = open.source.as_bytes().last().map_or(0, |level| level - b'0');
                self.conform.content.skipped_level |=
                    self.last_level != 0 && level > self.last_level + 1;
                self.last_level = level;
            },
            _ => {}
        }
        self.open.push(open);
        if empty {
            self.write_open();
            self.open.pop();
            if open.output.is_some() {
                self.page.text.pop();
                self.page.text.push_str(" />");
            }
        }
    }

    /// Writes a link in place of a frame. An EPUB cannot show another site.
    fn frame(&mut self, attributes: Attributes<'a>) {
        let url = find(attributes, "src").unwrap_or_default();
        if !path::external(url) || self.inside_link() {
            return;
        }
        let title = find(attributes, "title").filter(|title| !title.trim().is_empty());
        self.begin("a");
        self.page.text.push_str("<a");
        self.link("href", url);
        self.page.text.push('>');
        self.text(title.unwrap_or(url));
        self.page.text.push_str("</a>");
    }

    fn count_image(&mut self, attributes: Attributes<'a>) {
        let decorative = matches!(find(attributes, "role"), Some("presentation" | "none"))
            || find(attributes, "aria-hidden") == Some("true");
        let named = ["alt", "aria-label", "aria-labelledby"]
            .iter()
            .any(|key| find(attributes, key).is_some_and(|value| !value.trim().is_empty()));
        let content = &mut self.conform.content;
        content.images += 1;
        content.undescribed_images += usize::from(!decorative && !named);
    }

    /// Writes the attributes of an HTML element. The first value of an
    /// attribute wins.
    fn attributes(&mut self, open: Element<'a>) {
        let modern = self.conform.modern;
        let attributes = open.attributes;
        let mut style = String::new();
        for (index, (key, value)) in attributes.iter().enumerate() {
            let (key, value) = (&**key, &**value);
            if find(attributes.get(..index).unwrap_or_default(), key).is_some() {
                continue;
            }
            let own = has_word(open.own, key);
            let mut unit = "";
            let property = weavon_ast::match_name! { key,
                "style" => "",
                "align" => "text-align: ",
                "valign" => "vertical-align: ",
                "bgcolor" => "background-color: ",
                "color" => "color: ",
                "width" | "height" => {
                    if !value.starts_with(|c: char| c.is_ascii_digit()) {
                        continue;
                    }
                    if weavon_data::parse_u64(value).is_some() {
                        if own {
                            self.attribute(key, value);
                            continue;
                        }
                        unit = "px";
                    }
                    if key == "width" { "width: " } else { "height: " }
                },
                _ => {
                    self.kept_attribute(open, key, value, own);
                    continue;
                },
            };
            push_style(&mut style, property, value.trim(), unit);
        }
        push_style(&mut style, "", open.look, "");
        if open.source == "img" && !modern && find(attributes, "alt").is_none() {
            self.attribute("alt", "");
        }
        if !style.is_empty() {
            self.attribute("style", &style);
        }
    }

    fn kept_attribute(&mut self, open: Element<'a>, key: &str, value: &str, own: bool) {
        let modern = self.conform.modern;
        let kept = weavon_ast::match_name! { key,
            "id" => return self.identifier(value),
            "name" => {
                if open.source == "a" && find(open.attributes, "id").is_none() {
                    self.identifier(value);
                }
                own
            },
            "lang" | "xml:lang" => {
                let language = find(open.attributes, "xml:lang").unwrap_or(value);
                if language_tag(language) {
                    self.attribute(key, language);
                }
                false
            },
            "dir" => has_word("ltr rtl", value) || (modern && value == "auto"),
            "href" => {
                if own {
                    self.link("href", value);
                }
                false
            },
            "src" | "poster" => {
                if own && let Some(url) = self.resource(value) {
                    self.attribute(key, &url);
                }
                false
            },
            "aria-hidden" => modern && !open.stands_for_image,
            _ => own
                || has_word(GLOBAL, key)
                || (modern && (has_word(global_epub3(), key) || is_custom(key))),
        };
        if kept {
            self.attribute(key, value);
        }
    }

    fn attribute(&mut self, key: &str, value: &str) {
        attribute(&mut self.page.text, key, value);
    }

    fn identifier(&mut self, value: &str) {
        let id = identifier(value, self.conform.modern);
        let fragment = weavon_data::concat2("#", &id);
        let target = weavon_data::concat2(&self.page.path, &fragment);
        let targets = &mut self.conform.targets;
        if id.is_empty() {
            return;
        }
        let Entry::Vacant(target) = targets.entry(target) else {
            return;
        };
        target.insert(String::new());
        if let Entry::Vacant(owner) = targets.entry(fragment) {
            owner.insert(self.page.path.clone());
        }
        self.attribute("id", &id);
    }

    fn resource(&mut self, url: &str) -> Option<String> {
        if !self.conform.has_media(url) {
            return None;
        }
        let file = url.trim_start_matches("../");
        self.conform.content.animation |= file.ends_with(".gif");
        Some(path::relative(&self.page.path, file))
    }

    fn link(&mut self, name: &'static str, url: &str) {
        let url = url.trim();
        if path::external(url) {
            let (scheme, _) = url.split_once(':').unwrap_or_default();
            if url.starts_with("//") {
                self.attribute(name, &weavon_data::concat2("https:", url));
            } else if !["file", "data", "javascript"]
                .iter()
                .any(|refused| scheme.eq_ignore_ascii_case(refused))
            {
                self.attribute(name, &url.replace(' ', "%20"));
            }
            return;
        }
        let (target, fragment) = url.split_once('#').unwrap_or((url, ""));
        // EPUB permits no link to a media file. The HTML writer puts one in
        // each `video` and `audio` element.
        if (target.is_empty() && fragment.is_empty()) || self.conform.has_media(target) {
            return;
        }
        let page = if target.is_empty() {
            self.page.path.clone()
        } else {
            path::resolve(path::parent(&self.page.path), &path::decode(target))
                .unwrap_or_else(|| target.to_owned())
        };
        let mut fragment = identifier(&path::decode(fragment), self.conform.modern);
        if !fragment.is_empty() {
            fragment.insert(0, '#');
        }
        let start = self.page.text.len();
        self.attribute(name, &weavon_data::concat2(target, &fragment));
        self.page.links.put(Link {
            start,
            end: self.page.text.len(),
            name,
            page,
            fragment,
        });
    }

    /// Writes an element of SVG or MathML. EPUB takes each element and
    /// attribute there that has no other namespace.
    fn foreign(&mut self, mut open: Element<'a>, empty: bool, root: bool) {
        let name = open.source;
        self.page.script |= name == "script";
        let mut namespace = "";
        if root {
            self.begin(name);
            self.write_label();
            if name == "svg" {
                self.page.svg = true;
                namespace = "http://www.w3.org/2000/svg";
            } else {
                self.page.math = true;
                namespace = "http://www.w3.org/1998/Math/MathML";
            }
        }
        if is_xml_name(name) && !name.contains(':') {
            weavon_data::push2(&mut self.page.text, "<", name);
            if root {
                self.attribute("xmlns", namespace);
            }
            self.foreign_attributes(name, open.attributes);
            self.page.text.push_str(if empty { " />" } else { ">" });
            open.output = Some(name);
        }
        if !empty {
            (open.foreign, open.written) = (true, true);
            self.open.push(open);
        }
    }

    fn foreign_attributes(&mut self, name: &str, attributes: Attributes<'a>) {
        let modern = self.conform.modern;
        let mut has_xlink = false;
        for (index, (key, value)) in attributes.iter().enumerate() {
            let key = &**key;
            let (prefix, local) = key.split_once(':').unwrap_or(("", key));
            let custom = key.starts_with("data-") || key.starts_with("aria-");
            if !is_xml_name(key)
                || !(prefix.is_empty() || has_word("xml xlink", prefix))
                || key == "xmlns"
                || key.starts_with("on")
                || (key == "role" && !modern)
                || (custom && !(modern && is_custom(key)))
                || find(attributes.get(..index).unwrap_or_default(), key).is_some()
            {
                continue;
            }
            if prefix == "xlink" && !has_xlink {
                self.attribute("xmlns:xlink", "http://www.w3.org/1999/xlink");
                has_xlink = true;
            }
            if key == "id" {
                self.identifier(value);
            } else if local != "href" || value.starts_with("data:image/") {
                self.attribute(key, value);
            } else if name == "a" || value.starts_with('#') {
                let key = if prefix == "xlink" {
                    "xlink:href"
                } else {
                    "href"
                };
                self.link(key, value);
            } else if let Some(url) = self.resource(value) {
                self.attribute(key, &url);
            }
        }
    }
}

fn push_style(style: &mut String, property: &str, value: &str, unit: &str) {
    if value.is_empty() {
        return;
    }
    if !style.is_empty() && !style.ends_with(';') {
        style.push(';');
    }
    weavon_data::push3(style, property, value, unit);
}

pub(super) fn find<'a>(attributes: Attributes<'a>, key: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| &**value)
}

fn is_custom(key: &str) -> bool {
    key.strip_prefix("data-")
        .or_else(|| key.strip_prefix("aria-"))
        .is_some_and(|name| {
            is_xml_name(name) && !name.contains(|c: char| c == ':' || c.is_ascii_uppercase())
        })
}

pub(super) fn is_xml_name(name: &str) -> bool {
    let is_ncname = |part: &str| {
        part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    };
    match name.split_once(':') {
        Some((prefix, local)) => is_ncname(prefix) && is_ncname(local),
        None => is_ncname(name),
    }
}

#[inline(never)]
fn list_label(number: u64, style: &str) -> String {
    let is = |letter: &str, name: &str| style.eq_ignore_ascii_case(letter) || style.contains(name);
    let mut label = String::new();
    if is("i", "roman") && (1..4000).contains(&number) {
        let mut rest = number;
        let numerals = "m1000 cm900 d500 cd400 c100 xc90 l50 xl40 x10 ix9 v5 iv4 i1";
        for numeral in numerals.split(' ') {
            let letters = numeral.trim_end_matches(|c: char| c.is_ascii_digit());
            let value = numeral
                .get(letters.len()..)
                .and_then(weavon_data::parse_u64);
            while let Some(left) = value.and_then(|value| rest.checked_sub(value)) {
                rest = left;
                label.push_str(letters);
            }
        }
    } else if is("a", "alpha") && (1..=26).contains(&number) {
        label.push(char::from(b'a' + (number - 1) as u8));
    } else {
        weavon_data::push_u64(&mut label, number);
    }
    if style == "I" || style == "A" || style.contains("upper") {
        label.make_ascii_uppercase();
    }
    label.push_str(". ");
    label
}
