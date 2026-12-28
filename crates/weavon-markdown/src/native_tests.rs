//! Tests of the native-only syntax: `x_alerts`, `x_callouts`, `x_embeds`,
//! `x_block_refs`, `x_tags`, `x_criticmarkup` and the Obsidian preset.

use weavon_ast::callout::{Callout, CalloutCollapse, CalloutKind};
use weavon_ast::walk::{query_blocks, query_inlines};
use weavon_ast::{Attr, Block, Inline, Pandoc, Target};
use weavon_core::{Context, Extension, Extensions, ReaderOptions, default_extensions};

use crate::{obsidian_extensions, read_markdown, read_obsidian};

const NATIVE: [Extension; 6] = [
    Extension::XAlerts,
    Extension::XCallouts,
    Extension::XEmbeds,
    Extension::XBlockRefs,
    Extension::XTags,
    Extension::XCriticmarkup,
];

fn read_exts(text: &str, extensions: Extensions) -> Pandoc {
    let mut options = ReaderOptions::default();
    options.extensions = extensions;
    let mut context = Context::pure();
    read_markdown(text, "", &options, &mut context).unwrap()
}

/// Reads with the `markdown` defaults and `extra`.
fn read(text: &str, extra: &[Extension]) -> Pandoc {
    let mut extensions = default_extensions("markdown");
    for extension in extra {
        extensions.enable(*extension);
    }
    read_exts(text, extensions)
}

fn json(doc: &Pandoc) -> String {
    weavon_ast::json::to_json(doc)
}

fn para(text: &str) -> Block {
    Block::Para(words(text))
}

fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (k, word) in text.split(' ').enumerate() {
        if k > 0 {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(word.into()));
    }
    out
}

fn span(classes: &[&str], pairs: &[(&str, &str)], body: Vec<Inline>) -> Inline {
    Inline::span(attr("", classes, pairs), body)
}

fn attr(id: &str, classes: &[&str], pairs: &[(&str, &str)]) -> Attr {
    Attr::new(
        id,
        classes.iter().map(|c| (*c).into()).collect(),
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
    )
}

fn callout(
    kind: CalloutKind,
    title: Option<&str>,
    collapse: CalloutCollapse,
    body: Vec<Block>,
) -> Block {
    let mut callout = Callout::new(kind, body);
    callout.title = title.map(Into::into);
    callout.collapse = collapse;
    callout.into_block()
}

fn first_para(doc: &Pandoc) -> &[Inline] {
    match doc.blocks.first() {
        Some(Block::Para(inlines) | Block::Plain(inlines)) => inlines,
        other => panic!("no paragraph: {other:?}"),
    }
}

/// Tells whether the document has an element with one of the classes that
/// the native syntax makes.
fn has_native_node(doc: &Pandoc) -> bool {
    const CLASSES: [&str; 8] = [
        "callout",
        "obsidian-embed",
        "block-ref",
        "tag",
        "insertion",
        "deletion",
        "mark",
        "comment",
    ];
    let native = |attr: &Attr| CLASSES.iter().any(|c| attr.has_class(c));
    let mut found = false;
    query_blocks(doc, |block| {
        found |= matches!(block, Block::Div(b) if native(&b.0));
    });
    query_inlines(doc, |inline| {
        found |= matches!(inline, Inline::Span(b) if native(&b.0))
            || matches!(inline, Inline::Image(b) if native(&b.0));
    });
    found
}

// x_alerts

