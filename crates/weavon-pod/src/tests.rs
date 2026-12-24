use super::*;
use weavon_core::Result;

fn read(sources: &Sources, options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    unboxed(super::read(sources, options, context))
}

fn pod(input: &str, depth: usize) -> Result<Pandoc> {
    let mut context = Context::pure();
    context.limits.max_nesting_depth = depth;
    read(
        &Sources::from_text(input),
        &ReaderOptions::default(),
        &mut context,
    )
}

#[test]
fn native_heading_ids_match_section_links() -> Result<()> {
    let input = Sources::from_text(
        "=pod\n\nL<gauge instructions|/Using the C<dial>>\n\n=head1 Using the C<dial>\n\n=head1 Using the C<dial>\n",
    );
    let mut context = Context::pure();
    context.set_compat_mode(weavon_core::CompatMode::Native);
    let doc = read(&input, &ReaderOptions::default(), &mut context)?;
    let [
        Block::Para(inlines),
        Block::Header(first),
        Block::Header(second),
    ] = doc.blocks.as_slice()
    else {
        panic!("Expected a link followed by two headings");
    };
    assert!(matches!(inlines.as_slice(), [Inline::Link(link)]
            if link.2.url == "#using-the-dial"));
    assert_eq!(first.1.id, "using-the-dial");
    assert_eq!(second.1.id, "using-the-dial-1");
    Ok(())
}

#[test]
fn section_links_find_the_heading_with_the_same_text() -> Result<()> {
    let input = Sources::from_text(
        "=pod\n\nL</Setup?> and L<text|/\"Setup!\">\n\n=head1 Setup!\n\n=head1 Setup?\n",
    );
    let links = |doc: &Pandoc| -> Vec<(String, usize)> {
        let Some(Block::Para(inlines)) = doc.blocks.first() else {
            panic!("Missing the paragraph with the links");
        };
        inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Link(link) => Some((link.2.url.to_string(), link.0.attributes.len())),
                _ => None,
            })
            .collect()
    };
    let mut context = Context::pure();
    context.set_compat_mode(weavon_core::CompatMode::Native);
    let doc = read(&input, &ReaderOptions::default(), &mut context)?;
    let [_, Block::Header(first), Block::Header(second)] = doc.blocks.as_slice() else {
        panic!("Expected a paragraph followed by two headings");
    };
    assert_eq!(
        (first.1.id.as_str(), second.1.id.as_str()),
        ("setup", "setup-1")
    );
    assert_eq!(
        links(&doc),
        [("#setup-1".to_owned(), 0), ("#setup".to_owned(), 0)]
    );
    let doc = read(&input, &ReaderOptions::default(), &mut Context::pure())?;
    assert_eq!(
        links(&doc),
        [("#setup".to_owned(), 0), ("#setup".to_owned(), 0)]
    );
    Ok(())
}

#[test]
fn keeps_nested_codes_and_literal_angles() {
    let doc = pod("=pod\n\nB<< I<word> and <x> >>", 2).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Strong(vec![
            Inline::Emph(vec![Inline::Str("word".into())]),
            Inline::Space,
            Inline::Str("and".into()),
            Inline::Space,
            Inline::Str("<x>".into()),
        ])])]
    );
}

#[test]
fn treats_equals_without_a_letter_as_text() {
    let doc = pod(
        "=pod\n\n= foo\n\n=1x\n\n=\n\n=_x\n\n=cut\n\n= not pod\n\n==x\n\n=1x\n\n=\n\n=_x\n",
        128,
    )
    .unwrap();
    assert_eq!(
        doc.blocks,
        vec![
            Block::Para(vec![
                Inline::Str("=".into()),
                Inline::Space,
                Inline::Str("foo".into())
            ]),
            Block::Para(vec![Inline::Str("=1x".into())]),
            Block::Para(vec![Inline::Str("=".into())]),
            Block::Para(vec![Inline::Str("=_x".into())]),
        ]
    );
}

#[test]
fn classifies_item_markers_without_converting_numbers() {
    for marker in ["+2", "7..", "2\u{a0}"] {
        let input = format!("=over\n\n=item 1\n\nx\n\n=item {marker}\n\ny\n\n=back\n");
        let doc = pod(&input, 128).unwrap();
        assert!(
            matches!(&doc.blocks[..], [Block::DefinitionList(_)]),
            "{marker}: {:?}",
            doc.blocks
        );
    }
    for marker in ["99999999999999999999", "02", "2."] {
        let input = format!("=over\n\n=item 1\n\nx\n\n=item {marker}\n\ny\n\n=back\n");
        let doc = pod(&input, 128).unwrap();
        assert!(
            matches!(&doc.blocks[..], [Block::OrderedList(_)]),
            "{marker}: {:?}",
            doc.blocks
        );
    }
}

