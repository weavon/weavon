use crate::read_markdown;
use crate::tests::read_with;
use weavon_ast::{
    Attr, Block, Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, QuoteType,
    Target,
};
use weavon_core::{Context, Extension, ReaderOptions, default_extensions};

fn blocks(input: &str) -> Vec<Block> {
    read_with(input, "markdown").blocks
}

fn words(text: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    for word in text.split_whitespace() {
        if !inlines.is_empty() {
            inlines.push(Inline::Space);
        }
        inlines.push(Inline::Str(word.into()));
    }
    inlines
}

#[test]
fn raw_tex_overlay_characters() {
    for (command, rest) in [
        (r"\lambda ", "< 1 $ and K > 0"),
        (r"\alpha ", "< x $ y > z"),
    ] {
        let mut expected = vec![Inline::raw_inline(Format::new("tex"), command.into())];
        expected.extend(words(rest));
        assert_eq!(blocks(&format!("{command}{rest}")), [Block::Para(expected)]);
    }
    for text in [r"\lambda < 1 and K > 0", r"\only<beamer><é:+٢-@,|>{x}"] {
        assert_eq!(
            blocks(text),
            [Block::raw_block(Format::new("tex"), text.into())]
        );
    }
    let tex = |s: &str| Inline::raw_inline(Format::new("tex"), s.into());
    let html = |s: &str| Inline::raw_inline(Format::new("html"), s.into());
    for (input, tail) in [
        (r"\foo<article>{x}", vec![tex(r"\foo<article>{x}")]),
        (
            r"\foo<a/b>{ok}",
            vec![tex(r"\foo"), html("<a/b>"), Inline::Str("{ok}".into())],
        ),
        (
            r"\foo<a<b>{ok}",
            vec![
                tex(r"\foo"),
                Inline::Str("<a".into()),
                html("<b>"),
                Inline::Str("{ok}".into()),
            ],
        ),
    ] {
        let mut expected = vec![Inline::Str("X".into()), Inline::Space];
        expected.extend(tail);
        assert_eq!(blocks(&format!("X {input}")), [Block::Para(expected)]);
    }
    let command = format!(r"\only<{}>", "1-".repeat(40));
    assert_eq!(
        blocks(&format!("X {command}!")),
        [Block::Para(vec![
            Inline::Str("X".into()),
            Inline::Space,
            Inline::raw_inline(Format::new("tex"), command.into()),
            Inline::Str("!".into())
        ])]
    );
    for body in ["?", "1.2", "1/2", "a_b", "a\nb", "xml", "", "x\u{a0}y"] {
        let input = weavon_ast::join_text!("X \\foo<", body, ">");
        let document = blocks(&input);
        assert!(
            matches!(&document[..], [Block::Para(xs)] if xs.get(2) == Some(&Inline::raw_inline(Format::new("tex"), "\\foo".into()))),
            "{input:?}"
        );
    }
}

#[test]
fn fence_after_nested_item() {
    let plain = |s| Block::Plain(words(s));
    let lists = |marker, items| match marker {
        "-" => Block::BulletList(items),
        _ => Block::ordered_list(
            ListAttributes {
                start: 1,
                style: ListNumberStyle::Decimal,
                delim: ListNumberDelim::Period,
            },
            items,
        ),
    };
    let code = Block::code_block(Attr::new("", vec!["sh".into()], vec![]), "x".into());
    for marker in ["-", "1."] {
        for fence in ["~~~", "```"] {
            let fence = weavon_ast::join_text!(fence, "sh\nx\n", fence);
            let indent = " ".repeat(marker.len() + 1);
            let nested = lists(marker, vec![vec![plain("b:")]]);
            let item = format!("{marker} a\n{indent}{marker} b:");
            assert_eq!(
                blocks(&format!("{item}\n{fence}")),
                [lists(
                    marker,
                    vec![vec![plain("a"), nested.clone(), code.clone()]]
                )]
            );
            assert_eq!(
                blocks(&format!("{item}\n\n{fence}")),
                [lists(marker, vec![vec![plain("a"), nested]]), code.clone()]
            );
            assert_eq!(
                blocks(&format!("{marker} a\n{fence}")),
                [lists(marker, vec![vec![plain("a")]]), code.clone()]
            );
        }
    }
}

