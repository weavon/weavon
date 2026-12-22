//! The XHTML files of a native book, with their identifiers and links.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use weavon_core::{Context, LogMessage};

use crate::path;

/// One XHTML file of the book.
#[derive(Default)]
pub(super) struct Page {
    /// The path in the package, for example `text/ch001.xhtml`.
    pub path: String,
    pub text: String,
    pub math: bool,
    pub svg: bool,
    pub script: bool,
    pub ids: HashSet<String>,
    pub links: Vec<Link>,
}

impl Page {
    pub(super) fn new(path: impl Into<String>, text: String) -> Self {
        Self {
            path: path.into(),
            text,
            ..Self::default()
        }
    }
}

/// A link to a page of the book.
pub(super) struct Link {
    /// The place of the `href` attribute, with the space before it.
    pub attribute: Range<usize>,
    pub name: &'static str,
    pub page: String,
    pub fragment: String,
}

/// Corrects or removes each link to a page or an identifier that the book
/// does not have.
pub(super) fn resolve_links(pages: &mut [&mut Page], context: &mut Context) {
    let mut paths = HashMap::new();
    let mut owners = HashMap::new();
    for page in &*pages {
        paths.insert(page.path.as_str(), &**page);
        for id in &page.ids {
            owners.entry(id.as_str()).or_insert(page.path.as_str());
        }
    }
    let texts: Vec<String> = pages
        .iter()
        .map(|page| resolved_text(page, &paths, &owners, context))
        .collect();
    for (page, text) in pages.iter_mut().zip(texts) {
        page.text = text;
    }
}

fn resolved_text(
    page: &Page,
    paths: &HashMap<&str, &Page>,
    owners: &HashMap<&str, &str>,
    context: &mut Context,
) -> String {
    let mut out = String::with_capacity(page.text.len());
    let mut rest = 0;
    for link in &page.links {
        let target = paths.get(link.page.as_str());
        if target.is_some_and(|page| link.fragment.is_empty() || page.ids.contains(&link.fragment))
        {
            continue;
        }
        out.push_str(
            page.text
                .get(rest..link.attribute.start)
                .unwrap_or_default(),
        );
        rest = link.attribute.end;
        let owner = owners
            .get(link.fragment.as_str())
            .filter(|_| link.page == page.path);
        if let Some(owner) = owner {
            let url = if path::parent(owner) == path::parent(&page.path) {
                path::basename(owner)
            } else {
                owner
            };
            let fragment = path::escape(&link.fragment);
            weavon_data::push_slices(
                &mut out,
                &[" ", link.name, "=\"", url, "#", &fragment, "\""],
            );
        } else {
            if link.name == "xlink:href" {
                // A link of SVG needs a target.
                let own = path::basename(&page.path);
                weavon_data::push_slices(&mut out, &[" ", link.name, "=\"", own, "\""]);
            }
            let mut name = link.page.clone();
            if !link.fragment.is_empty() {
                weavon_data::push2(&mut name, "#", &link.fragment);
            }
            context.report(LogMessage::CouldNotFetchResource(
                name.into(),
                "The book has no such page or identifier. The text has no link.".into(),
            ));
        }
    }
    out.push_str(page.text.get(rest..).unwrap_or_default());
    out
}

/// Returns the identifier in a form that EPUB permits. EPUB 2 needs an XML
/// name without a colon. EPUB 3 needs text that a URL can hold.
pub(super) fn identifier(id: &str, modern: bool) -> String {
    let mut out = String::with_capacity(id.len());
    if !modern && id.starts_with(|c: char| !c.is_alphabetic() && c != '_') {
        out.push_str("id_");
    }
    for c in id.trim().chars() {
        let permitted = if modern {
            !c.is_whitespace() && !c.is_control() && !"\"#%<>\\^`{|}".contains(c)
        } else {
            c.is_alphanumeric() || matches!(c, '-' | '_' | '.')
        };
        if permitted {
            out.push(c);
        } else {
            out.push('_');
            weavon_data::push_hex(&mut out, u64::from(u32::from(c)), 2, false);
        }
    }
    out
}
