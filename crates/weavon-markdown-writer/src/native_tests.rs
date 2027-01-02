//! Tests of the native extensions and the native dialect writers.

use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Target, Text};
use weavon_core::{Context, Extension, Extensions, WrapOption, WriterOptions};

use crate::{SsgDialect, Variant, write_llm_markdown, write_ssg_markdown};

include!("../../weavon-native/tests/shared/table.rs");

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn para(inlines: Vec<Inline>) -> Block {
    Block::Para(inlines)
}

fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Meta::default(),
        blocks,
    }
}

fn callout(pairs: &[(&str, &str)], body: Vec<Block>) -> Block {
    Block::div(
        Attr::new(
            "",
            vec!["callout".into()],
            pairs
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect(),
        ),
        body,
    )
}

/// Writes blocks with the standard writer of a variant and extensions.
fn write_with(variant: Variant, extensions: Extensions, blocks: Vec<Block>) -> Text {
    let mut options = WriterOptions::default();
    options.extensions = extensions;
    options.wrap_text = WrapOption::WrapNone;
    crate::without_final_line(
        crate::write(&doc(blocks), &options, &mut Context::pure(), variant).unwrap(),
    )
}

fn gfm_with(extension: Extension) -> Extensions {
    let mut extensions = weavon_core::default_extensions("gfm");
    extensions.enable(extension);
    extensions
}

fn ssg(dialect: SsgDialect, blocks: Vec<Block>) -> Text {
    ssg_doc(dialect, doc(blocks))
}

fn ssg_doc(dialect: SsgDialect, doc: Pandoc) -> Text {
    let out = write_ssg_markdown(
        &doc,
        dialect,
        &WriterOptions::default(),
        &mut Context::pure(),
    );
    crate::without_final_line(out.unwrap())
}

#[test]
fn mdx_safe_escapes_braces_and_angle_brackets_in_text_only() {
    let blocks = ast! {
        Para["a{b}<c>" _ Code "{x} <y>" _ Math InlineMath "\\frac{a}{b}"]
        CodeBlock "fn f() { 1 < 2 }"
        Para[Math DisplayMath "x^{2}"]
    };
    let mut extensions = gfm_with(Extension::XMdxSafe);
    extensions.disable(Extension::TexMathGfm);
    for variant in [Variant::Commonmark, Variant::Markdown] {
        let out = write_with(variant, extensions, blocks.clone());
        assert!(out.starts_with("a\\{b\\}\\<c"), "{out}");
        assert!(out.contains("`{x} <y>`"), "{out}");
        assert!(out.contains("$\\frac{a}{b}$"), "{out}");
        assert!(out.contains("fn f() { 1 < 2 }"), "{out}");
        assert!(out.contains("$$x^{2}$$"), "{out}");
    }
    // Without the extension the text keeps the Pandoc escapes.
    let out = write_with(
        Variant::Commonmark,
        weavon_core::default_extensions("gfm"),
        ast! { Para["a{b}<c>"] },
    );
    assert_eq!(out, "a{b}\\<c\\>");
}

#[test]
fn mdx_safe_writes_no_autolinks_and_no_html_comments() {
    let url = "https://example.com";
    let link = Inline::link(
        Attr::default(),
        vec![str(url)],
        Target {
            url: url.into(),
            title: Text::default(),
        },
    );
    let out = write_with(
        Variant::Commonmark,
        gfm_with(Extension::XMdxSafe),
        ast! { Para[link] },
    );
    assert_eq!(out, "[https://example.com](https://example.com)");
    let list = || Block::BulletList(vec![vec![Block::Plain(vec![str("a")])]]);
    let out = write_with(
        Variant::Commonmark,
        gfm_with(Extension::XMdxSafe),
        vec![list(), list()],
    );
    assert_eq!(out, "- a\n\n{/* */}\n\n- a");
}

