//! Checks that the Muse writer puts a word with `::` in `<verbatim>`, so it
//! does not read as a definition.

use weavon_ast::{Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("muse").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (index, word) in text.split(' ').enumerate() {
        if index > 0 {
            out.push(Inline::Space);
        }
        out.push(s(word));
    }
    out
}

#[test]
fn muse_writer_puts_a_word_with_a_double_colon_in_verbatim_like_pandoc() -> TestResult {
    let cases = [
        (
            vec![Block::Para(words("a :: b"))],
            "a <verbatim>::</verbatim> b\n",
        ),
        (vec![Block::Para(words("::"))], "<verbatim>::</verbatim>\n"),
        (
            vec![Block::Para(words("a::b"))],
            "<verbatim>a::b</verbatim>\n",
        ),
        (
            vec![Block::Para(words("a ::: b"))],
            "a <verbatim>:::</verbatim> b\n",
        ),
        (
            vec![Block::Para(words("a:: b"))],
            "<verbatim>a::</verbatim> b\n",
        ),
        (
            vec![Block::BulletList(vec![vec![Block::Plain(words("a :: b"))]])],
            " - a <verbatim>::</verbatim> b\n",
        ),
        (
            vec![Block::header(1, Default::default(), words("a :: b"))],
            "* a <verbatim>::</verbatim> b\n",
        ),
        (
            vec![Block::Para(vec![
                s("a"),
                Inline::Space,
                Inline::Emph(vec![s("::")]),
            ])],
            "a *<verbatim>::</verbatim>*\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write(blocks)?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_a_single_colon_plain() -> TestResult {
    assert_eq!(write(vec![Block::Para(words("a:b : c"))])?, "a:b : c\n");
    Ok(())
}