#[test]
fn citation_keys_use_the_letter_classes_of_the_reader_mode() {
    for (input, compat, native) in [
        ("हिन्दी", "ह", "हिन्दी"),
        ("বাংলা", "ব", "বাংলা"),
        ("தமிழ்", "தம", "தமிழ்"),
        ("عَرَبِيّ", "ع", "عَرَبِيّ"),
        ("שָׁלוֹם", "ש", "שָׁלוֹם"),
        ("a\u{11f04}", "a\u{11f04}", "a\u{11f04}"),
        ("a\u{1c89}", "a", "a\u{1c89}"),
        ("a\u{16ea0}", "a", "a"),
        ("a\u{a7dd}", "a", "a"),
    ] {
        for (native_features, expected) in [(false, compat), (true, native)] {
            let mut options = ReaderOptions::default();
            options.extensions = default_extensions("markdown");
            options.native_features = native_features;
            for text in [format!("[@{input}]"), format!("@{input}")] {
                let doc = read_markdown(&text, "", &options, &mut Context::pure()).unwrap();
                let Some(Inline::Cite(cite)) = first_para(&doc).first() else {
                    panic!("no citation in {text}");
                };
                assert_eq!(cite.0[0].id, expected, "{text}, native {native_features}");
            }
        }
    }
}

#[test]
fn x_alerts_reads_the_five_github_alerts() {
    for (marker, kind) in [
        ("[!NOTE]", CalloutKind::Note),
        ("[!TIP]  ", CalloutKind::Tip),
        ("[!important]", CalloutKind::Important),
        ("[!Warning]", CalloutKind::Warning),
        ("[!CAUTION]", CalloutKind::Caution),
    ] {
        let doc = read(
            &format!("> {marker}\n> Body text.\n"),
            &[Extension::XAlerts],
        );
        assert_eq!(
            doc.blocks,
            [callout(
                kind,
                None,
                CalloutCollapse::None,
                vec![para("Body text.")]
            )],
            "{marker}"
        );
    }
}

#[test]
fn x_alerts_alone_keeps_other_headers_as_block_quotes() {
    for source in [
        "> [!NOTE] Title\n> Body",
        "> [!TIP]+\n> Body",
        "> [!info]\n> Body",
        "> [!hint]\n> Body",
        "> Plain quote",
    ] {
        let doc = read(source, &[Extension::XAlerts]);
        assert!(
            matches!(doc.blocks.as_slice(), [Block::BlockQuote(_)]),
            "{source}: {:?}",
            doc.blocks
        );
        assert_eq!(json(&doc), json(&read(source, &[])), "{source}");
    }
}

#[test]
fn x_alerts_takes_precedence_over_pandoc_alerts() {
    let doc = read(
        "> [!NOTE]\n> Body",
        &[Extension::Alerts, Extension::XAlerts],
    );
    assert_eq!(
        doc.blocks,
        [callout(
            CalloutKind::Note,
            None,
            CalloutCollapse::None,
            vec![para("Body")]
        )]
    );
}

// x_callouts

#[test]
fn x_callouts_reads_fold_markers_and_titles() {
    let cases = [
        (
            "> [!tip]+ Helpful Title\n> Body",
            CalloutKind::Tip,
            Some("Helpful Title"),
            CalloutCollapse::Open,
        ),
        (
            "> [!warning]- Hidden\n> Body",
            CalloutKind::Warning,
            Some("Hidden"),
            CalloutCollapse::Closed,
        ),
        (
            "> [!NOTE]\n> Body",
            CalloutKind::Note,
            None,
            CalloutCollapse::None,
        ),
        (
            "> [!faq]-\n> Body",
            CalloutKind::Question,
            None,
            CalloutCollapse::Closed,
        ),
        (
            "> [!example] An *example* title\n> Body",
            CalloutKind::Example,
            Some("An *example* title"),
            CalloutCollapse::None,
        ),
    ];
    for (source, kind, title, collapse) in cases {
        let doc = read(source, &[Extension::XCallouts]);
        assert_eq!(
            doc.blocks,
            [callout(kind, title, collapse, vec![para("Body")])],
            "{source}"
        );
    }
}