/// Raw HTML with the MDX problems of M7, inline and as blocks.
fn mdx_problem_blocks() -> Vec<Block> {
    ast! {
        Para["a" RawInline "html" "<br>" "b" _ RawInline "html" "<!-- note -->" _
            RawInline "html" "<img src=\"a.png\">"]
        RawBlock "html" "<div class=\"box\">\n<label for=\"x\">x</label><hr>\n</div>"
        RawBlock "html" "<!-- comment -->"
    }
}

#[test]
fn mdx_safe_sanitizes_raw_html() {
    let expected = "a<br />b {/* note */} <img src=\"a.png\" />\n\n\
        <div className=\"box\">\n<label htmlFor=\"x\">x</label><hr />\n</div>\n\n\
        {/* comment */}";
    let out = write_with(
        Variant::Commonmark,
        gfm_with(Extension::XMdxSafe),
        mdx_problem_blocks(),
    );
    assert_eq!(out, expected);
    // Pandoc Markdown writes two raw blocks in a row with no blank line.
    let out = write_with(
        Variant::Markdown,
        gfm_with(Extension::XMdxSafe),
        mdx_problem_blocks(),
    );
    assert_eq!(out, expected.replace("</div>\n\n{", "</div>\n{"));
    let out = ssg(SsgDialect::DocusaurusMdx, mdx_problem_blocks());
    assert!(out.contains(expected), "{out}");
    // JSX components and quoted values stay as they are.
    let out = write_with(
        Variant::Commonmark,
        gfm_with(Extension::XMdxSafe),
        ast! {
            Para[RawInline "html" "<Tabs class=\"a\">"
                RawInline "html" "<span title=\"class=b\" class=\"c\">"]
        },
    );
    assert_eq!(
        out,
        "<Tabs class=\"a\"><span title=\"class=b\" className=\"c\">"
    );
    // An empty comment gives no output.
    let out = write_with(
        Variant::Commonmark,
        gfm_with(Extension::XMdxSafe),
        ast! { Para["a" RawInline "html" "<!-- -->" "b"] },
    );
    assert_eq!(out, "ab");
}

#[test]
fn raw_html_without_mdx_safe_is_unchanged() {
    let expected = "a<br>b <!-- note --> <img src=\"a.png\">\n\n\
        <div class=\"box\">\n<label for=\"x\">x</label><hr>\n</div>\n\n\
        <!-- comment -->";
    let out = write_with(
        Variant::Commonmark,
        weavon_core::default_extensions("gfm"),
        mdx_problem_blocks(),
    );
    assert_eq!(out, expected);
    for dialect in [
        SsgDialect::MkDocsMaterial,
        SsgDialect::Hugo,
        SsgDialect::AstroStarlight,
        SsgDialect::Myst,
    ] {
        let out = ssg(dialect, mdx_problem_blocks());
        assert!(out.contains(expected), "{dialect:?}: {out}");
    }
}

#[test]
fn criticmarkup_writes_each_change_kind() {
    let blocks = ast! {
        Para[Span {"" "insertion"} ["new"] _ Span {"" "deletion"} ["old"] _ Span {"" "mark"} ["hi"]
            _ Span {"" "comment"} ["note"] _ Span {"" "deletion"} ["a"] Span {"" "insertion"} ["b"]]
    };
    let expected = "{++new++} {--old--} {==hi==} {>>note<<} {~~a~>b~~}";
    for variant in [Variant::Commonmark, Variant::Markdown] {
        let extensions = gfm_with(Extension::XCriticmarkup);
        assert_eq!(write_with(variant, extensions, blocks.clone()), expected);
    }
    // Without the extension the spans keep the Pandoc form.
    let out = write_with(
        Variant::Commonmark,
        weavon_core::default_extensions("gfm"),
        ast! { Para[Span {"" "insertion"} ["new"]] },
    );
    assert_eq!(out, "<span class=\"insertion\">new</span>");
}

