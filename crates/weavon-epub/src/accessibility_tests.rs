//! The accessibility check on books without a problem, on books with
//! problems, and on one planted problem for each rule.

use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc, Target};
use weavon_core::{CompatMode, Context, Diagnostic, Severity, SourceMap, WriterOptions};

use super::accessibility::{Finding, Rule, check};
use super::native_tests::{heading, para, titled, write_with};

/// The files of a book. A test plants a problem in a copy of it.
#[derive(Clone)]
struct Files(Vec<(&'static str, String)>);

impl Files {
    /// Replaces a text that the file has.
    fn edit(mut self, name: &str, old: &str, new: &str) -> Self {
        let file = self.0.iter_mut().find(|(other, _)| *other == name);
        let (_, text) = file.unwrap();
        assert!(text.contains(old), "{name} has no {old}");
        *text = text.replace(old, new);
        self
    }

    fn page(self, html: &str) -> Self {
        self.edit(PAGE, "<p>Text.</p>", html)
    }

    fn zip(&self) -> Vec<u8> {
        let mut zip = ArchiveWriter::new();
        for (name, text) in &self.0 {
            zip.write_stored(name, text.as_bytes()).unwrap();
        }
        zip.finish().unwrap()
    }

    fn findings(&self) -> Vec<Finding> {
        check(&self.zip(), &mut Context::pure()).unwrap()
    }

    /// Returns the identifiers of the rules that found a problem.
    fn ids(&self) -> Vec<&'static str> {
        let mut ids: Vec<_> = self.findings().iter().map(|f| f.rule.id()).collect();
        ids.dedup();
        ids
    }
}

const PACKAGE: &str = "OPS/content.opf";
const NAV: &str = "OPS/nav.xhtml";
const NCX: &str = "OPS/toc.ncx";
const PAGE: &str = "OPS/text/one page.xhtml";

const CONTAINER: &str = r#"<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

fn page(namespace: &str) -> String {
    format!(
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"{namespace} lang=\"en\" xml:lang=\"en\">\
         <head><title>One</title></head><body><h1>One</h1><p>Text.</p></body></html>"
    )
}

/// An EPUB 3 book that has all metadata, with a conformance claim.
fn epub3() -> Files {
    let ops = " xmlns:epub=\"http://www.idpf.org/2007/ops\"";
    Files(vec![
        ("META-INF/container.xml", CONTAINER.into()),
        (
            PACKAGE,
            r##"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id" xml:lang="en">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="id">urn:uuid:6a1c1b2a-8d0f-4c58-9c5a-0d3a5a1f7f10</dc:identifier>
<dc:title>Book</dc:title>
<dc:language>en</dc:language>
<meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
<meta property="schema:accessMode">textual</meta>
<meta property="schema:accessModeSufficient">textual</meta>
<meta property="schema:accessibilityFeature">tableOfContents</meta>
<meta property="schema:accessibilityHazard">none</meta>
<meta property="schema:accessibilitySummary">The book has text only.</meta>
<meta property="dcterms:conformsTo" id="claim">EPUB Accessibility 1.1 - WCAG 2.2 Level AA</meta>
<meta property="a11y:certifiedBy" refines="#claim">Ann</meta>
</metadata>
<manifest>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="one" href="text/one%20page.xhtml" media-type="application/xhtml+xml"/>
</manifest>
<spine><itemref idref="one"/></spine>
</package>"##
                .into(),
        ),
        (
            NAV,
            page(ops).replace(
                "<h1>One</h1><p>Text.</p>",
                "<nav epub:type=\"toc\" role=\"doc-toc\"><h1>Contents</h1><ol><li>\
                 <a href=\"text/one%20page.xhtml\">One</a></li></ol></nav>\
                 <nav epub:type=\"landmarks\" hidden=\"hidden\"><h2>Landmarks</h2><ol><li>\
                 <a epub:type=\"bodymatter\" href=\"text/one%20page.xhtml\">Start</a></li></ol></nav>",
            ),
        ),
        (PAGE, page(ops)),
    ])
}

/// An EPUB 2 book that has all metadata, with a conformance claim.
fn epub2() -> Files {
    Files(vec![
        ("META-INF/container.xml", CONTAINER.into()),
        (
            PACKAGE,
            r#"<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="id">urn:uuid:6a1c1b2a-8d0f-4c58-9c5a-0d3a5a1f7f10</dc:identifier>
<dc:title>Book</dc:title>
<dc:language>en</dc:language>
<meta name="schema:accessMode" content="textual"/>
<meta name="schema:accessModeSufficient" content="textual"/>
<meta name="schema:accessibilityFeature" content="tableOfContents"/>
<meta name="schema:accessibilityHazard" content="none"/>
<meta name="schema:accessibilitySummary" content="The book has text only."/>
<meta name="dcterms:conformsTo" content="EPUB Accessibility 1.1 - WCAG 2.0 Level A"/>
<meta name="a11y:certifiedBy" content="Ann"/>
</metadata>
<manifest>
<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
<item id="one" href="text/one%20page.xhtml" media-type="application/xhtml+xml"/>
</manifest>
<spine toc="ncx"><itemref idref="one"/></spine>
<guide><reference type="text" title="Start" href="text/one%20page.xhtml"/></guide>
</package>"#
                .into(),
        ),
        (
            NCX,
            r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><head/><docTitle><text>Book</text></docTitle><navMap><navPoint id="n1"><navLabel><text>One</text></navLabel><content src="text/one%20page.xhtml"/></navPoint></navMap></ncx>"#
                .into(),
        ),
        (PAGE, page("")),
    ])
}

/// Adds two page breaks, a page list and the source of the pages.
fn with_pages(book: Files) -> Files {
    book.page(
        "<div epub:type=\"pagebreak\" role=\"doc-pagebreak\" id=\"p1\" aria-label=\"1\"/>\
         <p>Text <span role=\"doc-pagebreak\" id=\"p2\">2</span></p>",
    )
    .edit(
        NAV,
        "</body>",
        "<nav epub:type=\"page-list\" role=\"doc-pagelist\"><ol>\
         <li><a href=\"text/one%20page.xhtml#p1\">1</a></li>\
         <li><a href=\"text/one%20page.xhtml#p2\">2</a></li></ol></nav></body>",
    )
    .edit(
        PACKAGE,
        "</metadata>",
        "<meta property=\"pageBreakSource\">urn:isbn:9780000000002</meta></metadata>",
    )
}

fn native(format: &str, doc: &Pandoc) -> Vec<Finding> {
    let options = WriterOptions::default();
    let book = write_with(format, options, doc, CompatMode::Native, None, None);
    check(&book.zip, &mut Context::pure()).unwrap()
}

/// Returns the lines of the accessibility metadata of a native book.
fn metadata(format: &str, doc: &Pandoc) -> Vec<String> {
    let options = WriterOptions::default();
    let book = write_with(format, options, doc, CompatMode::Native, None, None);
    book.part("content.opf")
        .lines()
        .map(str::trim)
        .filter(|line| {
            ["schema:", "conformsTo", "a11y:"]
                .iter()
                .any(|p| line.contains(p))
        })
        .map(Into::into)
        .collect()
}

const PIXEL: &str = "data:image/gif;base64,R0lGODlhAQABAAAAACw=";
const DOT: &str = "data:image/png;base64,iVBORw0KGgo=";

fn image(alt: &str, url: &str) -> Block {
    let alt = if alt.is_empty() {
        Vec::new()
    } else {
        vec![Inline::Str(alt.into())]
    };
    let target = Target::new(url, "");
    Block::Para(vec![
        Inline::Str("See".into()),
        Inline::image(Attr::default(), alt, target),
    ])
}

fn text(value: &str) -> MetaValue {
    MetaValue::MetaString(value.into())
}

#[test]
fn epub_a11y_accepts_a_complete_epub3_book() {
    assert_eq!(epub3().findings(), []);
}

#[test]
fn epub_a11y_accepts_a_complete_epub2_book() {
    assert_eq!(epub2().findings(), []);
}

#[test]
fn epub_a11y_accepts_a_book_with_print_pages() {
    assert_eq!(with_pages(epub3()).findings(), []);
    let old_source = with_pages(epub3()).edit(
        PACKAGE,
        "<meta property=\"pageBreakSource\">urn:isbn:9780000000002</meta>",
        "<dc:source id=\"src\">urn:isbn:9780000000002</dc:source>\
         <meta property=\"source-of\" refines=\"#src\">pagination</meta>",
    );
    assert_eq!(old_source.findings(), []);
}

#[test]
fn epub_a11y_accepts_described_and_decorative_images() {
    let book = epub3().page(
        "<p><img src=\"a.png\" alt=\"A cat\"/><img src=\"b.png\" alt=\"\"/>\
         <img src=\"c.png\" role=\"presentation\"/><img src=\"d.png\" aria-label=\"A dog\"/>\
         <span aria-hidden=\"true\"><img src=\"e.png\"/></span></p>\
         <p><a href=\"#top\"><img src=\"f.png\" alt=\"The map\"/></a></p>\
         <svg xmlns=\"http://www.w3.org/2000/svg\" role=\"img\"><title>A bird</title></svg>\
         <p><label><input type=\"checkbox\"/>Done</label></p>\
         <ul epub:type=\"list\"><li epub:type=\"list-item\">x</li></ul>",
    );
    assert_eq!(book.findings(), []);
}

#[test]
fn epub_a11y_accepts_tables_with_headers_and_layout_tables() {
    let book = epub3().page(
        "<table><tr><th scope=\"col\">A</th><th scope=\"col\">B</th></tr>\
         <tr><td>1</td><td>2</td></tr></table>\
         <table role=\"presentation\"><tr><td>1</td><td>2</td></tr><tr><td>3</td><td>4</td></tr></table>\
         <table><tr><td>One</td></tr><tr><td>column</td></tr></table>",
    );
    assert_eq!(book.findings(), []);
    let old = epub2().page(
        "<table><tr><td scope=\"row\">A</td><td>1</td></tr>\
         <tr><td scope=\"row\">B</td><td>2</td></tr></table>",
    );
    assert_eq!(old.findings(), []);
}

#[test]
fn epub_a11y_accepts_parts_in_other_languages() {
    let book = epub3().page(
        "<p><span lang=\"zh-Hant-TW\" xml:lang=\"zh-Hant-TW\">x</span> <i lang=\"\">y</i></p>\
         <h2>Two</h2><h3>Three</h3><h1>Again</h1><h2>&eacute;t&eacute;</h2>\
         <section epub:type=\"chapter\" role=\"doc-chapter\"><p><a href=\"#n\">The user guide</a></p></section>",
    );
    assert_eq!(
        book.edit(PAGE, "<html", "<!DOCTYPE html><html").findings(),
        []
    );
}

#[test]
fn epub_a11y_accepts_native_books() {
    let mut doc = titled(
        "T",
        vec![heading("one", "One"), para("Text."), image("A dot", DOT)],
    );
    for (key, value) in [
        (
            "accessibilityConformsTo",
            "EPUB Accessibility 1.1 - WCAG 2.2 Level AA",
        ),
        ("accessibilityCertifiedBy", "Ann"),
    ] {
        doc.meta.insert(key, text(value));
    }
    for format in ["epub2", "epub3"] {
        assert_eq!(native(format, &doc), [], "{format}");
    }
}

#[test]
fn epub_a11y_finds_a_book_without_metadata() {
    let start = "<meta property=\"schema:accessMode\"";
    let mut book = epub3();
    let (_, package) = &mut book.0[1];
    let end = package.find("</metadata>").unwrap();
    package.replace_range(package.find(start).unwrap()..end, "");
    assert_eq!(
        book.ids(),
        [
            "epub-a11y-access-mode",
            "epub-a11y-accessibility-feature",
            "epub-a11y-accessibility-hazard",
            "epub-a11y-access-mode-sufficient",
            "epub-a11y-accessibility-summary",
            "epub-a11y-conforms-to",
        ]
    );
}

#[test]
fn epub_a11y_finds_values_outside_the_vocabulary() {
    let meta = "<meta property=\"schema:accessibilityHazard\">none</meta>";
    let book = epub3()
        .edit(PACKAGE, ">tableOfContents<", ">toc<")
        .edit(
            PACKAGE,
            meta,
            &format!("{meta}{}", meta.replace("none", "sound")),
        )
        .edit(
            PACKAGE,
            "Sufficient\">textual",
            "Sufficient\">textual, smell",
        );
    let messages: Vec<_> = book.findings().into_iter().map(|f| f.message).collect();
    assert_eq!(
        messages,
        [
            "The `schema:accessibilityFeature` has the unknown value \"toc\".",
            "The `schema:accessibilityHazard` has another value next to \"none\".",
            "The `schema:accessModeSufficient` has the unknown value \"smell\".",
        ]
    );
}

#[test]
fn epub_a11y_finds_incorrect_conformance_claims() {
    let claim = "EPUB Accessibility 1.1 - WCAG 2.2 Level AA";
    for (value, ids) in [
        ("EPUB Accessibility 1.2 - WCAG 3.0 Level AAA", &[][..]),
        (
            "EPUB Accessibility 1.0 - WCAG 2.2 Level AA",
            &["epub-a11y-conformance-claim"],
        ),
        (
            "EPUB Accessibility 1.1 - WCAG 2.2 Level B",
            &["epub-a11y-conformance-claim"],
        ),
        (
            "epub accessibility 1.1 AA",
            &["epub-a11y-conformance-claim"],
        ),
        ("none", &["epub-a11y-conforms-to"]),
        (
            "http://www.idpf.org/epub/a11y/accessibility-20170105.html#wcag-aa",
            &["epub-a11y-conforms-to"],
        ),
    ] {
        assert_eq!(epub3().edit(PACKAGE, claim, value).ids(), ids, "{value}");
    }
}

#[test]
fn epub_a11y_finds_images_without_a_description() {
    let book = epub3().page(
        "<p><img src=\"a.png\"/><img src=\"b.png\" alt=\" \"/><span role=\"img\" id=\"s\">x</span>\
         <a href=\"c.xhtml\"><img src=\"c.png\" alt=\"\"/></a></p>",
    );
    let messages: Vec<_> = book.findings().into_iter().map(|f| f.message).collect();
    assert_eq!(
        messages,
        [
            "The image \"a.png\" has no text alternative.",
            "The image \"b.png\" has an `alt` with no text.",
            "The image \"s\" has no text alternative.",
            "The link to \"c.xhtml\" has no text.",
        ]
    );
}

#[test]
fn epub_a11y_finds_problems_in_headings_tables_and_links() {
    let book = epub3().page(
        "<h3>Deep   and\nwide</h3><h4> </h4>\
         <table><tr><td>Name</td><td>Age</td></tr><tr><td>Ann</td><td>7</td></tr></table>\
         <p><a href=\"x\">Read more...</a> <a href=\"y\" aria-label=\"The guide\">here</a></p>",
    );
    let findings = book.findings();
    let messages: Vec<_> = findings.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "The heading \"Deep and wide\" has the level 3 after a heading of the level 1.",
            "A heading of level 4 has no text.",
            "The table that starts with \"Name Age Ann 7\" has no header cell.",
            "The text of a link is only \"Read more...\".",
        ]
    );
    assert!(findings.iter().all(|f| f.part == PAGE));
}

