//! Checks an EPUB book against EPUB Accessibility 1.1.
//!
//! [`check`] reads the package document, the navigation, and each page of the
//! reading order, and returns the [`Finding`]s. Each finding names a [`Rule`],
//! which has a stable identifier, a [`Severity`], the requirement behind the
//! rule, and the way to correct the book. A finding converts to a
//! [`Diagnostic`] for the text, JSON, and SARIF output of Weavon.
//!
//! The check finds the problems that a program can find. A person must judge
//! the rest, for example whether the description of an image is correct.
//!
//! ```
//! use weavon_core::Context;
//! use weavon_epub::accessibility::check;
//!
//! let mut context = Context::pure();
//! assert!(check(b"not a book", &mut context).is_err());
//! ```

mod color;
mod contrast;
mod css;
mod metadata;
mod navigation;
mod page;
mod rules;
mod style;
mod work;

use std::collections::{HashMap, HashSet};

use weavon_archive::xml::{XmlElement, XmlError, XmlOptions, XmlParseError, decode_utf8};
use weavon_archive::zip::Archive;
use weavon_core::{Context, Diagnostic, Severity};

use self::contrast::Contrast;
use self::navigation::Navigation;
use self::page::Pages;
pub use self::rules::Rule;
use crate::book_xml::BookXml;
use crate::reader::{Item, Package, archive_error, manifest, xml_error};
use crate::{CrateResult, path};

const MAX_FINDINGS_OF_RULE: usize = 1000;

const MAX_QUOTED_CHARS: usize = 60;

const NCX: &str = "application/x-dtbncx+xml";
const XHTML: &str = "application/xhtml+xml";

const XML: &str = "http://www.w3.org/XML/1998/namespace";

const OPS: &str = "http://www.idpf.org/2007/ops";

/// A problem that makes a book less accessible.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Finding {
    /// The rule that found the problem.
    pub rule: Rule,
    /// The path of the file in the archive, for example `EPUB/content.opf`.
    pub part: String,
    /// The problem, with the text that identifies its place in the file.
    pub message: String,
}

impl Finding {
    /// The severity of the rule.
    pub fn severity(&self) -> Severity {
        self.rule.severity()
    }
}

impl From<Finding> for Diagnostic {
    /// Puts the path and the message in the message, and the requirement and
    /// the correction in the help text. An archive has no source span.
    fn from(finding: Finding) -> Self {
        let Finding {
            rule,
            part,
            message,
        } = finding;
        let message = weavon_data::concat3(&part, ": ", &message);
        Diagnostic::new(rule.id(), rule.severity(), message).with_help(weavon_data::concat4(
            rule.help(),
            " (",
            rule.criterion(),
            ")",
        ))
    }
}

/// Checks the bytes of an EPUB 2 or EPUB 3 book.
///
/// The findings are in the order of the package document, the navigation and
/// the pages. The result is the same for the same bytes. When one rule has
/// more than 1000 findings, the check keeps the first 1000 of them.
///
/// # Errors
///
/// Returns an error when the archive or the package document cannot be read,
/// when the book needs more than a limit of `context`, or when it uses an
/// external entity in native mode. The entities of all files together can add at most
/// [`Limits::max_input_size`](weavon_core::Limits::max_input_size) bytes. A
/// page that is missing or is not correct XML gives a finding.
pub fn check(bytes: &[u8], context: &mut Context) -> weavon_core::Result<Vec<Finding>> {
    run(bytes, context).map_err(Into::into)
}