#[test]
fn alternating_quote_context() {
    let double = |s| Inline::Quoted(QuoteType::DoubleQuote, words(s));
    for (input, first, between, second) in [
        (
            r#""He said 'yes" and "no' ok.""#,
            "He said ’yes",
            "and",
            "no’ ok.",
        ),
        (
            r#""say, 'They've got salt," Bible said, "Well, ok.""#,
            "say, ’They’ve got salt,",
            "Bible said,",
            "Well, ok.",
        ),
    ] {
        let mut expected = vec![double(first), Inline::Space];
        expected.extend(words(between));
        expected.extend([Inline::Space, double(second)]);
        assert_eq!(blocks(input), [Block::Para(expected)]);
    }
    let deepest = double("b");
    let inner = Inline::Quoted(
        QuoteType::SingleQuote,
        vec![Inline::Str("a".into()), Inline::Space, deepest],
    );
    assert_eq!(
        blocks(r#""outer 'a "b"' end""#),
        [Block::Para(vec![Inline::Quoted(
            QuoteType::DoubleQuote,
            vec![
                Inline::Str("outer".into()),
                Inline::Space,
                inner,
                Inline::Space,
                Inline::Str("end".into())
            ]
        )])]
    );
}

#[test]
fn single_quotes_around_punctuation() {
    for (input, prefix) in [
        ("a '-'", "a"),
        ("c == '-'", "c =="),
        ("c == '_' || c == '-'", "c == ’_’ || c =="),
    ] {
        let mut expected = words(prefix);
        expected.extend([
            Inline::Space,
            Inline::Quoted(QuoteType::SingleQuote, words("-")),
        ]);
        assert_eq!(blocks(input), [Block::Para(expected)]);
    }
}

#[test]
fn escaped_break_on_its_own_line() {
    for indent in ["", " ", "  "] {
        let input = weavon_ast::join_text!("- a\n", indent, "\\\n- b");
        assert_eq!(
            blocks(&input),
            [Block::BulletList(vec![
                vec![Block::Plain(vec![
                    Inline::Str("a".into()),
                    Inline::LineBreak
                ])],
                vec![Block::Plain(words("b"))]
            ])]
        );
    }
    for (input, breaks) in [("a\n\\\nb", 1), ("a\n\\\n\\\nb", 2), ("a  \n\\\nb", 2)] {
        let mut expected = words("a");
        expected.extend(std::iter::repeat_n(Inline::LineBreak, breaks));
        expected.extend(words("b"));
        assert_eq!(blocks(input), [Block::Para(expected)]);
    }
    let line = vec![
        Inline::Str("a".into()),
        Inline::LineBreak,
        Inline::Str("b".into()),
    ];
    assert_eq!(
        blocks("*a\n\\\nb*"),
        [Block::Para(vec![Inline::Emph(line.clone())])]
    );
    assert_eq!(
        blocks("\"a\n\\\nb\""),
        [Block::Para(vec![Inline::Quoted(
            QuoteType::DoubleQuote,
            line
        )])]
    );
}

/// `expected` is the output of the oracle `pandoc -f markdown -t json`.
fn assert_pandoc_json(input: &str, expected: &str) {
    let actual = weavon_ast::json::to_json(&read_with(input, "markdown"));
    assert_eq!(actual, expected, "input: {input:?}");
}

#[test]
fn a_closing_tag_after_a_void_or_self_closing_tag_stays_in_the_paragraph() {
    for (input, expected) in [
        (
            "<source>\ntext\n</source>\n",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"RawBlock","c":["html","<source>"]},{"t":"Para","c":[{"t":"Str","c":"text"},{"t":"SoftBreak"},{"t":"RawInline","c":["html","</source>"]}]}]}"#,
        ),
        (
            "<embed attr=\"x\">\ntext\n</embed>\nafter\n",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"RawBlock","c":["html","<embed attr=\"x\">"]},{"t":"Para","c":[{"t":"Str","c":"text"},{"t":"SoftBreak"},{"t":"RawInline","c":["html","</embed>"]},{"t":"SoftBreak"},{"t":"Str","c":"after"}]}]}"#,
        ),
        (
            "<track />\ntext\n</track>\n",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"RawBlock","c":["html","<track />"]},{"t":"Para","c":[{"t":"Str","c":"text"},{"t":"SoftBreak"},{"t":"RawInline","c":["html","</track>"]}]}]}"#,
        ),
        (
            "<area>\ntext\n</area>\n",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"RawBlock","c":["html","<area>"]},{"t":"Para","c":[{"t":"Str","c":"text"},{"t":"SoftBreak"},{"t":"RawInline","c":["html","</area>"]}]}]}"#,
        ),
        (
            "<video />\ntext\n</video>\n",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"RawBlock","c":["html","<video />"]},{"t":"Para","c":[{"t":"Str","c":"text"},{"t":"SoftBreak"},{"t":"RawInline","c":["html","</video>"]}]}]}"#,
        ),
        (
            "<hr>\n- a\n</hr>\n",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"RawBlock","c":["html","<hr>"]},{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"a"}]},{"t":"RawBlock","c":["html","</hr>"]}]]}]}"#,
        ),
        (
            "<div>\n<source>\ntext\n</source>\n</div>\n",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Div","c":[["",[],[]],[{"t":"RawBlock","c":["html","<source>"]},{"t":"Para","c":[{"t":"Str","c":"text"},{"t":"SoftBreak"},{"t":"RawInline","c":["html","</source>"]}]}]]}]}"#,
        ),
    ] {
        assert_pandoc_json(input, expected);
    }
}