#[test]
fn x_callouts_reads_each_kind_and_alias() {
    let names = [
        ("note", "note"),
        ("tip", "tip"),
        ("hint", "tip"),
        ("important", "important"),
        ("warning", "warning"),
        ("caution", "caution"),
        ("attention", "warning"),
        ("info", "info"),
        ("abstract", "abstract"),
        ("summary", "abstract"),
        ("tldr", "abstract"),
        ("todo", "todo"),
        ("success", "success"),
        ("check", "success"),
        ("done", "success"),
        ("question", "question"),
        ("help", "question"),
        ("faq", "question"),
        ("failure", "failure"),
        ("fail", "failure"),
        ("missing", "failure"),
        ("danger", "danger"),
        ("error", "danger"),
        ("bug", "bug"),
        ("example", "example"),
        ("quote", "quote"),
        ("cite", "quote"),
        ("Recipe", "recipe"),
        ("my-kind", "my-kind"),
    ];
    for (name, canonical) in names {
        let doc = read(&format!("> [!{name}]\n> Body"), &[Extension::XCallouts]);
        let [block] = doc.blocks.as_slice() else {
            panic!("{name}: {:?}", doc.blocks);
        };
        let callout = Callout::from_block(block).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(callout.kind.as_str(), canonical, "{name}");
        assert_eq!(callout.body, [para("Body")], "{name}");
    }
}

#[test]
fn x_callouts_nest_inside_callout_bodies() {
    let source = "> [!note] Outer\n> Outer body.\n>\n> > [!warning]- Inner\n> > Inner body.\n";
    let doc = read(source, &[Extension::XCallouts]);
    let inner = callout(
        CalloutKind::Warning,
        Some("Inner"),
        CalloutCollapse::Closed,
        vec![para("Inner body.")],
    );
    assert_eq!(
        doc.blocks,
        [callout(
            CalloutKind::Note,
            Some("Outer"),
            CalloutCollapse::None,
            vec![para("Outer body."), inner]
        )]
    );
}

#[test]
fn x_callouts_with_a_title_only_has_an_empty_body() {
    let doc = read("> [!info] Just a title", &[Extension::XCallouts]);
    assert_eq!(
        doc.blocks,
        [callout(
            CalloutKind::Info,
            Some("Just a title"),
            CalloutCollapse::None,
            vec![]
        )]
    );
}

#[test]
fn x_callouts_keeps_quotes_without_a_header() {
    for source in [
        "> Plain quote\n> more",
        "> [!tip]x\n> Body",
        "> [!two words]\n> Body",
        "> Text [!note]\n> Body",
    ] {
        let doc = read(source, &[Extension::XCallouts, Extension::XAlerts]);
        assert_eq!(json(&doc), json(&read(source, &[])), "{source}");
    }
}

// x_embeds

#[test]
fn x_embeds_reads_images_with_sizes_and_alt_text() {
    let image = |pairs: &[(&str, &str)], alt: Vec<Inline>, src: &str| {
        Inline::image(
            attr("", &["obsidian-embed"], pairs),
            alt,
            Target::new(src, ""),
        )
    };
    let cases = [
        (
            "![[image.png|300]]",
            image(&[("width", "300")], vec![], "image.png"),
        ),
        (
            "![[photo.JPG|300x200]]",
            image(&[("width", "300"), ("height", "200")], vec![], "photo.JPG"),
        ),
        (
            "![[pic.webp|A cat]]",
            image(&[], words("A cat"), "pic.webp"),
        ),
        (
            "![[dir/d.avif]]",
            image(&[], words("dir/d.avif"), "dir/d.avif"),
        ),
    ];
    for (source, expected) in cases {
        let doc = read(source, &[Extension::XEmbeds]);
        assert_eq!(first_para(&doc), [expected], "{source}");
    }
}

#[test]
fn x_embeds_reads_notes_with_headings_block_refs_and_aliases() {
    let cases = [
        (
            "![[Note]]",
            span(
                &["obsidian-embed"],
                &[("data-target", "Note")],
                words("Note"),
            ),
        ),
        (
            "![[My Note#Some Heading]]",
            span(
                &["obsidian-embed"],
                &[("data-target", "My Note"), ("data-heading", "Some Heading")],
                words("My Note"),
            ),
        ),
        (
            "![[Note#^abc-123]]",
            span(
                &["obsidian-embed"],
                &[("data-target", "Note"), ("data-block-ref", "abc-123")],
                words("Note"),
            ),
        ),
        (
            "![[Note#Heading|Shown text]]",
            span(
                &["obsidian-embed"],
                &[
                    ("data-target", "Note"),
                    ("data-heading", "Heading"),
                    ("data-alias", "Shown text"),
                ],
                words("Shown text"),
            ),
        ),
    ];
    for (source, expected) in cases {
        let doc = read(source, &[Extension::XEmbeds]);
        assert_eq!(first_para(&doc), [expected], "{source}");
    }
    let doc = read("See ![[Note]] here.", &[Extension::XEmbeds]);
    assert!(matches!(
        first_para(&doc),
        [
            Inline::Str(_),
            Inline::Space,
            Inline::Span(..),
            Inline::Space,
            Inline::Str(_)
        ]
    ));
}

