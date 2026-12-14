//! Checks that the Vimdoc writer starts a list that opens a list item on the
//! item's marker line, as Pandoc does.

use weavon_ast::{Block, Inline, ListAttributes, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("vimdoc").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn plain(text: &str) -> Vec<Block> {
    vec![Block::Plain(vec![Inline::Str(text.into())])]
}

#[test]
fn vimdoc_writer_starts_nested_list_on_marker_line_like_pandoc() -> TestResult {
    let inner = Block::BulletList(vec![plain("a"), plain("b")]);
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![inner.clone()]])])?,
        "- - a\n  - b\n"
    );
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![Block::BulletList(
            vec![vec![Block::BulletList(vec![plain("a")])]]
        )]])])?,
        "- - - a\n"
    );
    assert_eq!(
        write(vec![Block::ordered_list(
            ListAttributes::default(),
            vec![vec![inner]]
        )])?,
        "1. - a\n   - b\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_blocks_after_nested_list() -> TestResult {
    let mut item = vec![Block::BulletList(vec![plain("a")])];
    item.extend(plain("b"));
    assert_eq!(
        write(vec![Block::BulletList(vec![item, plain("c")])])?,
        "- - a\n\n  b\n- c\n"
    );
    Ok(())
}