#[test]
fn epub_a11y_finds_page_breaks_that_the_page_list_lacks() {
    let book = with_pages(epub3()).edit(NAV, "#p2", "#p3");
    let findings = book.findings();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule, Rule::PageList);
    assert_eq!(findings[0].part, PAGE);
    assert_eq!(
        findings[0].message,
        "The page list has no link to the page break \"p2\"."
    );

    let ncx = epub2()
        .page("<p role=\"doc-pagebreak\" id=\"p1\">1</p>")
        .edit(
            NCX,
            "</ncx>",
            "<pageList><pageTarget><content src=\"text/one%20page.xhtml#p1\"/></pageTarget></pageList></ncx>",
        );
    assert_eq!(ncx.ids(), ["epub-a11y-page-source"]);
}

#[test]
fn epub_a11y_finds_languages_that_are_wrong_or_absent() {
    let both = " lang=\"en\" xml:lang=\"en\"";
    for (new, ids) in [
        (" xml:lang=\"en\"", &[][..]),
        ("", &["epub-a11y-page-language"]),
        (" lang=\"en\" xml:lang=\"fr\"", &["epub-a11y-page-language"]),
        (" lang=\"english language\"", &["epub-a11y-page-language"]),
    ] {
        assert_eq!(epub3().edit(PAGE, both, new).ids(), ids, "{new}");
    }
}

