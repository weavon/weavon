use super::{plain, read};
use weavon_ast::{Block, Inline};
use weavon_core::Context;

#[test]
fn closed_djot_attrs_blank_lines_and_multiline_quotes_match_pandoc() {
    let mut compat = Context::pure();

    for (input, second_word) in [
        ("{.a} text\n indented\n", "indented"),
        ("{% comment %} text\n b\n", "b"),
        ("{#id} text\n b\n", "b"),
        ("{k=\"v\"} hi\n b\n", "b"),
        ("{.a .b}foo\n b\n", "b"),
        ("{.a %close%} b\n b\n", "b"),
    ] {
        let doc = read(input, &mut compat).unwrap();
        assert_eq!(
            doc.blocks.len(),
            2,
            "expected 2 paras for {input:?}, got {:?}",
            doc.blocks
        );
        assert_eq!(
            doc.blocks[1],
            Block::Para(vec![plain(second_word)]),
            "{input:?}"
        );
    }

    let list_doc = read("- {.a} text\n   b\n- c\n", &mut compat).unwrap();
    assert!(
        matches!(
            list_doc.blocks.as_slice(),
            [Block::BulletList(items)] if items.len() == 2 && items[0].len() == 2
        ),
        "list item split failed: {:?}",
        list_doc.blocks
    );
    let quote_doc = read("> {.a} text\n>  b\n> c\n", &mut compat).unwrap();
    assert!(
        matches!(
            quote_doc.blocks.as_slice(),
            [Block::BlockQuote(blocks)] if blocks.len() == 2
        ),
        "blockquote split failed: {:?}",
        quote_doc.blocks
    );

    for input in ["{.a}\n\nhi\n", "{.a\n .b}\n\nhi\n", "{.a\n .b}\n   \nhi\n"] {
        let doc = read(input, &mut compat).unwrap();
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![plain("hi")])],
            "{input:?}"
        );
    }
    let heading_blank = read("{.a\n .b}\n\n# Hi\n", &mut compat).unwrap();
    let [Block::Div(sec)] = heading_blank.blocks.as_slice() else {
        panic!("expected section div: {:?}", heading_blank.blocks);
    };
    assert_eq!(sec.0.classes, vec!["section"]);

    let kept = read("{.a\n .b}\n{% ok %}\nhi\n", &mut compat).unwrap();
    let [Block::Div(div)] = kept.blocks.as_slice() else {
        panic!("expected wrapper div: {:?}", kept.blocks);
    };
    assert_eq!(div.0.classes, vec!["a", "b"]);

    let esc_nl = read("{k=\"a\\\n b\"}\n# Hi\n", &mut compat).unwrap();
    let [Block::Div(sec)] = esc_nl.blocks.as_slice() else {
        panic!("expected section div: {:?}", esc_nl.blocks);
    };
    assert_eq!(sec.0.get("k"), Some("a\nb"));

    let collapsed = read("{k=\"a  \n b\"}\n# Hi\n", &mut compat).unwrap();
    let [Block::Div(sec)] = collapsed.blocks.as_slice() else {
        panic!("expected section div: {:?}", collapsed.blocks);
    };
    assert_eq!(sec.0.get("k"), Some("a b"));

    let wrapped = read("{k=\"a b\"}\nhi\n", &mut compat).unwrap();
    let [Block::Div(div)] = wrapped.blocks.as_slice() else {
        panic!("expected wrapper div: {:?}", wrapped.blocks);
    };
    assert_eq!(
        div.0.attributes,
        vec![("wrapper".into(), "1".into()), ("k".into(), "a b".into())]
    );

    let comment_brace = read("{.a\n  % a } b %\n  .b}\ntext\n", &mut compat).unwrap();
    assert_eq!(
        comment_brace.blocks,
        vec![
            Block::Para(vec![Inline::Space, plain("b"), Inline::Space, plain("%")]),
            Block::Para(vec![plain(".b}"), Inline::SoftBreak, plain("text")]),
        ]
    );
}

