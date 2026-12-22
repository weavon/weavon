//! Compat mode output that equals the output of the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> program.

use weavon_ast::{Attr, Block, Inline, MathType, Meta, MetaValue, Pandoc, Target};
use weavon_core::{CompatMode, WriterOptions};

use super::native_tests::{Book, heading, para, titled, write_with};

fn text(value: &str) -> MetaValue {
    MetaValue::MetaString(value.into())
}

fn list(values: &[MetaValue]) -> MetaValue {
    MetaValue::MetaList(values.to_vec())
}

fn map(entries: &[(&str, &str)]) -> MetaValue {
    let mut map = Meta::default();
    for (key, value) in entries {
        map.insert(*key, text(value));
    }
    MetaValue::MetaMap(map.0)
}

fn note(value: &str) -> Inline {
    Inline::Note(vec![para(value)])
}

fn compat(format: &str, options: WriterOptions, doc: &Pandoc) -> Book {
    let mode = CompatMode::Pandoc3_14;
    write_with(format, options, doc, mode, Some("en_US.UTF-8"), None)
}

fn prefix_options() -> WriterOptions {
    let mut options = WriterOptions::default();
    options.identifier_prefix = "p-".into();
    options
}

/// Returns the lines of the package metadata without the title, the date and
/// the generated identifier.
fn metadata(package: &str) -> Vec<&str> {
    package
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("<dc:") || line.starts_with("<meta "))
        .filter(|line| {
            !["<dc:date", "\"dcterms:modified\""]
                .iter()
                .any(|key| line.contains(key))
        })
        .collect()
}

#[test]
fn writes_the_package_metadata_in_the_order_of_pandoc() {
    let mut doc = titled("T", vec![para("Text.")]);
    for (key, value) in [
        (
            "identifier",
            list(&[
                map(&[("scheme", "DOI"), ("text", "x")]),
                map(&[("scheme", "Other"), ("text", "y")]),
            ]),
        ),
        ("author", list(&[text("Ann"), map(&[("name", "Bob")])])),
        (
            "creator",
            list(&[
                map(&[("text", "C"), ("role", "Editor")]),
                map(&[("text", "D"), ("role", "zz")]),
                map(&[("text", "E"), ("role", "wit")]),
            ]),
        ),
        (
            "subject",
            map(&[("text", "s"), ("authority", "LCSH"), ("term", "1")]),
        ),
        ("belongs-to-collection", text("Set")),
        ("collection-type", text("set")),
        ("group-position", text("2")),
        ("ibooks", map(&[("version", "1")])),
        ("accessModes", list(&[text("visual"), text("textual")])),
        ("accessModeSufficient", text("visual")),
        ("accessibilityFeatures", list(&[])),
        ("accessibilitySummary", text("Good")),
    ] {
        doc.meta.insert(key, value);
    }
    let modern = compat("epub3", WriterOptions::default(), &doc).part("content.opf");
    let relator = "property=\"role\" scheme=\"marc:relators\"";
    assert_eq!(
        metadata(&modern),
        [
            "<dc:identifier id=\"epub-id-1\">x</dc:identifier>",
            "<meta refines=\"#epub-id-1\" property=\"identifier-type\" scheme=\"onix:codelist5\">06</meta>",
            "<dc:identifier id=\"epub-id-2\">y</dc:identifier>",
            "<meta refines=\"#epub-id-2\" property=\"identifier-type\" scheme=\"onix:codelist5\">01</meta>",
            "<dc:title id=\"epub-title-1\">T</dc:title>",
            "<dc:language>en-US</dc:language>",
            "<meta property=\"ibooks:version\">1</meta>",
            "<dc:creator id=\"epub-creator-1\">Ann</dc:creator>",
            &format!("<meta refines=\"#epub-creator-1\" {relator}>aut</meta>"),
            "<dc:creator id=\"epub-creator-2\">C</dc:creator>",
            &format!("<meta refines=\"#epub-creator-2\" {relator}>edt</meta>"),
            "<dc:creator id=\"epub-creator-3\">D</dc:creator>",
            "<dc:creator id=\"epub-creator-4\">E</dc:creator>",
            &format!("<meta refines=\"#epub-creator-4\" {relator}>wit</meta>"),
            "<dc:subject id=\"subject-1\">s</dc:subject>",
            "<meta refines=\"#subject-1\" property=\"authority\">LCSH</meta>",
            "<meta refines=\"#subject-1\" property=\"term\">1</meta>",
            "<meta property=\"belongs-to-collection\" id=\"epub-collection-1\">Set</meta>",
            "<meta refines=\"#epub-collection-1\" property=\"collection-type\">series</meta>",
            "<meta refines=\"#epub-collection-1\" property=\"group-position\">2</meta>",
            "<meta property=\"schema:accessMode\">visual</meta>",
            "<meta property=\"schema:accessMode\">textual</meta>",
            "<meta property=\"schema:accessModeSufficient\">textual</meta>",
            "<meta property=\"schema:accessibilityHazard\">none</meta>",
            "<meta property=\"schema:accessibilitySummary\">Good</meta>",
        ]
    );

    let old = compat("epub2", WriterOptions::default(), &doc).part("content.opf");
    assert_eq!(
        metadata(&old),
        [
            "<dc:identifier id=\"epub-id-1\" opf:scheme=\"DOI\">x</dc:identifier>",
            "<dc:identifier id=\"epub-id-2\" opf:scheme=\"Other\">y</dc:identifier>",
            "<dc:title id=\"epub-title-1\">T</dc:title>",
            "<dc:language>en-US</dc:language>",
            "<meta name=\"ibooks:version\">1</meta>",
            "<dc:creator id=\"epub-creator-1\" opf:role=\"aut\">Ann</dc:creator>",
            "<dc:creator id=\"epub-creator-2\" opf:role=\"edt\">C</dc:creator>",
            "<dc:creator id=\"epub-creator-3\">D</dc:creator>",
            "<dc:creator id=\"epub-creator-4\" opf:role=\"wit\">E</dc:creator>",
            "<dc:subject id=\"subject-1\">s</dc:subject>",
            "<meta name=\"belongs-to-collection\" id=\"epub-collection-1\">Set</meta>",
            "<meta refines=\"#epub-collection-1\" name=\"collection-type\">series</meta>",
            "<meta refines=\"#epub-collection-1\" name=\"group-position\">2</meta>",
        ]
    );
}