#[test]
fn epub_a11y_reads_each_page_of_a_native_book() {
    let mut doc = titled(
        "T",
        vec![
            heading("one", "One"),
            image("", DOT),
            Block::header(3, Attr::default(), vec![Inline::Str("Deep".into())]),
        ],
    );
    doc.meta.insert("accessibilitySummary", text("Mine."));
    for format in ["epub2", "epub3"] {
        let ids: Vec<_> = native(format, &doc).iter().map(|f| f.rule.id()).collect();
        assert_eq!(
            ids,
            ["epub-a11y-conforms-to", "epub-a11y-heading-order"],
            "{format}"
        );
    }
}

/// Each rule finds the problem that the test plants, and no other rule does.
#[test]
fn epub_a11y_each_rule_finds_a_planted_problem() {
    let drop = |name: &str, text: &str| epub3().edit(name, text, "");
    let meta = |property: &str, value: &str| {
        drop(
            PACKAGE,
            &format!("<meta property=\"{property}\">{value}</meta>"),
        )
    };
    let ops = "xmlns:epub=\"http://www.idpf.org/2007/ops\"";
    for rule in Rule::ALL {
        let book = match rule {
            Rule::PackageLanguage => drop(PACKAGE, "<dc:language>en</dc:language>"),
            Rule::MetadataLanguage => drop(PACKAGE, " xml:lang=\"en\""),
            Rule::PublicationTitle => epub3().edit(PACKAGE, ">Book<", "> <"),
            Rule::AccessMode => meta("schema:accessMode", "textual"),
            Rule::AccessibilityFeature => meta("schema:accessibilityFeature", "tableOfContents"),
            Rule::AccessibilityHazard => meta("schema:accessibilityHazard", "none"),
            Rule::AccessModeSufficient => meta("schema:accessModeSufficient", "textual"),
            Rule::AccessibilitySummary => {
                meta("schema:accessibilitySummary", "The book has text only.")
            }
            Rule::MetadataValue => {
                epub3().edit(PACKAGE, "accessMode\">textual", "accessMode\">text")
            }
            Rule::ConformsTo => epub3().edit(PACKAGE, "EPUB Accessibility 1.1 - ", ""),
            Rule::ConformanceClaim => epub3().edit(PACKAGE, "Level AA", "Level aa"),
            Rule::CertifiedBy => epub3().edit(PACKAGE, "a11y:certifiedBy", "a11y:certifierReport"),
            Rule::TableOfContents => epub3().edit(NAV, "\"toc\"", "\"loi\""),
            Rule::Landmarks => epub3().edit(NAV, "\"landmarks\"", "\"loi\""),
            Rule::PageList => with_pages(epub3()).edit(NAV, "\"page-list\"", "\"loi\""),
            Rule::PageSource => with_pages(epub3()).edit(PACKAGE, "pageBreakSource", "source"),
            Rule::PageBreakLabel => with_pages(epub3()).edit(PAGE, " aria-label=\"1\"", ""),
            Rule::Unreadable => epub3().page("<p>Text.<br></p>"),
            Rule::PageTitle => epub3().edit(PAGE, "<title>One</title>", "<title/>"),
            Rule::PageLanguage => epub3().edit(PAGE, "xml:lang=\"en\"", "xml:lang=\"de\""),
            Rule::PartLanguage => epub3()
                .page("<p lang=\"french\">Texte 1</p>")
                .edit(PAGE, "french", "f"),
            Rule::ImageAlt => epub3().page("<p><img src=\"a.png\"/></p>"),
            Rule::HeadingOrder => epub3().page("<h4>Deep</h4>"),
            Rule::EmptyHeading => epub3().page("<h2><b/></h2>"),
            Rule::TableHeader => {
                epub3().page("<table><tr><td>1</td><td>2</td></tr><tr><td>3</td></tr></table>")
            }
            Rule::HeaderScope => {
                epub3().page("<table><tr><th scope=\"column\">1</th><td>2</td></tr></table>")
            }
            Rule::LinkText => epub3().page("<p><a href=\"#x\"><b> </b></a></p>"),
            Rule::GenericLinkText => epub3().page("<p><a href=\"#x\">Click <b>here</b></a></p>"),
            Rule::StructureRole => {
                epub3().page("<section epub:type=\"chapter\"><p>x</p></section>")
            }
        };
        assert!(book.0[3].1.contains(ops));
        assert_eq!(book.ids(), [rule.id()]);
    }
}

