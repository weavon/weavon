mod controls;

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use weavon_archive::xml::{XmlElement, XmlNode};

use self::controls::Controls;
use super::metadata::{not_a_language, number};
use super::{MAX_QUOTED_CHARS, OPS, Report, Rule, XML, descendants_last_first, has_word, quoted};
use crate::writer::language_tag;

const STRUCTURES_WITH_ROLE: &str = "abstract acknowledgments afterword appendix bibliography biblioref chapter \
                     colophon conclusion credit credits dedication endnotes epigraph epilogue \
                     errata figure footnote foreword glossary glossdef glossref glossterm help \
                     index introduction list list-item noteref notice page-list pagebreak part \
                     preface prologue pullquote qna referrer subtitle table tip toc";

fn has_native_role(element: &str, structure: &str) -> bool {
    matches!(
        (element, structure),
        ("figure", "figure")
            | ("ul" | "ol", "list")
            | ("li", "list-item")
            | ("table", "table")
            | ("dt" | "dfn", "glossterm")
            | ("dd", "glossdef")
    )
}

pub(super) struct Pages {
    modern: bool,
    pub breaks: Vec<PageBreak>,
}

pub(super) struct PageBreak {
    pub target: String,
    pub label: String,
}

struct Open<'a> {
    element: &'a XmlElement,
    children: std::slice::Iter<'a, XmlNode>,
    text_start: usize,
    hidden: bool,
    controls: controls::Start,
}

#[derive(Default)]
struct Table {
    rows: usize,
    cells: usize,
    columns: usize,
    needs_header: bool,
}

struct Walk<'a> {
    pages: &'a mut Pages,
    path: &'a str,
    report: &'a mut Report,
    labels: Labels<'a>,
    text: String,
    last_level: u32,
    tables: Vec<Table>,
    controls: Controls<'a>,
}

impl Pages {
    pub(super) fn new(modern: bool) -> Self {
        Self {
            modern,
            breaks: Vec::new(),
        }
    }

    pub(super) fn check(&mut self, html: &XmlElement, path: &str, report: &mut Report) {
        let title = html
            .child_local("head")
            .and_then(|head| head.child_local("title"))
            .is_some_and(|title| !title.all_text().trim().is_empty());
        if !title {
            report.add(Rule::PageTitle, path, || {
                "The page has no `title` with text.".into()
            });
        }
        page_language(html, path, report);
        let Some(body) = html.child_local("body") else {
            return;
        };
        let mut walk = Walk {
            pages: self,
            path,
            report,
            labels: Labels::of(html),
            text: String::new(),
            last_level: 0,
            tables: Vec::new(),
            controls: Controls::default(),
        };
        let mut stack = vec![walk.enter(body, false)];
        while let Some(open) = stack.last_mut() {
            match open.children.next() {
                Some(XmlNode::Text(text)) if !open.hidden => push_words(&mut walk.text, text),
                Some(XmlNode::Text(_)) => {}
                Some(XmlNode::Element(child)) => {
                    let hidden = open.hidden;
                    stack.push(walk.enter(child, hidden));
                }
                None => {
                    if let Some(open) = stack.pop() {
                        walk.leave(&open);
                    }
                }
            }
        }
        walk.report_controls();
    }
}

fn page_language(html: &XmlElement, path: &str, report: &mut Report) {
    let languages = [html.attr_unqualified("lang"), html.attr(XML, "lang")];
    let mut named = languages.into_iter().flatten().map(str::trim);
    let Some(first) = named.next().filter(|language| !language.is_empty()) else {
        report.add(Rule::PageLanguage, path, || {
            "The `html` element has no `lang`.".into()
        });
        return;
    };
    if !language_tag(first) {
        report.add(Rule::PageLanguage, path, || not_a_language("lang", first));
    }
    if let Some(other) = named.find(|other| !other.eq_ignore_ascii_case(first)) {
        report.add(Rule::PageLanguage, path, || {
            weavon_data::concat4(
                "The `lang` and the `xml:lang` are different: ",
                &quoted(first),
                " and ",
                &quoted(other),
            )
        });
    }
}

fn filled<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attr_unqualified(name)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[derive(Default)]
struct Labels<'a> {
    text: String,
    ranges: HashMap<&'a str, Range<usize>>,
}

struct OpenLabel<'a> {
    element: &'a XmlElement,
    children: std::slice::Iter<'a, XmlNode>,
    text_start: usize,
}

