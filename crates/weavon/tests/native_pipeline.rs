//! End-to-end tests of the native pipeline and engines.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::sync::{Arc, Mutex};

use weavon::ast::{Block, Inline, Pandoc};
use weavon::pipeline::{PipelineOptions, convert_bytes};
use weavon::{
    CancelToken, CompatMode, Context, Error, Extension, Output, ProgressEvent, PureHost, Reader,
    ReaderOptions, Stage, default_extensions,
};

fn text(output: Output) -> String {
    String::from_utf8(output.into_bytes()).unwrap()
}

fn context(files: &[(&str, &str)]) -> Context {
    let mut host = PureHost::sandboxed();
    for (path, text) in files {
        host.files.insert((*path).into(), text.as_bytes().to_vec());
    }
    Context::new(Box::new(host))
}

const PAGE: &str = r#"<!DOCTYPE html>
<html><head><title>Rust Ownership</title><style>body{color:red}</style></head>
<body>
<nav class="menu"><a href="/">Home</a> | <a href="/blog">Blog</a> | <a href="/about">About</a></nav>
<div class="layout">
<aside class="sidebar"><h3>Related</h3><ul><li><a href="/x">Other post</a></li></ul></aside>
<article>
<h1 id="main-title" class="title">Understanding Ownership</h1>
<p>Ownership is the central idea of Rust. Each value has one owner, and the value is dropped when the owner goes out of scope. This rule removes a whole class of memory errors.</p>
<p>See the <a href="guide/borrowing.html" class="btn">borrowing guide</a> and the <span class="note">diagram</span> below.</p>
<p><img src="img/owner.png" alt="Ownership diagram"></p>
<pre><code class="language-rust">let s = String::from("hi");</code></pre>
</article>
</div>
<footer><p>Copyright 2026 Example Blog. All rights reserved. Subscribe to the newsletter.</p></footer>
<script>track();</script>
</body></html>
"#;

#[test]
fn html_main_content_becomes_clean_llm_markdown() {
    let mut options = PipelineOptions::new(CompatMode::Native, "llm-markdown");
    options.main_content = true;
    options.clean = true;
    options.base_url = Some("https://blog.example.com/posts/ownership.html".into());
    let mut context = context(&[]);
    let result = convert_bytes(PAGE.as_bytes(), None, &options, &mut context).unwrap();
    assert_eq!(result.resolved_from, "html");
    let out = text(result.output);
    assert!(out.contains("# Understanding Ownership"), "{out}");
    assert!(
        out.contains("Ownership is the central idea of Rust."),
        "{out}"
    );
    assert!(
        out.contains("[borrowing guide](https://blog.example.com/posts/guide/borrowing.html)"),
        "{out}"
    );
    assert!(
        out.contains("![Ownership diagram](https://blog.example.com/posts/img/owner.png)"),
        "{out}"
    );
    assert!(out.contains("```"), "{out}");
    for noise in [
        "Home",
        "Other post",
        "Copyright",
        "track()",
        "color:red",
        "{",
        "<span",
        "<div",
    ] {
        assert!(!out.contains(noise), "{noise} in {out}");
    }
}

#[test]
fn stdin_input_is_sniffed_in_native_mode() {
    let cases: [(&str, &str, &str); 3] = [
        (
            "<!DOCTYPE html><html><body><p>Hello <b>web</b></p></body></html>",
            "html",
            "Hello **web**",
        ),
        (
            "\\documentclass{article}\n\\begin{document}\nHello \\textbf{tex}\n\\end{document}\n",
            "latex",
            "Hello **tex**",
        ),
        (
            r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"Hello"},{"t":"Space"},{"t":"Strong","c":[{"t":"Str","c":"json"}]}]}]}"#,
            "json",
            "Hello **json**",
        ),
    ];
    for (input, format, expected) in cases {
        let options = PipelineOptions::new(CompatMode::Native, "markdown");
        let result = convert_bytes(input.as_bytes(), None, &options, &mut context(&[])).unwrap();
        assert_eq!(result.resolved_from, format);
        assert_eq!(text(result.output).trim(), expected, "{format}");
    }
    let compat = PipelineOptions::new(CompatMode::Pandoc, "markdown");
    let result = convert_bytes(cases[0].0.as_bytes(), None, &compat, &mut context(&[])).unwrap();
    assert_eq!(result.resolved_from, "markdown");
}

