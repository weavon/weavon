//! Regression cases checked against <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColWidth, Format,
    Inline, MetaValue, Pandoc, Row, Table, TableBody, TableHead, Target,
};
use weavon_core::{Context, FormatSpec, Output, WrapOption, WriterOptions};

fn render(format: &str, doc: Pandoc, mut options: WriterOptions) -> String {
    let spec = FormatSpec::parse(format);
    options.extensions = spec.extensions().unwrap();
    let writer = crate::writer(&spec.name).unwrap();
    let Output::Text(text) = writer.write(&doc, &options, &mut Context::pure()).unwrap() else {
        unreachable!("the Markdown writer gives text");
    };
    if options.template.is_none() {
        crate::without_final_line(text).into_string()
    } else {
        text.into_string()
    }
}

fn render_with_logs(
    format: &str,
    doc: Pandoc,
    mut options: WriterOptions,
) -> (String, Vec<String>) {
    let spec = FormatSpec::parse(format);
    options.extensions = spec.extensions().unwrap();
    let writer = crate::writer(&spec.name).unwrap();
    let mut context = Context::pure();
    let Output::Text(text) = writer.write(&doc, &options, &mut context).unwrap() else {
        unreachable!("the Markdown writer gives text");
    };
    let out = if options.template.is_none() {
        crate::without_final_line(text).into_string()
    } else {
        text.into_string()
    };
    let logs = context
        .log()
        .iter()
        .map(|m| m.render().into_string())
        .collect();
    (out, logs)
}

fn document(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        blocks,
        ..Pandoc::default()
    }
}

fn write(format: &str, blocks: Vec<Block>) -> String {
    render(format, document(blocks), WriterOptions::default())
}

fn text(s: &str) -> Inline {
    Inline::Str(s.into())
}

fn para(s: &str) -> Block {
    Block::Para(vec![text(s)])
}

fn markdown_template() -> weavon_templates::Template {
    let source = weavon_data::default_template("markdown").unwrap();
    weavon_templates::Template::compile("markdown", source, 64, &mut |_| Err("no partials"))
        .unwrap()
}

fn plain_template() -> weavon_templates::Template {
    let source = weavon_data::default_template("plain").unwrap();
    weavon_templates::Template::compile("plain", source, 64, &mut |_| Err("no partials")).unwrap()
}

fn citation(id: &str) -> Inline {
    Inline::cite(
        vec![Citation {
            id: id.into(),
            prefix: vec![],
            suffix: vec![],
            mode: CitationMode::NormalCitation,
            note_num: 0,
            hash: 0,
        }],
        vec![text("fallback")],
    )
}

fn table_cell(content: Vec<Block>) -> Cell {
    Cell {
        content,
        ..Cell::default()
    }
}

fn table_row(cells: Vec<Cell>) -> Row {
    Row {
        cells,
        ..Row::default()
    }
}

/// Autolinks in plain text, in strong text and in small caps:
/// `https://example.test/a`, the same URL with `%20` for a space,
/// `mailto:` without a class, and an e-mail address.
fn autolinks() -> Vec<Block> {
    let link = |class: &str, label: &str, url: &str| {
        let classes = if class.is_empty() {
            vec![]
        } else {
            vec![class.into()]
        };
        Inline::link(
            Attr::new("", classes, vec![]),
            vec![text(label)],
            Target::new(url, ""),
        )
    };
    vec![
        Block::Para(vec![
            link("uri", "https://example.test/a", "https://example.test/a"),
            Inline::Space,
            link(
                "uri",
                "https://example.test/a b",
                "https://example.test/a%20b",
            ),
            Inline::Space,
            link("", "mailto:x@y.z", "mailto:x@y.z"),
            Inline::Space,
            link("email", "x@y.z", "mailto:x@y.z"),
        ]),
        Block::Para(vec![
            Inline::Strong(vec![link(
                "uri",
                "https://example.test/a",
                "https://example.test/a",
            )]),
            Inline::Space,
            Inline::SmallCaps(vec![link(
                "uri",
                "https://example.test/b",
                "https://example.test/b",
            )]),
            Inline::Space,
            Inline::Strong(vec![link("uri", "HTTPS://EX.TEST/", "HTTPS://EX.TEST/")]),
        ]),
    ]
}

mod layout_tests;
mod pandoc_314_round4_tests;
mod pandoc_314_tests;
mod rules_tests;

#[test]
fn tilde_escapes_with_subscript_or_strikeout() {
    for format in [
        "gfm",
        "markdown",
        "markdown-subscript",
        "markdown-strikeout",
        "markdown-superscript-subscript",
        "commonmark+strikeout",
        "commonmark+subscript",
        "commonmark_x",
        "markdown_mmd",
    ] {
        assert_eq!(write(format, vec![para("a~b")]), "a\\~b", "{format}");
        assert_eq!(write(format, vec![para("a~~b")]), "a\\~\\~b", "{format}");
    }
    for format in [
        "markdown-subscript-strikeout",
        "gfm-strikeout",
        "commonmark",
        "markdown_strict",
        "markdown_phpextra",
        "plain",
    ] {
        assert_eq!(write(format, vec![para("a~b")]), "a~b", "{format}");
        assert_eq!(write(format, vec![para("a~~b")]), "a~~b", "{format}");
    }
}

