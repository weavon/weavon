//! Native books that EPUBCheck accepts for sources that a web page permits.
//! `tools/epubcheck_matrix.py` proves the same with the EPUBCheck program.

use weavon_archive::xml::{self, XmlLimits, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::{Attr, Block, Caption, Format, Inline, MathType, MetaValue, Pandoc, Target};
use weavon_core::{CompatMode, Context, HtmlMathMethod, LogMessage, PureHost, WriterOptions};

use super::native_tests::{Book, heading, para, titled};

struct Source {
    doc: Pandoc,
    options: WriterOptions,
    context: Context,
}

impl Source {
    fn new(blocks: Vec<Block>) -> Self {
        let mut host = PureHost::default();
        for (name, bytes) in [
            ("pic.png", &b"\x89PNG\r\n\x1a\n"[..]),
            ("my (1).png", b"\x89PNG\r\n\x1a\n"),
            ("\u{fffd}.png", b"\x89PNG\r\n\x1a\n"),
            ("film.mp4", b"\0\0\0\x18ftypmp42"),
            ("scan.bmp", b"BM"),
            ("face.ttf", b"\0\x01\0\0"),
            ("2 Face.otf", b"OTTO"),
            ("base.css", b"h1 { color: red }"),
            (
                "book.css",
                b"@import 'base.css' print;\n@font-face { src: url(\"../fonts/2 Face.otf\") }\n\
                  p { background: url(pic.png) } q { background: url(gone.png) }\n/* url(x) */",
            ),
            (
                "quotes.css",
                br#"b { content: "a\"b"; background: url(pic.png); font-family: "Serif"; }
i { content: 'a\'b\\'; background: url(my\ \(1\).png) }
.a\"b { background: url('my \28 1\29.png') }
u { mask: url('data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"/>') }
s { mask: url( #a ) }
h1 { mask: url('DATA:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"/>') }
q { background: url(\0 .png) }"#,
            ),
        ] {
            host.files.insert(name.into(), bytes.to_vec());
        }
        let mut context = Context::new(Box::new(host));
        context.set_compat_mode(CompatMode::Native);
        let mut options = WriterOptions::default();
        options.native_features = true;
        Self {
            doc: titled("Test", blocks),
            options,
            context,
        }
    }

    fn write(&mut self, format: &str) -> Book {
        let zip = super::writer(format)
            .unwrap()
            .write(&self.doc, &self.options, &mut self.context)
            .unwrap()
            .into_bytes();
        Book { zip }
    }

    fn warnings(&self) -> Vec<&str> {
        self.context
            .log()
            .iter()
            .filter_map(|message| match message {
                LogMessage::CouldNotFetchResource(source, _) => Some(source.as_str()),
                _ => None,
            })
            .collect()
    }
}

fn raw(html: &str) -> Block {
    Block::raw_block(Format::new("html"), html.into())
}

fn body(page: &str) -> &str {
    let start = page.find("</h1>").unwrap() + 5;
    page[start..page.find("</body>").unwrap()].trim()
}

fn chapter(format: &str, html: &str) -> String {
    let book = Source::new(vec![heading("one", "One"), raw(html)]).write(format);
    let page = book.part("text/ch001.xhtml");
    let end = if format == "epub2" {
        "</div>"
    } else {
        "</section>"
    };
    body(&page).strip_suffix(end).unwrap().trim().to_owned()
}

#[test]
fn raw_html_becomes_xhtml() {
    for (html, xhtml) in [
        ("<p>a<br>b<hr>", "<p>a<br />b</p><hr />"),
        ("<UL><LI>a<li>b</UL>", "<ul><li>a</li><li>b</li></ul>"),
        ("a</b></i> &copy;&foo; <", "a ©&amp;foo; &lt;"),
        ("<b><i>x</b></i>", "<b><i>x</i></b>"),
        (
            "<input type=checkbox checked>",
            "<input type=\"checkbox\" checked=\"\" />",
        ),
        ("<!-- a -- b --->", "<!-- a - - b - -->"),
        ("<?php x ?><!DOCTYPE html>t", "t"),
        (
            "<ul>a<ul><li>b</ul></ul>",
            "<ul><li>a<ul><li>b</li></ul></li></ul>",
        ),
        (
            "<table><td>1<td>2</table>",
            "<table><tr><td>1</td><td>2</td></tr></table>",
        ),
        (
            "<b><p>x</p></b>",
            "<div style=\"font-weight: bold\"><p>x</p></div>",
        ),
        (
            "<b class=k id=i>a<p>b</p>c</b>",
            "<b class=\"k\" id=\"i\">a</b><div class=\"k\" style=\"font-weight: bold\"><p>b</p>c</div>",
        ),
        (
            "<svg viewBox='0 0 1 1'><linearGradient A:B=1 /><c:d>t</c:d></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"><linearGradient></linearGradient>t</svg>",
        ),
        (
            "<details>x</details>",
            "<details><summary>Details</summary>x</details>",
        ),
        ("<script>a < b</script>", "<script>a &lt; b</script>"),
        (
            "<font color=red>r</font><center>c</center><foo:bar>d</foo:bar>",
            "<span style=\"color: red\">r</span><div style=\"text-align: center\">c</div>d",
        ),
        (
            "<p align=center width=50% onclick=f() data-A=1 data-9=2 id=a id=b>x</p><p id=a>y</p>",
            "<p data-a=\"1\" id=\"a\" style=\"text-align: center;width: 50%\">x</p><p>y</p>",
        ),
        (
            "<svg><use xlink:href='#p'/><path id=p q:r=1 /></svg>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><use xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
             xlink:href=\"#p\" /><path id=\"p\" /></svg>",
        ),
        (
            "<svg viewBox='0 0 9 9'><svg viewBox='0 0 5 5'><rect/></svg><linearGradient ID='g'/></svg>\
             </svg><P ID=p>x</P>",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 9 9\"><svg viewBox=\"0 0 5 5\"><rect />\
             </svg><linearGradient ID=\"g\"></linearGradient></svg><p id=\"p\">x</p>",
        ),
        (
            "<iframe src='https://example.com/v' title=Clip></iframe>",
            "<a href=\"https://example.com/v\">Clip</a>",
        ),
    ] {
        assert_eq!(chapter("epub3", html), xhtml, "{html}");
    }
}

#[test]
fn epub2_has_only_xhtml_1_1() {
    for (html, xhtml) in [
        (
            "<details><summary>s</summary>t</details>",
            "<div><div>s</div>t</div>",
        ),
        (
            "<mark>m</mark>",
            "<span style=\"background-color: yellow\">m</span>",
        ),
        (
            "<label><input type=checkbox checked>x</label>",
            "\u{2611} x",
        ),
        (
            "<p role=note aria-label=n data-x=1 id='1:2'>p</p>",
            "<p id=\"id_1_3a2\">p</p>",
        ),
        (
            "<ol start=3 type=i><li>c<li>d</ol>",
            "<ol style=\"list-style-type: none\"><li>iii. c</li><li>iv. d</li></ol>",
        ),
        (
            "<ol start=5><li><img src=pic.png alt=ok></li></ol><p>After</p>",
            "<ol style=\"list-style-type: none\"><li>5. <img alt=\"ok\" src=\"../media/file0.png\" /></li></ol>\
             <p>After</p>",
        ),
        (
            "<ol start=5><li></li></ol><p>After</p>",
            "<ol style=\"list-style-type: none\"><li></li></ol><p>After</p>",
        ),
        (
            "<blockquote>q</blockquote>",
            "<blockquote><p>q</p></blockquote>",
        ),
        ("<ul></ul>", "<div></div>"),
        (
            "<table><tbody><tr><td>1</table><table><tfoot><tr><td>2</table>",
            "<table><tbody><tr><td>1</td></tr></tbody></table><table><tbody><tr><td>2</td></tr></tbody></table>",
        ),
        (
            "<img src=pic.png>",
            "<img src=\"../media/file0.png\" alt=\"\" />",
        ),
        ("<video src=film.mp4>No film</video>", "<div>No film</div>"),
    ] {
        assert_eq!(chapter("epub2", html), xhtml, "{html}");
    }
}

#[test]
fn an_empty_epub2_page_has_a_block() {
    let mut source = Source::new(Vec::new());
    let page = source.write("epub2").part("text/ch001.xhtml");
    assert!(page.contains("<div>") && page.contains("</div>"), "{page}");
}

#[test]
fn deep_raw_html_stays_well_formed() {
    let html = raw(&"<b><div>".repeat(20_000));
    let book = Source::new(vec![heading("one", "One"), html]).write("epub3");
    let mut zip = Archive::open(&book.zip, ArchiveLimits::default()).unwrap();
    let page = String::from_utf8(zip.read("EPUB/text/ch001.xhtml").unwrap().unwrap()).unwrap();
    let limits = XmlLimits {
        max_depth: 600,
        ..XmlLimits::default()
    };
    xml::parse(&page, &limits, XmlOptions::default()).unwrap();
}

#[test]
fn links_go_to_places_that_the_book_has() {
    let link = |url: &str| {
        Block::Para(vec![Inline::link(
            Attr::default(),
            vec![Inline::Str("go".into())],
            Target::new(url, ""),
        )])
    };
    let mut source = Source::new(vec![
        heading("one", "One"),
        link("#two"),
        raw("<a href='#two'>raw</a> <a href='ch002.xhtml#two'>file</a>"),
        link("other.html"),
        link("#nowhere"),
        link("file:///etc/hosts"),
        heading("two", "Two"),
    ]);
    let book = source.write("epub3");
    let page = book.part("text/ch001.xhtml");
    assert_eq!(
        page.matches("href=\"ch002.xhtml#two\"").count(),
        3,
        "{page}"
    );
    assert_eq!(page.matches("<a>go</a>").count(), 3, "{page}");
    assert_eq!(
        source.warnings(),
        ["text/other.html", "text/ch001.xhtml#nowhere"]
    );
}

#[test]
fn a_link_to_another_folder_has_a_relative_path() {
    let html = raw("<p><a href='#toc'>Back</a> <a href='#one'>up</a></p>");
    let mut source = Source::new(vec![heading("one", "One"), html]);
    let page = source.write("epub3").part("text/ch001.xhtml");
    assert!(
        page.contains("<p><a href=\"../nav.xhtml#toc\">Back</a> <a href=\"#one\">up</a></p>"),
        "{page}"
    );
    for (from, to, path) in [
        ("text/ch001.xhtml", "nav.xhtml", "../nav.xhtml"),
        ("nav.xhtml", "text/ch001.xhtml", "text/ch001.xhtml"),
        ("text/a.xhtml", "text/b.xhtml", "b.xhtml"),
        ("a.xhtml", "b.xhtml", "b.xhtml"),
        ("a/b/c.xhtml", "d.xhtml", "../../d.xhtml"),
        ("a/b/c.xhtml", "a/d/e/f.xhtml", "../d/e/f.xhtml"),
        ("ab/c.xhtml", "a/c.xhtml", "../a/c.xhtml"),
    ] {
        assert_eq!(super::path::relative(from, to), path, "{from} {to}");
    }
}

#[test]
fn a_stylesheet_keeps_its_strings() {
    let mut source = Source::new(vec![heading("one", "One")]);
    source
        .doc
        .meta
        .insert("css", MetaValue::MetaString("quotes.css".into()));
    let book = source.write("epub3");
    let mut zip = Archive::open(&book.zip, ArchiveLimits::default()).unwrap();
    let css = zip.read("EPUB/styles/stylesheet1.css").unwrap().unwrap();
    assert_eq!(
        String::from_utf8(css).unwrap(),
        r#"b { content: "a\"b"; background: url("../media/file0.png"); font-family: "Serif"; }
i { content: 'a\'b\\'; background: url("../media/file1.png") }
.a\"b { background: url("../media/file1.png") }
u { mask: url('data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"/>') }
s { mask: url( #a ) }
h1 { mask: url('DATA:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"/>') }
q { background: url("../media/file2.png") }"#
    );
    assert!(source.warnings().is_empty());
}

#[test]
fn identifiers_and_their_links_change_together() {
    let mut source = Source::new(vec![
        heading("a:b", "One"),
        Block::Para(vec![Inline::link(
            Attr::default(),
            vec![Inline::Str("up".into())],
            Target::new("#a:b", ""),
        )]),
    ]);
    let book = source.write("epub2");
    let page = book.part("text/ch001.xhtml");
    assert!(page.contains("id=\"a_3ab\""), "{page}");
    assert!(page.contains("href=\"ch001.xhtml#a_3ab\""), "{page}");
    assert!(book.part("nav.xhtml").contains("text/ch001.xhtml#a_3ab\""));
    assert!(book.part("toc.ncx").contains("text/ch001.xhtml#a_3ab\""));
    assert!(source.warnings().is_empty());
}

#[test]
fn a_missing_image_leaves_its_description() {
    let image = || {
        Inline::image(
            Attr::default(),
            vec![Inline::Str("Chart".into())],
            Target::new("gone.png", ""),
        )
    };
    let mut source = Source::new(vec![
        heading("one", "One"),
        Block::Para(vec![Inline::Str("See".into()), Inline::Space, image()]),
        raw("<figure><img src=gone.png alt=Bars><figcaption>Sales</figcaption></figure>"),
    ]);
    let page = source.write("epub3").part("text/ch001.xhtml");
    assert!(page.contains("<p>See Chart</p>"), "{page}");
    assert!(
        page.contains("<figure>Bars<figcaption>Sales</figcaption></figure>"),
        "{page}"
    );
    assert!(!page.contains("gone.png"), "{page}");
    assert_eq!(source.warnings(), ["gone.png"]);
}

/// Returns the text of the first figure of a page. The mark `|` is the start
/// of the caption.
fn figure_text(page: &str) -> String {
    let start = page
        .find("<figure")
        .or_else(|| page.find("<div class=\"float\""));
    let figure = &page[start.unwrap()..page.find("<p>End.</p>").unwrap()];
    let mut text = String::new();
    for part in figure.split('<') {
        let (tag, after) = part.split_once('>').unwrap_or(("", part));
        if tag.starts_with("div class=\"figcaption") || tag.starts_with("figcaption") {
            text.push('|');
        }
        text.push_str(after);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn words_before_the_end(page: &str) -> String {
    let (page, _) = body(page).split_once("<p>End.</p>").unwrap();
    let texts = page
        .split('<')
        .map(|part| part.split_once('>').map_or(part, |(_, text)| text));
    let text = texts.collect::<Vec<_>>().join(" ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn missing_figure(alt: Option<&str>, caption: Vec<Inline>) -> Block {
    let attributes = alt.map(|alt| ("alt".into(), alt.into()));
    let attr = Attr::new("", vec![], attributes.into_iter().collect());
    let target = Target::new("gone.png", "");
    let image = Inline::image(attr, caption.clone(), target);
    let caption = Caption {
        short: None,
        long: vec![Block::Plain(caption)],
    };
    let blocks = vec![Block::Plain(vec![image])];
    Block::Figure(Box::new((Attr::default(), caption, blocks)))
}

#[test]
fn a_figure_with_a_missing_image_shows_its_text_once() {
    let words = |text: &str| Inline::Str(text.into());
    let emphasis = vec![
        words("A"),
        Inline::Space,
        Inline::Emph(vec![words("big")]),
        Inline::Space,
        words("chart"),
    ];
    let math = Inline::Math(MathType::InlineMath, "x^2".into());
    let note = Inline::Note(vec![Block::Para(vec![words("Source.")])]);
    for format in ["epub2", "epub3"] {
        for (alt, caption, text) in [
            (None, emphasis.clone(), "|A big chart"),
            (Some("Bars"), emphasis.clone(), "Bars |A big chart"),
            (Some("A big"), emphasis.clone(), "A big |A big chart"),
            (Some(" A  big\nchart"), emphasis.clone(), "|A big chart"),
            (None, vec![words("Sales"), note.clone()], "|Sales1"),
        ] {
            let mut source = Source::new(vec![missing_figure(alt, caption), para("End.")]);
            let page = source.write(format).part("text/ch001.xhtml");
            assert_eq!(figure_text(&page), text, "{format} {alt:?}: {page}");
            assert!(!page.contains("aria-hidden"), "{format}: {page}");
        }
        let figure = missing_figure(None, vec![words("Area"), Inline::Space, math.clone()]);
        let page = Source::new(vec![figure, para("End.")])
            .write(format)
            .part("text/ch001.xhtml");
        assert_eq!(page.matches("Area").count(), 1, "{format}: {page}");
    }
}

#[test]
fn a_figure_of_raw_html_loses_no_text_of_a_missing_image() {
    for (html, text) in [
        (
            "<figure><img src=gone.png alt=A><img src=gone.png alt=B><figcaption>C</figcaption></figure>",
            "AB|C",
        ),
        (
            "<figure><img src=gone.png alt=A><img src=gone.png alt=B><figcaption>B</figcaption></figure>",
            "A|B",
        ),
        (
            "<figure><figcaption aria-hidden=true>A</figcaption><img src=gone.png alt=A></figure>",
            "|A",
        ),
        (
            "<figure><figcaption>A</figcaption><img src=gone.png alt=B></figure>",
            "|AB",
        ),
        (
            "<figure><img src=pic.png alt=A><figcaption>A</figcaption></figure>",
            "|A",
        ),
        (
            "<figure><img src=gone.png alt=A>More<figcaption>B</figcaption></figure>",
            "AMore|B",
        ),
        (
            "<figure><figure><img src=gone.png alt=A><figcaption>A</figcaption></figure>\
             <img src=gone.png alt=B><figcaption>B</figcaption></figure>",
            "|A|B",
        ),
        ("<figure><img src=gone.png alt=A></figure>", "A"),
        ("<figure><img src=gone.png alt=A>", "A"),
        ("<figure><img src=gone.png alt=A><figcaption>A", "A|A"),
        (
            "<figure><figcaption>A</figcaption> B <img src=gone.png alt=\"A B\"></figure>",
            "|A B A B",
        ),
        (
            "<figure><img src=gone.png alt=Cat><figcaption>Cat</figcaption><p>Credit: Alice</p></figure>",
            "|CatCredit: Alice",
        ),
        (
            "<figure><img src=gone.png alt=First><figcaption>First</figcaption>\
             <img src=gone.png alt=Second></figure>",
            "|FirstSecond",
        ),
        (
            "<figure><img src=gone.png alt=A><img src=gone.png alt=A><figcaption>A</figcaption></figure>",
            "|A",
        ),
        (
            "<figure><figcaption><div>A</div> B</figcaption> C <img src=gone.png alt=\"A B\"></figure>",
            "|A B C",
        ),
        (
            "<figure><div><figcaption>A</div> B <img src=gone.png alt=\"A B\"></figure>",
            "A B A B",
        ),
        (
            "<section><figure><figcaption>A</figcaption></section><p><img src=gone.png alt=A></p>",
            "|AA",
        ),
        (
            "<figure><img src=gone.png alt=\"Hello world\"><figcaption><p>Hello</p><p>world</p></figcaption></figure>",
            "|Helloworld",
        ),
        (
            "<figure><img src=gone.png alt=\"Hello world\"><figcaption>Hello<br>world</figcaption></figure>",
            "|Helloworld",
        ),
        (
            "<figure><img src=gone.png alt=\"Hello world\"><figcaption>Hel<b>lo</b> world</figcaption></figure>",
            "|Hello world",
        ),
    ] {
        let page = Source::new(vec![raw(html), para("End.")])
            .write("epub3")
            .part("text/ch001.xhtml");
        assert_eq!(figure_text(&page), text, "{html}: {page}");
        assert!(!page.contains("aria-hidden"), "{html}: {page}");
    }
}

#[test]
fn a_hidden_caption_with_other_text_does_not_replace_a_missing_image() {
    let caption = "Formula <span class=math>x</span>";
    let math = "Area <math><mi>x</mi></math>";
    for (alt, caption, text) in [
        ("B", "A", "B A"),
        (
            "Important description",
            caption,
            "Important description Formula x",
        ),
        (
            "Formula of the area",
            caption,
            "Formula of the area Formula x",
        ),
        (
            "Important description",
            math,
            "Important description Area x",
        ),
        ("Area x", math, "Area x"),
    ] {
        for (open, close) in [
            ("<figcaption aria-hidden=true>", "</figcaption></figure>"),
            ("<div class=figcaption aria-hidden=true>", "</div></figure>"),
        ] {
            let html = format!("<figure><img src=gone.png alt=\"{alt}\">{open}{caption}{close}");
            for format in ["epub2", "epub3"] {
                let page = Source::new(vec![heading("one", "One"), raw(&html), para("End.")])
                    .write(format)
                    .part("text/ch001.xhtml");
                let words = words_before_the_end(&page);
                assert_eq!(words, text, "{format} {html}: {page}");
            }
        }
    }
}

#[test]
fn a_caption_that_readers_do_not_show_does_not_replace_a_missing_image() {
    for caption in [
        "<figcaption hidden>A</figcaption>",
        "<figcaption style=\"display: none\">A</figcaption>",
        "<figcaption><span hidden>A</span></figcaption>",
        "<figcaption><span aria-hidden=true>A</span></figcaption>",
        "<div aria-hidden=true><figcaption>A</figcaption></div>",
        "<figcaption><img src=other.png alt=A hidden></figcaption>",
        "<figcaption><img src=other.png alt=A aria-hidden=true></figcaption>",
        "<figcaption><script>A</script></figcaption>",
        "<figcaption><template>A</template></figcaption>",
        "<figcaption><iframe>A</iframe></figcaption>",
    ] {
        let html = format!("<figure><img src=gone.png alt=A>{caption}</figure>");
        let page = Source::new(vec![raw(&html), para("End.")])
            .write("epub3")
            .part("text/ch001.xhtml");
        assert!(page.contains("<figure>A<"), "{html}: {page}");
    }
}

#[test]
fn the_caption_of_a_missing_image_keeps_its_attributes() {
    let caption = "id=\"fig1\" class=\"figcaption cap\" lang=\"fr\"";
    for (format, element, start, end) in [
        (
            "epub3",
            "figcaption",
            "<figcaption ",
            "</figcaption></figure>",
        ),
        ("epub2", "figcaption", "<div ", "</div></div>"),
        ("epub3", "div", "<div ", "</div></figure>"),
        ("epub2", "div", "<div ", "</div></div>"),
    ] {
        let hidden = if format == "epub3" {
            " aria-hidden=\"true\""
        } else {
            ""
        };
        for (alt, expected) in [
            ("A", format!(">{start}{caption}>A{end}")),
            ("B", format!(">B{start}{caption}{hidden}>A{end}")),
        ] {
            let html = format!(
                "<figure><img src=gone.png alt={alt}>\
                 <{element} {caption} aria-hidden=\"true\">A</{element}></figure>"
            );
            let page = Source::new(vec![raw(&html), para("End.")])
                .write(format)
                .part("text/ch001.xhtml");
            assert!(page.contains(&expected), "{format} {html}: {page}");
        }
    }
}

#[test]
fn a_figure_shows_the_formula_of_a_missing_image_once() {
    let caption = || {
        let formula = Inline::Math(MathType::InlineMath, "\\frac{\\alpha}{2}".into());
        vec![Inline::Str("Area".into()), Inline::Space, formula]
    };
    for method in [
        HtmlMathMethod::MathMl,
        HtmlMathMethod::PlainMath,
        HtmlMathMethod::MathSvg,
        HtmlMathMethod::MathJax("".into()),
        HtmlMathMethod::KaTex("".into()),
        HtmlMathMethod::GladTex,
    ] {
        for format in ["epub2", "epub3"] {
            let mut source = Source::new(vec![missing_figure(None, caption()), para("End.")]);
            source.options.html_math_method = method.clone();
            let page = source.write(format).part("text/ch001.xhtml");
            assert_eq!(
                page.matches("Area").count(),
                1,
                "{format} {method:?}: {page}"
            );
            assert!(!page.contains("aria-hidden"), "{format} {method:?}: {page}");
        }
    }
}

#[test]
fn navigation_shows_the_images_and_the_math_of_a_heading() {
    let image = Inline::image(Attr::default(), Vec::new(), Target::new("pic.png", ""));
    let math = Inline::Math(MathType::InlineMath, "x".into());
    let title = vec![image, math];
    let mut source = Source::new(vec![Block::header(
        1,
        Attr::new("h", vec![], vec![]),
        title,
    )]);
    let book = source.write("epub3");
    assert!(book.part("nav.xhtml").contains("src=\"media/file0.png\""));
    assert!(
        book.part("content.opf")
            .contains("properties=\"nav mathml\"")
    );
    let old = source.write("epub2").part("text/ch001.xhtml");
    assert!(old.contains("<svg ") && !old.contains("<math"), "{old}");
    assert!(!old.contains("aria-label"), "{old}");
}

#[test]
fn a_stylesheet_brings_its_files() {
    let mut source = Source::new(vec![heading("one", "One")]);
    source
        .doc
        .meta
        .insert("css", MetaValue::MetaString("book.css".into()));
    source.options.epub_fonts = ["face.ttf", "2 Face.otf", "face.ttf"]
        .map(Into::into)
        .to_vec();
    let book = source.write("epub3");
    let mut zip = Archive::open(&book.zip, ArchiveLimits::default()).unwrap();
    let css = zip.read("EPUB/styles/stylesheet1.css").unwrap().unwrap();
    assert_eq!(
        String::from_utf8(css).unwrap(),
        "@media print {\nh1 { color: red }\n}\n\
         @font-face { src: url(\"../fonts/2_Face.otf\") }\n\
         p { background: url(\"../media/file0.png\") } q { background: none }\n/* url(x) */"
    );
    assert_eq!(source.warnings(), ["gone.png"]);
    let package = book.part("content.opf");
    assert_eq!(package.matches("fonts/face.ttf").count(), 1, "{package}");
    assert!(
        package.contains("id=\"font_2_Face_otf\" href=\"fonts/2_Face.otf\""),
        "{package}"
    );
}

#[test]
fn an_uncommon_image_type_has_a_fallback() {
    let html = raw("<img src=scan.bmp alt=Scan>");
    let package = Source::new(vec![heading("one", "One"), html])
        .write("epub3")
        .part("content.opf");
    assert!(
        package.contains("media-type=\"image/bmp\" fallback=\"fallback\""),
        "{package}"
    );
    assert!(
        package.contains("id=\"fallback\" href=\"media/fallback.svg\""),
        "{package}"
    );
}

#[test]
fn the_package_leaves_out_metadata_that_epub_refuses() {
    let mut source = Source::new(vec![heading("one", "One")]);
    for key in ["author", "subject", "rights", "identifier"] {
        source
            .doc
            .meta
            .insert(key, MetaValue::MetaString(" ".into()));
    }
    source
        .doc
        .meta
        .insert("lang", MetaValue::MetaString("english_UK!".into()));
    let mut settings = weavon_ast::Meta::default();
    settings.insert("no such", MetaValue::MetaString("1".into()));
    settings.insert("version", MetaValue::MetaString("2".into()));
    source
        .doc
        .meta
        .insert("ibooks", MetaValue::MetaMap(settings.0));
    let package = source.write("epub3").part("content.opf");
    for absent in [
        "<dc:creator",
        "<dc:subject",
        "<dc:rights",
        "no such",
        "english",
    ] {
        assert!(!package.contains(absent), "{package}");
    }
    assert!(package.contains("urn:uuid:"), "{package}");
    assert!(
        package.contains("<dc:language>und</dc:language>"),
        "{package}"
    );
    assert!(
        package.contains("<meta property=\"ibooks:version\">2</meta>"),
        "{package}"
    );
    assert!(
        source
            .context
            .log()
            .contains(&LogMessage::InvalidLang("english_UK!".into()))
    );
}

#[test]
fn a_note_in_the_title_goes_after_the_title_page() {
    let mut source = Source::new(vec![heading("one", "One")]);
    let title = vec![Inline::Str("T".into()), Inline::Note(vec![para("Why.")])];
    source
        .doc
        .meta
        .insert("title", MetaValue::MetaInlines(title));
    let page = source.write("epub3").part("text/title_page.xhtml");
    let title = page.split("</h1>").next().unwrap();
    assert!(title.contains("href=\"#fn1\""), "{page}");
    assert!(!title.contains("Why."), "{page}");
    assert!(page.contains("id=\"fn1\">\n<p>Why.</p>"), "{page}");
}

#[test]
fn a_chapter_has_the_title_of_its_heading() {
    let mut source = Source::new(vec![para("Lead."), heading("one", "A & B")]);
    let book = source.write("epub3");
    assert!(
        book.part("text/ch001.xhtml")
            .contains("<title>Test</title>")
    );
    assert!(
        book.part("text/ch002.xhtml")
            .contains("<title>A &amp; B</title>")
    );
}

#[test]
fn language_tags_follow_bcp_47() {
    use super::writer::language_tag;
    for tag in [
        "en",
        "zh-Hant-TW",
        "de-CH-1996",
        "zh-cmn-Hans-CN",
        "sl-rozaj-biske",
        "en-u-ca-gregory",
        "x-private",
        "es-419",
    ] {
        assert!(language_tag(tag), "{tag}");
    }
    for tag in [
        "",
        "e",
        "english_UK!",
        "en-",
        "en-US-US",
        "en-US-Latn",
        "en-a",
        "12",
        "x",
    ] {
        assert!(!language_tag(tag), "{tag}");
    }
}