#[test]
fn criticmarkup_pairs_only_a_deletion_directly_before_an_insertion() {
    let blocks = ast! {
        Para[Span {"" "insertion"} ["b"] Span {"" "deletion"} ["a"] _ Span {"" "insertion"} ["c"]
            Span {"" "deletion"} ["d"] Span {"" "insertion"} ["e"] Span {"" "insertion"} ["f"]]
    };
    assert_eq!(
        write_with(
            Variant::Commonmark,
            gfm_with(Extension::XCriticmarkup),
            blocks
        ),
        "{++b++}{--a--} {++c++}{~~d~>e~~}{++f++}"
    );
}

/// Returns the start or the end mark of a Word comment, as the DOCX reader
/// gives it.
fn comment_mark(class: &str, id: &str, text: &str) -> Inline {
    let mut pairs = vec![("comment-id".into(), id.into())];
    if class == "comment-start" {
        pairs.push(("author".into(), "Ada".into()));
    }
    let content = if text.is_empty() {
        Vec::new()
    } else {
        vec![str(text)]
    };
    Inline::span(Attr::new("", vec![class.into()], pairs), content)
}

#[test]
fn criticmarkup_writes_word_comments_as_highlights_and_comments() {
    let blocks = ast! {
        Para[comment_mark("comment-start", "1", "note") Span {"" "mark"} ["hl"]
            comment_mark("comment-end", "1", "") _ comment_mark("comment-start", "2", "alone")
            comment_mark("comment-end", "2", "") _ comment_mark("comment-start", "3", "plain")
            "text" comment_mark("comment-end", "3", "")]
    };
    assert_eq!(
        write_with(
            Variant::Markdown,
            gfm_with(Extension::XCriticmarkup),
            blocks
        ),
        "{==hl==}{>>note<<} {>>alone<<} {==text==}{>>plain<<}"
    );
}

#[test]
fn criticmarkup_keeps_overlapping_word_comments_as_spans() {
    let blocks = ast! {
        Para[comment_mark("comment-start", "1", "one") "a" comment_mark("comment-start", "2", "two")
            "b" comment_mark("comment-end", "1", "") "c" comment_mark("comment-end", "2", "")]
    };
    let out = write_with(
        Variant::Markdown,
        gfm_with(Extension::XCriticmarkup),
        blocks.clone(),
    );
    assert!(!out.contains("{>>"), "{out}");
    assert!(out.contains("comment-start"), "{out}");
    // Without the extension, a Word comment keeps the span form.
    let out = write_with(
        Variant::Markdown,
        weavon_core::default_extensions("markdown"),
        ast! {
            Para[comment_mark("comment-start", "1", "note") comment_mark("comment-end", "1", "")]
        },
    );
    assert!(out.contains("comment-start"), "{out}");
}

#[test]
fn criticmarkup_keeps_the_marks_inside_a_comment_end() {
    // The DOCX reader puts a bookmark anchor and the end of a comment
    // that ends at the same point in the end mark: `[[]{end 2}]{end 1}`.
    let anchor = Inline::span(Attr::new("bm", vec!["anchor".into()], vec![]), vec![]);
    let mut end = comment_mark("comment-end", "1", "");
    if let Inline::Span(b) = &mut end {
        b.1 = vec![comment_mark("comment-end", "2", ""), anchor];
    }
    let blocks = ast! {
        Para[comment_mark("comment-start", "2", "outer") "a"
            comment_mark("comment-start", "1", "note") "text" end]
    };
    let out = write_with(
        Variant::Markdown,
        gfm_with(Extension::XCriticmarkup),
        blocks,
    );
    assert!(out.contains("{==text==}{>>note<<}"), "{out}");
    assert!(out.contains("#bm") || out.contains("\"bm\""), "{out}");
    assert_eq!(out.matches("comment-end").count(), 1, "{out}");
    assert!(out.contains("comment-start"), "{out}");
}

#[test]
fn criticmarkup_keeps_a_partial_highlight_in_a_comment() {
    let blocks = ast! {
        Para[comment_mark("comment-start", "1", "note") "a" _ Span {"" "mark"} ["b"]
            comment_mark("comment-end", "1", "")]
    };
    let out = write_with(
        Variant::Markdown,
        gfm_with(Extension::XCriticmarkup),
        blocks,
    );
    assert!(out.starts_with("{==a "), "{out}");
    assert!(out.ends_with("==}{>>note<<}"), "{out}");
    assert!(out.contains("mark") || out.contains("==b=="), "{out}");
}