impl<'a> Labels<'a> {
    #[inline(never)]
    fn of(html: &'a XmlElement) -> Self {
        let named: HashSet<&str> = descendants_last_first(html)
            .flat_map(|element| {
                ["aria-labelledby", "aria-describedby", "aria-details"]
                    .into_iter()
                    .filter_map(|name| element.attr_unqualified(name))
            })
            .flat_map(str::split_whitespace)
            .collect();
        let mut labels = Self::default();
        if named.is_empty() {
            return labels;
        }
        let mut separate = vec![html];
        while let Some(root) = separate.pop() {
            let mut stack = vec![labels.open(root, &mut separate)];
            while let Some(open) = stack.last_mut() {
                match open.children.next() {
                    Some(XmlNode::Text(text)) => push_words(&mut labels.text, text),
                    Some(XmlNode::Element(child)) if is_code(child) => {}
                    Some(XmlNode::Element(child)) if is_hidden(child) => separate.push(child),
                    Some(XmlNode::Element(child)) => {
                        stack.push(labels.open(child, &mut separate));
                    }
                    None => {
                        let id = open.element.attr_unqualified("id").unwrap_or_default();
                        if named.contains(id) {
                            let range = open.text_start..labels.text.len();
                            labels.ranges.entry(id).or_insert(range);
                        }
                        if is_separate_word(open.element) {
                            end_word(&mut labels.text);
                        }
                        stack.pop();
                    }
                }
            }
        }
        labels
    }

    /// An `aria-label` or an `alt` replaces the content of its element. The
    /// child elements then go to `separate`, because a label can name them.
    #[inline(never)]
    fn open(
        &mut self,
        element: &'a XmlElement,
        separate: &mut Vec<&'a XmlElement>,
    ) -> OpenLabel<'a> {
        if is_separate_word(element) {
            end_word(&mut self.text);
        }
        let text_start = self.text.len();
        let mut children = element.children.iter();
        if let Some(name) = text_name(element) {
            push_words(&mut self.text, name);
            separate.extend(element.elements());
            children = [].iter();
        }
        OpenLabel {
            element,
            children,
            text_start,
        }
    }

    fn get(&self, id: &str) -> Option<&str> {
        self.text.get(self.ranges.get(id)?.clone())
    }
}

fn text_name(element: &XmlElement) -> Option<&str> {
    filled(element, "aria-label").or_else(|| filled(element, "alt"))
}

fn is_code(element: &XmlElement) -> bool {
    matches!(element.name.local.as_str(), "script" | "style" | "template")
}

fn is_hidden(element: &XmlElement) -> bool {
    element.attr_unqualified("aria-hidden") == Some("true")
        || element.attr_unqualified("hidden").is_some()
        || matches!(element.name.local.as_str(), "desc" | "metadata")
}

fn is_separate_word(element: &XmlElement) -> bool {
    text_name(element).is_some() || is_block(element)
}

fn is_block(element: &XmlElement) -> bool {
    matches!(
        element.name.local.as_str(),
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "br"
            | "caption"
            | "dd"
            | "details"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "legend"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "td"
            | "th"
            | "tr"
            | "ul"
    )
}

fn cut_for_finding(name: &str) -> &str {
    let end = name.char_indices().nth(MAX_QUOTED_CHARS + 1);
    end.and_then(|(end, _)| name.get(..end)).unwrap_or(name)
}

fn push_words(out: &mut String, text: &str) {
    if text.starts_with(char::is_whitespace) {
        end_word(out);
    }
    for word in text.split_whitespace() {
        out.push_str(word);
        out.push(' ');
    }
    if !text.ends_with(char::is_whitespace) && out.ends_with(' ') {
        out.pop();
    }
}

fn end_word(out: &mut String) {
    if !out.is_empty() && !out.ends_with(' ') {
        out.push(' ');
    }
}

fn role(element: &XmlElement) -> &str {
    filled(element, "role")
        .and_then(|roles| roles.split_whitespace().next())
        .unwrap_or_default()
}

fn level(element: &XmlElement) -> Option<u32> {
    let native = match element.name.local.as_bytes() {
        [b'h', level @ b'1'..=b'6'] => Some(u32::from(level - b'0')),
        _ => None,
    };
    let is_heading = match role(element) {
        "heading" => true,
        "" => native.is_some(),
        _ => false,
    };
    let given = filled(element, "aria-level")
        .and_then(number)
        .filter(|level| *level > 0);
    is_heading.then(|| given.or(native).unwrap_or(2))
}