fn run(bytes: &[u8], context: &mut Context) -> CrateResult<Vec<Finding>> {
    context.check_deadline()?;
    let Package {
        archive,
        xml,
        path: opf,
        root,
    } = Package::open(bytes, context, context.limits.max_nesting_depth)?;
    let mut report = Report::default();
    metadata::check(&root, &opf, &mut report);

    let items = manifest(&root);
    let by_id: HashMap<&str, &Item<'_>> = items.iter().map(|item| (item.id, item)).collect();
    let mut book = Book {
        archive,
        xml,
        dir: path::parent(&opf),
        read: HashSet::new(),
    };
    let mut contrast = Contrast::new(context);
    let modern = !is_epub2(&root);
    let mut pages = Pages::new(modern);
    let mut navigation = Navigation::default();
    if modern {
        let has_nav = |item: &&Item<'_>| has_word(item.properties, "nav");
        if let Some(item) = items.iter().find(has_nav)
            && let Some((path, page)) = book.read_once(item.href, &mut report)?
        {
            navigation.read_page(&page, &path);
            pages.check(&page, &path, &mut report);
            contrast.check(&page, &path, &mut book.archive, &mut report)?;
        }
    } else {
        let spine = root.child_local("spine");
        let ncx = spine
            .and_then(|spine| by_id.get(spine.attr_unqualified("toc")?).copied())
            .or_else(|| items.iter().find(|item| item.mime == NCX));
        if let Some(item) = ncx
            && let Some((path, ncx)) = book.read_once(item.href, &mut report)?
        {
            navigation.read_ncx(&ncx, &path);
        }
        navigation.landmarks = root
            .child_local("guide")
            .is_some_and(|guide| guide.child_local("reference").is_some());
    }
    for itemref in root
        .child_local("spine")
        .into_iter()
        .flat_map(|spine| spine.children_local("itemref"))
    {
        context.check_deadline()?;
        let item = itemref
            .attr_unqualified("idref")
            .and_then(|id| by_id.get(id))
            .filter(|item| item.mime == XHTML);
        if let Some(item) = item
            && let Some((path, page)) = book.read_once(item.href, &mut report)?
        {
            pages.check(&page, &path, &mut report);
            contrast.check(&page, &path, &mut book.archive, &mut report)?;
        }
    }
    navigation.check(&root, &opf, &pages.breaks, &mut report);
    Ok(report.findings)
}

struct Book<'a> {
    archive: Archive<'a>,
    xml: BookXml,
    dir: &'a str,
    read: HashSet<String>,
}

impl Book<'_> {
    fn read_once(
        &mut self,
        href: &str,
        report: &mut Report,
    ) -> CrateResult<Option<(String, XmlElement)>> {
        let href = path::decode(href);
        let Some(name) = path::resolve(self.dir, &href) else {
            report.add(Rule::Unreadable, &href, || {
                "The path is not a path in the book.".into()
            });
            return Ok(None);
        };
        if !self.read.insert(name.clone()) {
            return Ok(None);
        }
        let Some(bytes) = self.archive.read(&name).map_err(archive_error)? else {
            report.add(Rule::Unreadable, &name, || {
                "The book has no such file.".into()
            });
            return Ok(None);
        };
        let options = XmlOptions {
            html_entities: true,
            ..XmlOptions::default()
        };
        let parsed = decode_utf8(&bytes)
            .map_err(XmlParseError::from)
            .and_then(|text| self.xml.parse(text, options));
        match parsed {
            Ok(root) => Ok(Some((name, root))),
            Err(XmlParseError::Xml(
                error @ (XmlError::Syntax { .. }
                | XmlError::UnknownEntity { .. }
                | XmlError::NotUtf8 { .. }),
            )) => {
                report.add(Rule::Unreadable, &name, || {
                    weavon_data::concat2("The file is not correct XML: ", &error.format_pandoc())
                });
                Ok(None)
            }
            Err(refused) => Err(xml_error(&refused, &name).into()),
        }
    }
}

#[derive(Default)]
struct Report {
    findings: Vec<Finding>,
    counts: HashMap<Rule, usize>,
}

impl Report {
    fn add(&mut self, rule: Rule, part: &str, message: impl FnOnce() -> String) {
        let count = self.counts.entry(rule).or_default();
        if *count < MAX_FINDINGS_OF_RULE {
            *count += 1;
            self.findings.push(Finding {
                rule,
                part: part.to_owned(),
                message: message(),
            });
        }
    }
}

fn is_epub2(package: &XmlElement) -> bool {
    package
        .attr_unqualified("version")
        .is_some_and(|version| version.trim_start().starts_with('2'))
}

fn has_word(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|other| other == word)
}

fn quoted(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(MAX_QUOTED_CHARS).collect();
    let line = words.join(" ");
    let mut chars = line.chars().filter(|c| !c.is_control());
    let mut out = String::from("\"");
    out.extend(chars.by_ref().take(MAX_QUOTED_CHARS));
    if chars.next().is_some() {
        out.push_str("...");
    }
    out.push('"');
    out
}

fn descendants_last_first(element: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    let mut stack = vec![element];
    std::iter::from_fn(move || {
        let element = stack.pop()?;
        stack.extend(element.elements());
        Some(element)
    })
}
