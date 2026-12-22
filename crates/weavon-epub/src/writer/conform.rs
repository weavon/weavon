//! Makes the body of each page of a native book valid XHTML for EPUB.
//!
//! The HTML writer gives the HTML of a web page, and a document can hold raw
//! HTML of any quality. This pass reads the tags of a page once and writes
//! each element, attribute, identifier and link in a form that EPUB permits.
//! The last step, [`super::page::resolve_links`], needs the identifiers of all
//! pages.

use std::borrow::Cow;
use std::collections::HashSet;

use weavon_core::Context;
use weavon_core::shared::{Quotes, escape_html_into};
use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, tokenize_borrowed};

use super::elements::{
    Rule, base_rule, ends, holds_text, implied_child, is_block, is_text_element, is_void, permits,
    rule, text_look,
};
use super::metadata::language_tag;
use super::page::{Link, Page, identifier, resolve_links};
use crate::path;

/// The limits for raw HTML. Web browsers have the same limit for the depth.
const MAX_DEPTH: usize = 512;
const MAX_ATTRIBUTES: usize = 256;
const MAX_PREFIXES: usize = 64;

/// The namespace prefixes that an attribute can use without a declaration in
/// the page. The pass declares `xlink`.
const RESERVED_PREFIXES: [&str; 3] = ["xml", "xmlns", "xlink"];

/// The kinds of content in the book, for the accessibility metadata.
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
    /// Whether a page has a heading two or more levels below the last one.
    pub skipped_level: bool,
}

/// The parts of the check that all pages share.
pub(super) struct Conform {
    modern: bool,
    /// The paths of the media files in the package.
    media: HashSet<String>,
    content: Content,
}

struct Element<'a> {
    source: Cow<'a, str>,
    /// The name in the page, if the page has the tags of the element.
    output: Option<Cow<'a, str>>,
    /// Whether the element is `svg`, `math` or a part of them.
    foreign: bool,
    /// The next number of an EPUB 2 list that does not start at 1, and the
    /// CSS that names the numerals.
    number: Option<(u64, &'a str)>,
    /// The number of namespace prefixes outside of the element.
    prefixes: usize,
    /// The place of the start tag in the page.
    tag: usize,
    /// Whether the element has text or a child.
    filled: bool,
}

impl Conform {
    pub(super) fn new(modern: bool, media: impl Iterator<Item = String>) -> Self {
        Self {
            modern,
            media: media.collect(),
            content: Content::default(),
        }
    }