/// Reads `input` with `autolink_bare_uris` and returns its one paragraph.
fn bare_uri_paragraph(input: &str) -> Vec<Inline> {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    options.extensions.enable(Extension::AutolinkBareUris);
    let mut doc = read_markdown(input, "", &options, &mut Context::pure()).unwrap();
    let Some(Block::Para(inlines)) = doc.blocks.pop() else {
        panic!("Expected a paragraph for {input:?}.");
    };
    assert!(doc.blocks.is_empty(), "{input}");
    inlines
}

/// The Pandoc oracle gave each expected paragraph.
#[test]
fn a_bare_uri_in_a_link_label_is_text() {
    let uri = "https://example.org/x";
    let link =
        |label: Vec<Inline>, url: &str| Inline::link(Attr::default(), label, Target::new(url, ""));
    let text = |text: &str| Inline::Str(text.into());
    for (input, expected) in [
        (
            "[https://example.org/x](https://example.org/x)",
            link(vec![text(uri)], uri),
        ),
        (
            "[me@example.org](mailto:me@example.org)",
            link(vec![text("me@example.org")], "mailto:me@example.org"),
        ),
        (
            "[*https://example.org/x*](y)",
            link(vec![Inline::Emph(vec![text(uri)])], "y"),
        ),
        (
            "[![https://example.org/x](z.png)](y)",
            link(
                vec![Inline::image(
                    Attr::default(),
                    vec![text(uri)],
                    Target::new("z.png", ""),
                )],
                "y",
            ),
        ),
    ] {
        assert_eq!(bare_uri_paragraph(input), [expected], "{input}");
    }
}

/// The Pandoc oracle gave each expected paragraph.
#[test]
fn a_bare_uri_before_a_closing_anchor_tag_is_text() {
    let html = |tag: &str| Inline::raw_inline(Format::new("html"), tag.into());
    for (uri, close) in [
        ("https://example.org/x", "</a>"),
        ("https://example.org/x", "</A >"),
        ("https://example.org/x", "</a/>"),
        ("me@example.org", "</a>"),
    ] {
        assert_eq!(
            bare_uri_paragraph(&format!("<a href=\"y\">{uri}{close}")),
            [html("<a href=\"y\">"), Inline::Str(uri.into()), html(close)],
            "{uri}{close}"
        );
    }
    for after in ["</abbr>", " y</a>", ".</a>"] {
        let input = format!("https://example.org/x{after}");
        let inlines = bare_uri_paragraph(&input);
        assert!(
            matches!(inlines.first(), Some(Inline::Link(_))),
            "{input} gave {inlines:?}"
        );
    }
}

#[test]
fn only_a_complete_closing_anchor_suppresses_a_bare_link() {
    for name in ["a-link", "a:x", "a_x"] {
        for uri in ["https://x", "me@example.org"] {
            let input = format!("<{name}>{uri}</{name}>");
            let inlines = bare_uri_paragraph(&input);
            assert!(
                matches!(
                    inlines.as_slice(),
                    [Inline::RawInline(_), Inline::Link(_), Inline::RawInline(_)]
                ),
                "{input} gave {inlines:?}"
            );
        }
    }
    assert!(matches!(
        bare_uri_paragraph("https://x</a").first(),
        Some(Inline::Link(_))
    ));
}