impl<'a> Walk<'a> {
    fn label(&self, element: &XmlElement) -> Option<String> {
        let mut text = String::new();
        let ids = filled(element, "aria-labelledby").unwrap_or_default();
        for label in ids.split_whitespace().filter_map(|id| self.labels.get(id)) {
            if text.len() <= MAX_QUOTED_CHARS {
                end_word(&mut text);
                push_words(&mut text, cut_for_finding(label));
            }
        }
        Some(text)
            .filter(|text| !text.trim().is_empty())
            .or_else(|| filled(element, "aria-label").map(Into::into))
    }

    fn enter(&mut self, element: &'a XmlElement, hidden: bool) -> Open<'a> {
        let name = element.name.local.as_str();
        let hidden = hidden || is_code(element) || is_hidden(element);
        if is_block(element) {
            end_word(&mut self.text);
        }
        let text_start = self.text.len();
        if !hidden {
            self.language(element);
            self.structure(element, name);
            self.table(element, name);
        }
        Open {
            element,
            children: element.children.iter(),
            text_start,
            hidden,
            controls: self.controls.start(element, hidden),
        }
    }

    fn add(&mut self, rule: Rule, message: impl FnOnce() -> String) {
        self.report.add(rule, self.path, message);
    }

    fn language(&mut self, element: &XmlElement) {
        for language in [element.attr_unqualified("lang"), element.attr(XML, "lang")]
            .into_iter()
            .flatten()
            .map(str::trim)
        {
            if !language.is_empty() && !language_tag(language) {
                self.add(Rule::PartLanguage, || not_a_language("lang", language));
            }
        }
    }

    /// Puts the name of an image in place of the text of its content.
    fn image(&mut self, element: &XmlElement, name: &str, start: usize) {
        let role = role(element);
        let drawing = matches!(role, "img" | "graphics-document" | "graphics-symbol");
        let has_alt = match name {
            "img" => true,
            "area" if element.attr_unqualified("href").is_some() => true,
            "input" if controls::has_type(element, "image") => true,
            _ if drawing || name == "svg" => false,
            _ => return,
        };
        let alt = element.attr_unqualified("alt").filter(|_| has_alt);
        let text = self
            .label(element)
            .or_else(|| alt.map(Into::into))
            .filter(|text| !text.trim().is_empty())
            .or_else(|| match name {
                "svg" => element
                    .child_local("title")
                    .map(|title| title.all_text().into()),
                _ => filled(element, "title").map(Into::into),
            })
            .filter(|text| !text.trim().is_empty());
        if let Some(text) = text {
            self.text.truncate(start);
            end_word(&mut self.text);
            push_words(&mut self.text, cut_for_finding(text.trim_start()));
            end_word(&mut self.text);
            return;
        }
        let decorative =
            alt == Some("") && name == "img" || matches!(role, "presentation" | "none");
        if !decorative && (drawing || name != "svg") {
            self.add(Rule::ImageAlt, || {
                let source = ["src", "href", "id"]
                    .into_iter()
                    .find_map(|name| filled(element, name))
                    .unwrap_or(name);
                let problem = if alt.is_some() {
                    " has an `alt` with no text."
                } else {
                    " has no text alternative."
                };
                weavon_data::concat3("The image ", &quoted(source), problem)
            });
        }
    }

    fn structure(&mut self, element: &XmlElement, name: &str) {
        let kind = element.attr(OPS, "type").unwrap_or_default();
        let role = role(element);
        if role.is_empty() {
            let structure = kind
                .split_whitespace()
                .find(|kind| has_word(STRUCTURES_WITH_ROLE, kind) && !has_native_role(name, kind));
            if let Some(structure) = structure {
                self.add(Rule::StructureRole, || {
                    weavon_data::concat_slices(&[
                        "The `",
                        name,
                        "` element with the `epub:type` ",
                        &quoted(structure),
                        " has no `role`.",
                    ])
                });
            }
        }
    }

    fn table(&mut self, element: &XmlElement, name: &str) {
        match name {
            "table" => self.tables.push(Table {
                needs_header: !matches!(role(element), "presentation" | "none"),
                ..Table::default()
            }),
            "tr" => {
                if let Some(table) = self.tables.last_mut() {
                    table.rows += 1;
                    table.cells = 0;
                }
            }
            "th" | "td" => {
                let scope = element.attr_unqualified("scope");
                let known = scope.is_some_and(|scope| {
                    matches!(
                        &*scope.to_ascii_lowercase(),
                        "row" | "col" | "rowgroup" | "colgroup"
                    )
                });
                if let Some(table) = self.tables.last_mut() {
                    table.cells += 1;
                    table.columns = table.columns.max(table.cells);
                    table.needs_header &= name != "th" && (self.pages.modern || !known);
                }
                let Some(scope) = scope else { return };
                if !known {
                    self.add(Rule::HeaderScope, || {
                        weavon_data::concat3("The `scope` ", &quoted(scope), " is not correct.")
                    });
                } else if name == "td" && self.pages.modern {
                    self.add(Rule::HeaderScope, || {
                        "A `td` element has a `scope`, which only `th` can have.".into()
                    });
                }
            }
            _ => {}
        }
    }

    fn leave(&mut self, open: &Open<'a>) {
        let Open {
            element,
            text_start: start,
            ..
        } = *open;
        if open.hidden {
            return;
        }
        let name = element.name.local.as_str();
        self.image(element, name, start);
        self.control(open, name);
        if let Some(level) = level(element) {
            self.heading(element, level, start);
        }
        if role(element) == "link" || (name == "a" && element.attr_unqualified("href").is_some()) {
            self.link(element, start);
        }
        if has_word(element.attr(OPS, "type").unwrap_or_default(), "pagebreak")
            || role(element) == "doc-pagebreak"
        {
            self.page_break(element, start);
        }
        if name == "table"
            && let Some(table) = self.tables.pop()
            && table.needs_header
            && table.rows > 1
            && table.columns > 1
        {
            let text = quoted(self.since(start));
            self.add(Rule::TableHeader, || {
                weavon_data::concat3("The table that starts with ", &text, " has no header cell.")
            });
        }
        if is_block(element) {
            end_word(&mut self.text);
        }
    }

    fn since(&self, start: usize) -> &str {
        self.text.get(start..).unwrap_or_default().trim()
    }

    fn heading(&mut self, element: &XmlElement, level: u32, start: usize) {
        if self.since(start).is_empty() && self.label(element).is_none() {
            self.add(Rule::EmptyHeading, || {
                weavon_data::concat3("A heading of level ", &level.to_string(), " has no text.")
            });
        }
        let last = std::mem::replace(&mut self.last_level, level);
        if last != 0 && level > last.saturating_add(1) {
            let text = quoted(self.since(start));
            self.add(Rule::HeadingOrder, || {
                weavon_data::concat_slices(&[
                    "The heading ",
                    &text,
                    " has the level ",
                    &level.to_string(),
                    " after a heading of the level ",
                    &last.to_string(),
                    ".",
                ])
            });
        }
    }

    fn link(&mut self, element: &XmlElement, start: usize) {
        let label = self.label(element);
        let text = label.as_deref().unwrap_or_else(|| self.since(start));
        let text = if text.is_empty() {
            filled(element, "title").unwrap_or_default()
        } else {
            text
        };
        if text.is_empty() {
            let target = quoted(filled(element, "href").unwrap_or_default());
            self.add(Rule::LinkText, || {
                weavon_data::concat3("The link to ", &target, " has no text.")
            });
            return;
        }
        let words = text
            .trim_end_matches(['.', ':', '>', '\u{2026}', '\u{bb}'])
            .trim();
        let generic = words.len() <= 12
            && matches!(
                &*words.to_ascii_lowercase(),
                "click here"
                    | "click"
                    | "here"
                    | "learn more"
                    | "link"
                    | "more"
                    | "read more"
                    | "this"
                    | "this link"
                    | "this page"
            );
        if generic {
            let text = quoted(text);
            self.add(Rule::GenericLinkText, || {
                weavon_data::concat3("The text of a link is only ", &text, ".")
            });
        }
    }

    fn page_break(&mut self, element: &XmlElement, start: usize) {
        let id = filled(element, "id").unwrap_or_default();
        let text = self
            .label(element)
            .or_else(|| filled(element, "title").map(Into::into))
            .unwrap_or_else(|| self.since(start).to_owned());
        if text.is_empty() {
            self.add(Rule::PageBreakLabel, || {
                weavon_data::concat3("The page break ", &quoted(id), " has no page number.")
            });
        }
        self.pages.breaks.push(PageBreak {
            target: weavon_data::concat3(self.path, "#", id),
            label: text,
        });
    }
}