const BOOK: &str = "---\ntitle: Book\n---\n\n# Intro {#sec:intro}\n\n!include chapters/one.md\n\nAs @fig:plot shows, see @sec:intro and [@smith2020].\n";
const CHAPTER: &str = "---\nauthor: Ann\n---\n\n![A plot](plot.png){#fig:plot}\n\n```{.rust include-me=1}\nfn main() {}\n```\n";

fn book_options(to: &str) -> PipelineOptions {
    let mut options = PipelineOptions::new(CompatMode::Native, to);
    options.from = Some("markdown".into());
    let mut extensions = default_extensions("markdown");
    extensions.enable(Extension::XInclude);
    extensions.enable(Extension::XCrossref);
    options.reader_options.extensions = extensions;
    options
}

#[test]
fn includes_and_crossrefs_reach_html() {
    let mut context = context(&[("book/chapters/one.md", CHAPTER)]);
    let options = book_options("html");
    let result = convert_bytes(
        BOOK.as_bytes(),
        Some("book/main.md"),
        &options,
        &mut context,
    )
    .unwrap();
    assert_eq!(result.included_files, ["book/chapters/one.md"]);
    let html = text(result.output).replace('\n', " ");
    assert!(html.contains("Figure\u{a0}1:"), "{html}");
    assert!(
        html.contains("<a href=\"#fig:plot\">fig.\u{a0}1</a>"),
        "{html}"
    );
    assert!(html.contains("<a href=\"#sec:intro\">Intro</a>"), "{html}");
    assert!(html.contains("smith2020"), "{html}");
    let meta = &result.document.meta;
    assert!(meta.get("title").is_some() && meta.get("author").is_some());
    assert!(
        context.diagnostics().is_empty(),
        "{:?}",
        context.diagnostics()
    );
}

#[test]
fn includes_and_crossrefs_reach_docx() {
    let mut context = context(&[("book/chapters/one.md", CHAPTER)]);
    let options = book_options("docx");
    let result = convert_bytes(
        BOOK.as_bytes(),
        Some("book/main.md"),
        &options,
        &mut context,
    )
    .unwrap();
    let Output::Binary(bytes) = result.output else {
        panic!("docx is binary");
    };
    assert!(bytes.starts_with(b"PK"));
    let Some(Reader::Binary(reader)) = weavon::formats::reader("docx") else {
        panic!("no docx reader");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("docx");
    let back = reader.read(&bytes, &options, &mut Context::pure()).unwrap();
    let mut strings = String::new();
    weavon::ast::walk::query_inlines(&back.blocks, |inline| {
        if let Inline::Str(text) = inline {
            strings.push_str(text);
            strings.push(' ');
        }
    });
    assert!(strings.contains("Figure\u{a0}1:"), "{strings}");
    assert!(strings.contains("fig.\u{a0}1"), "{strings}");
}

#[test]
fn compat_mode_skips_native_steps() {
    let mut context = context(&[("book/chapters/one.md", CHAPTER)]);
    let mut options = PipelineOptions::new(CompatMode::Pandoc, "html");
    options.from = Some("markdown".into());
    options.enable_include = true;
    options.enable_crossref = true;
    options.clean = true;
    let result = convert_bytes(
        BOOK.as_bytes(),
        Some("book/main.md"),
        &options,
        &mut context,
    )
    .unwrap();
    assert!(result.included_files.is_empty());
    let html = text(result.output);
    assert!(html.contains("!include chapters/one.md"), "{html}");
    assert!(!html.contains("#fig:plot"), "{html}");
    assert!(context.source_map().is_empty());
    let options = PipelineOptions::new(CompatMode::Pandoc, "llm-markdown");
    assert_eq!(
        convert_bytes(b"x", None, &options, &mut self::context(&[])).unwrap_err(),
        Error::UnknownWriter("llm-markdown".into())
    );
}

#[test]
fn a_cancel_token_stops_the_pipeline() {
    let mut context = context(&[]);
    let token = CancelToken::new();
    token.cancel();
    context.set_cancel_token(Some(token));
    let options = PipelineOptions::new(CompatMode::Native, "html");
    let error = convert_bytes(b"# Title\n", None, &options, &mut context).unwrap_err();
    assert_eq!(error, Error::Cancelled);
}

#[test]
fn a_cancel_during_the_pipeline_stops_it_at_the_next_check() {
    let token = CancelToken::new();
    let stages = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&stages);
    let cancel = token.clone();
    let mut context = context(&[]);
    context.set_cancel_token(Some(token));
    context.set_progress_sink(Some(Arc::new(move |event: &ProgressEvent| {
        seen.lock().unwrap().push(event.stage);
        if event.stage == Stage::Write {
            cancel.cancel();
        }
    })));
    let options = PipelineOptions::new(CompatMode::Native, "html");
    let error = convert_bytes(b"# Title\n", None, &options, &mut context).unwrap_err();
    assert_eq!(error, Error::Cancelled);
    assert_eq!(*stages.lock().unwrap(), [Stage::Read, Stage::Write]);
}

