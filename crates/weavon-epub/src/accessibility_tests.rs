use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc, Target};
use weavon_core::{CompatMode, Context, Diagnostic, Severity, SourceMap, WriterOptions};

use super::accessibility::{Finding, Rule, check};
use super::native_tests::{heading, para, titled, write_with};

#[derive(Clone)]
struct Files(Vec<(&'static str, String)>);

impl Files {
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

    fn messages(&self) -> Vec<String> {
        self.findings().into_iter().map(|f| f.message).collect()
    }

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

const PAGES: [&str; 5] = [
    "OPS/p0.xhtml",
    "OPS/p1.xhtml",
    "OPS/p2.xhtml",
    "OPS/p3.xhtml",
    "OPS/p4.xhtml",
];

fn nested_entities(levels: usize) -> String {
    let mut subset = "<!DOCTYPE html [<!ENTITY lol0 \"lol\">".to_owned();
    for level in 1..=levels {
        let references = format!("&lol{};", level - 1).repeat(10);
        subset += &format!("<!ENTITY lol{level} \"{references}\">");
    }
    subset + "]>"
}

fn with_entities(count: usize, levels: usize, html: &str) -> Files {
    let mut items = String::new();
    let mut spine = String::new();
    let mut book = epub3();
    for name in &PAGES[..count] {
        let id = &name[4..6];
        items += &format!(
            "<item id=\"{id}\" href=\"{id}.xhtml\" media-type=\"application/xhtml+xml\"/>"
        );
        spine += &format!("<itemref idref=\"{id}\"/>");
        let text = page("").replace("<p>Text.</p>", html);
        book.0.push((name, nested_entities(levels) + &text));
    }
    book.edit(PACKAGE, "</manifest>", &(items + "</manifest>"))
        .edit(PACKAGE, "</spine>", &(spine + "</spine>"))
}

fn check_within(book: &Files, max_input_size: u64) -> weavon_core::Result<Vec<Finding>> {
    let mut context = Context::pure();
    context.limits.max_input_size = max_input_size;
    check(&book.zip(), &mut context)
}

fn native(format: &str, doc: &Pandoc) -> Vec<Finding> {
    let options = WriterOptions::default();
    let book = write_with(format, options, doc, CompatMode::Native, None, None);
    check(&book.zip, &mut Context::pure()).unwrap()
}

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
         <section epub:type=\"chapter\" role=\"doc-chapter\"><p><a href=\"#n\">The user guide</a>\
         <a href=\"#n\" aria-labelledby=\"more\">1</a> <b id=\"more\">Part 1</b></p></section>",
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
    let error = check(&too_deep.zip(), &mut context).unwrap_err();
    assert!(error.to_string().contains("nesting"), "{error}");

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

#[test]
fn epub_a11y_reads_the_level_of_a_heading() {
    let skipped = |text: &str, level: u32, last: u32| {
        format!("The heading \"{text}\" has the level {level} after a heading of the level {last}.")
    };
    for (html, messages) in [
        (
            "<div role=\"heading\" aria-level=\"4294967295\">Big</div><h2>Next</h2>",
            vec![skipped("Big", u32::MAX, 1)],
        ),
        (
            "<div role=\"heading\" aria-level=\"0\">Zero</div><h6>Six</h6>",
            vec![skipped("Six", 6, 2)],
        ),
        (
            "<h1 role=\"heading\">One</h1><h3>Three</h3>",
            vec![skipped("Three", 3, 1)],
        ),
        (
            "<h1 role=\"heading\" aria-level=\"0\">One</h1><h3>Three</h3>",
            vec![skipped("Three", 3, 1)],
        ),
        ("<h6 aria-level=\"2\">Two</h6><h3>Three</h3>", vec![]),
        (
            "<h6 role=\"heading\" aria-level=\"2\">Two</h6><h3>Three</h3>",
            vec![],
        ),
        ("<h6 role=\"presentation\">x</h6><h2>Two</h2>", vec![]),
        ("<div role=\"heading\">Two</div><h3>Three</h3>", vec![]),
    ] {
        assert_eq!(epub3().page(html).messages(), messages, "{html}");
    }
}

#[test]
fn epub_a11y_stops_at_the_entity_limit_of_a_page() {
    let error = check_within(&with_entities(5, 7, "<p>&lol7;</p>"), 512 << 10).unwrap_err();
    assert!(error.to_string().contains("OPS/p0.xhtml"), "{error}");
    assert!(error.to_string().contains("entity expansion"), "{error}");
}

#[test]
fn epub_a11y_stops_at_the_entity_limit_of_a_book() {
    let html = "<p>&lol6;</p>";
    assert_eq!(
        check_within(&with_entities(1, 6, html), 40 << 20),
        Ok(vec![])
    );
    let error = check_within(&with_entities(5, 6, html), 40 << 20).unwrap_err();
    assert!(error.to_string().contains("OPS/p4.xhtml"), "{error}");
    assert!(error.to_string().contains("entity expansion"), "{error}");
}

#[test]
fn epub_a11y_counts_the_entities_of_each_file() {
    let references = 10 * "&lol0;".len() as u64;
    let text = "lol".len() as u64;
    let entity = (1 + 10 + 100 + 1_000) * references + 10_000 * text;
    let page = with_entities(
        2,
        4,
        "<p title=\"&lol4;\">&lol4;<b title='x'/><!-- &lol4; --><![CDATA[&lol4;]]> &amp;&#65;&eacute;</p>",
    );
    assert_eq!(check_within(&page, 4 * entity), Ok(vec![]));
    assert!(check_within(&page, 4 * entity - 1).is_err());

    let markup = with_entities(1, 4, "&row;").edit(
        PAGES[0],
        "]>",
        "<!-- <!ENTITY row \"\"> --><!ENTITY % row \"\">\
         <!ENTITY row '<p title=\"&lol4;\">&lol4;</p>'><!ENTITY row \"\">]>",
    );
    let row = "<p title=\"&lol4;\">&lol4;</p>".len() as u64;
    assert_eq!(check_within(&markup, 2 * entity + row), Ok(vec![]));
    assert!(check_within(&markup, 2 * entity + row - 1).is_err());

    let broken = with_entities(3, 4, "<p>&lol4;</p><br>");
    assert_eq!(check_within(&broken, 3 * entity).unwrap().len(), 3);
    let error = check_within(&broken, 3 * entity - 1).unwrap_err();
    assert!(error.to_string().contains("OPS/p2.xhtml"), "{error}");

    let mut package = with_entities(1, 4, "<p>&lol4;</p>").edit(PACKAGE, ">Book<", ">&lol4;<");
    package.0[1].1.insert_str(0, &nested_entities(4));
    assert_eq!(check_within(&package, 2 * entity), Ok(vec![]));
    assert!(check_within(&package, 2 * entity - 1).is_err());
}

#[test]
fn epub_a11y_reads_entities_that_never_end() {
    let mut chain =
        "<!DOCTYPE html [<!ENTITY self \"&self;\"><!ENTITY amp \"&#38;#38;\">".to_owned();
    for level in 0..20_000 {
        chain += &format!("<!ENTITY n{level} \"&n{};\">", level + 1);
    }
    chain += "]><html";
    for html in ["<p><br></p>&n0;", "<p>&self;</p>", "<p title=\"&self;\"/>"] {
        let book = epub3().page(html).edit(PAGE, "<html", &chain);
        assert_eq!(book.ids(), ["epub-a11y-unreadable-file"], "{html}");
    }
    let amp = epub3().page("<p>&amp;</p>").edit(PAGE, "<html", &chain);
    assert_eq!(amp.findings(), []);
}

#[test]
fn epub_a11y_refuses_an_external_entity_in_native_mode() {
    let book = epub3().page("<p>&x;</p>").edit(
        PAGE,
        "<html",
        "<!DOCTYPE html [<!ENTITY x SYSTEM \"x.txt\">]><html",
    );
    assert_eq!(book.ids(), ["epub-a11y-unreadable-file"]);
    let mut native = Context::pure().with_compat(CompatMode::Native);
    let error = check(&book.zip(), &mut native).unwrap_err();
    assert!(error.to_string().contains("external entity &x;"), "{error}");
}

#[test]
fn epub_a11y_reads_the_name_of_a_drawing() {
    let svg = |attributes: &str, content: &str| {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {attributes}>{content}</svg>")
    };
    let link = |content: &str| format!("<p><a href=\"x.xhtml\">{content}</a></p>");
    let empty = "The link to \"x.xhtml\" has no text.".to_owned();
    let generic = "The text of a link is only \"here\".".to_owned();
    let path = "<path d=\"M0 0\"/>";
    for (html, messages) in [
        (link(&svg("role=\"img\" aria-label=\"Home\"", path)), vec![]),
        (link(&svg("aria-label=\"Home\"", path)), vec![]),
        (link(&svg("role=\"img\"", "<title>Home</title>")), vec![]),
        (link(&svg("", "<title>Home</title>")), vec![]),
        (
            format!(
                "<h1>{}</h1>",
                svg("role=\"img\" aria-label=\"Title\"", path)
            ),
            vec![],
        ),
        (link(&svg("", path)), vec![empty.clone()]),
        (link(&svg("", "<desc>A house</desc>")), vec![empty]),
        (
            link(&svg("role=\"img\" aria-label=\"here\"", "<text>12</text>")),
            vec![generic.clone()],
        ),
        (
            link(&svg("role=\"img\"", "<title>here</title><text>12</text>")),
            vec![generic],
        ),
    ] {
        assert_eq!(epub3().page(&html).messages(), messages, "{html}");
    }
}

#[test]
fn epub_a11y_reads_the_text_that_a_label_names() {
    let link = |label: &str, content: &str| {
        format!(
            "<p id=\"here\">Full description</p><p id=\"d1\">Here</p><p id=\"none\"><b/></p>\
             <p id=\"pic\"><img src=\"b.png\" alt=\"The map\"/></p>\
             <p id=\"own\" aria-label=\"The map\"><b id=\"d2\"><i id=\"d3\">Here</i></b></p>\
             <p><a href=\"x.xhtml\" {label}>{content}</a></p>"
        )
    };
    let image = |label: &str| {
        link(
            "",
            &format!("<img src=\"a.png\" aria-labelledby=\"{label}\"/>"),
        )
    };
    let generic = "The text of a link is only \"Here\".".to_owned();
    let no_name = [
        "The image \"a.png\" has no text alternative.",
        "The link to \"x.xhtml\" has no text.",
    ];
    for (html, messages) in [
        (image("here"), vec![]),
        (image("pic"), vec![]),
        (image("none here"), vec![]),
        (image("own"), vec![]),
        (image("d1"), vec![generic.clone()]),
        (image("d2"), vec![generic.clone()]),
        (image("d3"), vec![generic.clone()]),
        (image("gone"), no_name.map(Into::into).to_vec()),
        (image("none"), no_name.map(Into::into).to_vec()),
        (link("aria-labelledby=\"here\"", "more"), vec![]),
        (link("aria-labelledby=\"d1\"", "The guide"), vec![generic]),
        (link("aria-labelledby=\"gone\"", "The guide"), vec![]),
        (
            link("aria-labelledby=\"d1 here\" aria-label=\"more\"", "x"),
            vec![],
        ),
    ] {
        assert_eq!(epub3().page(&html).messages(), messages, "{html}");
    }
}

#[test]
fn epub_a11y_reads_navigation_inside_navigation() {
    let toc = "<nav epub:type=\"toc\" role=\"doc-toc\">";
    let outer = |attributes: &str| {
        with_pages(epub3())
            .edit(NAV, "<body>", &format!("<body><nav {attributes}>"))
            .edit(NAV, "</body>", "</nav></body>")
    };
    assert_eq!(outer("aria-label=\"Navigation\"").findings(), []);
    let plain_inside = epub3().edit(NAV, toc, &format!("{toc}<nav>")).edit(
        NAV,
        "</ol></nav><nav",
        "</ol></nav></nav><nav",
    );
    assert_eq!(plain_inside.findings(), []);
    let links_in_inner_nav =
        outer("epub:type=\"toc\" role=\"doc-toc\"").edit(NAV, toc, "<nav epub:type=\"loi\">");
    assert_eq!(
        links_in_inner_nav.messages(),
        ["The book has no table of contents with links."]
    );
}

#[test]
fn epub_a11y_finds_metadata_values_with_an_unknown_detail() {
    for (property, old, new) in [
        ("accessMode", "textual", "textual/totally-invalid"),
        ("accessModeSufficient", "textual", "textual/bogus"),
        (
            "accessibilityFeature",
            "tableOfContents",
            "tableOfContents/fake",
        ),
        (
            "accessibilityFeature",
            "tableOfContents",
            "highContrastAudio/fake",
        ),
        ("accessibilityFeature", "tableOfContents", "largePrint/+18"),
        ("accessibilityFeature", "tableOfContents", "braille/"),
        ("accessibilityHazard", "none", "none/bogus"),
    ] {
        let start = format!("\"schema:{property}\">");
        let book = epub3().edit(PACKAGE, &(start.clone() + old), &(start + new));
        let message = format!("The `schema:{property}` has the unknown value \"{new}\".");
        assert_eq!(book.messages(), [message]);
    }
    for value in [
        "highContrastAudio/noBackground",
        "highContrastAudio/switchableBackground",
        "largePrint/18",
        "braille/math/grade2",
        "displayTransformability/font-size",
        "signLanguage/sgn-en-us",
    ] {
        let book = epub3().edit(PACKAGE, ">tableOfContents<", &format!(">{value}<"));
        assert_eq!(book.findings(), [], "{value}");
    }
}

#[test]
fn epub_a11y_finds_hazards_that_contradict() {
    let hazards = |values: &[&str]| {
        let meta =
            |value: &str| format!("<meta property=\"schema:accessibilityHazard\">{value}</meta>");
        let all: String = values.iter().map(|value| meta(value)).collect();
        epub3().edit(PACKAGE, &meta("none"), &all).messages()
    };
    for (first, second) in [
        ("flashing", "noFlashingHazard"),
        ("noMotionSimulationHazard", "motionSimulation"),
        ("sound", "noSoundHazard"),
        ("unknownSoundHazard", "sound"),
        ("noFlashingHazard", "unknownFlashingHazard"),
    ] {
        assert_eq!(
            hazards(&[first, second]),
            [format!(
                "The `schema:accessibilityHazard` has the values \"{first}\" and \"{second}\", which contradict each other."
            )]
        );
    }
    for alone in ["none", "unknown"] {
        assert_eq!(
            hazards(&["flashing", alone]),
            [format!(
                "The `schema:accessibilityHazard` has another value next to \"{alone}\"."
            )]
        );
    }
    let empty: [String; 0] = [];
    assert_eq!(
        hazards(&["flashing", "noSoundHazard", "unknownMotionSimulationHazard"]),
        empty
    );
}

#[test]
fn epub_a11y_reads_only_digits_in_the_versions_of_a_claim() {
    let claim = "EPUB Accessibility 1.1 - WCAG 2.2 Level AA";
    for value in [
        "EPUB Accessibility +1.+1 - WCAG +2.+0 Level AA",
        "EPUB Accessibility 1.1 - WCAG 2.+2 Level AA",
        "EPUB Accessibility 1. - WCAG 2.2 Level AA",
    ] {
        assert_eq!(
            epub3().edit(PACKAGE, claim, value).ids(),
            ["epub-a11y-conformance-claim"],
            "{value}"
        );
    }
}

#[test]
fn epub_a11y_takes_a_scope_only_on_a_header_cell() {
    let table = |scope: &str| {
        format!(
            "<table><tr><td scope=\"{scope}\">A</td><td>1</td></tr>\
             <tr><td>B</td><td>2</td></tr></table>"
        )
    };
    let both = ["epub-a11y-header-scope", "epub-a11y-table-header"];
    assert_eq!(epub3().page(&table("bogus")).ids(), both);
    assert_eq!(epub3().page(&table("row")).ids(), both);
    assert_eq!(epub2().page(&table("bogus")).ids(), both);
    assert_eq!(epub2().page(&table("ROW")).findings(), []);
}