#[test]
fn criticmarkup_escapes_literal_marks_in_text() {
    let blocks = || {
        ast! { Para["{++text++}" _ "{>>x<<}" _ Span {"" "insertion"} ["a++}b"]] }
    };
    let out = write_with(
        Variant::Markdown,
        gfm_with(Extension::XCriticmarkup),
        blocks(),
    );
    assert!(out.starts_with(r"\{++text++\} \{"), "{out}");
    assert!(out.contains(r"{++a++\}b++}"), "{out}");
    // Without the extension, the text stays as it is.
    let out = write_with(
        Variant::Markdown,
        weavon_core::default_extensions("markdown"),
        ast! { Para["{++text++}"] },
    );
    assert_eq!(out, "{++text++}");
}

#[test]
fn llm_markdown_has_no_attributes_raw_html_or_fenced_divs() {
    let id_attr = Attr::new("intro", vec!["lead".into()], vec![("k".into(), "v".into())]);
    let blocks = ast! {
        (Block::header(1, id_attr.clone(), ast! { "Title" }))
        (Block::div(id_attr.clone(), ast! {
            Para[(Inline::span(id_attr.clone(), ast! { "span" })) _ "text" SoftBreak "more" _
                RawInline "html" "<b>"]
        }))
        RawBlock "html" "<div>raw</div>"
        CodeBlock {"c" "rust"} "let x = 1;"
        CodeBlock "plain"
        para(vec![Inline::image(id_attr, ast! { "alt" },
            Target { url: "a.png".into(), title: Text::default(), })])
        callout(&[("kind", "warning"), ("title", "Be careful")], ast! { Para["Body"] })
        callout(&[("kind", "recipe")], ast! { Para["Mix"] })
    };
    let mut context = Context::pure();
    let out = write_llm_markdown(&doc(blocks), &WriterOptions::default(), &mut context);
    let out = crate::without_final_line(out.unwrap());
    assert_eq!(
        out,
        "# Title\n\nspan text more\n\n``` rust\nlet x = 1;\n```\n\n```\nplain\n```\n\n\
         ![alt](a.png)\n\n> [!WARNING]\n> **Be careful**\n>\n> Body\n\n\
         > [!NOTE]\n> **Recipe**\n>\n> Mix"
    );
    for noise in ["{", ":::", "<", "class"] {
        assert!(!out.contains(noise), "{noise} in {out}");
    }
}

#[test]
fn llm_markdown_writes_simple_tables_as_pipe_tables() {
    let options = WriterOptions::default();
    let row = |texts: [&str; 2]| weavon_ast::Row {
        attr: Attr::default(),
        cells: texts
            .iter()
            .map(|text| weavon_ast::Cell {
                content: ast! { Plain[str(text)] },
                ..Default::default()
            })
            .collect(),
    };
    let table = table! {
        vec![weavon_ast::ColSpec::default(); 2], head: vec![row(["A", "B"])],
            body: vec![row(["1", "2"])]
    };
    let out = write_llm_markdown(&doc(vec![table]), &options, &mut Context::pure()).unwrap();
    assert_eq!(out, "| A   | B   |\n|-----|-----|\n| 1   | 2   |\n");
}