#[test]
fn commonmark_heading_line_breaks_use_spaces_at_level_three_and_above() {
    let ab = || vec![text("a"), Inline::LineBreak, text("b")];
    assert_eq!(
        write("commonmark", vec![Block::header(1, Attr::default(), ab())]),
        "a\\\nb\n=="
    );
    assert_eq!(
        write("commonmark", vec![Block::header(2, Attr::default(), ab())]),
        "a\\\nb\n--"
    );
    for format in [
        "commonmark",
        "gfm",
        "commonmark_x",
        "commonmark_x+hard_line_breaks",
    ] {
        assert_eq!(
            write(format, vec![Block::header(3, Attr::default(), ab())]),
            "### a b",
            "{format}"
        );
    }
    let sub_lb = vec![Inline::Subscript(ab())];
    assert_eq!(
        write(
            "commonmark_x",
            vec![Block::header(3, Attr::default(), sub_lb.clone())]
        ),
        "### ~a b~"
    );
    assert_eq!(
        write("markdown", vec![Block::header(3, Attr::default(), sub_lb)]),
        "### ~a\\ b~"
    );
}

#[test]
fn inline_math_ending_with_comment_adds_newline() {
    use weavon_ast::MathType::{DisplayMath, InlineMath};
    let m = |kind, s: &str| vec![Block::Para(vec![Inline::Math(kind, s.into())])];
    for (format, input, expected) in [
        ("markdown", (InlineMath, "x % c"), "$x % c\n$"),
        ("markdown", (InlineMath, "% c"), "$% c\n$"),
        ("markdown", (InlineMath, "x % c\n"), "$x % c\n$"),
        ("markdown", (InlineMath, "x \\\\% c"), "$x \\\\% c\n$"),
        ("markdown", (InlineMath, "x \\% c"), "$x \\% c$"),
        ("markdown", (InlineMath, "x % c\ny"), "$x % c\ny$"),
        ("markdown", (DisplayMath, "x % c"), "$$x % c$$"),
        ("commonmark_x", (InlineMath, "x % c"), "$x % c\n$"),
        ("gfm", (InlineMath, "x % c"), "$`x % c\n`$"),
        (
            "markdown-tex_math_dollars+tex_math_single_backslash",
            (InlineMath, "x % c"),
            "\\(x % c\n\\)",
        ),
        (
            "markdown-tex_math_dollars+tex_math_double_backslash",
            (InlineMath, "x % c"),
            "\\\\(x % c\n\\\\)",
        ),
        ("markua", (InlineMath, "x % c"), "`x % c`$"),
    ] {
        assert_eq!(
            write(format, m(input.0, input.1)),
            expected,
            "{format} {:?}",
            input.1
        );
    }
}

#[test]
fn math_fallback_trims_outer_whitespace_for_texmath_only() {
    use weavon_ast::MathType::DisplayMath;
    for (format, want_nosuch, want_sqrt) in [
        ("plain", "$$\n\\nosuch{y} $$", "$$ \\sqrt{ $$"),
        (
            "markdown-tex_math_dollars",
            "$$\n\\\\nosuch{y} $$",
            "$$ \\\\sqrt{ $$",
        ),
    ] {
        let (out, logs) = render_with_logs(
            format,
            document(vec![Block::Para(vec![Inline::Math(
                DisplayMath,
                "\n\\nosuch{y} ".into(),
            )])]),
            WriterOptions::default(),
        );
        assert_eq!(out, want_nosuch, "{format}");
        assert_eq!(
            logs,
            vec![
                "[WARNING] Could not convert TeX math \n  \\nosuch{y} , rendering as TeX:\n  \\nosuch{y}\n         ^\n  unexpected control sequence \\nosuch\n  expecting \"%\", \"\\\\label\", \"\\\\tag\", \"\\\\nonumber\", whitespace or \"\\\\allowbreak\"\n"
            ],
            "{format}"
        );

        let (out2, logs2) = render_with_logs(
            format,
            document(vec![Block::Para(vec![Inline::Math(
                DisplayMath,
                " \\sqrt{ ".into(),
            )])]),
            WriterOptions::default(),
        );
        assert_eq!(out2, want_sqrt, "{format}");
        assert!(
            logs2[0].starts_with(
                "[WARNING] Could not convert TeX math  \\sqrt{ , rendering as TeX:\n  \\sqrt{\n        ^\n  unexpected eof\n"
            ),
            "{format}: {}",
            logs2[0]
        );
    }
}

#[test]
fn math_fallback_preserves_trailing_escaped_space_for_display_math() {
    use weavon_ast::MathType::DisplayMath;
    for format in ["plain", "markdown_strict", "commonmark"] {
        for (tex, want_caret) in [
            ("\\text{\\ ", "  \\text{\\ \n          ^\n"),
            ("\\text{a\\ ", "  \\text{a\\ \n           ^\n"),
        ] {
            let (_out, logs) = render_with_logs(
                format,
                document(vec![Block::Para(vec![Inline::Math(
                    DisplayMath,
                    tex.into(),
                )])]),
                WriterOptions::default(),
            );
            assert_eq!(logs.len(), 1, "{format} {tex:?}");
            assert!(
                logs[0].contains(want_caret),
                "{format} {tex:?}: {}",
                logs[0]
            );
        }
    }
}
