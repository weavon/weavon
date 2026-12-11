//! Checks how the Muse writer writes empty inline code.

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

fn code(text: &str) -> Inline {
    Inline::Code(Box::new((Attr::default(), text.into())))
}

#[test]
fn muse_writer_writes_empty_code_as_a_code_tag_like_pandoc() -> TestResult {
    let s = |text: &str| Inline::Str(text.into());
    let cases = [
        (Block::Para(vec![code("")]), "<code></code>\n"),
        (
            Block::Para(vec![s("a"), code(""), s("b")]),
            "a<code></code>b\n",
        ),
        (
            Block::header(1, Attr::default(), vec![code("")]),
            "* <code></code>\n",
        ),
        (Block::Para(vec![code("x")]), "=x=\n"),
        (Block::Para(vec![code("a=b")]), "<code>a=b</code>\n"),
        (Block::Para(vec![code(" x")]), "<code> x</code>\n"),
    ];
    for (block, expected) in cases {
        assert_eq!(write(block)?, expected);
    }
    Ok(())
}