#[test]
fn llm_markdown_standalone_renders_frontmatter_and_body_and_honors_empty_template() {
    let mut no_partials =
        |_: &str| -> Result<String, std::convert::Infallible> { Ok(String::new()) };
    let commonmark_source = weavon_data::default_template("commonmark").unwrap();
    let default_tpl = weavon_templates::Template::compile(
        "templates/default.commonmark",
        commonmark_source,
        32,
        &mut no_partials,
    )
    .unwrap();

    let mut options = WriterOptions::default();
    options.template = Some(default_tpl);

    let body = ast! { Header 1 ["Heading"] Para["Hello" _ "world."] };

    // With metadata: emits YAML front matter followed by the rendered body.
    let out_with_meta =
        write_llm_markdown(&with_meta(body.clone()), &options, &mut Context::pure()).unwrap();
    assert_eq!(
        crate::without_final_line(out_with_meta),
        "---\ntitle: Page\n---\n\n# Heading\n\nHello world."
    );

    // Without metadata: still renders the full body (never empty).
    let out_no_meta =
        write_llm_markdown(&doc(body.clone()), &options, &mut Context::pure()).unwrap();
    assert_eq!(
        crate::without_final_line(out_no_meta),
        "# Heading\n\nHello world."
    );

    // Explicit custom template still overrides the default standalone template.
    let custom_tpl =
        weavon_templates::Template::compile("custom.md", "CUSTOM:\n$body$", 32, &mut no_partials)
            .unwrap();
    let mut custom_options = WriterOptions::default();
    custom_options.template = Some(custom_tpl);
    let out_custom =
        write_llm_markdown(&doc(body.clone()), &custom_options, &mut Context::pure()).unwrap();
    assert_eq!(
        crate::without_final_line(out_custom),
        "CUSTOM:\n# Heading\n\nHello world."
    );

    // SSG dialects with the CommonMark standalone template also render front matter and body.
    let out_ssg = write_ssg_markdown(
        &with_meta(vec![untitled()]),
        SsgDialect::DocusaurusMdx,
        &options,
        &mut Context::pure(),
    )
    .unwrap();
    assert_eq!(
        crate::without_final_line(out_ssg),
        "---\ntitle: Page\n---\n\n:::warning\n\nBody\n\n:::"
    );

    // Explicit zero-byte template renders empty output honestly for both LLM and SSG dialects.
    let empty_tpl =
        weavon_templates::Template::compile("empty.md", "", 32, &mut no_partials).unwrap();
    let mut empty_options = WriterOptions::default();
    empty_options.template = Some(empty_tpl);
    assert_rows! {
        write_llm_markdown(&with_meta(body), &empty_options, &mut Context::pure()).unwrap() => "";
        write_ssg_markdown(&with_meta(vec![untitled()]), SsgDialect::DocusaurusMdx, &empty_options,
            &mut Context::pure()).unwrap()
            => "";
    }
}

fn titled() -> Block {
    callout(
        &[("kind", "tip"), ("title", "Use \"this\"")],
        ast! { Para["Body"] },
    )
}

fn untitled() -> Block {
    callout(&[("kind", "warning")], ast! { Para["Body"] })
}

fn folded(collapse: &str) -> Block {
    callout(
        &[("kind", "note"), ("title", "More"), ("collapse", collapse)],
        ast! { Para["Body"] },
    )
}

fn nested() -> Block {
    callout(
        &[("kind", "danger")],
        ast! { Para["Outer"] callout(&[("kind", "info")], ast! { Para["Inner"] }) },
    )
}

fn with_meta(blocks: Vec<Block>) -> Pandoc {
    let mut doc = doc(blocks);
    doc.meta
        .0
        .insert("title".into(), MetaValue::MetaInlines(ast! { "Page" }));
    doc
}

#[test]
fn docusaurus_writes_admonitions_and_mdx_safe_text() {
    let d = SsgDialect::DocusaurusMdx;
    assert_rows! { ssg(d):
        vec![titled()] => ":::tip[Use \"this\"]\n\nBody\n\n:::";
        vec![untitled()] => ":::warning\n\nBody\n\n:::";
        vec![folded("closed")] => ":::note[More]\n\nBody\n\n:::";
        vec![nested()] => "::::danger\n\nOuter\n\n:::info\n\nInner\n\n:::\n\n::::";
        vec![para(vec![str("{x} <y>")])] => "\\{x\\} \\<y\\>";
    }
    assert_rows! { ssg_doc:
        d, with_meta(vec![untitled()]) => "---\ntitle: Page\n---\n\n:::warning\n\nBody\n\n:::";
    }
}

