//! Checks that the ANSI writer drops the space after the number of an empty
//! ordered item and keeps it after the bullet of an empty bullet item. The
//! expected values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{
    Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Meta, Pandoc,
};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_tail_writers::writer("ansi").ok_or("Missing writer.")?;
    let Output::Text(text) = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    Ok(format!("{text}\n"))
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn ordered(items: Vec<Vec<Block>>) -> Block {
    Block::ordered_list(ListAttributes::default(), items)
}

#[test]
fn an_empty_ordered_item_has_no_space_after_its_number_like_pandoc() -> TestResult {
    let empty_div = Block::Div(Box::new((Attr::default(), Vec::new())));
    let alpha = ListAttributes {
        start: 1,
        style: ListNumberStyle::LowerAlpha,
        delim: ListNumberDelim::OneParen,
    };
    let start_nine = ListAttributes {
        start: 9,
        ..ListAttributes::default()
    };
    let cases = [
        (ordered(vec![vec![]]), "1.\n".to_owned()),
        (
            ordered(vec![vec![], vec![plain("a")]]),
            "1.\n\n2. a\n".to_owned(),
        ),
        (
            ordered(vec![vec![plain("a")], vec![]]),
            "1. a\n\n2.\n".to_owned(),
        ),
        (ordered(vec![vec![empty_div]]), "1.\n".to_owned()),
        (Block::ordered_list(alpha, vec![vec![]]), "a)\n".to_owned()),
        (
            Block::ordered_list(start_nine, vec![vec![], vec![]]),
            " 9.\n\n10.\n".to_owned(),
        ),
        (
            Block::BulletList(vec![vec![ordered(vec![vec![]])]]),
            "• 1.\n".to_owned(),
        ),
    ];
    for (block, body) in cases {
        assert_eq!(write(vec![block])?, format!("{body}{END}"));
    }
    Ok(())
}

#[test]
fn an_empty_bullet_item_keeps_the_space_after_its_bullet_like_pandoc() -> TestResult {
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![]])])?,
        format!("• {END}")
    );
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![
            Block::Plain(Vec::new())
        ]])])?,
        format!("• {END}")
    );
    Ok(())
}
