//! Checks how the Typst writer writes an empty code block.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_typst::writer("typst").ok_or("Missing writer.")?;
    let Output::Text(mut text) =
        writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text.to_string())
}

fn code(classes: &[&str], text: &str) -> Block {
    let classes = classes.iter().map(|class| (*class).into()).collect();
    Block::CodeBlock(Box::new((Attr::new("", classes, vec![]), text.into())))
}

#[test]
fn typst_writer_writes_no_line_inside_an_empty_code_block_like_pandoc() -> TestResult {
    let cases = [
        (vec![code(&[], "")], "```\n```\n"),
        (vec![code(&["haskell"], "")], "```haskell\n```\n"),
        (
            vec![
                Block::Para(vec![Inline::Str("a".into())]),
                code(&[], ""),
                Block::Para(vec![Inline::Str("b".into())]),
            ],
            "a\n\n```\n```\n\nb\n",
        ),
        (
            vec![Block::BulletList(vec![vec![code(&[], "")]])],
            "- ```\n  ```\n",
        ),
        (vec![code(&[], "\n")], "```\n\n```\n"),
        (vec![code(&[], " ")], "```\n \n```\n"),
        (vec![code(&[], "x\n")], "```\nx\n```\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write(blocks)?, expected);
    }
    Ok(())
}