    /// Corrects the pages of a book. The writer makes the cover page, which
    /// holds no content of the document.
    pub(super) fn book<'a>(
        mut self,
        pages: impl Iterator<Item = &'a mut Page>,
        cover: Option<&'a mut Page>,
        context: &mut Context,
    ) -> Content {
        let mut pages: Vec<&mut Page> = pages.collect();
        for page in &mut pages {
            self.page(page);
        }
        pages.extend(cover);
        resolve_links(&mut pages, context);
        self.content
    }

    /// Corrects the text between the `body` tags of a page.
    fn page(&mut self, page: &mut Page) {
        let source = std::mem::take(&mut page.text);
        let body = source
            .find("<body")
            .and_then(|start| Some(start + source.get(start..)?.find('>')? + 1))
            .zip(source.rfind("</body>"))
            .and_then(|(start, end)| {
                Some((
                    source.get(..start)?,
                    source.get(start..end)?,
                    source.get(end..)?,
                ))
            });
        let Some((head, body, tail)) = body else {
            page.text = source;
            return;
        };
        // The pass marks the content that it keeps.
        (page.math, page.svg, page.script) = (false, false, false);
        let tokens = tokenize_borrowed(body);
        let mut writer = Writer {
            conform: self,
            up: "../".repeat(page.path.matches('/').count()),
            page,
            open: Vec::new(),
            hidden: None,
            prefixes: Vec::new(),
            styles: String::new(),
            label: String::new(),
            description: None,
            loose: false,
            level: 0,
        };
        writer.page.text.reserve(source.len());
        let mut rest = tokens.tokens.iter().peekable();
        while let Some(token) = rest.next() {
            match &token.kind {
                BorrowedTokenKind::Open(name, attributes) => {
                    let empty = rest
                        .next_if(|next| {
                            next.bytes == token.bytes
                                && matches!(next.kind, BorrowedTokenKind::Close(_))
                        })
                        .is_some();
                    writer.start(name, tokens.attrs(*attributes), empty);
                }
                BorrowedTokenKind::Close(name) => writer.end(name),
                BorrowedTokenKind::Text(text) => writer.text(text),
                BorrowedTokenKind::Comment(text) => writer.comment(text),
            }
        }
        writer.close_to(0);
        let Writer { styles, loose, .. } = writer;
        self.assemble(page, head, tail, &styles, loose);
    }

    /// Puts the body between the start and the end of the page.
    fn assemble(&self, page: &mut Page, head: &str, tail: &str, styles: &str, loose: bool) {
        let body = std::mem::take(&mut page.text);
        // The body of an EPUB 2 page needs one or more block elements.
        let wrap = !self.modern && (loose || body.trim().is_empty());
        page.text.reserve(head.len() + body.len() + tail.len() + 32);
        match head.split_once("</head>") {
            Some((start, end)) if !styles.is_empty() => {
                page.text.push_str(start);
                page.text.push_str("  <style type=\"text/css\">");
                escape_html_into(styles, Quotes::None, &mut page.text);
                weavon_data::push2(&mut page.text, "</style>\n</head>", end);
            }
            _ => page.text.push_str(head),
        }
        if wrap {
            page.text.push_str("\n<div>");
        }
        let shift = page.text.len();
        for link in &mut page.links {
            link.attribute.start += shift;
            link.attribute.end += shift;
        }
        page.text.push_str(&body);
        if wrap {
            page.text.push_str("</div>\n");
        }
        page.text.push_str(tail);
    }
}

struct Writer<'a, 'b> {
    conform: &'b mut Conform,
    page: &'b mut Page,
    /// The path from the folder of the page to the root of the package.
    up: String,
    open: Vec<Element<'a>>,
    /// The index of the open element whose content the page leaves out.
    hidden: Option<usize>,
    /// The namespace prefixes that the open `svg` and `math` elements declare.
    prefixes: Vec<&'a str>,
    /// The content of `style` elements, which move to the head of the page.
    styles: String,
    /// The label of a list item that has no text yet.
    label: String,
    /// The description of the image that the open figure lost. A caption with
    /// `aria-hidden` has the same text and takes its place.
    description: Option<String>,
    /// Whether the body has text or inline elements outside of a block.
    loose: bool,
    /// The level of the last heading.
    level: u8,
}