#[test]
fn mkdocs_writes_admonitions_with_an_indented_body() {
    let d = SsgDialect::MkDocsMaterial;
    assert_rows! { ssg(d):
        vec![titled()] => "!!! tip \"Use &quot;this&quot;\"\n\n    Body";
        vec![untitled()] => "!!! warning\n\n    Body";
        vec![folded("closed")] => "??? note \"More\"\n\n    Body";
        vec![folded("open")] => "???+ note \"More\"\n\n    Body";
        vec![nested()] => "!!! danger\n\n    Outer\n\n    !!! info\n\n        Inner";
    }
    assert_rows! { ssg_doc:
        d, with_meta(vec![untitled()]) => "---\ntitle: Page\n---\n\n!!! warning\n\n    Body";
    }
}

#[test]
fn hugo_writes_notice_shortcodes() {
    let d = SsgDialect::Hugo;
    assert_rows! { ssg(d):
        vec![titled()] => "{{% notice tip \"Use \\\"this\\\"\" %}}\nBody\n{{% /notice %}}";
        vec![untitled()] => "{{% notice warning %}}\nBody\n{{% /notice %}}";
        vec![folded("open")] => "{{% notice note \"More\" %}}\nBody\n{{% /notice %}}";
        vec![nested()]
            => "{{% notice warning %}}\nOuter\n\n{{% notice info %}}\nInner\n{{% /notice %}}\n{{% /notice %}}";
    }
    assert_rows! { ssg_doc:
        d, with_meta(vec![untitled()])
            => "---\ntitle: Page\n---\n\n{{% notice warning %}}\nBody\n{{% /notice %}}";
    }
}

#[test]
fn starlight_writes_asides() {
    let d = SsgDialect::AstroStarlight;
    assert_rows! { ssg(d):
        vec![titled()] => ":::tip[Use \"this\"]\n\nBody\n\n:::";
        vec![untitled()] => ":::caution\n\nBody\n\n:::";
        vec![folded("closed")] => ":::note[More]\n\nBody\n\n:::";
        vec![nested()] => "::::danger\n\nOuter\n\n:::note\n\nInner\n\n:::\n\n::::";
    }
    assert_rows! { ssg_doc:
        d, with_meta(vec![untitled()]) => "---\ntitle: Page\n---\n\n:::caution\n\nBody\n\n:::";
    }
    assert_rows! { ssg:
        // Starlight reads `.md` files, so the text keeps the gfm escapes.
        d, ast! { Para["{x}"] } => "{x}";
    }
}

#[test]
fn myst_writes_directives() {
    let d = SsgDialect::Myst;
    assert_rows! { ssg(d):
        vec![titled()] => "```{admonition} Use \"this\"\n:class: tip\n\nBody\n```";
        vec![untitled()] => "```{warning}\nBody\n```";
        vec![folded("closed")] => "```{admonition} More\n:class: note dropdown\n\nBody\n```";
        vec![nested()]
            => "````{danger}\nOuter\n\n```{admonition} Info\n:class: info\n\nInner\n```\n````";
    }
    let code = callout(&[("kind", "note")], ast! { CodeBlock {"" "py"} "x = 1" });
    assert_eq!(ssg(d, vec![code]), "````{note}\n``` py\nx = 1\n```\n````");
    assert_eq!(
        ssg_doc(d, with_meta(vec![untitled()])),
        "---\ntitle: Page\n---\n\n```{warning}\nBody\n```"
    );
}

#[test]
fn dialect_names_parse() {
    for (name, dialect) in [
        ("docusaurus-mdx", SsgDialect::DocusaurusMdx),
        ("docusaurus", SsgDialect::DocusaurusMdx),
        ("mkdocs-md", SsgDialect::MkDocsMaterial),
        ("mkdocs", SsgDialect::MkDocsMaterial),
        ("hugo-md", SsgDialect::Hugo),
        ("hugo", SsgDialect::Hugo),
        ("starlight-md", SsgDialect::AstroStarlight),
        ("starlight", SsgDialect::AstroStarlight),
        ("myst-md", SsgDialect::Myst),
        ("myst", SsgDialect::Myst),
    ] {
        assert_eq!(SsgDialect::parse(name), Some(dialect));
        assert_eq!(SsgDialect::parse(dialect.name()), Some(dialect));
    }
    assert_eq!(SsgDialect::parse("jekyll"), None);
}