#[test]
fn takes_the_book_title_from_text_and_main_titles() {
    let main = map(&[("type", "main"), ("text", "Main")]);
    let subtitle = map(&[("type", "subtitle"), ("text", "Sub")]);
    // The title, the book title, and the heading before the first text.
    for (value, title, first_heading) in [
        (list(&[text("A"), text("B")]), "AB", "AB"),
        (list(&[text("A"), main.clone()]), "AMain", "AMain"),
        (list(&[subtitle.clone(), main]), "Main", "Main"),
        (subtitle, "Sub", ""),
    ] {
        let mut doc = titled("", vec![para("Text.")]);
        doc.meta.insert("title", value);
        let book = compat("epub3", WriterOptions::default(), &doc);
        let page = book.part("text/title_page.xhtml");
        assert!(page.contains(&format!("<title>{title}</title>")), "{page}");
        let chapter = book.part("text/ch001.xhtml");
        let heading = format!("<h1 class=\"unnumbered\">{first_heading}</h1>");
        assert!(chapter.contains(&heading), "{chapter}");
    }
}

#[test]
fn numbers_the_title_page_notes_by_field_name() {
    let mut doc = titled("", vec![heading("one", "One")]);
    for (key, value, content) in [("title", "A", "n"), ("abstract", "R", "j")] {
        let inlines = vec![Inline::Str(value.into()), note(content)];
        doc.meta.insert(key, MetaValue::MetaInlines(inlines));
    }
    doc.meta.insert("abstract-title", text("Kurz"));
    let options = prefix_options();
    let page = compat("epub2", options, &doc).part("text/title_page.xhtml");
    for part in [
        "<h1 class=\"title\">A<a href=\"#p-fn2\" class=\"footnote-ref\" id=\"p-fnref2\">2</a></h1>",
        "R<a href=\"#p-fn1\" class=\"footnote-ref\" id=\"p-fnref1\">1</a>",
        "<div class=\"abstract-title\">Kurz</div>",
    ] {
        assert!(page.contains(part), "{page}");
    }
    assert!(!page.contains("class=\"footnotes"), "{page}");
}

