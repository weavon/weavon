//! The rules for the content of a page.

use weavon_archive::xml::{XmlElement, XmlNode};

use super::metadata::not_a_language;
use super::{OPS, Report, Rule, XML, has_word, quoted};
use crate::writer::language_tag;

/// The structures of `epub:type` that have a role of the same meaning.
const ROLES: &str = "abstract acknowledgments afterword appendix bibliography biblioref chapter \
                     colophon conclusion credit credits dedication endnotes epigraph epilogue \
                     errata figure footnote foreword glossary glossdef glossref glossterm help \
                     index introduction list list-item noteref notice page-list pagebreak part \
                     preface prologue pullquote qna referrer subtitle table tip toc";

/// Tells whether an element of HTML has the role of a structure itself.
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

/// The checked pages of a book.
pub(super) struct Pages {
    modern: bool,
    pub breaks: Vec<PageBreak>,
}

/// The place of a page of the print book.
pub(super) struct PageBreak {
    /// The path and the identifier, for example `EPUB/text/ch001.xhtml#p1`.
    pub target: String,
    pub label: String,
}

/// An open element of the page.
struct Open<'a> {
    element: &'a XmlElement,
    children: std::slice::Iter<'a, XmlNode>,
    /// The length of the page text at the start of the element.
    start: usize,
    /// Whether assistive technology ignores the element.
    hidden: bool,
}

#[derive(Default)]
struct Table {
    rows: usize,
    /// The number of cells in the current row.
    cells: usize,
    columns: usize,
    header: bool,
}

/// The state of the check in one page.
struct Walk<'a> {
    pages: &'a mut Pages,
    path: &'a str,
    report: &'a mut Report,
    /// The text that a screen reader reads, with one space between words.
    text: String,
    /// The level of the last heading.
    level: u32,
    tables: Vec<Table>,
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
            text: String::new(),
            level: 0,
            tables: Vec::new(),
        };
        let mut stack = vec![walk.enter(body, false)];
        while let Some(open) = stack.last_mut() {
            match open.children.next() {
                Some(XmlNode::Text(text)) if !open.hidden => walk.read(text),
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

/// Returns an attribute that has text.
fn filled<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attr_unqualified(name)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Returns the name that the attributes give to an element. A label from
/// `aria-labelledby` is in another element, so its identifier stands for it.
fn label(element: &XmlElement) -> Option<&str> {
    ["aria-label", "aria-labelledby"]
        .into_iter()
        .find_map(|name| filled(element, name))
}

fn role(element: &XmlElement) -> &str {
    filled(element, "role")
        .and_then(|roles| roles.split_whitespace().next())
        .unwrap_or_default()
}

/// Returns the level of a heading.
fn level(element: &XmlElement) -> Option<u32> {
    match role(element) {
        "heading" => Some(
            filled(element, "aria-level")
                .and_then(|level| level.parse().ok())
                .unwrap_or(2),
        ),
        "" => match element.name.local.as_bytes() {
            [b'h', level @ b'1'..=b'6'] => Some(u32::from(level - b'0')),
            _ => None,
        },
        _ => None,
    }
}

impl Walk<'_> {
    /// Adds text with one space in place of each run of white space.
    fn read(&mut self, text: &str) {
        if text.starts_with(char::is_whitespace) {
            self.space();
        }
        for word in text.split_whitespace() {
            self.text.push_str(word);
            self.text.push(' ');
        }
        if !text.ends_with(char::is_whitespace) && self.text.ends_with(' ') {
            self.text.pop();
        }
    }

    fn space(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with(' ') {
            self.text.push(' ');
        }
    }

    fn enter<'a>(&mut self, element: &'a XmlElement, hidden: bool) -> Open<'a> {
        let name = element.name.local.as_str();
        let hidden = hidden
            || element.attr_unqualified("aria-hidden") == Some("true")
            || element.attr_unqualified("hidden").is_some()
            || matches!(name, "script" | "style" | "template");
        let start = self.text.len();
        if !hidden {
            self.language(element);
            self.image(element, name);
            self.structure(element, name);
            self.table(element, name);
        }
        Open {
            element,
            children: element.children.iter(),
            start,
            hidden,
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

    /// Checks the text alternative of an image and adds it to the text.
    fn image(&mut self, element: &XmlElement, name: &str) {
        let role = role(element);
        let drawing = matches!(role, "img" | "graphics-document" | "graphics-symbol");
        let has_alt = match name {
            "img" => true,
            "area" if element.attr_unqualified("href").is_some() => true,
            "input" if element.attr_unqualified("type") == Some("image") => true,
            _ if drawing => false,
            _ => return,
        };
        let title = if name == "svg" {
            element.child_local("title").map(XmlElement::all_text)
        } else {
            filled(element, "title").map(Into::into)
        };
        let title = title.as_deref().map(str::trim).unwrap_or_default();
        let alt = element.attr_unqualified("alt").filter(|_| has_alt);
        let text = label(element)
            .or(alt.map(str::trim))
            .filter(|text| !text.is_empty())
            .unwrap_or(title);
        if !text.is_empty() {
            // The walk reads the `title` of an SVG drawing itself.
            if name != "svg" {
                self.space();
                self.read(text);
                self.space();
            }
            return;
        }
        let decorative =
            alt == Some("") && name == "img" || matches!(role, "presentation" | "none");
        if !decorative {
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
                .find(|kind| has_word(ROLES, kind) && !has_native_role(name, kind));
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
                // A table for the layout needs no header.
                header: matches!(role(element), "presentation" | "none"),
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
                if let Some(table) = self.tables.last_mut() {
                    table.cells += 1;
                    table.columns = table.columns.max(table.cells);
                    table.header |= name == "th" || scope.is_some();
                }
                let Some(scope) = scope else { return };
                let known = matches!(
                    &*scope.to_ascii_lowercase(),
                    "row" | "col" | "rowgroup" | "colgroup"
                );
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

    fn leave(&mut self, open: &Open<'_>) {
        let Open { element, start, .. } = *open;
        if open.hidden {
            return;
        }
        let name = element.name.local.as_str();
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
            && !table.header
            && table.rows > 1
            && table.columns > 1
        {
            let text = quoted(self.since(start));
            self.add(Rule::TableHeader, || {
                weavon_data::concat3("The table that starts with ", &text, " has no header cell.")
            });
        }
        if matches!(name, "br" | "dd" | "div" | "dt" | "li" | "p" | "td" | "th") {
            self.space();
        }
    }

    /// Returns the text from the start of an element.
    fn since(&self, start: usize) -> &str {
        self.text.get(start..).unwrap_or_default().trim()
    }

    fn heading(&mut self, element: &XmlElement, level: u32, start: usize) {
        if self.since(start).is_empty() && label(element).is_none() {
            self.add(Rule::EmptyHeading, || {
                weavon_data::concat3("A heading of level ", &level.to_string(), " has no text.")
            });
        }
        let last = std::mem::replace(&mut self.level, level);
        if last != 0 && level > last + 1 {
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
        let text = label(element).unwrap_or_else(|| self.since(start));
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
        let text = label(element)
            .or(filled(element, "title"))
            .unwrap_or_else(|| self.since(start))
            .to_owned();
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
