//! Checks how the Muse writer writes underlined text.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(block: Block) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![block],
    };
    let writer = weavon_light::writer("muse").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

#[test]
fn muse_writer_writes_underline_with_underscores_like_pandoc() -> TestResult {
    let s = |text: &str| Inline::Str(text.into());
    let u = |xs: Vec<Inline>| Inline::Underline(xs);
    let cases = [
        (Block::Para(vec![u(vec![s("a")])]), "_a_\n"),
        (
            Block::Para(vec![u(vec![s("a"), Inline::Space, s("b")])]),
            "_a b_\n",
        ),
        (Block::Para(vec![u(vec![])]), "__\n"),
        (
            Block::Para(vec![s("x"), u(vec![s("a")]), s("y")]),
            "x_a_y\n",
        ),
        (
            Block::Para(vec![u(vec![Inline::Emph(vec![s("a")])])]),
            "_*a*_\n",
        ),
        (
            Block::Para(vec![Inline::Strong(vec![u(vec![s("a")])])]),
            "**_a_**\n",
        ),
        (Block::Para(vec![u(vec![u(vec![s("a")])])]), "__a__\n"),
        (
            Block::Para(vec![u(vec![s("a=b")])]),
            "_<verbatim>a=b</verbatim>_\n",
        ),
        (
            Block::header(1, Attr::default(), vec![u(vec![s("a")])]),
            "* _a_\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(block)?, expected);
    }
    Ok(())
}