#[test]
fn links_to_identifiers_without_the_prefix() {
    let link = Inline::link(
        Attr::default(),
        vec![Inline::Str("two".into())],
        Target::new("#two", ""),
    );
    let doc = titled(
        "T",
        vec![
            heading("one", "One"),
            Block::Para(vec![link]),
            heading("two", "Two"),
        ],
    );
    let options = prefix_options();
    let book = compat("epub3", options.clone(), &doc);
    assert!(
        book.part("text/ch001.xhtml")
            .contains("<a href=\"ch002.xhtml#two\">")
    );
    assert!(book.part("nav.xhtml").contains("text/ch002.xhtml#two\""));
    assert!(book.part("text/ch002.xhtml").contains("id=\"p-two\""));

    let native = write_with("epub3", options, &doc, CompatMode::Native, None, None);
    assert!(
        native
            .part("text/ch001.xhtml")
            .contains("<a href=\"ch002.xhtml#p-two\">")
    );
    assert!(
        native
            .part("nav.xhtml")
            .contains("text/ch002.xhtml#p-two\"")
    );
}

#[test]
fn sets_the_direction_and_the_citation_css_on_the_pages_that_pandoc_sets() {
    let refs = Block::div(
        Attr::new("refs", vec!["csl-bib-body".into()], Vec::new()),
        vec![para("Source.")],
    );
    let mut doc = titled(
        "T",
        vec![heading("one", "One"), heading("two", "Two"), refs],
    );
    doc.meta.insert("dir", text("rtl"));
    let book = compat("epub3", WriterOptions::default(), &doc);
    assert!(book.part("text/title_page.xhtml").contains(" dir=\"rtl\">"));
    let css = "div.csl-bib-body";
    for (part, has_css) in [("text/ch001.xhtml", false), ("text/ch002.xhtml", true)] {
        let page = book.part(part);
        assert!(!page.contains("dir=\"rtl\""), "{page}");
        assert_eq!(page.contains(css), has_css, "{page}");
    }
}

#[test]
fn marks_math_on_the_title_page_and_keeps_a_heading_line_break() {
    let math = Inline::Math(MathType::InlineMath, "x".into());
    let mut doc = titled("", Vec::new());
    doc.meta.insert("title", MetaValue::MetaInlines(vec![math]));
    let broken = vec![Inline::Str("Two".into()), Inline::LineBreak];
    doc.blocks.push(Block::header(1, Attr::default(), broken));
    let book = compat("epub3", WriterOptions::default(), &doc);
    assert!(book.part("content.opf").contains(
        "href=\"text/title_page.xhtml\" media-type=\"application/xhtml+xml\" properties=\"mathml\""
    ));
    let nav = book.part("nav.xhtml");
    assert!(nav.contains("Two<br />\n</a>"), "{nav}");
}

#[test]
fn names_only_media_types_and_gives_an_unmeasured_cover_no_size() {
    let image = |url: &str| {
        Block::Para(vec![Inline::image(
            Attr::default(),
            Vec::new(),
            Target::new(url, ""),
        )])
    };
    let mut doc = titled(
        "T",
        vec![
            image("data:application/pdf;base64,eA=="),
            image("data:image/gif;base64,eA=="),
        ],
    );
    doc.meta
        .insert("cover-image", text("data:image/tiff;base64,eA=="));
    let book = compat("epub3", WriterOptions::default(), &doc);
    let package = book.part("content.opf");
    for file in [
        "media/file0.pdf\" media-type=\"application/octet-stream\"",
        "media/file1.gif\" media-type=\"image/gif\"",
    ] {
        assert!(package.contains(file), "{package}");
    }
    let cover = book.part("text/cover.xhtml");
    assert!(cover.contains("viewBox=\"0 0 0 0\""), "{cover}");
}
