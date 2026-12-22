//! The rules for the table of contents, the landmarks and the page list.

use std::collections::HashSet;

use weavon_archive::xml::XmlElement;

use super::page::PageBreak;
use super::{OPS, Report, Rule, has_word, metadata, quoted};
use crate::path;

/// The navigation of an EPUB 3 navigation page or an EPUB 2 NCX file.
#[derive(Default)]
pub(super) struct Navigation {
    toc: bool,
    pub landmarks: bool,
    page_list: bool,
    /// The targets of the page list, for example `EPUB/text/ch001.xhtml#p1`.
    page_links: HashSet<String>,
}

impl Navigation {
    /// Reads the `nav` elements of a navigation page.
    pub(super) fn read_page(&mut self, page: &XmlElement, path: &str) {
        let mut stack = vec![page];
        while let Some(element) = stack.pop() {
            if element.name.local != "nav" {
                stack.extend(element.elements());
                continue;
            }
            let kind = element.attr(OPS, "type").unwrap_or_default();
            let links: Vec<&str> = descendants(element)
                .filter(|element| element.name.local == "a")
                .filter_map(|link| link.attr_unqualified("href"))
                .collect();
            if links.is_empty() {
                continue;
            }
            self.toc |= has_word(kind, "toc");
            self.landmarks |= has_word(kind, "landmarks");
            if has_word(kind, "page-list") {
                self.page_list = true;
                self.page_links
                    .extend(links.iter().filter_map(|link| target(link, path)));
            }
        }
    }

    pub(super) fn read_ncx(&mut self, ncx: &XmlElement, path: &str) {
        let links = |name| {
            ncx.child_local(name)
                .into_iter()
                .flat_map(descendants)
                .filter(|element| element.name.local == "content")
                .filter_map(|content| content.attr_unqualified("src"))
        };
        self.toc = links("navMap").next().is_some();
        self.page_list = links("pageList").next().is_some();
        self.page_links = links("pageList")
            .filter_map(|link| target(link, path))
            .collect();
    }

    pub(super) fn check(
        &self,
        package: &XmlElement,
        part: &str,
        breaks: &[PageBreak],
        report: &mut Report,
    ) {
        if !self.toc {
            report.add(Rule::TableOfContents, part, || {
                "The book has no table of contents with links.".into()
            });
        }
        if !self.landmarks {
            report.add(Rule::Landmarks, part, || {
                "The book has no landmarks with links.".into()
            });
        }
        if !self.page_list && !breaks.is_empty() {
            report.add(Rule::PageList, part, || {
                "The book has page breaks, but no page list.".into()
            });
        }
        if self.page_list {
            for page_break in breaks {
                if !self.page_links.contains(&page_break.target) {
                    let (path, id) = page_break
                        .target
                        .split_once('#')
                        .unwrap_or((&page_break.target, ""));
                    report.add(Rule::PageList, path, || {
                        weavon_data::concat3(
                            "The page list has no link to the page break ",
                            &quoted(if id.is_empty() { &page_break.label } else { id }),
                            ".",
                        )
                    });
                }
            }
        }
        if (self.page_list || !breaks.is_empty()) && !has_page_source(package) {
            report.add(Rule::PageSource, part, || {
                "The book has page numbers, but the package does not name their source.".into()
            });
        }
    }
}

/// Tells whether the package has `pageBreakSource`, or the older form, a
/// `dc:source` with the property `source-of`.
fn has_page_source(package: &XmlElement) -> bool {
    !metadata::values(package, "pageBreakSource").is_empty()
        || metadata::values(package, "source-of")
            .iter()
            .any(|value| value == "pagination")
}

/// Returns the path and the fragment of a link in the archive.
fn target(link: &str, page: &str) -> Option<String> {
    let (file, fragment) = link.trim().split_once('#')?;
    let file = if file.is_empty() {
        page.to_owned()
    } else {
        path::resolve(path::parent(page), &path::decode(file))?
    };
    Some(weavon_data::concat3(&file, "#", &path::decode(fragment)))
}

/// Returns the element and each element in it.
fn descendants(element: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    let mut stack = vec![element];
    std::iter::from_fn(move || {
        let element = stack.pop()?;
        stack.extend(element.elements());
        Some(element)
    })
}