#[test]
fn abbreviations_keep_nbsp_with_autolink_bare_uris() {
    let expected = [Block::Para(vec![
        Inline::Str("See".into()),
        Inline::Space,
        Inline::Str("e.g.\u{00a0}Mr.\u{00a0}Smith.".into()),
    ])];
    for (format, extra) in [
        ("markdown", &[Extension::AutolinkBareUris][..]),
        ("markdown_github", &[Extension::Smart][..]),
        (
            "markdown_mmd",
            &[Extension::Smart, Extension::AutolinkBareUris][..],
        ),
    ] {
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions(format);
        for &ext in extra {
            options.extensions.enable(ext);
        }
        let mut context = Context::pure();
        let doc = read_markdown("See e.g. Mr. Smith.", "", &options, &mut context).unwrap();
        assert_eq!(doc.blocks, expected, "{format}");
    }

    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    options.extensions.enable(Extension::AutolinkBareUris);
    let mut context = Context::pure();
    let doc = read_markdown(
        "Visit https://example.com e.g. Dr. Jones.",
        "",
        &options,
        &mut context,
    )
    .unwrap();
    assert_eq!(
        doc.blocks,
        [Block::Para(vec![
            Inline::Str("Visit".into()),
            Inline::Space,
            Inline::link(
                Attr::new("", vec!["uri".into()], vec![]),
                vec![Inline::Str("https://example.com".into())],
                Target::new("https://example.com", ""),
            ),
            Inline::Space,
            Inline::Str("e.g.\u{00a0}Dr.\u{00a0}Jones.".into()),
        ])]
    );
}

/// The Pandoc oracle gave each expected link.
#[test]
fn each_known_scheme_starts_a_bare_uri() {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    options.extensions.enable(Extension::AutolinkBareUris);
    for uri in [
        "ssh://git@example.org/x.git",
        "git://example.org/x.git",
        "doi:10.1000/182",
        "view-source:x",
    ] {
        let doc = read_markdown(uri, "", &options, &mut Context::pure()).unwrap();
        let link = Inline::link(
            Attr::new("", vec!["uri".into()], vec![]),
            vec![Inline::Str(uri.into())],
            Target::new(uri, ""),
        );
        assert_eq!(doc.blocks, [Block::Para(vec![link])], "{uri}");
    }
}

#[test]
fn custom_non_ascii_abbreviation_joins_after_ascii_prefix() {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    options.abbreviations = ["café".into()].into_iter().collect();
    let mut context = Context::pure();
    let doc = read_markdown("café bar", "", &options, &mut context).unwrap();
    assert_eq!(
        doc.blocks,
        [Block::Para(vec![Inline::Str("café\u{00a0}bar".into())])]
    );
}

#[test]
fn math_spans_keep_outer_newlines_and_trailing_backslash_space() {
    use weavon_ast::MathType::{DisplayMath, InlineMath};
    for (format, input, expected) in [
        ("markdown", "$$ x+y $$", (DisplayMath, "x+y")),
        ("markdown", "$$\n  x+y  \n$$", (DisplayMath, "\nx+y\n")),
        ("markdown", "$$ \n x \n $$", (DisplayMath, "\nx\n")),
        ("markdown", "$$ \n $$", (DisplayMath, "\n")),
        ("markdown", "$$  $$", (DisplayMath, "")),
        ("markdown", "$a\\\\$", (InlineMath, "a\\\\ ")),
        ("markdown", "$$a\\\\$$", (DisplayMath, "a\\\\ ")),
        ("markdown", "$$a\\\\  $$", (DisplayMath, "a\\\\ ")),
        ("markdown", "$$a\\\\ \n$$", (DisplayMath, "a\\\\\n")),
        ("markdown", "$$a\\ $$", (DisplayMath, "a\\ ")),
        ("markdown", "$$a\\ \n$$", (DisplayMath, "a\\\n")),
        ("markdown", "$a % c \n$", (InlineMath, "a % c\n")),
        (
            "markdown+tex_math_single_backslash",
            "\\(a\\\\\\)",
            (InlineMath, "a\\\\ "),
        ),
        (
            "markdown+tex_math_single_backslash",
            "\\[\n  x  \n\\]",
            (DisplayMath, "\nx\n"),
        ),
        (
            "markdown+tex_math_double_backslash",
            "\\\\(\n  x  \n\\\\)",
            (InlineMath, "\nx\n"),
        ),
        (
            "markdown+tex_math_double_backslash",
            "\\\\[a\\\\\\\\\\\\]",
            (DisplayMath, "a\\\\\\\\ "),
        ),
    ] {
        let mut options = ReaderOptions::default();
        options.extensions = weavon_core::FormatSpec::parse(format).extensions().unwrap();
        let mut context = Context::pure();
        let doc = read_markdown(input, "", &options, &mut context).unwrap();
        assert_eq!(
            doc.blocks,
            [Block::Para(vec![Inline::Math(
                expected.0,
                expected.1.into()
            )])],
            "{format} {input:?}"
        );
    }
}