type Attributes<'a> = &'a [BorrowedAttr<'a>];

impl<'a> Writer<'a, '_> {
    fn text(&mut self, text: &str) {
        if self.hidden.is_some() {
            if self.open.last().is_some_and(|open| open.source == "style") {
                self.styles.push_str(text);
            }
            return;
        }
        if !text.trim().is_empty() {
            self.begin("");
            self.page.text.push_str(&self.label);
            self.label.clear();
        }
        escape_html_into(text, Quotes::None, &mut self.page.text);
    }

    /// Returns the name of the element that the next text or tag goes into.
    fn parent(&self) -> Option<&str> {
        self.open
            .iter()
            .rev()
            .find_map(|open| open.output.as_deref())
    }

    /// Writes the elements that the content model needs before the element
    /// `name`, or before text when the name is empty.
    fn begin(&mut self, name: &str) {
        let modern = self.conform.modern;
        while let Some(child) = self
            .parent()
            .and_then(|parent| implied_child(parent, name, modern))
        {
            self.fill();
            self.push(Cow::Borrowed(child), Some(Cow::Borrowed(child)));
            weavon_data::push3(&mut self.page.text, "<", child, ">");
        }
        match self.parent() {
            None => self.loose |= !is_block(name),
            Some("details")
                if name != "summary" && self.open.last().is_some_and(|open| !open.filled) =>
            {
                self.page.text.push_str("<summary>Details</summary>");
            }
            _ => {}
        }
        self.fill();
    }

    fn fill(&mut self) {
        for open in self.open.iter_mut().rev() {
            open.filled = true;
            if open.output.is_some() {
                break;
            }
        }
    }

    /// Prepares the open elements for a block element, which text elements
    /// such as `b` cannot hold.
    fn begin_block(&mut self) {
        let mut index = self.open.len();
        let mut text_elements = Vec::new();
        while let Some(open) = index.checked_sub(1).and_then(|last| self.open.get(last)) {
            index -= 1;
            match open.output.as_deref() {
                None => {}
                Some("a" | "ins" | "del") if self.conform.modern => {}
                Some("a") => {
                    self.close_to(index);
                    text_elements.clear();
                }
                Some(name) if is_text_element(name) => text_elements.push(index),
                Some(_) => break,
            }
        }
        for index in text_elements {
            self.rename_to_div(index);
        }
    }

    /// Changes an open element to a `div` with the look of the element.
    fn rename_to_div(&mut self, index: usize) {
        let Some(open) = self.open.get_mut(index) else {
            return;
        };
        let Some(old) = open.output.replace(Cow::Borrowed("div")) else {
            return;
        };
        let tag = open.tag;
        let look = text_look(&old);
        let text = &mut self.page.text;
        let before = text.len();
        text.replace_range(tag + 1..tag + 1 + old.len(), "div");
        if !look.is_empty() {
            let start = text.get(tag..).and_then(|text| text.split('>').next());
            match start.and_then(|start| start.find(" style=\"")) {
                Some(at) => text.insert_str(tag + at + 8, &weavon_data::concat2(look, ";")),
                None => {
                    text.insert_str(tag + 4, &weavon_data::concat3(" style=\"", look, "\""));
                }
            }
        }
        let after = text.len();
        let moved = |place: usize| place + after - before;
        for open in self.open.iter_mut().skip(index + 1) {
            open.tag = moved(open.tag);
        }
        for link in self.page.links.iter_mut().rev() {
            if link.attribute.start < tag {
                break;
            }
            link.attribute = moved(link.attribute.start)..moved(link.attribute.end);
        }
    }

    fn comment(&mut self, text: &str) {
        if self.hidden.is_none() {
            // XML permits no `--` in a comment.
            let text = text.replace("--", "- -").replace("--", "- -");
            let end = if text.ends_with('-') { " -->" } else { "-->" };
            weavon_data::push3(&mut self.page.text, "<!--", &text, end);
        }
    }

    fn end(&mut self, name: &str) {
        let index = self
            .open
            .iter()
            .rposition(|open| open.source.eq_ignore_ascii_case(name));
        if let Some(index) = index {
            self.close_to(index);
        }
    }

    fn close_to(&mut self, length: usize) {
        while self.open.len() > length {
            if self.open.last().is_some_and(|open| open.source == "figure")
                && let Some(description) = self.description.take()
            {
                self.text(&description);
            }
            self.complete();
            let Some(open) = self.open.pop() else { break };
            if let Some(name) = open.output {
                weavon_data::push3(&mut self.page.text, "</", &name, ">");
            }
            self.prefixes.truncate(open.prefixes);
            if self.hidden == Some(self.open.len()) {
                self.hidden = None;
            }
        }
    }

    /// Gives an empty element the content that EPUB needs.
    fn complete(&mut self) {
        let Some(open) = self
            .open
            .last()
            .filter(|open| !open.filled && !open.foreign)
        else {
            return;
        };
        match open.output.as_deref() {
            Some("details") => self.begin(""),
            _ if self.conform.modern => {}
            Some("tr") => self.page.text.push_str("<td></td>"),
            Some("thead" | "tbody") => self.page.text.push_str("<tr><td></td></tr>"),
            Some("ul" | "ol" | "dl" | "table" | "blockquote") => {
                self.rename_to_div(self.open.len() - 1);
            }
            _ => {}
        }
    }

    fn start(&mut self, name: &'a str, attributes: Attributes<'a>, empty: bool) {
        // The name of a declaration starts with `!` or `?`.
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) || self.open.len() >= MAX_DEPTH {
            return;
        }
        let attributes = attributes.get(..MAX_ATTRIBUTES).unwrap_or(attributes);
        let inside = self.open.last().is_some_and(|open| open.foreign);
        if inside && self.hidden.is_none() {
            return self.foreign(Cow::Borrowed(name), attributes, empty, false);
        }
        let name = lowercase(name);
        if self.hidden.is_some() {
            if !empty && !is_void(&name) {
                self.push(name, None);
            }
            return;
        }
        if name == "svg" || (name == "math" && self.conform.modern) {
            return self.foreign(name, attributes, empty, true);
        }
        let (targets, limits) = ends(&name);
        let ended = self.open.iter().rposition(|open| {
            let source = &*open.source;
            targets.contains(&source) || limits.contains(&source)
        });
        if let Some(index) = ended
            && let Some(open) = self.open.get(index)
            && targets.contains(&&*open.source)
        {
            self.close_to(index);
        }
        let known = !matches!(
            base_rule(&name, self.conform.modern),
            Rule::Unwrap | Rule::Skip
        );
        if known {
            if is_block(&name) || matches!(self.rule(&name), Rule::Rename("div", _)) {
                self.begin_block();
            }
            self.begin(&name);
        }
        let rule = self.rule(&name);
        self.html(name, attributes, rule, empty);
    }

    fn rule(&self, name: &str) -> Rule {
        let mut parents = self.open.iter().rev().map(|open| &*open.source);
        let parent = match (parents.next(), parents.next()) {
            (Some("div"), Some("dl")) => "dl",
            (parent, _) => parent.unwrap_or_default(),
        };
        let rule = rule(name, parent, self.conform.modern);
        if name == "a" && self.open.iter().any(|open| open.source == "a") {
            return Rule::Unwrap;
        }
        let output = match rule {
            Rule::Keep(_) => name,
            Rule::Rename(output, _) => output,
            Rule::Unwrap | Rule::Skip => return rule,
        };
        if is_block(output) && self.parent().is_some_and(|parent| holds_text(parent, name)) {
            return Rule::Rename("span", "display: block");
        }
        rule
    }

    fn push(&mut self, source: Cow<'a, str>, output: Option<Cow<'a, str>>) {
        self.open.push(Element {
            source,
            output,
            foreign: false,
            number: None,
            prefixes: self.prefixes.len(),
            tag: self.page.text.len(),
            filled: false,
        });
    }

    fn html(
        &mut self,
        name: Cow<'a, str>,
        mut attributes: Attributes<'a>,
        rule: Rule,
        empty: bool,
    ) {
        let empty = empty || is_void(&name);
        let modern = self.conform.modern;
        let (output, own, mut look) = match rule {
            Rule::Keep(own) => (Some(name.clone()), own, ""),
            Rule::Rename(name, look) => (Some(Cow::Borrowed(name)), "", look),
            Rule::Unwrap => (None, "", ""),
            Rule::Skip => {
                if name == "iframe" {
                    self.frame(attributes);
                }
                if !empty {
                    self.hidden = Some(self.open.len());
                    self.push(name, None);
                }
                return;
            }
        };
        let source = find(attributes, "src").and_then(|url| self.resource(url));
        match &*name {
            "img" => {
                let alt = find(attributes, "alt").unwrap_or_default();
                if source.is_none() {
                    if self.open.last().is_some_and(|open| open.source == "figure") {
                        self.description = Some(alt.to_owned());
                    } else {
                        self.text(alt);
                    }
                    return;
                }
                self.count_image(attributes);
            }
            "embed" | "source" if source.is_none() => return,
            "input" if !modern => {
                let checked = find(attributes, "checked").is_some();
                if find(attributes, "type") == Some("checkbox") {
                    self.text(if checked { "\u{2611} " } else { "\u{2610} " });
                }
            }
            "figcaption" => {
                if let Some(description) = self.description.take() {
                    if find(attributes, "aria-hidden").is_some() {
                        attributes = &[];
                    } else {
                        self.text(&description);
                    }
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = name.as_bytes().last().map_or(0, |level| level - b'0');
                self.conform.content.skipped_level |= self.level != 0 && level > self.level + 1;
                self.level = level;
            }
            "audio" => self.conform.content.audio = true,
            "video" => self.conform.content.video = true,
            "script" => {
                self.page.script = true;
                self.conform.content.script = true;
            }
            _ => {}
        }
        let mut number = None;
        if name == "ol"
            && !modern
            && let Some(start) = find(attributes, "start").and_then(|start| start.parse().ok())
            && start != 1
        {
            let style = find(attributes, "type").or_else(|| find(attributes, "style"));
            number = Some((start, style.unwrap_or_default()));
            look = "list-style-type: none";
        }
        let tag = self.page.text.len();
        if let Some(output) = &output {
            weavon_data::push2(&mut self.page.text, "<", output);
            self.attributes(&name, own, look, attributes);
            self.page.text.push_str(if empty { " />" } else { ">" });
        }
        if empty {
            return;
        }
        if name == "li"
            && let Some((next, style)) = self.open.last_mut().and_then(|list| list.number.as_mut())
        {
            self.label = list_label(*next, style);
            *next = next.saturating_add(1);
        }
        self.push(name, output);
        if let Some(open) = self.open.last_mut() {
            open.number = number;
            open.tag = tag;
        }
    }

    /// Writes a link in place of a frame. An EPUB cannot show another site.
    fn frame(&mut self, attributes: Attributes<'a>) {
        let Some(url) = find(attributes, "src").filter(|url| path::external(url)) else {
            return;
        };
        let title = find(attributes, "title").filter(|title| !title.trim().is_empty());
        if self.open.iter().all(|open| open.source != "a") {
            self.begin("a");
            self.page.text.push_str("<a");
            self.link("href", url);
            self.page.text.push('>');
            self.text(title.unwrap_or(url));
            self.page.text.push_str("</a>");
        }
    }

    fn count_image(&mut self, attributes: Attributes<'a>) {
        let named = |key| find(attributes, key).is_some_and(|value| !value.trim().is_empty());
        let decorative = matches!(find(attributes, "role"), Some("presentation" | "none"))
            || find(attributes, "aria-hidden") == Some("true");
        let content = &mut self.conform.content;
        content.images += 1;
        if !decorative
            && !["alt", "aria-label", "aria-labelledby"]
                .into_iter()
                .any(named)
        {
            content.undescribed_images += 1;
        }
    }

    /// Writes the attributes of an HTML element. The first value of an
    /// attribute wins.
    fn attributes(&mut self, name: &str, own: &str, look: &str, attributes: Attributes<'a>) {
        let modern = self.conform.modern;
        let mut style = String::new();
        let mut look_like = |property: &str, value: &str| {
            if !style.is_empty() && !style.ends_with(';') {
                style.push(';');
            }
            style.push_str(property);
            style.push_str(value.trim());
        };
        let language = ["xml:lang", "lang"]
            .into_iter()
            .filter_map(|key| find(attributes, key))
            .find(|tag| language_tag(tag));
        for (index, (key, value)) in attributes.iter().enumerate() {
            let key = lowercase(key);
            let before = attributes.get(..index).unwrap_or_default();
            if find(before, &key).is_some() {
                continue;
            }
            let value = &**value;
            match &*key {
                "id" => self.identifier(value),
                "name" if name == "a" && find(attributes, "id").is_none() => {
                    self.identifier(value);
                }
                "lang" | "xml:lang" => {
                    if let Some(language) = language {
                        self.attribute(&key, language);
                    }
                }
                "dir" => {
                    let value = value.trim().to_ascii_lowercase();
                    if matches!(&*value, "ltr" | "rtl") || (modern && value == "auto") {
                        self.attribute("dir", &value);
                    }
                }
                "style" => look_like("", value),
                "align" if name != "img" => look_like("text-align: ", value),
                "valign" => look_like("vertical-align: ", value),
                "bgcolor" => look_like("background-color: ", value),
                "color" if name == "font" => look_like("color: ", value),
                "width" | "height" => {
                    let number = !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit());
                    if number && permits(own, &key, modern) {
                        self.attribute(&key, value);
                    } else if value.starts_with(|c: char| c.is_ascii_digit()) {
                        let unit = if number { "px" } else { "" };
                        look_like("", &weavon_data::concat4(&key, ": ", value, unit));
                    }
                }
                "href" if permits(own, "href", modern) => self.link("href", value),
                "src" | "poster" if permits(own, &key, modern) => {
                    if let Some(url) = self.resource(value) {
                        self.attribute(&key, &url);
                    }
                }
                key if permits(own, key, modern) || (modern && is_custom(key)) => {
                    self.attribute(key, value);
                }
                _ => {}
            }
        }
        if !look.is_empty() {
            look_like("", look);
        }
        if name == "img" && !modern && find(attributes, "alt").is_none() {
            self.attribute("alt", "");
        }
        if !style.is_empty() {
            self.attribute("style", &style);
        }
    }

    fn attribute(&mut self, key: &str, value: &str) {
        weavon_data::push3(&mut self.page.text, " ", key, "=\"");
        escape_html_into(value, Quotes::Double, &mut self.page.text);
        self.page.text.push('"');
    }

    /// Writes an identifier that the page does not have yet.
    fn identifier(&mut self, value: &str) {
        let id = identifier(value, self.conform.modern);
        if !id.is_empty() && !self.page.ids.contains(&id) {
            self.attribute("id", &id);
            self.page.ids.insert(id);
        }
    }

    /// Returns the URL of a media file of the package.
    fn resource(&mut self, url: &str) -> Option<String> {
        let file = url.trim_start_matches("../");
        if !self.conform.media.contains(file) {
            return None;
        }
        self.page.svg |= file.ends_with(".svg");
        self.conform.content.animation |= file.ends_with(".gif");
        Some(weavon_data::concat2(&self.up, file))
    }

    fn link(&mut self, name: &'static str, url: &str) {
        let url = url.trim();
        if url.starts_with("//") {
            return self.attribute(name, &weavon_data::concat2("https:", url));
        }
        if path::external(url) {
            let scheme = url.split(':').next().unwrap_or_default();
            if !["file", "data", "javascript"]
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
        let media = target.trim_start_matches("../");
        if (target.is_empty() && fragment.is_empty()) || self.conform.media.contains(media) {
            return;
        }
        let page = if target.is_empty() {
            self.page.path.clone()
        } else {
            path::resolve(path::parent(&self.page.path), &path::decode(target))
                .unwrap_or_else(|| target.to_owned())
        };
        let fragment = identifier(&path::decode(fragment), self.conform.modern);
        let start = self.page.text.len();
        if fragment.is_empty() {
            self.attribute(name, target);
        } else {
            self.attribute(name, &weavon_data::concat3(target, "#", &fragment));
        }
        self.page.links.push(Link {
            attribute: start..self.page.text.len(),
            name,
            page,
            fragment,
        });
    }

    /// Writes an element of SVG or MathML. EPUB takes each element and
    /// attribute there that has a declared namespace.
    fn foreign(&mut self, name: Cow<'a, str>, attributes: Attributes<'a>, empty: bool, root: bool) {
        let outside = self.prefixes.len();
        for (key, _) in attributes {
            if let Some(prefix) = key.strip_prefix("xmlns:")
                && outside < MAX_PREFIXES
            {
                self.prefixes.push(prefix);
            }
        }
        if root {
            self.begin(&name);
        }
        match &*name {
            "svg" if root => self.page.svg = true,
            "math" if root => {
                self.page.math = true;
                self.conform.content.math = true;
            }
            "script" => {
                self.page.script = true;
                self.conform.content.script = true;
            }
            _ => {}
        }
        let prefix = name.split_once(':').map(|(prefix, _)| prefix);
        let named =
            is_xml_name(&name) && prefix.is_none_or(|prefix| self.prefixes.contains(&prefix));
        if named {
            weavon_data::push2(&mut self.page.text, "<", &name);
            if root && find(attributes, "xmlns").is_none() {
                let namespace = if name == "svg" {
                    "http://www.w3.org/2000/svg"
                } else {
                    "http://www.w3.org/1998/Math/MathML"
                };
                self.attribute("xmlns", namespace);
            }
            self.foreign_attributes(&name, attributes);
            self.page.text.push_str(if empty { " />" } else { ">" });
        }
        if empty {
            self.prefixes.truncate(outside);
        } else {
            self.open.push(Element {
                output: named.then(|| name.clone()),
                source: name,
                foreign: true,
                number: None,
                prefixes: outside,
                tag: self.page.text.len(),
                filled: true,
            });
        }
    }

    fn foreign_attributes(&mut self, name: &str, attributes: Attributes<'a>) {
        if !self.prefixes.contains(&"xlink")
            && attributes.iter().any(|(key, _)| key.starts_with("xlink:"))
        {
            self.attribute("xmlns:xlink", "http://www.w3.org/1999/xlink");
        }
        for (index, (key, value)) in attributes.iter().enumerate() {
            let before = attributes.get(..index).unwrap_or_default();
            let declared = key.split_once(':').is_none_or(|(prefix, _)| {
                RESERVED_PREFIXES.contains(&prefix) || self.prefixes.contains(&prefix)
            });
            if !declared || !is_xml_name(key) || before.iter().any(|(other, _)| other == key) {
                continue;
            }
            let link = match &**key {
                "id" => {
                    self.identifier(value);
                    continue;
                }
                "href" => "href",
                "xlink:href" => "xlink:href",
                key if key.starts_with("on") => continue,
                "role" if !self.conform.modern => continue,
                key if (key.starts_with("data-") || key.starts_with("aria-"))
                    && !(self.conform.modern && is_custom(key)) =>
                {
                    continue;
                }
                _ => {
                    self.attribute(key, value);
                    continue;
                }
            };
            if name == "a" || value.starts_with('#') {
                self.link(link, value);
            } else if value.starts_with("data:image/") {
                self.attribute(link, value);
            } else if let Some(url) = self.resource(value) {
                self.attribute(link, &url);
            }
        }
    }
}