#[test]
fn x_embeds_leaves_other_brackets_alone() {
    for source in ["![alt](x.png)", "![[a]", "![[a\nb]]", "![[ ]]", "![[a[b]]"] {
        let doc = read(source, &[Extension::XEmbeds]);
        assert_eq!(json(&doc), json(&read(source, &[])), "{source}");
    }
}

// x_block_refs

#[test]
fn x_block_refs_anchors_a_trailing_block_id() {
    let anchor = |id: &str| Inline::span(attr(id, &["block-ref"], &[]), vec![]);
    let doc = read("Some text ^abc-123", &[Extension::XBlockRefs]);
    let mut expected = words("Some text");
    expected.push(anchor("abc-123"));
    assert_eq!(doc.blocks, [Block::Para(expected)]);

    let doc = read("Line one\n^id1", &[Extension::XBlockRefs]);
    let mut expected = words("Line one");
    expected.push(anchor("id1"));
    assert_eq!(doc.blocks, [Block::Para(expected)]);

    let doc = read("- item ^x9\n- other", &[Extension::XBlockRefs]);
    let Some(Block::BulletList(items)) = doc.blocks.first() else {
        panic!("{:?}", doc.blocks);
    };
    assert_eq!(
        items[0],
        [Block::Plain(vec![Inline::Str("item".into()), anchor("x9")])]
    );

    let doc = read("| a |\n|---|\n| b |\n\n^table-id", &[Extension::XBlockRefs]);
    assert_eq!(
        doc.blocks.last(),
        Some(&Block::Para(vec![anchor("table-id")]))
    );
}

#[test]
fn x_block_refs_needs_a_clean_id_after_white_space() {
    for source in ["text^abc", "text ^bad_id", "text ^", "text ^abc.", "^a b"] {
        let doc = read(source, &[Extension::XBlockRefs]);
        assert_eq!(json(&doc), json(&read(source, &[])), "{source}");
    }
}

// x_tags

#[test]
fn x_tags_reads_tags_after_white_space() {
    let tag = |name: &str| {
        span(
            &["tag"],
            &[("data-tag", name)],
            vec![Inline::Str(format!("#{name}").into())],
        )
    };
    let doc = read("#tag and #foo/bar-baz.", &[Extension::XTags]);
    assert_eq!(
        first_para(&doc),
        [
            tag("tag"),
            Inline::Space,
            Inline::Str("and".into()),
            Inline::Space,
            tag("foo/bar-baz"),
            Inline::Str(".".into()),
        ]
    );
    let doc = read("Text\n#nested/tag/", &[Extension::XTags]);
    assert_eq!(
        first_para(&doc),
        [
            Inline::Str("Text".into()),
            Inline::SoftBreak,
            tag("nested/tag"),
            Inline::Str("/".into()),
        ]
    );
}

#[test]
fn x_tags_ignores_numbers_colors_code_links_and_urls() {
    for source in [
        "Issue #123 and color #ff00aa.",
        "Code `#tag` here.",
        "A [#tag](https://x.org) link.",
        "Go to <https://example.com/#frag>.",
        "Word#tag and C# here.",
        "(#tag)",
    ] {
        let doc = read(source, &[Extension::XTags]);
        assert_eq!(json(&doc), json(&read(source, &[])), "{source}");
        assert!(!has_native_node(&doc), "{source}");
    }
    let mut extensions = default_extensions("markdown");
    extensions.enable(Extension::AutolinkBareUris);
    let source = "See https://example.com/#frag now";
    let plain = read_exts(source, extensions);
    extensions.enable(Extension::XTags);
    assert_eq!(json(&read_exts(source, extensions)), json(&plain));
}