#[test]
fn bad_input_and_unknown_formats_are_errors() {
    let options = PipelineOptions::new(CompatMode::Native, "html");
    let error = convert_bytes(b"ok \xff bad", None, &options, &mut context(&[])).unwrap_err();
    assert!(
        matches!(
            error,
            Error::Utf8Decoding {
                offset: 3,
                byte: 0xff,
                ..
            }
        ),
        "{error:?}"
    );
    let mut options = PipelineOptions::new(CompatMode::Native, "html");
    options.from = Some("nosuch".into());
    assert_eq!(
        convert_bytes(b"x", None, &options, &mut context(&[])).unwrap_err(),
        Error::UnknownReader("nosuch".into())
    );
}

#[test]
fn pipeline_and_include_reject_binary_inputs_as_text() {
    let mut options = PipelineOptions::new(CompatMode::Native, "markdown");
    options.from = Some("markdown".into());
    for (name, bytes) in [
        ("b.docx", b"PK\x03\x04\x14\x00\xff".as_slice()),
        ("b.pdf", b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".as_slice()),
        ("b.doc", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1\x00".as_slice()),
        ("b.djvu", b"AT&TFORM\x00\x00\x00\x10DJVU\xff".as_slice()),
    ] {
        assert_eq!(
            convert_bytes(bytes, Some(name), &options, &mut context(&[])).unwrap_err(),
            Error::InputNotText(format!("file '{name}'").into())
        );
        assert_eq!(
            convert_bytes(bytes, None, &options, &mut context(&[])).unwrap_err(),
            Error::InputNotText("stdin".into())
        );
    }

    // Including a binary document as text via `x_include` fails with InputNotText.
    let mut host = weavon_core::PureHost::default();
    host.files
        .insert("a.md".into(), b"# A\n\n!include b.docx\n".to_vec());
    host.files
        .insert("b.docx".into(), b"PK\x03\x04\x14\x00\xff".to_vec());
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    let mut inc_opts = PipelineOptions::new(CompatMode::Native, "markdown");
    inc_opts.from = Some("markdown+x_include".into());
    let err = convert_bytes(
        b"# A\n\n!include b.docx\n",
        Some("a.md"),
        &inc_opts,
        &mut ctx,
    )
    .unwrap_err();
    assert_eq!(err, Error::InputNotText("file 'b.docx'".into()));
}

#[test]
fn an_include_cycle_fails_the_pipeline_with_a_diagnostic() {
    let mut context = context(&[("a.md", "!include b.md\n"), ("b.md", "!include a.md\n")]);
    let mut options = PipelineOptions::new(CompatMode::Native, "html");
    options.from = Some("markdown".into());
    options.enable_include = true;
    let error =
        convert_bytes(b"!include b.md\n", Some("a.md"), &options, &mut context).unwrap_err();
    assert_eq!(
        error,
        Error::App("include cycle: a.md -> b.md -> a.md".into())
    );
    assert_eq!(context.diagnostics()[0].code, "E_INCLUDE_CYCLE");
}

#[test]
fn obsidian_input_and_ssg_output_work_end_to_end() {
    let mut options = PipelineOptions::new(CompatMode::Native, "mkdocs-md");
    options.from = Some("obsidian".into());
    let input = "> [!warning] Careful\n> Hot surface.\n";
    let result = convert_bytes(input.as_bytes(), None, &options, &mut context(&[])).unwrap();
    let out = text(result.output);
    assert!(out.contains("!!! warning \"Careful\""), "{out}");
    assert!(matches!(result.document.blocks[0], Block::Div(..)));
}

#[test]
fn llm_markdown_output_cleans_without_the_flag() {
    let options = PipelineOptions {
        from: Some("markdown".into()),
        ..PipelineOptions::new(CompatMode::Native, "llm-markdown")
    };
    let input = "# Title {#t .c}\n\n::: box\nText <b>raw</b>.\n:::\n";
    let result = convert_bytes(input.as_bytes(), None, &options, &mut context(&[])).unwrap();
    assert_eq!(text(result.output), "# Title\n\nText raw.\n");
}

#[test]
fn from_and_to_take_extension_changes_and_native_names() {
    let mut options = PipelineOptions::new(CompatMode::Native, "plain");
    options.from = Some("markdown+smart".into());
    let result = convert_bytes(b"\"Hi\"...\n", Some("a.md"), &options, &mut context(&[])).unwrap();
    assert_eq!(result.resolved_from, "markdown");
    assert_eq!(text(result.output), "\u{201c}Hi\u{201d}\u{2026}\n");
    options.from = Some("markdown-smart".into());
    options.to = "markdown-smart".into();
    let result = convert_bytes(b"\"Hi\"\n", None, &options, &mut context(&[])).unwrap();
    assert_eq!(text(result.output), "\"Hi\"\n");
    options.from = Some("obsidian".into());
    options.to = "html".into();
    let result = convert_bytes(b"See [[Page]].\n", None, &options, &mut context(&[])).unwrap();
    assert_eq!(result.resolved_from, "obsidian");
    let mut options = PipelineOptions::new(CompatMode::Native, "html");
    options.from = Some("nosuch+smart".into());
    assert_eq!(
        convert_bytes(b"x", None, &options, &mut context(&[])).unwrap_err(),
        Error::UnknownReader("nosuch".into())
    );
}

#[test]
fn an_unknown_reader_names_the_normalized_format() {
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> prints the format without extensions and in lowercase,
    // and adds a second line for PDF.
    let pdf_message = "Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF.";
    for (from, message) in [
        ("PDF", pdf_message),
        ("pdf+smart", pdf_message),
        ("Pdf-smart", pdf_message),
        ("NoSuch+smart", "Unknown input format 'nosuch'"),
    ] {
        let mut options = PipelineOptions::new(CompatMode::Pandoc, "html");
        options.from = Some(from.into());
        let error = convert_bytes(b"x", None, &options, &mut context(&[])).unwrap_err();
        assert_eq!(error.to_string(), message, "{from}");
    }
}

const DIAGRAM: &str =
    "```mermaid\nflowchart LR\n  A[Start] --> B{Check}\n```\n\n```dot\ndigraph { a -> b }\n```\n";

#[test]
fn diagrams_become_svg_in_native_mode_only() {
    let mut options = PipelineOptions::new(CompatMode::Native, "html");
    options.from = Some("markdown+x_diagrams".into());
    let mut ctx = context(&[]);
    let result = convert_bytes(DIAGRAM.as_bytes(), None, &options, &mut ctx).unwrap();
    assert!(ctx.diagnostics().is_empty(), "{:?}", ctx.diagnostics());
    let out = text(result.output);
    assert_eq!(
        out.matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{out}"
    );
    assert!(out.contains(">Start<") && out.contains(">Check<"), "{out}");
    assert!(!out.contains("<code"), "{out}");
    // The option runs the step without the extension; a binary format gets an image.
    let mut options = PipelineOptions::new(CompatMode::Native, "native");
    options.enable_diagrams = true;
    let result = convert_bytes(DIAGRAM.as_bytes(), None, &options, &mut context(&[])).unwrap();
    assert!(matches!(&result.document.blocks[0], Block::RawBlock(..)));
    // A text format such as LaTeX keeps a self-contained data URI.
    let mut latex = PipelineOptions::new(CompatMode::Native, "latex");
    latex.enable_diagrams = true;
    let mut latex_context = context(&[]);
    let result = convert_bytes(DIAGRAM.as_bytes(), None, &latex, &mut latex_context).unwrap();
    let url = first_image_url(&result.document);
    assert!(url.starts_with("data:image/svg+xml;base64,"), "{url}");
    assert!(latex_context.media.is_empty());
    // An archive format such as DOCX gets a media bag entry.
    let mut docx = PipelineOptions::new(CompatMode::Native, "docx");
    docx.enable_diagrams = true;
    let mut docx_context = context(&[]);
    let result = convert_bytes(DIAGRAM.as_bytes(), None, &docx, &mut docx_context).unwrap();
    let url = first_image_url(&result.document);
    assert!(url.starts_with("media/diagram-"), "{url}");
    let item = docx_context.media.get(&url).unwrap();
    assert_eq!(item.mime_type, "image/svg+xml");
    assert!(item.contents.starts_with(b"<svg "));
    // Compat mode keeps the code blocks.
    let mut compat = PipelineOptions::new(CompatMode::Pandoc, "html");
    compat.enable_diagrams = true;
    let result = convert_bytes(DIAGRAM.as_bytes(), None, &compat, &mut context(&[])).unwrap();
    let out = text(result.output);
    assert!(!out.contains("<svg"), "{out}");
    assert!(out.contains("class=\"sourceCode mermaid\""), "{out}");
}

const CHART: &str = "```chart\ntype: bar\ntitle: Sales\nlabels: [Q1, Q2]\nseries:\n  - name: Rev\n    values: [10, 20]\n```\n";

#[test]
fn charts_become_svg_in_native_mode_only() {
    let mut options = PipelineOptions::new(CompatMode::Native, "html");
    options.from = Some("markdown+x_charts".into());
    let mut ctx = context(&[]);
    let result = convert_bytes(CHART.as_bytes(), None, &options, &mut ctx).unwrap();
    assert!(ctx.diagnostics().is_empty(), "{:?}", ctx.diagnostics());
    let out = text(result.output);
    assert_eq!(
        out.matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        1,
        "{out}"
    );
    assert!(out.contains("Sales") && out.contains(">Q1<"), "{out}");

    // DOCX gets a media bag entry.
    let mut docx = PipelineOptions::new(CompatMode::Native, "docx");
    docx.enable_charts = true;
    let mut docx_context = context(&[]);
    let result = convert_bytes(CHART.as_bytes(), None, &docx, &mut docx_context).unwrap();
    let url = first_image_url(&result.document);
    assert!(url.starts_with("media/chart-"), "{url}");
    let item = docx_context.media.get(&url).unwrap();
    assert_eq!(item.mime_type, "image/svg+xml");
    assert!(item.contents.starts_with(b"<svg "));

    // Compat mode ignores enable_charts and leaves the chart block untouched.
    let mut compat = PipelineOptions::new(CompatMode::Pandoc, "html");
    compat.enable_charts = true;
    let result = convert_bytes(CHART.as_bytes(), None, &compat, &mut context(&[])).unwrap();
    let out = text(result.output);
    assert!(!out.contains("<svg"), "{out}");
    assert!(out.contains("Sales"), "{out}");
}

/// Returns the URL of the image in the first paragraph of `document`.
fn first_image_url(document: &Pandoc) -> String {
    let Block::Para(inlines) = &document.blocks[0] else {
        panic!("{:?}", document.blocks[0]);
    };
    let Inline::Image(b) = &inlines[0] else {
        panic!("{inlines:?}");
    };
    let (_, _, target) = &**b;
    target.url.to_string()
}

fn image_urls(from: &str, input: &str, extension: &str, context: &mut Context) -> Vec<String> {
    let mut options = PipelineOptions::new(CompatMode::Pandoc, "json");
    options.from = Some(from.into());
    options.reader_options.default_image_extension = extension.into();
    let result = convert_bytes(input.as_bytes(), None, &options, context).unwrap();
    let mut urls = Vec::new();
    weavon::ast::walk::query_inlines(&result.document, |inline| {
        if let Inline::Image(image) = inline {
            urls.push(image.2.url.to_string());
        }
    });
    urls
}

#[test]
fn default_image_extension_uses_the_last_path_component() {
    let cases = [
        ("foo", "foo.png"),
        ("sub/foo", "sub/foo.png"),
        ("foo.jpg", "foo.jpg"),
        ("sub/foo.svg", "sub/foo.svg"),
        ("dir.v1/foo", "dir.v1/foo.png"),
        ("./foo", "./foo.png"),
        ("../foo", "../foo.png"),
        ("foo.", "foo."),
        (".foo", ".foo"),
        ("foo/", "foo/.png"),
        ("", ".png"),
        ("https://example.com/img", "https://example.com/img.png"),
        ("https://example.com/img.png", "https://example.com/img.png"),
        (
            "https://example.com/img?a=1#frag",
            "https://example.com/img?a=1#frag.png",
        ),
        (
            "https://example.com/path.v1/img",
            "https://example.com/path.v1/img.png",
        ),
        ("image?b=1.2", "image?b=1.2"),
        ("mailto:abc", "mailto:abc.png"),
        ("mailto:x@example.com", "mailto:x@example.com"),
    ];
    for (from, sample) in [
        ("markdown", "![](foo)"),
        ("latex", r"\includegraphics{foo}"),
    ] {
        let input = cases
            .iter()
            .map(|(path, _)| sample.replace("foo", path))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            image_urls(from, &input, "png", &mut context(&[])),
            cases.map(|(_, expected)| expected),
            "{from}"
        );
        for (ext, expected) in [
            ("", "foo"),
            (".png", "foo.png"),
            ("..png", "foo..png"),
            (" ", "foo. "),
            (" png ", "foo. png "),
            (".", "foo."),
            ("x/y", "foo.x/y"),
        ] {
            assert_eq!(
                image_urls(from, sample, ext, &mut context(&[])),
                [expected],
                "{from} {ext:?}"
            );
        }
    }
}

#[test]
fn default_image_extension_depends_on_the_reader_and_image_syntax() {
    for from in [
        "markdown",
        "markdown_strict",
        "markdown_mmd",
        "markdown_phpextra",
        "markdown_github",
    ] {
        assert_eq!(
            image_urls(
                from,
                "![x][ref] [link][ref] ![](data:image/png;base64,abc)\n\n[ref]: pic",
                "png",
                &mut context(&[])
            ),
            ["pic.png", "data:image/png;base64,abc"],
            "{from}"
        );
    }
    assert_eq!(
        image_urls(
            "markdown+wikilinks_title_after_pipe",
            "![[foo]] ![](DATA:abc)",
            "png",
            &mut context(&[])
        ),
        ["foo", "DATA:abc.png"]
    );
    assert_eq!(
        image_urls(
            "latex",
            r"\includegraphics{data:image/png;base64,abc}",
            "png",
            &mut context(&[])
        ),
        ["data:image/png;base64,abc.png"]
    );
    for (from, input) in [
        ("commonmark", "![](foo)"),
        ("commonmark_x", "![](foo)"),
        ("gfm", "![](foo)"),
        ("rst", ".. image:: foo\n"),
        ("html", "<img src=\"foo\">"),
        ("typst", "#image(\"foo\")"),
        ("mediawiki", "[[File:foo]]"),
        ("jira", "!foo!"),
        ("creole", "{{foo}}"),
        ("textile", "!foo!"),
        ("dokuwiki", "{{foo}}"),
        ("tikiwiki", "{img src=\"foo\"}"),
        (
            "docbook",
            "<article><para><inlinemediaobject><imageobject><imagedata fileref=\"foo\"/></imageobject></inlinemediaobject></para></article>",
        ),
        (
            "jats",
            "<article><body><p><graphic xlink:href=\"foo\"/></p></body></article>",
        ),
    ] {
        assert_eq!(
            image_urls(from, input, "png", &mut context(&[])),
            ["foo"],
            "{from}"
        );
    }
    assert!(image_urls("org", "[[file:foo]]", "png", &mut context(&[])).is_empty());
}

#[test]
fn latex_probes_local_files_only_without_a_default_image_extension() {
    let mut cx = context(&[
        ("a", ""),
        ("a.pdf", ""),
        ("a.png", ""),
        ("b.mps", ""),
        ("b.jpeg", ""),
        ("c.svg", ""),
        ("d.eps", ""),
        (".e.png", ""),
    ]);
    let input = r"\includegraphics{a} \includegraphics{b} \includegraphics{c} \includegraphics{d} \includegraphics{.e}";
    assert_eq!(
        image_urls("latex", input, "", &mut cx),
        ["a.pdf", "b.mps", "c", "d", ".e"]
    );
    assert_eq!(
        image_urls("latex", input, "jpg", &mut cx),
        ["a.jpg", "b.jpg", "c.jpg", "d.jpg", ".e"]
    );
}