#[test]
fn epub_a11y_rules_have_stable_identifiers_and_texts() {
    let mut ids: Vec<_> = Rule::ALL.iter().map(|rule| rule.id()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), Rule::ALL.len());
    for rule in Rule::ALL {
        assert!(rule.id().starts_with("epub-a11y-"));
        for text in [rule.summary(), rule.help()] {
            assert!(text.ends_with('.'), "{text}");
        }
        assert!(
            ["WCAG ", "EPUB "]
                .iter()
                .any(|s| rule.criterion().starts_with(s))
        );
    }
}

#[test]
fn epub_a11y_findings_give_sarif_results() {
    let book = epub3().page("<h2>Two</h2><p><img src=\"a.png\"/></p>");
    let diagnostics: Vec<Diagnostic> = book.findings().into_iter().map(Into::into).collect();
    assert_eq!(diagnostics[0].severity, Severity::Error);
    assert_eq!(
        diagnostics[0].message,
        "OPS/text/one page.xhtml: The image \"a.png\" has no text alternative."
    );
    let sarif = weavon_core::render_sarif(&diagnostics, &SourceMap::default(), "1.0.0");
    let log: serde_json::Value = serde_json::from_str(&sarif).unwrap();
    let result = &log["runs"][0]["results"][0];
    assert_eq!(result["ruleId"], "epub-a11y-image-alt");
    assert_eq!(result["level"], "error");
    let help = result["properties"]["help"].as_str().unwrap();
    assert!(help.ends_with("(WCAG 1.1.1)"), "{help}");
}

