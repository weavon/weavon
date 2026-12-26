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