fn find<'a>(attributes: &'a [BorrowedAttr<'_>], key: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| &**value)
}

fn lowercase(name: &str) -> Cow<'_, str> {
    if name.bytes().any(|c| c.is_ascii_uppercase()) {
        Cow::Owned(name.to_ascii_lowercase())
    } else {
        Cow::Borrowed(name)
    }
}

/// Tests the name of a `data-` or `aria-` attribute.
fn is_custom(key: &str) -> bool {
    key.strip_prefix("data-")
        .or_else(|| key.strip_prefix("aria-"))
        .is_some_and(|name| {
            is_xml_name(name) && !name.contains(|c: char| c == ':' || c.is_ascii_uppercase())
        })
}

pub(super) fn is_xml_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && !name.ends_with(':')
        && name.matches(':').count() < 2
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
}

/// Returns the label of a list item, for example `iv. `.
fn list_label(number: u64, style: &str) -> String {
    let roman = style == "i" || style == "I" || style.contains("roman");
    let alpha = style == "a" || style == "A" || style.contains("alpha");
    let mut label = String::new();
    if roman && (1..4000).contains(&number) {
        let mut rest = number;
        for (value, numeral) in [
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
        ] {
            while rest >= value {
                rest -= value;
                label.push_str(numeral);
            }
        }
    } else if alpha && (1..=26).contains(&number) {
        label.push(char::from(b'a' + (number - 1) as u8));
    } else {
        label = number.to_string();
    }
    if style == "I" || style == "A" || style.contains("upper") {
        label.make_ascii_uppercase();
    }
    label.push_str(". ");
    label
}