fn read_spec(input: &str, format: &str) -> Vec<Block> {
    let mut options = ReaderOptions::default();
    options.extensions = weavon_core::FormatSpec::parse(format).extensions().unwrap();
    let mut context = Context::pure();
    read_markdown(input, "", &options, &mut context)
        .unwrap()
        .blocks
}

#[test]
fn raw_void_html_tags_do_not_search_for_closers() {
    let html = |s: &str| Block::raw_block(Format::new("html"), s.into());
    assert_eq!(
        read_spec(
            "<div markdown=1>\n<hr>\n</div>\n</hr>\n</div>\n",
            "markdown+markdown_attribute"
        ),
        [
            Block::div(
                Attr::new("", vec![], vec![("markdown".into(), "1".into())]),
                vec![html("<hr>")]
            ),
            html("</hr>"),
            html("</div>"),
        ]
    );
    for tag in ["hr", "col", "meta"] {
        let input = format!("<{tag}>\nx\n</{tag}>\n");
        let got = read_spec(&input, "markdown_strict");
        assert_eq!(
            got,
            [
                html(&format!("<{tag}>")),
                Block::Para(vec![
                    Inline::Str("x".into()),
                    Inline::SoftBreak,
                    Inline::raw_inline(Format::new("html"), format!("</{tag}>").into()),
                ]),
            ],
            "{tag}"
        );
    }
}

#[test]
fn raw_html_blocks_close_implicitly_on_incompatible_open_tags() {
    let html = |s: &str| Block::raw_block(Format::new("html"), s.into());
    assert_eq!(
        read_spec(
            "<p><div>x</div></p>\n\n<ul><li>a<li>b</ul>\n\n<table><tr><td>a<tr><td>b</table>\n\n<p>q<p>r\n\nend\n",
            "markdown_strict"
        ),
        [
            html("<p>"),
            html("<div>x</div>"),
            html("</p>"),
            html("<ul><li>a<li>b</ul>"),
            html("<table><tr><td>a<tr><td>b</table>"),
            html("<p>"),
            Block::Para(vec![
                Inline::Str("q".into()),
                Inline::raw_inline(Format::new("html"), "<p>".into()),
                Inline::Str("r".into()),
            ]),
            Block::Para(vec![Inline::Str("end".into())]),
        ]
    );
    assert_eq!(
        read_spec("<p>\n<p/>\n</p>\n", "markdown_strict"),
        [html("<p>"), html("<p/>"), html("</p>")]
    );
    assert_eq!(
        read_spec(
            "<thead>\n<thead>\n<tbody>\n</thead>\n</thead>\n",
            "markdown_strict"
        ),
        [
            html("<thead>"),
            html("<thead>"),
            html("<tbody>"),
            html("</thead>"),
            html("</thead>"),
        ]
    );
    assert_eq!(
        read_spec("<colgroup>\n<tr>\n</colgroup>\n", "markdown_strict"),
        [html("<colgroup>"), html("<tr>"), html("</colgroup>")]
    );
    assert_eq!(
        read_spec("<head>\n<body>\n</head>\n", "markdown_strict"),
        [html("<head>"), html("<body>"), html("</head>")]
    );
    assert_eq!(
        read_spec("<td>a\n<tr>b\n</td>\n", "markdown_strict"),
        [
            html("<td>"),
            Block::Para(vec![
                Inline::Str("a".into()),
                Inline::SoftBreak,
                Inline::raw_inline(Format::new("html"), "<tr>".into()),
                Inline::Str("b".into()),
                Inline::SoftBreak,
                Inline::raw_inline(Format::new("html"), "</td>".into()),
            ]),
        ]
    );
    assert_eq!(
        read_spec("<dt>a\n<dd>b\n</dt>\n", "markdown_strict"),
        [
            html("<dt>"),
            Block::Para(vec![
                Inline::Str("a".into()),
                Inline::SoftBreak,
                Inline::raw_inline(Format::new("html"), "<dd>".into()),
                Inline::Str("b".into()),
                Inline::SoftBreak,
                Inline::raw_inline(Format::new("html"), "</dt>".into()),
            ]),
        ]
    );
    assert_eq!(
        read_spec(
            "<p>\n*x*\n<div>y</div>\n</p>\n",
            "markdown+markdown_attribute"
        ),
        [
            html("<p>"),
            Block::Plain(vec![Inline::Emph(vec![Inline::Str("x".into())])]),
            Block::div(
                Attr::default(),
                vec![Block::Plain(vec![Inline::Str("y".into())])]
            ),
            html("</p>"),
        ]
    );
    for kept in [
        "<p>\n<!-- <div> -->\n</p>",
        "<p>\n</div>\n</p>",
        "<p>\n<span title=\"<div>\">\n</p>",
    ] {
        assert_eq!(
            read_spec(&format!("{kept}\n"), "markdown_strict"),
            [html(kept)],
            "{kept:?}"
        );
    }
}