#[test]
fn dialects_write_dollar_math_and_fenced_code() {
    let blocks = ast! { Para[Math InlineMath "x"] CodeBlock "code" };
    for dialect in [
        SsgDialect::DocusaurusMdx,
        SsgDialect::MkDocsMaterial,
        SsgDialect::Hugo,
        SsgDialect::AstroStarlight,
        SsgDialect::Myst,
    ] {
        assert_eq!(ssg(dialect, blocks.clone()), "$x$\n\n```\ncode\n```");
    }
}

#[test]
fn the_standard_writers_keep_callout_divs() {
    let out = write_with(
        Variant::Markdown,
        weavon_core::default_extensions("markdown"),
        vec![untitled()],
    );
    assert_eq!(out, "::: {.callout kind=\"warning\"}\nBody\n:::");
}

#[test]
fn nested_callouts_are_safe_on_a_small_stack() {
    fn nested_callouts(levels: usize) -> Pandoc {
        let mut block = para(vec![str("x")]);
        for _ in 0..levels {
            block = callout(&[("kind", "note"), ("title", "T")], vec![block]);
        }
        doc(vec![block])
    }
    let write = |dialect: Option<SsgDialect>, levels: usize| {
        let doc = nested_callouts(levels);
        let options = WriterOptions::default();
        let mut context = Context::pure();
        let result = match dialect {
            Some(dialect) => write_ssg_markdown(&doc, dialect, &options, &mut context),
            None => write_llm_markdown(&doc, &options, &mut context),
        };
        // The drop of the tree is recursive and does not count.
        std::mem::forget(doc);
        result
    };
    for dialect in [
        None,
        Some(SsgDialect::DocusaurusMdx),
        Some(SsgDialect::MkDocsMaterial),
        Some(SsgDialect::Hugo),
        Some(SsgDialect::AstroStarlight),
        Some(SsgDialect::Myst),
    ] {
        let (deepest, deep_error) = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || {
                let mut deepest = 0;
                for levels in 1..=130 {
                    if write(dialect, levels).is_ok() {
                        deepest = levels;
                    }
                }
                (deepest, write(dialect, 10_000).is_err())
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(deepest >= 40, "{dialect:?}: {deepest}");
        assert!(deep_error, "{dialect:?}");
    }
}

#[test]
fn docusaurus_mdx_emits_jsx_class_name_on_generated_html_tags() {
    let blocks = ast! {
        Div {"box-id" "notice" "wide"} [Para[Span {"" "badge"} ["New"] _ SmallCaps["Caps"] _
            Link {"" "cta"} ["Go"] -> "https://example.com"]]
        Figure {"" "diagram"} [Plain[Image {"" "hero", "width" = "200"} ["Alt"] -> "pic.png"]]
    };
    let out = ssg(SsgDialect::DocusaurusMdx, blocks);
    let flat = out.replace('\n', " ");
    assert!(
        !out.contains(" class=\""),
        "docusaurus-mdx must not emit HTML class= attributes: {out}"
    );
    assert!(
        flat.contains("<div id=\"box-id\" className=\"notice wide\">"),
        "{out}"
    );
    assert!(
        flat.contains("<span className=\"badge\">New</span>"),
        "{out}"
    );
    assert!(
        flat.contains("<span className=\"smallcaps\">Caps</span>"),
        "{out}"
    );
    assert!(
        flat.contains("<a href=\"https://example.com\" className=\"cta\">Go</a>"),
        "{out}"
    );
    assert!(out.contains("<figure className=\"diagram\">"), "{out}");
    assert!(out.contains("className=\"hero\""), "{out}");
}