#[test]
fn resolves_entities_from_parsed_content() {
    for (input, expected) in [
        ("E< lt >", "<"),
        ("E<I<lt>>", "<"),
        ("E<< foo >>", "E<foo>"),
        ("E<foo  bar>", "E<foo bar>"),
        ("E<B<x>>", "E<x>"),
        ("E<lt >", "E<lt >"),
        ("E<0>", "\u{fffd}"),
        ("E<00>", "\u{fffd}"),
        ("E<0x0>", "\u{fffd}"),
        ("E<0x00>", "\u{fffd}"),
    ] {
        let doc = pod(&format!("=pod\n\n{input}\n"), 128).unwrap();
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![Inline::Str(expected.into())])],
            "{input}"
        );
    }
}

#[test]
fn reports_unknown_codes_before_unclosed_delimiters() {
    for input in ["Y<bar", "B<Y<bar", "Y<Q<bar>>"] {
        assert_parse_error(
            &format!("=pod\n\n{input}\n"),
            "unknown Pod formatting code Y",
        );
    }
}

#[test]
fn reports_bare_end_in_raw_block() {
    assert_parse_error(
        "=begin html\n\nx\n\n=end\n",
        "Error at (line 5, column 5):\nunexpected '\\n'\n=end\n    ^",
    );
}

#[test]
fn reports_the_first_mismatched_character_in_end_format() {
    assert_parse_error(
        "=begin :note\n\nx\n\n=end :other\n",
        "Error at (line 5, column 7):\nunexpected 'o'\n=end :other\n      ^",
    );
    assert_parse_error(
        "=begin :note\n\nx\n\n=end :note extra\n",
        "Error at (line 5, column 12):\nunexpected 'e'\n=end :note extra\n           ^",
    );
}

#[test]
fn preserves_non_ascii_whitespace_and_escapes_error_characters() {
    let doc = pod("=pod\n\nx\u{a0}\u{3000}\n", 128).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("x\u{a0}\u{3000}".into())])]
    );
    let doc = pod("=head1 \u{a0}Title\n\n=for html\u{a0} x\n", 128).unwrap();
    assert_eq!(
        doc.blocks,
        vec![
            Block::header(1, Attr::default(), vec![Inline::Str("\u{a0}Title".into())]),
            Block::raw_block(Format::new("html"), "\u{a0} x\n".into()),
        ]
    );
    assert_parse_error(
        "=head1\u{a0}Title\n",
        "Error at (line 1, column 7):\nunexpected '\\160'\n=head1\u{a0}Title\n      ^",
    );
    assert_parse_error(
        "=pod\n\n=éx\n",
        "Error at (line 3, column 2):\nunexpected '\\233'\nexpecting Pod command\n=éx\n ^",
    );
}

fn assert_parse_error(input: &str, expected: &str) {
    let error = pod(input, 128).unwrap_err();
    assert_eq!(error.exit_code(), 64);
    assert_eq!(error.to_string(), expected);
}

#[test]
fn rejects_spaces_in_url_targets() {
    for (link, column) in [
        ("L<https://example.org/a b>", 24),
        ("L<text|https://example.org/a b>", 29),
    ] {
        assert_parse_error(
            &format!("=pod\n\n{link}\n\n=cut\n"),
            &format!(
                "Error at (line 3, column {column}):\nunexpected ' '\nexpecting Pod paragraph\n{link}\n{:>column$}",
                "^",
            ),
        );
    }
}

#[test]
fn rejects_unclosed_openers_in_one_scan() {
    let input = format!("=pod\n\n{}text", "B<< ".repeat(30_000));
    let error = pod(&input, 128).unwrap_err();
    assert_eq!(error.exit_code(), 64);
    assert_eq!(
        error.to_string(),
        "Error at (line 5, column 1):\nunexpected '\\n'\nexpecting Pod paragraph\n\n^"
    );
}

#[test]
fn limits_input_size() {
    let mut context = Context::pure();
    context.limits.max_input_size = 32;
    let input = Sources::from_text(format!("=head1 {}", "x".repeat(32)));
    assert!(matches!(
        read(&input, &ReaderOptions::default(), &mut context),
        Err(Error::App(_))
    ));
}

#[test]
fn nested_blocks_and_inlines_fit_on_a_two_mebibyte_stack() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let input = format!(
                "{}{}word{}\n\n{}",
                "=over\n\n".repeat(160),
                "B<".repeat(160),
                ">".repeat(160),
                "=back\n\n".repeat(160),
            );
            assert!(pod(&input, 320).is_ok());
            assert!(matches!(pod(&input, 319), Err(Error::App(_))));
            let invalid = format!("{input}=over\n\n");
            assert!(matches!(pod(&invalid, 320), Err(Error::Parse(_))));
        })
        .unwrap()
        .join()
        .unwrap();
}