#[test]
fn raw_tex_commands_accept_multiline_definition_and_parbox_arguments() {
    for raw in [
        "\\renewcommand\n{\\y}\n{</div>}",
        "\\parbox%\n{a}{b}",
        "\\NewDocumentCommand\n{\\y}\n{m}\n{#1}",
        "\\NewDocumentEnvironment\n{foo}\n{m}\n{a}\n{b}",
        "\\def\n\\y\n{a}",
        "\\renewcommand\n\\y\n{a}",
    ] {
        assert_eq!(
            blocks(&format!("{raw}\n")),
            [Block::raw_block(Format::new("tex"), raw.into())],
            "{raw:?}"
        );
    }
    for text in ["\\def\n{\\y}\n{a}\n", "\\let\n\\y\n\\z\n"] {
        assert!(
            matches!(blocks(text).as_slice(), [Block::Para(_)]),
            "{text:?}"
        );
    }
}

#[test]
fn unclosed_raw_tex_brace_keeps_command_and_remainder_as_text() {
    assert_eq!(
        blocks("Broken $\\frac{1$ math.\n"),
        [Block::Para(vec![
            Inline::Str("Broken".into()),
            Inline::Space,
            Inline::Str("$".into()),
            Inline::raw_inline(Format::new("tex"), "\\frac".into()),
            Inline::Str("{1$".into()),
            Inline::Space,
            Inline::Str("math.".into()),
        ])]
    );
    assert_eq!(
        blocks("Broken $\\frac{1}{2$ math.\n"),
        [Block::Para(vec![
            Inline::Str("Broken".into()),
            Inline::Space,
            Inline::Str("$".into()),
            Inline::raw_inline(Format::new("tex"), "\\frac{1}".into()),
            Inline::Str("{2$".into()),
            Inline::Space,
            Inline::Str("math.".into()),
        ])]
    );
}

#[test]
fn bare_links_respect_word_boundaries() {
    for input in [
        "foo.ssh://host",
        "word.doi:10.1000/182",
        "foo.git://x",
        "a.sftp://host",
        "x.http://a",
        "word.https://x",
        "..ssh://host",
        ".me@example.org",
    ] {
        assert_eq!(
            bare_uri_paragraph(input),
            [Inline::Str(input.into())],
            "{input}"
        );
    }
    for (input, uri) in [
        ("...ssh://host", "ssh://host"),
        (r"\.ssh://host", "ssh://host"),
        ("(ssh://host)", "ssh://host"),
        ("go. ssh://host", "ssh://host"),
        ("[http://example.org/x]", "http://example.org/x"),
        ("*x*http://a", "http://a"),
    ] {
        let link = Inline::link(
            Attr::new("", vec!["uri".into()], vec![]),
            vec![Inline::Str(uri.into())],
            Target::new(uri, ""),
        );
        assert!(bare_uri_paragraph(input).contains(&link), "{input}");
    }
}