// x_criticmarkup

#[test]
fn x_criticmarkup_reads_each_form() {
    let critic = |class: &str, body: Vec<Inline>| span(&[class], &[], body);
    let cases = [
        (
            "{++inserted text++}",
            vec![critic("insertion", words("inserted text"))],
        ),
        (
            "{--deleted text--}",
            vec![critic("deletion", words("deleted text"))],
        ),
        (
            "{~~old text~>new text~~}",
            vec![
                critic("deletion", words("old text")),
                critic("insertion", words("new text")),
            ],
        ),
        (
            "{==highlighted text==}",
            vec![critic("mark", words("highlighted text"))],
        ),
        (
            "{>>comment text<<}",
            vec![critic("comment", words("comment text"))],
        ),
    ];
    for (source, expected) in cases {
        let doc = read(source, &[Extension::XCriticmarkup]);
        assert_eq!(first_para(&doc), expected, "{source}");
    }
}

#[test]
fn x_criticmarkup_reads_formatting_inside_and_text_around() {
    let doc = read(
        "a{++*new* `x`++}b and {~~**old**~>_new_~~}.",
        &[Extension::XCriticmarkup],
    );
    assert_eq!(
        first_para(&doc),
        [
            Inline::Str("a".into()),
            span(
                &["insertion"],
                &[],
                vec![
                    Inline::Emph(vec![Inline::Str("new".into())]),
                    Inline::Space,
                    Inline::code(Attr::default(), "x".into()),
                ]
            ),
            Inline::Str("b".into()),
            Inline::Space,
            Inline::Str("and".into()),
            Inline::Space,
            span(
                &["deletion"],
                &[],
                vec![Inline::Strong(vec![Inline::Str("old".into())])]
            ),
            span(
                &["insertion"],
                &[],
                vec![Inline::Emph(vec![Inline::Str("new".into())])]
            ),
            Inline::Str(".".into()),
        ]
    );
}

#[test]
fn x_criticmarkup_leaves_unclosed_delimiters_as_text() {
    for source in [
        "{++open text",
        "{--open",
        "{~~a~~} no arrow",
        "{==open",
        "{>>open",
        "{x} and {{y}}",
        "a{b} c",
    ] {
        let doc = read(source, &[Extension::XCriticmarkup]);
        assert_eq!(json(&doc), json(&read(source, &[])), "{source}");
        assert!(!has_native_node(&doc), "{source}");
    }
}