#[test]
fn blank_lines_preserve_chained_block_attrs_and_discard_before_blocks() {
    let mut compat = Context::pure();

    for (input, expected_classes) in [
        ("{.a}\n\n{.b}\nx\n", vec!["a", "b"]),
        ("{.a\n .b}\n\n{.c}\nx\n", vec!["a", "b", "c"]),
        ("{.a}\n\n\n{.b}\n\n{.c}\nx\n", vec!["a", "b", "c"]),
        ("{.a}\n\n{% c %}\nx\n", vec!["a"]),
        ("{.a}\n{.b}\nx\n", vec!["a", "b"]),
    ] {
        let doc = read(input, &mut compat).unwrap();
        let [Block::Div(div)] = doc.blocks.as_slice() else {
            panic!("expected wrapper div for {input:?}, got {:?}", doc.blocks);
        };
        assert_eq!(div.0.classes, expected_classes, "{input:?}");
    }

    let heading = read("{.a}\n\n{.b}\n# Hi\n", &mut compat).unwrap();
    let [Block::Div(sec)] = heading.blocks.as_slice() else {
        panic!("expected section div: {:?}", heading.blocks);
    };
    assert_eq!(sec.0.classes, vec!["a", "b", "section"]);

    for input in ["{.a}\n\n{.b}\n\nhi\n", "{.a\n .b}\n\nhi\n"] {
        let doc = read(input, &mut compat).unwrap();
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![plain("hi")])],
            "{input:?}"
        );
    }

    let attr_with_tail = read("{.a}\n\n{.b} x\n", &mut compat).unwrap();
    assert_eq!(
        attr_with_tail.blocks,
        vec![Block::Para(vec![Inline::Space, plain("x")])]
    );
}

#[test]
fn quoted_attr_values_preserve_unicode_spaces_and_fold_djot_separators() {
    let mut compat = Context::pure();

    for (input, expected) in [
        ("{k=\"a\u{00a0}b\"}\n# Hi\n", "a\u{00a0}b"),
        ("{k=\"a\u{00a0}b\n c\"}\n# Hi\n", "a\u{00a0}b c"),
        ("{k=\"a\u{2003}b\"}\n# Hi\n", "a\u{2003}b"),
        ("{k=\"a\u{202f}b\"}\n# Hi\n", "a\u{202f}b"),
        ("{k=\"a\u{3000}b\"}\n# Hi\n", "a\u{3000}b"),
        ("{k=\"a\x0bb\x0cc\"}\n# Hi\n", "a\x0bb\x0cc"),
        ("{k=\"a\tb\"}\n# Hi\n", "a b"),
        ("{k=\"a\r\n b\"}\n# Hi\n", "a b"),
    ] {
        let doc = read(input, &mut compat).unwrap();
        let [Block::Div(sec)] = doc.blocks.as_slice() else {
            panic!("expected section div for {input:?}, got {:?}", doc.blocks);
        };
        assert_eq!(sec.0.get("k"), Some(expected), "{input:?}");
    }

    let inline_doc = read("[x]{k=\"a\u{00a0}b\n c\"}\n", &mut compat).unwrap();
    let [Block::Para(inlines)] = inline_doc.blocks.as_slice() else {
        panic!("expected para: {:?}", inline_doc.blocks);
    };
    let [Inline::Span(span)] = inlines.as_slice() else {
        panic!("expected span: {inlines:?}");
    };
    assert_eq!(span.0.get("k"), Some("a\u{00a0}b c"));
}

#[test]
fn multiline_brace_para_scans_linearly_and_handles_edge_cases() {
    let mut compat = Context::pure();

    for (input, expected_paras) in [
        ("{k=\"a\n b\n c\"} tail\n indented\n", 2),
        ("{k=\"a\\\"\n b\"} tail\n indented\n", 2),
        ("{% } %\n .a} tail\n", 2),
        ("{% \" %\n .a} tail\n indented\n", 2),
        ("{k=a% \" %\n .c} tail\n indented\n", 2),
        ("{not attr} tail\n indented\n", 1),
        ("{k=\"a\n b\" bad} tail\n indented\n", 1),
    ] {
        let doc = read(input, &mut compat).unwrap();
        assert_eq!(
            doc.blocks.len(),
            expected_paras,
            "unexpected para count for {input:?}: {:?}",
            doc.blocks
        );
    }

    let n = 1000;
    let mut big = String::from("{k=\"a\n");
    for _ in 0..n {
        big.push_str(" b\n");
    }
    big.push_str(" c\"} tail\n");
    let _ = crate::attrs::take_parse_stats();
    let doc = read(&big, &mut compat).unwrap();
    let (calls, bytes) = crate::attrs::take_parse_stats();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Space, plain("tail")])]
    );
    assert!(
        calls <= 6,
        "expected O(1) attrs::parse calls on {n}-line attr para, got {calls}"
    );
    assert!(
        bytes <= 4 * big.len(),
        "expected O(N) bytes parsed by attrs::parse on {n}-line attr para, got {bytes} for len {}",
        big.len()
    );
}