#[test]
fn epub_a11y_check_has_bounds() {
    let mut context = Context::pure();
    assert!(check(b"PK", &mut context).is_err());

    let images = "<img src=\"a.png\"/>".repeat(1500);
    let book = epub3().page(&format!("<p>{images}</p>"));
    assert_eq!(book.findings().len(), 1000);

    let deep = |depth: usize| "<div>".repeat(depth) + "x" + &"</div>".repeat(depth);
    let limit = context.limits.max_nesting_depth;
    assert_eq!(epub3().page(&deep(limit - 10)).findings(), []);
    let too_deep = epub3().page(&deep(limit + 10));
    assert_eq!(too_deep.ids(), ["epub-a11y-unreadable-file"]);

    let twice = epub3().edit(PACKAGE, "<spine>", "<spine><itemref idref=\"one\"/>");
    assert_eq!(twice.page("<h3>x</h3>").ids(), ["epub-a11y-heading-order"]);
    let missing = epub3().edit(PACKAGE, "one%20page", "two");
    assert_eq!(missing.ids(), ["epub-a11y-unreadable-file"]);
}

#[test]
fn epub_a11y_metadata_describes_the_content() {
    let plain = titled("T", vec![heading("one", "One"), para("Text.")]);
    assert_eq!(
        metadata("epub3", &plain),
        [
            "<meta property=\"schema:accessMode\">textual</meta>",
            "<meta property=\"schema:accessModeSufficient\">textual</meta>",
            "<meta property=\"schema:accessibilityFeature\">readingOrder</meta>",
            "<meta property=\"schema:accessibilityFeature\">structuralNavigation</meta>",
            "<meta property=\"schema:accessibilityFeature\">tableOfContents</meta>",
            "<meta property=\"schema:accessibilityHazard\">none</meta>",
            "<meta property=\"schema:accessibilitySummary\" xml:lang=\"en\">This publication has a \
             table of contents and a logical reading order. No evaluation for conformance to EPUB \
             Accessibility is on record.</meta>",
        ]
    );

    let mut doc = plain.clone();
    doc.blocks.extend([image("A dot", DOT), image("", PIXEL)]);
    let lines = metadata("epub2", &doc).join("\n");
    for line in [
        "<meta name=\"schema:accessMode\" content=\"visual\" />",
        "<meta name=\"schema:accessModeSufficient\" content=\"textual,visual\" />",
        "<meta name=\"schema:accessibilityHazard\" content=\"unknown\" />",
    ] {
        assert!(lines.contains(line), "{lines}");
    }
    for absent in [
        "content=\"alternativeText\"",
        "Sufficient\" content=\"textual\"",
    ] {
        assert!(!lines.contains(absent), "{lines}");
    }

    for (key, value) in [
        ("accessModes", MetaValue::MetaList(vec![text("tactile")])),
        ("accessibilityHazards", text("flashing")),
        ("accessibilitySummary", text("Mine.")),
        (
            "accessibilityConformsTo",
            text("EPUB Accessibility 1.1 - WCAG 2.2 Level AA"),
        ),
        ("accessibilityCertifiedBy", text("Ann")),
    ] {
        doc.meta.insert(key, value);
    }
    let lines = metadata("epub3", &doc).join("\n");
    for line in [
        "\"schema:accessMode\">tactile<",
        "\"schema:accessibilityHazard\">flashing<",
        "\"schema:accessibilitySummary\">Mine.<",
        "\"dcterms:conformsTo\" id=\"epub-conformance\">EPUB Accessibility 1.1 - WCAG 2.2 Level AA<",
        "refines=\"#epub-conformance\" property=\"a11y:certifiedBy\">Ann<",
    ] {
        assert!(lines.contains(line), "{lines}");
    }
    assert!(!lines.contains(">textual<"), "{lines}");
}