#[test]
fn x_criticmarkup_closers_skip_escapes_and_code_spans() {
    let str = |text: &str| Inline::Str(text.into());
    let cases = [
        (
            r"{++a \++} b++}",
            vec![span(
                &["insertion"],
                &[],
                vec![str("a"), Inline::Space, str("++}"), Inline::Space, str("b")],
            )],
        ),
        (
            r"{++a ++\} b++}",
            vec![span(
                &["insertion"],
                &[],
                vec![str("a"), Inline::Space, str("++}"), Inline::Space, str("b")],
            )],
        ),
        (
            "{--`--}` x--}",
            vec![span(
                &["deletion"],
                &[],
                vec![
                    Inline::code(Attr::default(), "--}".into()),
                    Inline::Space,
                    str("x"),
                ],
            )],
        ),
        (
            r"{~~a \~> b~>c~~}",
            vec![
                span(
                    &["deletion"],
                    &[],
                    vec![str("a"), Inline::Space, str("~>"), Inline::Space, str("b")],
                ),
                span(&["insertion"], &[], vec![str("c")]),
            ],
        ),
        (r"\{++a++}", vec![str("{++a++}")]),
        (
            r"{++a\\++}",
            vec![span(&["insertion"], &[], vec![str(r"a\")])],
        ),
    ];
    for (source, expected) in cases {
        let doc = read(source, &[Extension::XCriticmarkup]);
        assert_eq!(first_para(&doc), expected, "{source}");
    }
    // A closer that is escaped or in code leaves the opener unclosed.
    for source in [r"{++a \++}", "{++`++}`"] {
        let doc = read(source, &[Extension::XCriticmarkup]);
        assert!(!has_native_node(&doc), "{source}");
    }
}

// The Obsidian preset

#[test]
fn obsidian_extensions_is_markdown_with_the_obsidian_set() {
    let extensions = obsidian_extensions();
    for extension in [
        Extension::WikilinksTitleAfterPipe,
        Extension::TexMathDollars,
        Extension::YamlMetadataBlock,
        Extension::TaskLists,
        Extension::PipeTables,
        Extension::Strikeout,
        Extension::Footnotes,
        Extension::FencedCodeBlocks,
        Extension::BacktickCodeBlocks,
        Extension::FencedCodeAttributes,
        Extension::AutolinkBareUris,
        Extension::SpaceInAtxHeader,
        Extension::XCallouts,
        Extension::XAlerts,
        Extension::XEmbeds,
        Extension::XBlockRefs,
        Extension::XTags,
    ] {
        assert!(extensions.contains(extension), "{}", extension.name());
    }
    assert!(!extensions.contains(Extension::XCriticmarkup));
    assert!(
        default_extensions("markdown")
            .iter()
            .filter(|e| *e != Extension::BlankBeforeBlockquote)
            .all(|e| extensions.contains(e))
    );
    assert!(!extensions.contains(Extension::BlankBeforeBlockquote));
}

#[test]
fn read_obsidian_reads_a_vault_note() {
    let source = "---\ntitle: Vault\n---\n\n#project See [[Other Note|other]] and ![[d.png|200]].\n\n> [!tip]+ Remember\n> A fact. ^fact-1\n";
    let mut context = Context::pure();
    let doc = read_obsidian(source, "", &ReaderOptions::default(), &mut context).unwrap();
    assert!(doc.meta.get("title").is_some());
    let inlines = first_para(&doc);
    assert!(matches!(&inlines[0], Inline::Span(b) if b.0.has_class("tag")));
    assert!(
        inlines
            .iter()
            .any(|x| matches!(x, Inline::Link(b) if b.0.has_class("wikilink")))
    );
    assert!(inlines.iter().any(
        |x| matches!(x, Inline::Image(b) if b.0.has_class("obsidian-embed") && b.0.get("width") == Some("200"))
    ));
    let Some(Block::Div(..)) = doc.blocks.get(1) else {
        panic!("{:?}", doc.blocks);
    };
    let callout = Callout::from_block(&doc.blocks[1]).unwrap();
    assert_eq!(callout.kind, CalloutKind::Tip);
    assert_eq!(callout.collapse, CalloutCollapse::Open);
    assert!(matches!(
        callout.body.as_slice(),
        [Block::Para(inlines)] if matches!(inlines.last(), Some(Inline::Span(b)) if b.0.id == "fact-1")
    ));
}

// Compatibility: without the `x_` extensions, nothing changes.

const ALL_CONSTRUCTS: &str = "> [!NOTE]\n> Alert body.\n\n> [!tip]+ Title\n> Callout body.\n\n![[image.png|300]] and ![[Note#Head|Alias]]\n\nText with an id ^block-1\n\n#tag and #foo/bar here.\n\n{++ins++} {--del--} {~~a~>b~~} {==hi==} {>>note<<}\n";

#[test]
fn without_x_extensions_each_construct_is_ordinary_markdown() {
    for format in [
        "markdown",
        "markdown_strict",
        "markdown_phpextra",
        "markdown_mmd",
    ] {
        let doc = read_exts(ALL_CONSTRUCTS, default_extensions(format));
        assert!(!has_native_node(&doc), "{format}: {:?}", doc.blocks);
    }
    let doc = read(ALL_CONSTRUCTS, &[]);
    assert!(matches!(doc.blocks[0], Block::BlockQuote(_)));
    assert!(matches!(doc.blocks[1], Block::BlockQuote(_)));
    let text = |k: usize| match &doc.blocks[k] {
        Block::Para(inlines) => weavon_core::shared::stringify(inlines),
        other => panic!("{other:?}"),
    };
    assert!(text(3).ends_with("^block-1"));
    assert!(text(4).starts_with("#tag"));
    assert!(text(5).starts_with("{++ins++}"));
}

#[test]
fn each_x_extension_changes_only_its_construct() {
    let plain = read(ALL_CONSTRUCTS, &[]);
    for extension in NATIVE {
        let doc = read(ALL_CONSTRUCTS, &[extension]);
        assert_ne!(json(&doc), json(&plain), "{}", extension.name());
        // The other blocks stay as they are.
        let changed = doc
            .blocks
            .iter()
            .zip(&plain.blocks)
            .filter(|(a, b)| a != b)
            .count();
        let expected = match extension {
            Extension::XAlerts => 1,
            Extension::XCallouts => 2,
            _ => 1,
        };
        assert_eq!(changed, expected, "{}", extension.name());
    }
}

#[test]
fn x_extensions_keep_text_without_constructs() {
    let mut all = default_extensions("markdown");
    for extension in NATIVE {
        all.enable(extension);
    }
    for source in [
        "# Heading {#id .class}\n\nA {b} c#d e^f [span]{.x} `code`{.y}\n",
        "> quote\n> > nested\n\n- [ ] task\n",
        "Price: $5 {and} #1, #ff0000 and ^ alone.\n\n::: note\nDiv\n:::\n",
        "[[Wiki]] and ![img](a.png){width=3} and {+a+} {-b-}\n",
    ] {
        assert_eq!(
            json(&read_exts(source, all)),
            json(&read(source, &[])),
            "{source}"
        );
    }
}

fn obsidian(source: &str) -> Pandoc {
    let mut context = Context::pure();
    read_obsidian(source, "", &ReaderOptions::default(), &mut context).unwrap()
}

/// Regression: the Obsidian reader kept `%%comments%%` as text.
#[test]
fn obsidian_removes_comments_but_not_code() {
    let doc = obsidian(
        "Text %%hidden comment%% more.\n\n%%\nblock\ncomment\n%%\n\nCode `%%keep%%`.\n\n```\n%%keep%%\n```\n\nOpen %% only.\n",
    );
    assert_eq!(
        doc.blocks,
        [
            para("Text more."),
            Block::Para(vec![
                Inline::Str("Code".into()),
                Inline::Space,
                Inline::code(Attr::default(), "%%keep%%".into()),
                Inline::Str(".".into()),
            ]),
            Block::code_block(Attr::default(), "%%keep%%".into()),
            para("Open %% only."),
        ]
    );
    // A comment over many lines keeps the line numbers of what follows.
    assert_eq!(strip_comments_for_test("a %%x\ny%% b\nc"), "a \n b\nc");
    assert_eq!(strip_comments_for_test("a %%x%% b %%c\nd"), "a  b %%c\nd");
}

/// Regression: a nested quote in a callout (`> > Nested quote`) became text.
#[test]
fn obsidian_keeps_a_nested_quote_in_a_callout() {
    let doc = obsidian("> [!warning]- Title\n> Callout text\n> > Nested quote\n");
    assert_eq!(
        doc.blocks,
        [callout(
            CalloutKind::Warning,
            Some("Title"),
            CalloutCollapse::Closed,
            vec![
                para("Callout text"),
                Block::BlockQuote(vec![para("Nested quote")]),
            ],
        )]
    );
}

fn strip_comments_for_test(text: &str) -> String {
    crate::native::strip_comments(text).into_owned()
}

#[test]
fn obsidian_keeps_abbreviation_nbsp_with_autolinks() {
    let simple = obsidian("See e.g. Mr. Smith.");
    assert_eq!(
        simple.blocks,
        [Block::Para(vec![
            Inline::Str("See".into()),
            Inline::Space,
            Inline::Str("e.g.\u{00a0}Mr.\u{00a0}Smith.".into()),
        ])]
    );

    let mixed = obsidian("Visit https://example.com e.g. Dr. Jones.");
    assert_eq!(
        mixed.blocks,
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
